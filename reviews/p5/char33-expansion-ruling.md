# CHAR-33 expansion ruling (Decision Maker, delegated, 2026-12-18)

The stream A implementer asked for the CHAR-33 outline, **Skin on crowd bodies**, to be expanded
into a full WP that one agent can finish and test in this container. If that cannot be done
honestly here, the ruling must say what to do instead. The container has lavapipe and no GPU, a
few CPU cores, about 8 GB of free disk, no network for new crates, no subagents and no person to
ask for weeks. Ollie is away, and the standing instruction sends this decision here. Nothing in
this ruling marks an Open section Decided (R17).

**Verdict: CHAR-33 is buildable and testable here, as one M, with no change to any other crate.**
It goes third in stream A's batch 4, on top of CHAR-35 (8e49df63), which is three of at most six
WPs. The order that `reviews/p5/next-wp-after-char31-ruling.md` and
`reviews/p5/char35-expansion-ruling.md` set stands: DEST-01 is still at `review`, so CHAR-33 comes
next, then ANIM-27. DEST-02 comes back in front as soon as DEST-01 passes review.

The outline leaves one choice open: whether a crowd body's skin family comes from the mesh part
or from the variant. This ruling takes neither as the outline frames it. **The part is the mesh's
first part, as it is for characters, and the profile is the pedestrian's own: the same
`CharacterSkin` its character form reads** (R2, R3). That is what makes "a promoted pedestrian
keeps its family" true by construction, and it needs no format change.

I read the following at the worktree's head, 8e49df63 (`local/anim-11`). No cargo command was run
for this ruling.

Docs:
- AGENTS.md;
- `reviews/p5/char35-expansion-ruling.md` in full (the model for this ruling);
- `reviews/p5/next-wp-after-char31-ruling.md` (the order, and the CHAR-33 notes);
- `reviews/p5/char26-expansion-ruling.md` (R2, which filed CHAR-33; R10, which left crowd
  `profile` colours to it; the CHAR-33 outline);
- `reviews/p5/stream-a-pr-batching-ruling.md`;
- the character rendering build spec: "Where the code stands"; CHAR-02 and CHAR-14 with their
  `Built` and status notes; CHAR-24; CHAR-26 (as referenced); CHAR-32 and CHAR-35 with their
  `Built` paragraphs; the CHAR-33 outline;
- the module spec: Implementation status (CHAR-02's skin paragraph, part materials (CHAR-19),
  part domains (CHAR-20), CHAR-26, CHAR-28, CHAR-31, CHAR-32, CHAR-35, Still to do); What to build
  (2, 4, 14 to 16, 19); How it works: Skin (the G-buffer layout) and Crowds; Public API sketch
  (`SkinProfile`); Invariants; Known traps; Human review required; Risks and open questions;
  Design decisions;
- `progress.md` (row 19 and section 19), `docs/what-to-use.md` (the crowd row), and the ANIM-27
  outline in the animation build spec.

Code:
- `euc_char_render`:
  - `src/skin.rs` (all of it: `SKIN_MODEL_ID`, `skin_param`, `curvature_slot`,
    `vertex_curvature`, `skin_lut_layer`, `skin_lut_sample`, `SKIN_WGSL`);
  - `src/lut.rs` (`LutJobs`, `valid_path`, `DEFAULT_SLOT`);
  - `src/lib.rs` (`SkinProfile`, `CharacterError`, the crate doc);
  - `src/components.rs` (`CharacterSkin`, `CrowdCharacter`, `CrowdFrame`);
  - `src/feature.rs`:
    - `DRAW_WGSL`: `CharOut` (its `curvature` at location 7 and `word` at 6), `vs_deformed` (the
      curvature lookup by `vertex_index` plus the visible list's delta), `fs_character` (the
      model word, the slot, the `profile` colour by `PROFILE_DEBUG_BIT`), `family_color`;
    - `PROFILE_PALETTE`, `CharacterDebugView`, `debug_tint`, `crowd_tint`;
    - `Characters::add_mesh` (curvature per mesh), `set_skin` (the family's layer, the default
      slot), `wait_for_skin_lut`, `skin_lut_pending`, `skin_family_conflicts`;
    - `CharacterFeature` (fields, `new`, `with_characters`), `ExtractedCharacter`,
      `ExtractedCrowd`, `extract`, `sync_crowds`, `sync_ecs`, `apply_crowd_debug_view`;
    - `prepare` (the character visible list's words, `any_skin`, the curvature buffer,
      `write_skin_lut`, the crowd block), `build_characters` (the `char.skin_lut` import),
      `build_crowd` (the pipeline and group 3 switching), `register` (`char.visible`,
      `char.normal_map`, `char.crowd`, `char.crowd_cut`, every crowd pipeline), `destroy`;
  - `src/crowd.rs`: `CROWD_WORDS`, `CROWD_SKIN_WGSL`, `VS_CROWD_WGSL`, `CROWD_CUT_WGSL`,
    `crowd_wgsl`, `crowd_cut_wgsl`, `crowd_vertex_layout`, `CrowdDesc`, `CrowdRenderBatch`,
    `BatchDraw`, `CutDraw`, `MeshEntry`, `Member`, `add_mesh`, `spawn`, `prepare` (the G-buffer
    list, the shadow lists, the map members), `entry_words`, `push_entry`, `cut_of`, and the unit
    test `crowd_cut_vertex_is_vs_crowd_but_its_cutoff`;
  - `tests/skin.rs` (its rig, `uv_sphere`, `merged`, `lit_face`, `FacePixel`, the bounds
    `FACE_RELATIVE` and `FACE_FLOOR`, `profile_debug_view_colours_by_family`), `tests/crowds.rs`
    (its rig, `compare`, `assert_twins`), `tests/crowd_cut_parts.rs` (its rigs, coverage texels,
    the promotion helpers), `tests/ecs.rs` (`debug_view_setting_tints_and_restores`);
- `euc_renderer`: `mesh.rs` (`SKINNED_STRIDE`, `SKINNED_UV1_OFFSET`, `SKINNED_TANGENT_OFFSET`,
  `MeshData::uv1`), `deferred::model_word`;
- `euc_rhi`: `BufferUsage`, `CommandEncoder::set_vertex_buffer` (a slot and an offset),
  `draw_indexed`, `GraphicsPipelineDesc::vertex_buffers`, the web profile in `device.rs`.

## What the code has, and the gaps that shape the ruling

1. **The skin model is a per-draw word plus a per-vertex curvature.** A character's visible list
   entry carries its model word (`model_word(SKIN_MODEL_ID, skin_param(family))`, plus
   `PROFILE_DEBUG_BIT` under `profile`). `vs_deformed` reads the curvature from `char_curvature`
   (group 2 binding 1) at `vertex_index` plus a per-draw delta in the list. `fs_character` writes
   the word into `gbuffer.emissive` alpha, and the slot `clamp(curvature / 400, 0, 1)` into
   `gbuffer.normal.w`. Lighting does the rest. Nothing in lighting, materials or the renderer
   needs to change for a second writer of the word.
2. **The crowd already has the word, but writes no skin into it.** A crowd entry's eighth word is
   its model word. Every entry gets the frame's word: 0, or `PROFILE_DEBUG_BIT` under `profile`.
   So `fs_character` already colours every crowd body grey under `profile`. The word is per
   entry, and an entry is per member and part (CHAR-32), so a per-member, per-part word costs no
   new word. **No ninth word is needed** (CHAR-35's gap 2 still holds).
3. **The crowd has no curvature, and no free per-draw slot for a delta.** `vs_crowd` passes 0.0
   as `CharOut`'s curvature. The crowd's group 2 (`char.crowd`) binds the list and the atlas, and
   leaves binding 1 free. A storage buffer there would need a per-draw delta (the curvature's
   start less the mesh's `base_vertex`), and the list has no free word for it.
   - Indexing by `vertex_index` alone would need a buffer as large as the mesh pool.
   - A uniform record, as CHAR-35's cutoff, would need a third group 3 layout.
   - **A second vertex buffer needs neither.** Drawn with `base_vertex` 0, the pool's vertex
     buffer bound at `base_vertex × SKINNED_STRIDE`, and the curvature buffer bound at the
     mesh's first curvature, it fetches the mesh's own curvature per vertex. The RHI takes a
     slot and an offset (`set_vertex_buffer(slot, buffer, offset)`), and pipelines take several
     vertex buffer layouts. It adds no storage binding, so CHAR-24's budget is untouched.
4. **`vs_crowd` is an entry point, so it cannot be called.** WGSL forbids calling an entry point.
   CHAR-35 copied `vs_crowd` into `vs_crowd_cut` and pinned the copy with a unit test. A skin
   stage needs a vertex input that `vs_crowd` lacks, so it is a copy too, and so is its cut twin.
5. **Characters put their profile on part 0 only.** `Characters::set_skin` and the ECS
   `CharacterSkin` give the whole character one profile. The draw loop gives it to the first part,
   and later parts draw with word 0 (CHAR-19: "the skin, eye, teeth and normal-map profiles apply
   to the first part"). A promoted pedestrian's character therefore has skin on part 0 only,
   whatever the crowd does.
6. **The profile a promoted pedestrian's character uses is the entity's `CharacterSkin`.** The
   character extract reads `Option<&CharacterSkin>`, and `sync_ecs` gives it to the character. The
   crowd extract does not read it.
7. **The variant table has no skin field.** `CrowdVariantTable` v1 has outfits and tints. A
   family per row would change its format (Data formats, and CHAR-34's planned version 2) and
   CHAR-26's pinned pick. That is a format decision, and it is not needed: a game that wants skin
   to vary with the seed can pick a profile from the seed in its `MemberHooks` and put it in
   `CharacterSkin`.
8. **The skin table is handed to lighting by the character path only.** `prepare` writes
   `char.skin_lut` only when a drawn character has skin (`any_skin`). `build_characters` imports
   it into the graph, and returns before that when no character draws. A crowd-only scene would
   leave lighting on its plain-cosine fallback.
9. **The family's table layer lives in `Characters`' state.** `families` (the path each layer is
   made from) and `LutJobs` are in `Characters`. `Crowds` is a separate handle with its own lock.
   `CharacterFeature` makes both, and `with_characters` replaces the `Characters` after.
10. **Struct literals pin three types.** Existing tests build `CrowdDesc` and `CrowdCharacter` by
    struct literal, so neither can gain a field. No test builds `CrowdRenderBatch` by literal, so
    it can gain one, as CHAR-35 gave it `cut`.
11. **Disk.** About 8 GB is free. One new test binary, the `euc_char_render` tests and one
    `xtask ci` fit, with less margin than CHAR-35 had (stop condition 9).

## Rulings

**R1. Scope.** CHAR-33 builds, in `euc_char_render` only:
- **A skin profile per crowd member** (R2, R4): `Crowds::set_skin`, and the entity's
  `CharacterSkin` for ECS crowd bodies.
- **Skin on the member's first part** in the G-buffer (R3, R5): the model word with the family,
  and the bind-pose curvature per vertex reaching the crowd vertex stage (R6, R7).
- **The skin table** for crowd skin, through the same family layers characters use (R8).
- **The promoted pedestrian** keeps its family, by reading the same component in both forms (R9).
- **`r.char.debug_view` `profile`** colours a crowd body's skin part by family, as it colours a
  character's, with no new code in the shader (R5).

Members without a profile keep CHAR-35's exact path and bytes (R11). Shadows, maps, impostors and
the variant table are unchanged (R10).

**R2. Where the profile comes from: the pedestrian, not the variant or the mesh part.**
- **ECS crowd bodies** take the entity's `CharacterSkin`, the component the character form
  already reads. The crowd extract reads it beside `CrowdCharacter`.
- **Handle members** take `Crowds::set_skin(id, profile)`, as `Characters::set_skin` gives a
  character its profile.
- **The profile's family** is the model word's parameter. Its mean free path makes the family's
  table layer (R8). Its albedo and roughness are not read, as for characters: they come from the
  part's material (the outfit, CHAR-32).

Why not the variant:
- it needs a table format change (gap 7), which is CHAR-34's version 2 and a Data formats edit;
- it changes nothing a game cannot already do: a profile picked from the seed in the game's hook.

Why not a profile per mesh part:
- the character form keeps its profile per character (gap 6). A per-mesh family would have to
  override the game's own `CharacterSkin` on promotion to keep the family, which makes two
  owners of one component;
- one family per mesh cannot vary per pedestrian.

**R3. Which part is skin: the first, as for characters.**
- A member's profile applies to **part 0** of its crowd mesh only, exactly as a character's
  profile applies to its first part (gap 5). Later parts draw with the standard model.
- A one-part mesh is skin over the whole body, as a one-part character with a profile is.
- So a game puts its pedestrian's skin (face, hands) first among the crowd mesh's submeshes, and
  first in the character mesh too.
- Skin on another part, or on two parts, needs characters to take it as well. It is recorded under
  "Still to do" (R16), not filed.

**R4. The API.** No field is added to `CrowdDesc` or `CrowdCharacter` (gap 10).

```rust
// euc_char_render::crowd
impl Crowds {
    /// Draws member `id`'s first mesh part with the skin model and `profile` (CHAR-33), or with
    /// the standard model for `None`, as `Characters::set_skin` draws a character's first part.
    /// The family picks the skin table layer, made from the mean free path of the last profile
    /// set for that family through this or the feature's `Characters` handle. Albedo and
    /// roughness come from the part's material. Refuses a path that is not finite and positive
    /// (`InvalidSkin`), then an unknown member (`UnknownCrowd`).
    pub fn set_skin(&self, id: CrowdId, profile: Option<SkinProfile>) -> Result<(), CharacterError>;
    /// The member's profile, from `set_skin` (or its entity's `CharacterSkin`).
    pub fn skin(&self, id: CrowdId) -> Option<SkinProfile>;
}

pub struct CrowdRenderBatch {
    // …CHAR-32's and CHAR-35's fields, then:
    /// The batch draws part 0 and at least one of its members has a skin profile (CHAR-33).
    pub skin: bool,
}
```

- **Refusals, in this order:** `CharacterError::InvalidSkin` when the profile's path fails
  `lut::valid_path` (on an unknown member too); then `UnknownCrowd(id)`. No new error variant.
- **No device argument.** The change takes effect at the next `prepare`.
- **`CharacterSkin`'s rustdoc** gains: "On an entity with a `CrowdCharacter`, its crowd body's
  first part draws with this profile too (CHAR-33)."
- A member keeps its profile through form changes (body, band, switch, impostor) and through
  `set_seed`, `set_tier` and `set_cast_shadow`. `despawn` drops it.

**R5. The word: per G-buffer entry, part 0 only.**
- In `prepare`'s **G-buffer list**, the part-0 entry of a member with a profile carries
  `model_word(SKIN_MODEL_ID, skin_param(family)) | w`, where `w` is the frame's word (0, or
  `PROFILE_DEBUG_BIT` under `profile`). Every other G-buffer entry carries `w`, as now.
- **Shadow lists and map members keep `w`**, as now. Their bytes do not change with skin, and
  depth passes do not read the word.
- `CROWD_WORDS` stays 8. The entry layout, the share in the slot entry, and the shadow and map
  stride are unchanged.
- **`profile`, with no shader change:**
  - a skin member's first part shows `PROFILE_PALETTE[family]`, through the existing
    `fs_character` code;
  - a member without a profile, and every later part, stays the neutral grey it is now. This is
    a known difference from characters: a character's later parts carry word 0, so `profile`
    shows their material. It is recorded (R16), not changed, so that frames without skin keep
    their bytes with `profile` on too.
- `CrowdRenderBatch::skin` is true for a part-0 batch with at least one member with a profile.
  The batches, their order, members, counts and `CrowdStats` are otherwise exactly CHAR-35's.
- A member without a profile in a skin batch writes word `w` and no slot, so its pixels are what
  `char.crowd` would draw (R11 tests it).

**R6. The curvature: a crowd curvature vertex buffer.**
- **Computed once a mesh.** `Crowds::add_mesh` computes `vertex_curvature(&mesh.positions,
  &mesh.normals, &mesh.indices)`, exactly as `Characters::add_mesh` does, and keeps it on the
  `MeshEntry` with its first element in the crowd curvature buffer. So a crowd mesh and the same
  `MeshData` added as a character mesh have bit-identical curvature.
- **New buffer `char.crowd_curvature`, owned by the feature:** every crowd mesh's curvature as
  `f32`, in mesh order, usage `VERTEX | COPY_DST`.
  - `prepare` writes it when a crowd mesh was added since the last write (a dirty flag), and grows
    it as needed.
  - `destroy` frees it (REND-55).
- **The vertex input.** A new vertex buffer layout at slot 1: stride 4, step `Vertex`, one
  attribute at location 6, `Float32`, offset 0. With `crowd_vertex_layout()` at slot 0 this is 7
  attributes in 2 buffers, inside WebGPU's 16 and 8.
- **A skin batch draws with the pool bound at its mesh.** It binds:
  - slot 0: the pool's skinned vertices at offset `base_vertex × SKINNED_STRIDE`;
  - slot 1: `char.crowd_curvature` at offset `first_curvature × 4`;

  and calls `draw_indexed(index_count, instances, first_index, 0, first_instance)`. Indices are
  mesh-relative, so every vertex and its curvature are the mesh's own. The next non-skin batch
  binds slot 0 at offset 0 again and draws with its `base_vertex`, as now.
- **No storage binding is added.** No group layout changes.
- **Fallback, only if the RHI or wgpu refuses the offset draw** (a validation error on lavapipe or
  under the web profile): `add_mesh` uploads a copy of the mesh whose second UV set
  (`MeshData::uv1`) is `[curvature, 0.0]` for each vertex. The skin pipelines then read location
  6 from slot 0 at `SKINNED_UV1_OFFSET`, with no second buffer and the usual `base_vertex`. No
  crowd pipeline reads the second UV set today, so nothing else changes. If the fallback is used,
  the PR says so and records that a crowd mesh's own second UV set is not kept in the pool.

**R7. Pipelines and shaders: two new pipelines, no existing WGSL text changed.**
- **A new WGSL constant in `crowd.rs`** (call it `CROWD_SKIN_MODEL_WGSL`; "skin model" because
  `CROWD_SKIN_WGSL` already names the crowd's joint skinning) holds two vertex stages:
  - `vs_crowd_skin_model`: `vs_crowd`'s text with its name changed, the parameter
    `@location(6) curvature: f32,` added after the tangent's, and `CharOut`'s curvature argument
    `curvature` in place of `0.0` (in the call, `word, 0.0, world` becomes
    `word, curvature, world`);
  - `vs_crowd_skin_model_cut`: `vs_crowd_cut`'s text with the same three changes.
- **Two sources.** `vs_crowd_skin_model` is built from `crowd_source` plus its text, and
  `vs_crowd_skin_model_cut` from CHAR-35's cut source plus its text. Split the constant in two if
  one module cannot hold both. `crowd_source` and `crowd_cut_source` themselves are unchanged.
- **New pipeline `char.crowd_skin_model`:** `vs_crowd_skin_model` with `fs_character`, vertex
  buffers `[crowd_vertex_layout(), the curvature layout]`, and otherwise exactly `char.crowd`'s
  state: layouts `[view, scene, char.crowd, char.normal_map]`, targets, depth, back-face culling.
- **New pipeline `char.crowd_skin_model_cut`:** `vs_crowd_skin_model_cut` with `fs_character`,
  the same two vertex buffers, and otherwise exactly `char.crowd_cut`'s state, group 3
  `char.crowd_cut`.
- **`build_crowd`** picks a batch's pipeline from its `(cut, skin)`:
  - `(false, false)`: `char.crowd`;
  - `(true, false)`: `char.crowd_cut`;
  - `(false, true)`: `char.crowd_skin_model`;
  - `(true, true)`: `char.crowd_skin_model_cut`.

  On a change it sets the pipeline and binds group 3 again (CHAR-35's rule), and it sets slot 0
  as R6 says. With no skin batch, the pass records exactly what it records now.
- **Depth paths are unchanged.** Curvature does not reach depth. `char.crowd_depth`,
  `char.crowd_map_depth` and both cut depth pipelines, the shadow lists and the hook are not
  touched.
- **A unit test pins both copies** (R13).
- `VS_CROWD_WGSL`, `CROWD_SKIN_WGSL`, `CROWD_CUT_WGSL`, `DRAW_WGSL` and `COVERAGE_WGSL` stay byte
  for byte. Every existing pipeline's shader text, layouts and states are unchanged.

**R8. The skin table: one table, one family register, the crowd included.**
- **One register.** A family's layer is made from the mean free path of the **last profile set
  for it through either handle**, `Characters::set_skin` or `Crowds::set_skin`.
- **The link.** The feature links its `Crowds` to its `Characters` in every constructor
  (`new`, `Default`, `with_characters`). `Crowds::set_skin`:
  1. validates;
  2. sets the member under the crowd lock;
  3. releases the crowd lock;
  4. records the family through the link, with the same code `Characters::set_skin` runs (its
     family tail moved into one `pub(crate)` function both call: set the family's path, request
     its layer and the default slot's).

  Neither lock is ever held while the other is taken. So after `Crowds::set_skin`,
  `Characters::wait_for_skin_lut` and `skin_lut_pending` cover the crowd's layers.
- **Writing the table.** `prepare` writes `char.skin_lut` in any frame where a drawn character
  has skin **or a crowd G-buffer batch has `skin`**.
- **Handing it to lighting.** `build_crowd`, for a non-shadow view that draws a skin batch,
  imports `char.skin_lut` when every layer is written and the graph has no `char.skin_lut` yet,
  so a crowd-only scene's skin is lit with the table. `build_characters` is unchanged.
- **`Characters::skin_family_conflicts` stays about characters.** Crowd members are not in it.
  This is recorded (R16). A promoted pedestrian brings no conflict, since both forms read one
  component.

**R9. ECS and the promoted pedestrian.**
- `ExtractedCrowd` gains the entity's `CharacterSkin` as `Option<SkinProfile>`. The crowd query
  gains `Option<&CharacterSkin>`.
- `sync_crowds` calls `Crowds::set_skin` on spawn (each switch between forms spawns again) and
  whenever the profile changed since the last extract, `None` included.
- **The character form is unchanged:** `sync_ecs` already gives the same component to the
  character, on part 0.
- So a pedestrian's family, path and part are the same in both forms, from its first frame in
  each, with no feature-owned state and no ownership rule. That is the outline's gate "a promoted
  pedestrian keeps its family", met by construction and tested (R13).
- An entity without `CharacterSkin` draws the standard model in both forms, as now.

**R10. Other forms and paths: unchanged.**
- **Band and switch (CHAR-28, CHAR-31):** a fading body's part-0 entry carries the member's share
  and its skin word, so its kept pixels are skin. The impostor's pixels are the bake's.
- **Impostors** shade with geometry's standard path: a skin part on an impostor is its bake's
  albedo, with no pre-integrated falloff. No bake recipe changes. This is recorded (R16).
- **Shadows and maps:** no change (R5, R7). `shadow_stats`, `crowd_map_drawn` and `casters()` are
  unchanged.
- **Alpha-cut skin parts (CHAR-35):** a part 0 with both a coverage and a skin member draws with
  `char.crowd_skin_model_cut`. Its pixels are cut as CHAR-35 cuts them, and the kept ones carry
  the skin word and slot. Its shadows are CHAR-35's.
- `lod` and `batch` debug views, the variant table, the look, the tint and the outfit impostors
  are unchanged.

**R11. Without a profile, CHAR-35 bit for bit.**
- A frame in which no member has a profile makes:
  - no skin-model pipeline bind;
  - no slot 1 bind;
  - no change to any word, batch, list, map run, draw or captured byte.

  This holds with `r.char.debug_view` `off` and with `profile`.
- Setting a profile and then `None` puts everything back.
- In a frame with skin:
  - every member without a profile draws bit-identical pixels to the same frame without any
    profile, even in a skin batch;
  - every other mesh's bytes are unchanged;
  - shadow views and cascades are bit-identical.
- Adding a crowd mesh computes its curvature but changes no drawn byte.
- Every existing test passes unchanged (R14).

**R12. Crates, layers, dependencies, PSOs.** Only `euc_char_render` changes:
- `src/crowd.rs`, `src/feature.rs`, `src/components.rs` (rustdoc only) and `src/lib.rs` (the
  crate doc's list);
- one new test file and one new unit test;
- the docs.

`Cargo.toml` is unchanged. No change to `euc_renderer`, `euc_rhi`, `euc_lighting`,
`euc_materials`, `euc_geometry`, `euc_geometry_build`, `euc_animation`, `euc_population` or
`euc_client`, nor to `layers.ron`, `deny.toml`, any settings file, golden, baseline or budget
row.

**No other crate needs to change:**
- lighting reads the model word and the table by name;
- the renderer's `model_word` and `decode_model_word` exist;
- the RHI takes several vertex buffers and a vertex buffer offset;
- `euc_client` registers `shading_models()`, skin included, and writes no crowd skin.

No separate WP is filed. If the build finds otherwise, that is stop condition 1.

**⚠ PSO change.** Two new pipelines, `char.crowd_skin_model` and `char.crowd_skin_model_cut`,
with a new vertex buffer layout (the curvature at slot 1, location 6). No new bind group layout.
Every existing pipeline's shader text, layouts and states are unchanged. Character PSOs need a
one-time re-cook (R16).

**R13. Tests.** Generated neutral data only, with no names from any game. GPU tests return early
with no adapter, and run on lavapipe here. Bounds are CHAR-02's, CHAR-07's and CHAR-35's, and
none is new or looser:
- the skin model's CPU twin: every skin pixel within `FACE_RELATIVE` (0.0034) of the twin plus
  `FACE_FLOOR` (1e-4), with more than 400 skin pixels and more than 5 lit past the terminator;
- G-buffer twins: at most 1% of covered pixels differ, and channels by at most 2/255;
- the curvature slot: within one f16 step;
- a cut: 30 to 70% kept with the 4 × 4 checker at 0.5;
- `profile`: family colours within 2/255, and grey at 188 ± 2.

The full list is in the WP.

**R14. Existing tests: zero edits, zero pins.**
- No existing test, unit test or expectation changes.
- The new unit test goes in `crowd.rs`'s existing `#[cfg(test)]` module, as a new function. New
  GPU tests go in a new `tests/crowd_skin.rs`.
- If an existing test fails, that is stop condition 3. Do not edit it.

**R15. Size, dependencies and order.**
- **Size: M.** The work is:
  - the API, the member state and the family link (S);
  - the word per entry and the batch flag (S);
  - the curvature buffer, the two pipelines and `build_crowd` (S to M);
  - the table write and import (XS);
  - the ECS read (XS);
  - seven GPU tests that mostly copy `tests/skin.rs`'s rig and CHAR-07's, CHAR-32's and CHAR-35's.
- **Depends on: `CHAR-32, CHAR-35, CHAR-02`.** CHAR-35 is added to the outline's row, because a
  cut skin part needs CHAR-35's layout and vertex stage (R10). It is already the commit below
  this one.
  - CHAR-02 is `done`.
  - CHAR-32 and CHAR-35 are at `review` in this stack. The WP lists them under Provisional, and
    through them CHAR-07, CHAR-08, CHAR-25, CHAR-26, CHAR-28, CHAR-29, CHAR-31 and ANIM-11.
  - Stop condition 4 covers any of them moving.
- **No split.** The word without the curvature would light every crowd face as a sphere of
  infinite radius, which is worse than the honest standard model it has now.
- **Order.** Third in batch 4, on top of 8e49df63. Then ANIM-27, unless DEST-01 has passed review,
  which puts DEST-02 first.

**R16. The person checks and the records.**
- **Person checks:**
  - **VER-23:** on a real GPU with real crowd content, pedestrians' faces and hands read as skin,
    as the promoted character's do. A promotion and a demotion show no shading pop on the skin.
    The dissolve into the impostor (whose skin is its bake's) is not noticed at 80 m.
  - **VER-20:** `bench_crowd_p5` with skin on part 0 of a three-part mesh, on a GPU with
    timestamps, against the LOD2 bone-texture row (≤ 0.20 ms, hard limit 0.40 ms). A skin batch
    fetches one more vertex attribute.
  - The PR carries forward the person checks of CHAR-07, CHAR-08, CHAR-25, CHAR-26, CHAR-28,
    CHAR-29, CHAR-31, CHAR-32 and CHAR-35.
- **Recorded for a person, not decided:**
  - the PSO change (two pipelines and a vertex layout: a one-time re-cook);
  - the profile is the pedestrian's (`CharacterSkin` or `Crowds::set_skin`), not the variant
    table's or the mesh's. A game that wants skin to follow the seed picks it in its hook;
  - skin goes on the first part only, as for characters. A game puts skin first among its
    submeshes. Skin on another part is "Still to do";
  - crowd impostors shade skin parts with the bake's albedo, with no pre-integrated falloff;
  - under `profile`, a crowd body's later parts and members without skin stay grey, while a
    character's later parts show their material (CHAR-19's word 0);
  - `Characters::skin_family_conflicts` does not count crowd members;
  - curvature is the bind pose's, in mesh units, so a scaled member keeps its unscaled curvature
    (CHAR-02's limit);
  - skin batches draw with `base_vertex` 0 and the pool bound at the mesh, or, with the R6
    fallback, a crowd mesh's second UV set holds its curvature;
  - `vs_crowd` now has three pinned copies (`vs_crowd_cut`, `vs_crowd_skin_model`,
    `vs_crowd_skin_model_cut`). ANIM-27, which changes `vs_crowd`, must change all four, or fold
    them into one shared function at the cost of a re-cook. That is ANIM-27's expansion's choice.

  No LOD table entry, distance, cap, bias, setting or model id changes. Skin stays model 1, and no
  model id is assigned (Human review required is not touched).

**R17. Open sections.** Nothing here decides an Open item:
- the spec's open question on vertex animation textures, and animation's on who changes a crowd
  clip, are untouched;
- the 4-bit shading-model field's resolutions are not touched: no id is added;
- the PR must not edit any of these in the module spec:
  - the LOD table;
  - "Risks and open questions";
  - Design decisions;
  - Human review required;
  - Known traps;
  - Invariants;
  - Data formats (the variant table is unchanged);
  - the Public API sketch;
  - the Definition of done boxes;
- no guide page covers 3D crowds or skin, so `docs/guide/` and the `make-a-game` skill are
  unchanged.

## The full WP (replaces the CHAR-33 outline in `docs/game-engine/build/rendering/character-rendering.md`)

````markdown
### CHAR-33 Skin on crowd bodies

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-32, CHAR-35, CHAR-02 | todo |

**Goal.** Crowd bodies draw the standard model, so a pedestrian's face and hands lose the
pre-integrated skin its promoted character has. Give a crowd member a `SkinProfile`
(`Crowds::set_skin`, or its entity's `CharacterSkin`, the component its character form reads). Draw
its first mesh part with skin model 1:
- the model word with the profile's family;
- the bind-pose curvature per vertex, reaching the crowd vertex stage through a curvature vertex
  buffer;
- the family's layer of the one skin table, handed to lighting for crowd-only scenes too.

`r.char.debug_view` `profile` then colours a crowd body's skin part by family. Members without a
profile keep CHAR-35's exact path and bytes. Ruling: `reviews/p5/char33-expansion-ruling.md` (R1
to R17).

**Read first.**
- The ruling, and `reviews/p5/char35-expansion-ruling.md` (R3, R4, R7 and R11).
- Module spec: Implementation status (CHAR-02's skin paragraph, part materials (CHAR-19), CHAR-32,
  CHAR-35); How it works: Skin (the G-buffer layout) and Crowds; Known traps; Human review
  required.
- CHAR-02, CHAR-14, CHAR-32 and CHAR-35 in this build spec, with their `Built` paragraphs.
- Code:
  - `euc_char_render`:
    - `src/skin.rs`, `src/lut.rs`, `src/components.rs`;
    - `src/feature.rs`: `DRAW_WGSL` (`CharOut`, `vs_deformed`, `fs_character`), `Characters`
      (`add_mesh`, `set_skin`, `wait_for_skin_lut`), `CharacterFeature` (constructors),
      `extract`, `sync_crowds`, `prepare` (`any_skin`, `write_skin_lut`, the crowd block),
      `build_characters` (the table import), `build_crowd`, `register`, `destroy`;
    - `src/crowd.rs`: `VS_CROWD_WGSL`, `CROWD_CUT_WGSL`, `crowd_vertex_layout`, `CrowdRenderBatch`,
      `BatchDraw`, `MeshEntry`, `Member`, `add_mesh`, `prepare`, `push_entry`, and the unit test
      `crowd_cut_vertex_is_vs_crowd_but_its_cutoff`;
    - `tests/skin.rs` (all of it), `tests/crowds.rs` (`compare`, `assert_twins`),
      `tests/crowd_cut_parts.rs` (rigs, coverage texels, promotion helpers);
  - `euc_renderer`: `mesh.rs` (`SKINNED_STRIDE`, `SKINNED_UV1_OFFSET`), `deferred::model_word`;
  - `euc_rhi`: `set_vertex_buffer`, `draw_indexed`, `BufferUsage::VERTEX`.

**Change.**
- `euc_char_render`:
  - `src/crowd.rs`:
    - the member's profile, `set_skin` and `skin` (R2, R4), and the link to the feature's
      `Characters` for the family (R8);
    - each `MeshEntry`'s curvature and its first element in the curvature buffer, computed in
      `add_mesh` (R6);
    - the part-0 G-buffer entry's skin word, `CrowdRenderBatch::skin`, and `BatchDraw`'s
      curvature offset (R5, R6);
    - `CROWD_SKIN_MODEL_WGSL` (`vs_crowd_skin_model`, `vs_crowd_skin_model_cut`) and the
      curvature vertex layout (R6, R7);
    - the rustdoc of `set_skin`, `skin`, `CrowdRenderBatch` and the module doc.
  - `src/feature.rs`:
    - `Characters::set_skin`'s family tail as one `pub(crate)` function both handles call, and the
      link in every `CharacterFeature` constructor (R8);
    - `ExtractedCrowd`'s profile, the crowd query and `sync_crowds` (R9);
    - the `char.crowd_curvature` buffer (written in `prepare` when a mesh was added, freed in
      `destroy`);
    - the pipelines `char.crowd_skin_model` and `char.crowd_skin_model_cut` (R7);
    - `build_crowd`'s pipeline choice, vertex buffers and table import (R6, R7, R8);
    - `prepare`'s table write for crowd skin (R8).
  - `src/components.rs`: `CharacterSkin`'s rustdoc (R4).
  - `src/lib.rs`: the crate doc's list of what is built.
- Tests:
  - new: `euc_char_render/tests/crowd_skin.rs`;
  - new unit test in `src/crowd.rs`.

  No existing test changes.
- Docs as Step 8 lists.

No `Cargo.toml`, settings file, crate, third-party dependency, golden, baseline or budget row
changes. No existing WGSL text, bind group layout or pipeline changes: `VS_CROWD_WGSL`,
`CROWD_SKIN_WGSL`, `CROWD_CUT_WGSL`, `DRAW_WGSL` and `COVERAGE_WGSL` are byte for byte the same.
`euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_materials`, `euc_geometry`, `euc_geometry_build`,
`euc_animation`, `euc_population` and `euc_client` are not changed.

**API.**

```rust
// euc_char_render::crowd
pub struct CrowdRenderBatch {
    pub mesh: CrowdMeshId,
    pub atlas: CrowdAtlasId,
    pub part: u32,
    pub first_instance: u32,
    pub instances: u32,
    pub cut: bool,
    /// The batch draws part 0 and at least one of its members has a skin profile (CHAR-33).
    pub skin: bool,
}

impl Crowds {
    /// Draws the member's first mesh part with the skin model and `profile`, or the standard
    /// model for `None`, as `Characters::set_skin` draws a character's first part. Refuses, in
    /// order: a path that is not finite and positive (`InvalidSkin`), an unknown member
    /// (`UnknownCrowd`).
    pub fn set_skin(&self, id: CrowdId, profile: Option<SkinProfile>) -> Result<(), CharacterError>;
    pub fn skin(&self, id: CrowdId) -> Option<SkinProfile>;
}
```

An ECS crowd body takes its entity's `CharacterSkin`. If a name or signature must differ to fit the
code, change the spelling, not the meaning, and say so in the PR.

**Steps.**
1. **The profile** (R2, R4, R8): `set_skin`, `skin`, the member state, the family function and the
   link. Run `cargo test -p euc_char_render`. Every existing test must pass unchanged.
2. **The word and the batches** (R5): the part-0 G-buffer word and `CrowdRenderBatch::skin`.
3. **The curvature and the pipelines** (R6, R7): curvature in `add_mesh`, `char.crowd_curvature`,
   `CROWD_SKIN_MODEL_WGSL`, the two pipelines, `build_crowd`. Then
   `crowd_skin_model_vertex_is_vs_crowd_but_its_curvature`,
   `crowd_skin_is_validated_and_kept_per_member` and
   `a_crowd_skin_part_writes_its_character_twin_s_word_and_curvature`. If the offset draw is
   refused, take the ruling's R6 fallback and say so.
4. **The table** (R8): the write and the import. Then `a_lit_crowd_face_matches_the_skin_model_twin`.
5. **Bytes and cuts** (R10, R11): `crowd_skin_leaves_every_other_byte_alone` and
   `a_cut_skin_part_keeps_its_cut_and_its_word`. Run `cargo test -p euc_char_render`.
6. **ECS, promotion and `profile`** (R5, R9): `a_promoted_pedestrian_keeps_its_family` and
   `profile_colours_crowd_skin_by_family`.
7. **Checks**: every command under Done when, the web profile run included.
8. **Docs** (R16, R17):
   - Module spec:
     - a new Implementation status paragraph after CHAR-35's: "Done (skin on crowd bodies,
       CHAR-33, in review)", in the terms above. It carries:
       - the measured numbers;
       - the PSO change;
       - R16's person checks and records;
       - "Provisional on CHAR-32 and CHAR-35 (and CHAR-07, CHAR-08, CHAR-25, CHAR-26, CHAR-28,
         CHAR-29, CHAR-31 and ANIM-11), all in review".
     - "Still to do":
       - drop "skin on crowd bodies and their `profile` colours (CHAR-33), ";
       - after "a crowd part coverage per outfit rather than per mesh part", add ", skin on a
         part other than a mesh's first (characters and crowds), skin shading on crowd
         impostors, crowd members in the skin family conflict report".

     Do not edit CHAR-02's or any other existing paragraph, the LOD table, "Risks and open
     questions", Design decisions, Human review required, Known traps, Invariants, Data formats,
     the Public API sketch or the Definition of done boxes.
   - Build spec:
     - this WP's Status and its `Built` paragraph, with the PSO change;
     - "Where the code stands": a bullet after CHAR-35's, "Skin on crowd bodies (CHAR-33,
       review): a crowd member with a skin profile (`Crowds::set_skin`, or its entity's
       `CharacterSkin`) draws its first part with skin model 1, its family and its bind-pose
       curvature, as its promoted character does";
     - in "Missing", drop "skin on crowd bodies (CHAR-33), ";
     - the Level now row gains "; skin on crowd bodies (CHAR-33)".
   - `progress.md` and `docs/what-to-use.md`, as the ruling's table says.

**Tests.** Generated neutral data only: `tests/skin.rs`'s spheres and face, CHAR-07's bar,
CHAR-35's checker, and grey and plain coloured materials. No names from any game. GPU tests return
early with no adapter, and ran on lavapipe here. The rig is `tests/skin.rs`'s (characters, crowds
and lighting with a sun and a black sky, captures of `LIT_HDR`, `GBUFFER_ALBEDO`, `GBUFFER_NORMAL`
and `GBUFFER_EMISSIVE`, the skin model registered), with a crowd atlas added.

The test data:
- **"The headed bar"**:
  - part 0 is a sphere of radius 0.09 m (`tests/skin.rs`'s `uv_sphere`, not welded to the bar),
    its centre 0.1 m above the bar's top, every vertex weighted 1.0 to the bar's upper joint;
  - part 1 is CHAR-07's bar.

  Its crowd form takes CHAR-07's two-joint atlas. Its character twin is the same `MeshData` added
  with `Characters::add_mesh`, spawned with `spawn_parts([skin, grey])`, posed with the atlas's
  rows (`sample_rows`) and given the same profile with `Characters::set_skin`. `skin` is
  `SkinProfile::with_albedo([0.75, 0.5, 0.4]).standard_material()`, and grey is (0.5, 0.5, 0.5).
- **"The face"** is `tests/skin.rs`'s `lit_face` head (a head, a nose and two ears in family 2,
  path [1.2, 0.5, 0.3] mm). As a crowd mesh it has one joint, with an atlas whose only clip is the
  bind row.
- **"The head"** is the pixels whose decoded word is skin in the character twin's capture. Every
  head used has more than 400 pixels; the test asserts that first. If it is smaller, move the
  member nearer or use a view of up to 256 × 256. That is not a loosening.

`euc_char_render` unit test (a new function in `crowd.rs`'s test module):
- `crowd_skin_model_vertex_is_vs_crowd_but_its_curvature`:
  - `vs_crowd_skin_model`'s text is `vs_crowd`'s with only three changes: the name, the added
    parameter `@location(6) curvature: f32,` after the tangent's, and `word, 0.0, world` for
    `word, curvature, world`;
  - `vs_crowd_skin_model_cut`'s is `vs_crowd_cut`'s with the same three.

`euc_char_render/tests/crowd_skin.rs` (GPU):
- `crowd_skin_is_validated_and_kept_per_member`:
  - **refusals**: a path with NaN, 0 or −1 gives `InvalidSkin` (for an unknown member too, so the
    order holds); an unknown member gives `UnknownCrowd`;
  - **read-back**: `skin` reads back, and `None` removes it. A despawned member's id is refused;
  - **batches**: with members of the headed bar in view, one with a profile, part 0's batch has
    `skin: true` and part 1's `false`. With no profile, every batch is `false`. `stats().batches`
    and every batch's part, first instance, count and `cut` equal the run with no profile;
  - **the table**: after `Crowds::set_skin` with a family's new path, `Characters::wait_for_skin_lut`
    returns and `skin_lut_pending()` is 0.
- `a_crowd_skin_part_writes_its_character_twin_s_word_and_curvature`. CHAR-07's four
  `(phase, facing)` poses of the headed bar, crowd member and twin both in family 5:
  - CHAR-07's `compare` on Albedo, Normals and Depth: at most 1% of covered pixels differ, and
    channels by at most 2/255;
  - the decoded model words are equal on all but at most 1% of the pixels both cover. Head pixels
    are `(SKIN_MODEL_ID, 5)` and bar pixels `(0, 0)`, in both;
  - on every head pixel of both, the slot (`GBUFFER_NORMAL` w) is within one f16 step of
    `curvature_slot(1.0 / 0.09)`, as `skin_word_carries_family_and_curvature` checks a
    character's;
  - the worst share, channel and slot error are printed.
- `a_lit_crowd_face_matches_the_skin_model_twin`. The face as a crowd body, **with no character in
  the scene**, lit by the sun alone. `Characters::wait_for_skin_lut` is called right after
  `Crowds::set_skin`, before any frame:
  - every skin pixel is within `FACE_RELATIVE` × expected + `FACE_FLOOR` of `tests/skin.rs`'s CPU
    twin (`skin_lut_layer`, `skin_lut_sample`, the dielectric `brdf_cos`), in every channel;
  - there are more than 400 skin pixels, and more than 5 lit past the terminator;
  - the same face as a character, in a run of its own, has the same skin pixel count within 1%.
  - The worst relative error is printed.
- `crowd_skin_leaves_every_other_byte_alone`. **First**, the headed bar with no profile, in two
  runs: never given a profile, and given one then `None`. Each run is checked with
  `r.char.debug_view` `off` and with `profile`:
  - the Albedo, Normals, Depth, Emissive and InstanceIds captures, a renderer shadow view and
    CHAR-25's cascade are bit-identical to the first run's;
  - `batches()` and `shadow_stats()` are equal, with every `skin` false.

  **Then** two members of the headed bar side by side, A and B, and C, a member of CHAR-32's
  split bar (a second mesh) apart. Two runs, A with a profile and A without:
  - every pixel outside A's, and every shadow and cascade texel, is bit-identical between the two
    runs. B shares A's skin batch in the first run;
  - C's batches are equal in the two runs.
- `a_cut_skin_part_keeps_its_cut_and_its_word`. The headed bar, part 0 with CHAR-35's checker
  coverage at cutoff 0.5, crowd member and twin both in family 5 (the twin's part 0 cut with
  `Characters::set_part_coverage`):
  - CHAR-07's `compare` on Albedo, Normals and Depth: at most 1% and 2/255;
  - in both, the cut keeps 30 to 70% of the head's pixels;
  - every kept head pixel decodes `(SKIN_MODEL_ID, 5)`, with its slot within one f16 step of
    `curvature_slot(1.0 / 0.09)`;
  - the batch is `{ cut: true, skin: true }`.
- `a_promoted_pedestrian_keeps_its_family`. ECS entities of the headed bar in a row, as
  CHAR-32's promotion test promotes them (CHAR-26's mechanism), each with a `CrowdCharacter`, a
  `SkinnedCharacter` of the twin mesh and a `CharacterSkin`. There are four, in families 3, 7, 11
  and 15, and a fifth with no `CharacterSkin`. Steps: crowd, character, crowd, character, crowd:
  - at each step, each entity's head centre decodes `(SKIN_MODEL_ID, family)`, and the fifth's
    `(0, 0)`. Every entity is promoted twice, and there are 0 mismatches;
  - on the family-7 entity, the head pixels of the last crowd frame and the first character frame
    are each within the CPU twin's bound (`FACE_RELATIVE`, `FACE_FLOOR`);
  - changing its `CharacterSkin` to family 9 while it is a crowd body shows `(1, 9)` the next
    frame. Removing the component shows `(0, 0)` the next frame.
- `profile_colours_crowd_skin_by_family`. Under `r.char.debug_view` `profile`: crowd members of
  the headed bar in families 2 and 9 and one without a profile, and a character twin in family 2:
  - the family-2 crowd head's albedo equals the family-2 character head's within 2/255, and
    differs from the family-9 head's;
  - the head of the member without a profile is grey (188 ± 2), as `profile_debug_view_colours_by_family`
    has a character without skin;
  - turning the view `off` restores each crowd body's own albedo, byte for byte.

Existing tests: none changes (R14).

**Settings.** None. `cargo run -p xtask -- check-settings` passes unchanged.

**Done when.**
- `cargo test -p euc_char_render`: unit tests, `crowd_skin`, `skin`, `crowd_cut_parts`,
  `crowd_parts`, `crowds`, `crowd_variants`, `crowd_fade`, `crowd_switch`, `crowd_impostors`,
  `crowd_shadows`, `ecs_tiers`, `ecs`, `parts`, `map_shadows`, and every existing test.
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test crowd_skin --test skin --test crowd_cut_parts`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_client --test crowd_frames --test population_tiers` (unchanged)
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - no existing test changed;
  - no `Cargo.toml` or settings file changed;
  - no existing WGSL text, bind group layout or pipeline changed;
  - no file changed in `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_materials`,
    `euc_geometry`, `euc_geometry_build`, `euc_animation`, `euc_population` or `euc_client`;
  - no golden, baseline, budget row or protected path changed.

**Review.**
- A frame with no profile takes exactly CHAR-35's path: the same words, batches, lists, runs and
  draws, and no skin-model pipeline or slot 1 bind, with `profile` on or off.
- Only a member's part-0 G-buffer entry carries the skin word. Shadow and map entries carry the
  frame's word, as before.
- A skin batch draws with `base_vertex` 0, slot 0 at the mesh, and slot 1 at the mesh's
  curvature. The next batch restores slot 0. (With the R6 fallback: one buffer, and the PR says
  so.)
- The family's layer follows the last profile set through either handle. No lock is held across
  the two handles.
- A crowd-only scene hands `char.skin_lut` to lighting.
- A promoted pedestrian's family comes from its one `CharacterSkin` in both forms.
- Nothing is allocated per member per frame in `prepare`.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Skin;
Crowds; What to build 4 and 19; Implementation status: CHAR-02, CHAR-32, CHAR-35).
````

## Changes to existing WPs in the same PR

- **CHAR-33** is replaced by the full WP above.
  - Its metadata row becomes `| P5 | M | CHAR-32, CHAR-35, CHAR-02 | todo |` (R15), then `doing`,
    then `review`.
  - Its `Built` paragraph says "Provisional on: CHAR-32 and CHAR-35 (`review`), and through them
    CHAR-07, CHAR-08, CHAR-25, CHAR-26, CHAR-28, CHAR-29, CHAR-31 (`review`) and ANIM-11
    (`review`)".
  - It carries the measured numbers, a `**⚠ PSO change.**` paragraph, R16's person checks
    (`Person check:` bullets under `Still open:`) and R16's records.
- No other WP's text changes. CHAR-34 and ANIM-27 stay as they are. ANIM-27's expansion will find
  R16's note on the `vs_crowd` copies in the module spec's CHAR-33 paragraph.

## Doc changes in the CHAR-33 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/rendering/character-rendering.md` | CHAR-33 replaced by the full WP (row as above; status `doing`, then `review` with `Built` and the PSO change). "Where the code stands": Step 8's bullet after CHAR-35's. "Missing": drop "skin on crowd bodies (CHAR-33), ". The Level now row gains "; skin on crowd bodies (CHAR-33)" |
| `docs/game-engine/modules/rendering/character-rendering.md` | Implementation status: the new paragraph after CHAR-35's. "Still to do" as Step 8 says. Not CHAR-02's or any other existing paragraph, the LOD table, "Risks and open questions", Design decisions, Human review required, Known traps, Invariants, Data formats, the Public API sketch or the Definition of done boxes |
| `progress.md` | **Status row 19**: append ", skin on crowd bodies: a crowd member with a skin profile (its entity's `CharacterSkin`, the one its promoted character reads) draws its first part with the pre-integrated skin model, its family and its bind-pose curvature (CHAR-33, review)". In its last cell, drop "crowd skin (CHAR-33), ". **Section 19**: a Done bullet saying the same, with the measured numbers (the twin's worst share and channel, the slot error, the lit face's worst relative error and pixel counts, the cut's kept share, the promotions and mismatches). In the P5 To do line, drop "skin on crowd bodies (CHAR-33), " |
| `docs/what-to-use.md` | In the "Hundreds of animated background people in a 3D world" row, after the CHAR-35 clause, add: "; a pedestrian's skin (its first part) draws with the pre-integrated skin model when its entity has a `CharacterSkin`, as its promoted character does (`Crowds::set_skin` for handle members) (CHAR-33)" |
| `docs/guide/*`, `.claude/skills/make-a-game/SKILL.md` | Unchanged: no guide page covers 3D crowds or skin |

## Stop and report, do not decide

Report it on the board and in the PR, rather than working around it, if:
1. **Another crate must change.** For example:
   - lighting ignores the crowd's skin pixels, or needs the table imported some other way;
   - the RHI refuses both the offset draw and the R6 fallback;
   - the renderer's pool cannot carry the fallback's second UV set.

   These are other modules' code. File nothing; report what is needed.
2. **A twin misses.** The G-buffer twin misses 1% and 2/255, a slot misses one f16 step, a word
   mismatch passes 1%, or the lit face misses `FACE_RELATIVE` and `FACE_FLOOR`. Report the
   numbers, the pose and the pixels. Do not loosen.
3. **Existing tests.** Any existing test, unit test or expectation fails. Report it. Do not edit it
   (R14).
4. **A dependency moves.** CHAR-32 or CHAR-35 changes in review in a way that touches the crowd
   list, `prepare`, `build_crowd`, the cut pipelines or `vs_crowd_cut`. Or CHAR-02's or CHAR-14's
   word, slot, table or family rules change. Or batch 3 or 4 is split so that one of them leaves
   the stack.
5. **Bytes move.** `crowd_skin_leaves_every_other_byte_alone` finds any differing byte or texel
   outside the skin member's own pixels. That is R11 broken. Report it.
6. **A lock order cannot be kept.** `Crowds::set_skin` cannot reach the family register without
   holding both locks, or a test deadlocks. Report the call chain. Do not add a third lock
   without saying so.
7. **WebGPU limits.** The web profile run fails on the second vertex buffer, the attribute count
   or the offset.
8. **An Open question blocks.** A choice would settle the spec's VAT question, animation's crowd
   clip question, or a shading-model id.
9. **Disk.** Free disk falls under about 3 GB before `xtask ci`. Run `cargo clean -p` on crates
   that are not needed, or report. Run `ci` with `--allow-missing deny` only if cargo-deny is the
   missing piece, and say so.
10. **A cost or a content rule wants a decision.** For example, skin on another part, a family per
    variant row, skin on impostors, or crowd members in the conflict report. These are R16's
    records. Record it; do not build it.

## Notes for the implementer

- **The copies.** Copy `vs_crowd`'s body into `vs_crowd_skin_model` and `vs_crowd_cut`'s into
  `vs_crowd_skin_model_cut`. In each:
  - change the name;
  - add `@location(6) curvature: f32,` after `@location(5) tangent: vec4<f32>,`;
  - change `word, 0.0, world` to `word, curvature, world`.

  The unit test applies the same three substitutions to the originals and compares. Build each
  new source by `format!` from the existing source and the new text, as CHAR-35 builds
  `crowd_cut_wgsl`.
- **The pipelines.** Make `char.crowd_skin_model` as `register` makes `char.crowd`, and
  `char.crowd_skin_model_cut` as it makes `char.crowd_cut`. The only differences are the vertex
  stage and the second vertex buffer layout.
- **The word.** `push_entry` takes the model word as it does now. In the G-buffer loop, pass
  `skin_word | model_word` for part 0 of a member with a profile, and `model_word` otherwise. The
  shadow and map calls are unchanged. When an entry joins an existing batch, OR its skin into
  `batch.skin`.
- **The curvature offset.** Keep each crowd mesh's first curvature element on its `MeshEntry`, and
  carry it in `BatchDraw`. The buffer holds the meshes in `add_mesh` order, and is rewritten only
  when a mesh was added.
- **`build_crowd`.** Track the bound pipeline as a pair `(cut, skin)`. On a skin batch, set slot 0
  to `(vertices, base_vertex × 80)` and slot 1 to `(curvature, first × 4)`, and draw with
  `base_vertex` 0. On the next non-skin batch, set slot 0 back to `(vertices, 0)`.
- **The table import.** In `build_crowd`, before `add_pass`, for a non-shadow view with a skin
  batch: if every layer is written and `graph.texture(SKIN_LUT)` is `None`, import it as
  `build_characters` does.
- **The link.** Keep it as a `pub(crate)` `Option<Characters>` in the crowd state (or beside it),
  set in `CharacterFeature`'s constructors. `Characters` does not hold the `Crowds`, so there is no
  cycle.
- **Twin rigs.** Copy `tests/skin.rs`'s rig, `uv_sphere`, `merged`, `lit_face`'s twin loop and
  bounds, CHAR-07's bar, atlas, `compare` and `assert_twins`, CHAR-35's checker texels, and
  CHAR-32's promotion helpers into `crowd_skin.rs`, since test files share no module here.
- **Commit and PR.** One commit, `CHAR-33 Skin on crowd bodies`, third in stream A's batch 4, on
  top of CHAR-35 (8e49df63). That is three of at most six WPs (`stream-a-pr-batching-ruling.md`:
  one commit a WP). The PR section's first lines say:
  - the WP is provisional on CHAR-32 and CHAR-35, and through them on CHAR-07, CHAR-08, CHAR-25,
    CHAR-26, CHAR-28, CHAR-29, CHAR-31 and ANIM-11;
  - the PSO change;
  - whether the R6 fallback was used;
  - R16's person checks and records;
  - that no existing test and no existing WGSL text was edited.
- **The board.** Set CHAR-33 to `in_progress`, then `review`. If the eucalyptus MCP server does
  not connect in the container, say so in the PR. The reviewer then updates the board.
- **After CHAR-33.** The order stands: DEST-02 if DEST-01 has passed review by then, else ANIM-27.
  ANIM-27's expansion must account for `vs_crowd`'s three pinned copies (R16).
