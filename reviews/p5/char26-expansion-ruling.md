# CHAR-26 expansion ruling: crowd appearance from the agent seed (Decision Maker, delegated, 2026-12-18)

The stream A implementer asked for CHAR-26 to be expanded into a full WP that one agent can
finish and test in this container: 4 CPU cores, lavapipe and no GPU, no network for new crates,
about 13 GB of free disk, and no person to ask for weeks. `reviews/p5/next-wp-after-char08-ruling.md`
put CHAR-26 after CHAR-29 and CHAR-28. Its outline leaves one choice open: "an impostor per
variant, or a tint the impostor draw takes, chosen when this is expanded". It also lists more work
than one M can hold: parts, skin, alpha-cut and translucent parts, and `profile` colours. Ollie is
away, and the standing instruction sends these decisions here. Nothing in this ruling marks an
Open section Decided (R17).

I read the following at the worktree's head, 14924b3a (CHAR-28 on CHAR-29 on CHAR-25 on CHAR-08).
No cargo command was run for this ruling.

Docs:
- AGENTS.md; `docs/game-engine/build/README.md` (picking a WP, provisional dependencies, the
  rules for every WP);
- `reviews/p5/next-wp-after-wpart15-ruling.md` (R2, where CHAR-26 was filed),
  `next-wp-after-char08-ruling.md` (the order, and the "Still to do" item on crowd parts' shadows),
  `char28-expansion-ruling.md` and `char29-expansion-ruling.md` (the format),
  `stream-a-pr-batching-ruling.md` (six WPs a batch);
- the character rendering build spec: "Where the code stands"; CHAR-07, CHAR-08, CHAR-25, CHAR-28
  and CHAR-29 with their `Built` paragraphs; CHAR-19 and CHAR-20 (parts, alpha-cut and
  translucent parts); the CHAR-26, CHAR-27, CHAR-30 and CHAR-31 outlines; CHAR-09 to CHAR-13;
- the character rendering module spec: Implementation status (CHAR-02, CHAR-07, CHAR-08, CHAR-19,
  CHAR-20, CHAR-25, CHAR-28, CHAR-29, Still to do); What to build 14 and 16; LOD selection;
  Crowds; the Public API sketch (`CrowdInstance::seed`, `palette`); Data formats (the variant
  table); Integration points; Interface requests; Performance budgets (the identity pop row);
  Everything needed (64 variants); Definition of done; Testing; Invariants (7); Known traps;
  Human review required; Risks and open questions; Design decisions (CHAR-D4, CHAR-D5);
- the population module spec (`PopulationMember::appearance_seed`, the character rendering row)
  and its build spec (`appearance_seed` in the member sketch);
- the geometry module spec (GEOM-16, GEOM-24, GEOM-25 paragraphs) and build spec ("Where the
  code stands");
- `agents/protected-areas.ron`; `progress.md` (row 17, row 19, sections 17 and 19);
  `docs/what-to-use.md` (the crowd row); `docs/guide/` (no 3D crowd page).

Code:
- `euc_char_render`:
  - `src/crowd.rs`: the module doc, `CrowdDesc`, `MeshEntry` (`grouped`), `Member`, `CrowdState`,
    `Crowds::spawn`, `despawn`, `instance`, `instances`, `impostor_members`, `destroy`,
    `group_key`, `remove_groups`, `remove_mesh_groups`, `decide` (the 17-group loop), `VS_CROWD_WGSL`;
  - `src/feature.rs`: `ExtractedCharacter`, `ExtractedCrowd`, `EcsCharacter`, `EcsCrowd`,
    `extract` (the character query has seven elements), `update_scene`, `sync_ecs`,
    `sync_crowds`, `apply_debug_view`, `apply_crowd_debug_view`, `debug_tint`, `crowd_tint`,
    `saved_overrides`, `saved_crowd_overrides`, and `fs_character`'s `gbuffer_out`;
  - `src/components.rs`, `src/lib.rs` (`CharacterError`), `src/parts.rs`, `src/skin.rs`,
    `Cargo.toml` (no `serde` or `ron` yet);
- `euc_renderer`: `src/scene.rs` (`InstanceOverrides`, `set_overrides`, `overrides`,
  `set_material`, `material_of`, `material`, `MaterialParams::base_color`, `material_flags`,
  `MATERIAL_FLAG_TRANSLUCENT`, `pose`), `src/shaders.rs` (`instance_material`, `finish`);
- `euc_geometry`: `src/impostor.rs` (`ImpostorPlacement`, `Group`, `set_group`, `set_range`,
  `set_opacity`, `INSTANCE_STRIDE`, `POOL_STRIDE`, `SEGMENT_BYTES`, `IMPOSTOR_SEGMENT_WGSL`, the
  three fetches, `Placement`, `ImpOut`, `vs_impostor`, `fs_impostor`, `fs_impostor_shadow`,
  `impostor_cull`, the CPU cull's records, the pool's segment table, `group_caster_runs`);
  `tests/impostor.rs` (its struct literals of `ImpostorPlacement`);
- `euc_geometry_build::impostor::BakeMaterial`;
- `euc_population`: `src/member.rs` (`PopulationMember::appearance_seed`, `MemberHooks::spawned`),
  `src/agent.rs` (`agent_seed`), `src/plugin.rs` (the seed copied at spawn);
- `euc_client`: `src/population_tiers.rs`, `tests/population_tiers.rs`;
- `euc_math` (`mix64`, `splitmix64`); the workspace `serde` and `ron` entries and the rendering
  crates that already use them (`euc_vfx`, `euc_post`).

## Question 1: is CHAR-26 ready, or blocked

**Ruling: CHAR-26 is ready, cut to an M (R2, R3).** Its Depends on becomes `CHAR-07, CHAR-08,
CHAR-28`: the variant reaches CHAR-08's impostor groups and CHAR-28's fading groups, whose keys
this WP extends. All three are at `review` in this stack. CHAR-26 lists them, and CHAR-25 (under
CHAR-28) and ANIM-11 (under CHAR-07), as provisional dependencies.

Why it is not blocked:
- **No Open question decides it.** The variant table, its 256-row limit and "appearance from the
  seed, shared by mesh and impostor" (CHAR-D4, Invariant 7) are in the spec. The LOD table, the
  caps and the shading-model ids are untouched. The spec's open question on vertex animation
  textures is untouched.
- **The seed exists.** `PopulationMember::appearance_seed` is on every live member (POP-04),
  copied from `VirtualAgent::seed`, and fixed for the agent's life. A game's
  `MemberHooks::spawned` receives the member, so it can hand the seed to the crowd component it
  adds. No bridge system is needed.
- **The impostor change is small and checkable.** One tint per impostor group, which is
  bit-identical when white (R9). `euc_geometry` is not protected.
- **No layer, protected file or new third-party crate.** `serde` and `ron` are workspace crates,
  already used by rendering crates at this layer.
- **Its gates run here.** They are ECS state on lavapipe, and pixel colours of uniform-albedo
  meshes in the `Albedo` capture. Nothing is timed.

## What the code has, and the gaps that shape the ruling

1. **A crowd body's look is already per member.** Each member is a GPU scene instance with its
   own material slot and `InstanceOverrides`. `fs_character`'s `gbuffer_out` reads the material by
   the instance's slot and multiplies its base colour by the instance's tint. So members of one
   batch can wear different materials and tints in the same instanced draw, at no new cost.
2. **A GPU scene material is factors only.** It has a base colour, roughness, metallic, emission
   and occlusion, and no textures. So an outfit is a `MaterialId`, and a body's albedo is exactly
   `base_color × tint` on every pixel of a mesh with no vertex colour.
3. **An impostor's colour is baked.** Geometry's group placements carry position, rotation, scale
   and the group's opacity, and nothing else. Records are full: three `vec4` a placement, on the CPU
   path (`INSTANCE_STRIDE` 48) and in the GPU pool (`POOL_STRIDE` 48). The pool's per-group
   segment is 32 bytes. The CPU path draws one draw per impostor across all groups, so a per-draw
   value cannot carry a group's colour.
4. **`ImpostorPlacement` is built by struct literal** in five of geometry's tests and in
   `crowd.rs`. A new field breaks those tests.
5. **Crowd impostor groups are 17 a mesh** (casting, not casting, 15 fading shares), each found
   by filtering all members, and tracked in a `[bool; 17]`.
6. **A promotion spawns a new id** (CHAR-29). The pedestrian entity keeps its `CrowdCharacter`
   while it is a character, because the `CrowdFrame` alone switches the form (CHAR-07). The
   character extract's query has seven elements; the limit is eight.
7. **The debug views write the instance tint.** `apply_debug_view` and `apply_crowd_debug_view`
   save a member's "own" overrides on the first tinted frame and put them back when the view goes
   `off`. A tint that changes while a view is on is lost on restore.
8. **Crowd meshes have one material.** `Crowds::add_mesh` takes the whole index range, and a
   member draws in `char.crowd`'s one opaque pipeline. Parts would need a draw per part, the
   coverage cut (CHAR-20), the translucency queue and their shadows. That alone is an M.
9. **Crowds use the standard model.** Skin needs a model word with a family per member or part,
   and per-vertex curvature in `vs_crowd`, which the crowd vertex layout does not carry. On a
   one-material crowd mesh, skin would shade the clothes as skin, so skin needs parts first.
10. **Hair cards and face presets have nothing to drive.** Hair (CHAR-10) is not built, and crowd
    bodies have no morph targets.

## Rulings

**R1. Scope.** CHAR-26 builds:
- **The variant table**: a RON asset, `CrowdVariantTable`, with outfits and rows of an outfit and a
  tint, up to 256 rows (R4).
- **The pick**: `appearance_variant(seed, rows)`, a salted jump consistent hash (R5).
- **The binding**: a table registered with its outfits' `MaterialId`s and bound to crowd meshes
  (R6).
- **The look on every form**:
  - crowd bodies, through the handle (`CrowdDesc::seed`) and ECS (`CrowdCharacter::seed`) (R7);
  - characters after promotion, through ECS (R8);
  - impostors, through a group tint in geometry (R9).
- **Debug views** that put the look back (R10).
- **The spec's two gates**, made concrete (R11).

**R2. Cut, and filed.** Each cut is filed rather than grown into this WP:
- **Crowd meshes with parts: CHAR-32** (outline below). That covers a material a part, the
  variant's outfit a part, alpha-cut and translucent crowd parts, their shadows (the "Still to do"
  item CHAR-25 left "with CHAR-26"), and how parts reach the impostor. One group tint can only
  recolour a whole impostor, so per-part colour there needs a mask or per-outfit-set bakes. That
  is a choice of its own.
- **Skin on crowd bodies, and `profile` colours for crowds: CHAR-33.** It depends on CHAR-32
  (gap 9).
- **Variant hair cards and face presets: CHAR-34.** It depends on CHAR-10 (gap 10). The spec's
  variant table names `hair` and `face_preset`; v1 of the format has neither, and a later version
  adds them (R4).
- **Not filed, recorded** (R15): impostors show the bake's roughness and metallic, not the
  outfit's.

**R3. Size and order.** M. It is the fifth WP of stream A's batch 3, on top of 14924b3a. The
batching ruling's limit is six.

**R4. The variant table: an asset in RON, v1.** It is content, not a setting:
- The spec says "Tables are assets" (What to build 16) and gives its format as RON (Data formats).
- A setting is one value a person tunes. A table of up to 256 rows that a game authors per
  archetype is content.
- Nothing goes in `character-rendering.settings.ron` (R12).

The engine ships no table. A game keeps its tables as RON files of its own content and parses
them with `CrowdVariantTable::from_ron`. Tests generate theirs.

The format:

```ron
(
    version: 1,
    outfits: ["outfit_0", "outfit_1"],
    variants: [
        (outfit: 0, tint: (1.0, 1.0, 1.0)),
        (outfit: 1, tint: (0.8, 0.6, 0.5)),
    ],
)
```

- `version`: 1. Anything else is refused.
- `outfits`: 1 to 256 names, each non-empty and unique. They are binding keys: the game passes
  one `MaterialId` per name, in order, when it registers the table (R6). The engine reads no
  material by name, since it does not link `euc_materials`.
- `variants`: 1 to 256 rows (the spec's limit). Each row has:
  - `outfit`: an index into `outfits`;
  - `tint`: linear RGB, each component finite and in 0..=1, multiplying the outfit's base
    colour.
- Unknown fields are refused (`#[serde(deny_unknown_fields)]`). `hair` and `face_preset` are not
  v1 fields. CHAR-34 adds them as version 2, or as optional fields that default.
- `from_ron(&str)` parses and validates. It returns `CharacterError::Variants(String)` naming the
  field or row, and never panics.
- `to_ron()` writes one canonical form: `ron::ser::to_string_pretty` with a fixed
  `PrettyConfig`. `from_ron(to_ron(t)) == t`, and `to_ron` of that is byte-identical.
- `validate()` is public, so a table built in code is checked the same way.

The order of rows is part of the identity: reordering or removing rows changes most pedestrians'
clothes. Appending rows moves few (R5). The rustdoc says so.

**R5. The pick: a salted jump consistent hash.** Exactly this, in `src/appearance.rs`:

```rust
/// Mixed into the seed so appearance does not follow other uses of it ("appearan").
pub const APPEARANCE_SALT: u64 = 0x6170_7065_6172_616e;

/// The row of a table of `variants` rows that `seed` wears: Lamping and Veach's jump consistent
/// hash of the seed mixed with `APPEARANCE_SALT`. `None` for an empty table. The same on every
/// platform: integer steps and IEEE double products and quotients only.
pub fn appearance_variant(seed: u64, variants: u16) -> Option<u16> {
    if variants == 0 {
        return None;
    }
    let mut key = euc_math::mix64(seed ^ APPEARANCE_SALT);
    let (mut b, mut j) = (-1i64, 0i64);
    while j < i64::from(variants) {
        b = j;
        key = key.wrapping_mul(2_862_933_555_777_941_757).wrapping_add(1);
        j = ((b + 1) as f64 * ((1u64 << 31) as f64 / ((key >> 33) + 1) as f64)) as i64;
    }
    Some(b as u16)
}
```

Why this form:
- **It depends on the seed and the row count only.** The entity id, the form, the frame, the
  platform and the order of spawns do not enter it (Invariant 7). So it is stable across
  promotion and demotion by construction. Both forms call this one function.
- **Salted and mixed.** Games and tests may pass small seeds. `mix64` spreads them, and the salt
  decorrelates the clothes from the seed's other uses (population's schedule).
- **Jump consistent hash, not `hash % n`.** When a game appends a row in a patch, only about
  1/(n+1) of pedestrians change clothes, and all of them move to the new row. With a modulo or a
  multiply-shift, nearly every pedestrian would change. That matters for saves and for two
  clients that must show the same street.
- **The values are a format.** The unit test pins nine picks as literals (R11). Changing them is a
  format change, which needs a person.

**R6. Binding a table.**
- `Crowds::add_variants(&self, scene: &GpuScene, table: &CrowdVariantTable, outfits:
  &[MaterialId]) -> Result<CrowdVariantsId, CharacterError>`. It validates the table and refuses
  the binding with `CharacterError::Variants` when:
  - `outfits.len()` differs from the table's outfit count;
  - an outfit is not a material of `scene` (`scene.material(id)` is `None`);
  - an outfit's material is translucent (`MATERIAL_FLAG_TRANSLUCENT`). A crowd body draws opaque
    whatever its material, while a promoted character's part would draw translucent (CHAR-20), so
    the two forms would differ.

  It stores each row resolved as `(MaterialId, [f32; 3])`.
- `Crowds::set_variants(&self, scene: &mut GpuScene, mesh: CrowdMeshId, variants:
  Option<CrowdVariantsId>) -> Result<(), CharacterError>` binds a table to a crowd mesh, which is
  the archetype. It applies to the mesh's existing members at once (R7). An unknown mesh gives
  `UnknownCrowdMesh`, and an unknown table gives the new `UnknownVariants(CrowdVariantsId)`.
- `Crowds::variants(mesh) -> Option<CrowdVariantsId>`.
- `Crowds::look(&self, mesh: CrowdMeshId, seed: u64) -> Option<CrowdLook>`, with
  `CrowdLook { variant: u16, material: MaterialId, tint: [f32; 4] }` (alpha 1). It is `None` when
  the mesh is unknown or has no table. It is the one resolver: the crowd path, the character path
  and a game promoting characters by hand all call it.
- Tables are never removed. They are a few kilobytes, and `destroy` drops them with the state.

**R7. Crowd bodies.**
- `CrowdDesc` gains `seed: Option<u64>`, and `CrowdCharacter` gains `seed: Option<u64>`. `new` sets
  both to `None`. Tests and `feature.rs` build `CrowdDesc` with `..CrowdDesc::new(..)` or name
  every field, so no existing test changes.
- **A member's look** is `look(mesh, seed)` when it has a seed and its mesh has a table.
  - Its instance's material is the look's outfit, not `CrowdDesc::material`.
  - Its instance's tint is the look's tint. Emission and the other override fields are kept.
  - `Member` keeps its own `material`, its `seed` and its `variant: Option<u16>`.
  - Without a look, the member draws as now: `CrowdDesc::material` and a tint of 1.
  - Losing a look (seed `None`, or the table unbound) puts the material and a tint of 1 back.
- **The look is applied immediately**, in `spawn`, `set_seed` and `set_variants`, by scene
  writes. There is no frame delay, so a member never shows a frame in another look.
- **New API:**
  - `Crowds::set_seed(&self, scene: &mut GpuScene, id: CrowdId, seed: Option<u64>) -> Result<(),
    CharacterError>`;
  - `Crowds::seed(id) -> Option<u64>`;
  - `Crowds::variant(id) -> Option<u16>`.
- **The look owns the tint.** A game's own tint on a member with a look is overwritten whenever
  the look is applied. The rustdoc of `instance` says so.
- **ECS.** `sync_crowds` spawns with `CrowdDesc { seed: c.seed, .. }`. It calls `set_seed` when
  the extracted seed changes. With a look, a change of `CrowdCharacter::material` is kept on the
  member but not drawn.
- **A game's hook** sets the seed:
  `CrowdCharacter { seed: Some(member.appearance_seed), ..CrowdCharacter::new(mesh, material) }`
  in `MemberHooks::spawned`. No `euc_client` system is added. The seed is fixed for the agent's
  life and is in hand at spawn, so a bridge would only copy a constant every frame.

**R8. Characters after promotion.**
- **ECS.** A pedestrian entity carries `SkinnedCharacter`, `CrowdCharacter` and a `WorldTransform`,
  and is a character while it has no `CrowdFrame`. Its character form takes the same look:
  - The character extract's query gains `Option<&CrowdCharacter>`, its eighth element.
    `ExtractedCharacter` gains `appearance: Option<(CrowdMeshId, u64)>`, which is `Some` when the
    entity has a `CrowdCharacter` with a seed.
  - `sync_ecs` resolves `crowds.look(mesh, seed)` every frame. The jump hash is a few integer
    steps, and nothing is allocated.
    - On spawn, the character's material is the look's outfit, or else
      `SkinnedCharacter::material`, and its instance tint is the look's tint.
    - On a frame where the resolved look differs from the one `EcsCharacter` last applied, the
      material and tint are written. With no look, the material is
      `SkinnedCharacter::material` and the tint is 1.
  - A promotion spawns a new character with the look already set, before `apply_debug_view` runs
    in the same `update_scene`. So the first character frame wears it.
- **Handle characters** are the game's own. `Crowds::look` gives the material and tint for the
  game to set on `Characters::instance(id)`. The rustdoc of `look` says so. No `Characters` method
  is added.
- **The table is the crowd mesh's.** The character mesh has none. A character with no
  `CrowdCharacter` has no look.

**R9. Impostors: a tint the impostor draw takes, per group.** I rule a change to `euc_geometry`,
held to this list:
- `Group` gains `tint: [f32; 3]`, default `[1.0; 3]`. It is kept across `set_group`, as opacity
  and range are.
- `Impostors::set_tint(&self, key: u64, tint: [f32; 3]) -> Result<(), String>`. It errs for a
  component that is not finite or is negative, and for a group that is not set, as `set_range`
  does. `Impostors::tint(&self, key: u64) -> Option<[f32; 3]>` reads it back.
- WGSL:
  - `Placement` gains `tint: vec3<f32>`;
  - `ImpOut` gains `@location(8) @interpolate(flat) p_tint: vec3<f32>`, written by `vs_impostor`;
  - `fs_impostor` writes `vec4<f32>(s.albedo * in.p_tint, 1.0)`;
  - `fs_impostor_shadow` and `impostor_surface` are unchanged.
- The CPU path's records gain a fourth `vec4`, `(tint, 0)`: `INSTANCE_STRIDE` goes from 48 to 64.
  - `IMPOSTOR_FETCH_CPU_WGSL` reads four `vec4` a placement.
  - `group_caster_runs` (lighting's maps) writes the same 16 floats, since it shares that fetch.
- The pool path's segment gains `tint: vec3<f32>` after `kind`: `SEGMENT_BYTES` goes from 32 to
  48. `IMPOSTOR_FETCH_POOL_WGSL` takes `seg.tint`. Pool entries stay 48 bytes.
- `IMPOSTOR_FETCH_SCENE_WGSL` (GEOM-24's hand-over) gives `vec3<f32>(1.0)`, so placed instances
  are unchanged.
- Nothing else: no new binding, no field on `ImpostorPlacement` (gap 4), and no change to the cull
  rules, `ImpostorRange`, the counters or `euc_renderer`.

A tint of 1 multiplies by exactly 1.0, so every existing impostor frame is bit-identical, and
every existing geometry, lighting and world-render test passes unchanged. If any does not, that
is stop condition 1.

**The crowd side:**
- **Keys.** A member with a look is placed in groups keyed as CHAR-28 keys them, plus
  `(variant + 1) << CROWD_GROUP_VARIANT_SHIFT`, with `CROWD_GROUP_VARIANT_SHIFT = 40` (9 bits,
  1..=256).
  - A member without a look keeps exactly CHAR-08's, CHAR-25's and CHAR-28's keys and writes no
    tint.
  - So a crowd with no seeds has the same groups, keys, stats and counters as before.
- **The tint** of a variant's group is the outfit's current `scene.material(m).base_color` rgb
  times the look's tint, component by component in `f32`. It is written with `set_tint` every
  time the group is written: after `set_range`, and before `set_opacity` for fading groups.
- **The bake.** A crowd mesh with a table must have its impostor baked with a white base colour
  (`BakeMaterial::base_color` `[1.0; 4]`). Then the impostor's albedo is the body's, `base ×
  tint`.
  - The rustdoc of `set_variants`, `crowd_posed_mesh` and the guide row say so.
  - A mesh baked in a colour is multiplied by it. This is documented, not detected.
  - An unseeded member on a mesh with a table draws its own material as a body, and the white bake
    as an impostor. The rustdoc says to seed every member of such a mesh.
- **Collecting the groups.** `decide` collects every mesh's impostor members in one pass, into a
  `BTreeMap<u64, Vec<ImpostorPlacement>>` kept between frames, in key then id order. It writes
  each group and removes the keys it wrote last frame that are absent now.
  - `MeshEntry::grouped` becomes the set of keys written last frame, in place of `[bool; 17]`.
  - `remove_groups`, `remove_mesh_groups`, a refused group and `destroy` remove every key in it.
  - A refused write turns the mesh's members back to bodies, as now.
- **`Crowds::impostor_group(id) -> Option<u64>`** (new): the key of the group the member was placed
  in at the last decision. It is for tests and tools.
- **Shadows** do not read the tint. Variant groups split by `cast_shadow` as CHAR-25's do, and
  fading ones cast none, as CHAR-28's do.

**Why not an impostor per variant.**
- Each impostor is three atlases, about a megabyte each at the sizes CHAR-08 bakes.
- 64 variants (the spec's content line) would be 64 bakes and 64 registrations per mesh, at load
  or in CHAR-27's cook, for what one multiply does.
- It would also split the CPU path's draws by variant.

**Why not a tint per placement.** It needs a field on `ImpostorPlacement` (gap 4), which breaks
five existing geometry tests. It also grows the pool's entries as well as the CPU records. A
group's tint fits crowds, whose groups are already per mesh and per state.

The group count grows with the variants seen: up to 17 a variant a mesh. The CPU path still makes
one draw per impostor, so draws do not grow.

**R10. Debug views.**
- `lod` and `batch` tint seeded members and characters as they tint everything now.
- **Turning a view `off` restores the look's tint.** It puts back each crowd member's saved
  overrides with its current look's tint (`Crowds::look_tint(id)`, crate-private), and each ECS
  character's with the tint `EcsCharacter` last applied. So a seed changed while a view was on is
  not lost (gap 7).
- `profile` leaves crowd bodies as they are, as now. Crowd `profile` colours are CHAR-33.
- No view value is added.

**R11. The gates, made concrete.**
- **The spec's unit row, "seed → variant stable across promotion, 10k seeds", at two levels:**
  - The pure pick (`appearance.rs`):
    - 10,000 seeds;
    - fixed outputs;
    - spread;
    - gentle growth;
    - pinned values.
  - Through the real syncs, `ten_thousand_seeds_keep_their_variant_through_promotion`:
    - 10 rounds of 1,000 ECS pedestrians, 10,000 distinct seeds in all;
    - each pedestrian is a crowd body, then a character, then a crowd body again;
    - on every frame each form wears its seed's row;
    - zero mismatches.
- **The budget row, "0 identity pops over a 60 s walk", as `no_identity_pops_over_a_60_s_walk`:**
  - 32 pedestrians walk for 60 s of simulated time at 10 Hz (600 frames). They pass through
    every form: character, body, band and impostor, under a cap.
  - **An identity pop** is any frame on which:
    - an entity's live form wears a look other than its seed's row: material, tint, `variant`,
      or the impostor group's key and tint; or
    - a body or character pixel attributed to it, through `InstanceIds`, has an `Albedo` more
      than 2/255 from its look's colour.
  - The gate is zero pops. The walk must also exercise each switch: at least 20 promotions, 20
    demotions, and the other counts the WP's Tests list.
- **The colour of each form against the variant, as `each_form_shows_the_variant_colour`:** one
  pedestrian as a character, a body, a fading member and an impostor, each against its look's
  colour.
- The thresholds are in the WP's Tests. The pick's pinned values and the tolerance figures are
  printed in the PR.

**R12. Settings.** None is added, and none becomes live. The table is an asset (R4).
`character-rendering.settings.ron` is untouched, and the count stays "11 keys, 5 live".

**R13. Crates and files.**
- `euc_char_render`:
  - new `src/appearance.rs`: the table, its RON, `appearance_variant`, `APPEARANCE_SALT`, the
    limits, and unit tests;
  - `src/crowd.rs`: `CrowdVariantsId`, `CrowdLook`, `CROWD_GROUP_VARIANT_SHIFT`, `CrowdDesc::seed`,
    `Member`'s look fields, the variant store, the `Crowds` methods of R6, R7 and R9, the group
    collection in `decide`, `grouped`, the module doc's paragraph, and a unit test;
  - `src/components.rs`: `CrowdCharacter::seed`, and the rustdoc's CHAR-26 reference becoming
    CHAR-32;
  - `src/feature.rs`: the extract's query and `ExtractedCharacter::appearance`, `sync_ecs`'s
    looks, `EcsCharacter`'s last look, `sync_crowds`'s seed, the two debug view restores, and the
    unit test `extraction_reads_the_seed`;
  - `src/lib.rs`: the module, the exports, `CharacterError::UnknownVariants` and `Variants`, and
    the crate doc's list;
  - `Cargo.toml`: `[dependencies]` gains `serde = { workspace = true }` and `ron = { workspace =
    true }`, with a comment;
  - new `tests/crowd_variants.rs`.
- `euc_geometry`: `src/impostor.rs` as R9 lists, and one new test in `tests/impostor.rs`. No
  existing test there changes.
- `engine/Cargo.lock`: `euc_char_render`'s dependency list only.
- Not changed: `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_world_render`, `euc_animation`,
  `euc_population` and `euc_client`. Nor `layers.ron`, `engine/ci`, `deny.toml`, any settings
  file, golden, baseline or budget row.

**R14. Existing tests.** No existing test or expectation changes. The only additions to an existing
file are the new test in `euc_geometry/tests/impostor.rs` and the new unit tests in
`src/crowd.rs` and `src/feature.rs`. If an existing test fails, that is stop condition 3.

**R15. The person check and the records.**
- **Person check for VER-23.** On a real GPU, with real crowd content (one archetype, 64
  variants, an impostor baked white), a viewport walking down a street:
  - the crowd reads as varied;
  - a pedestrian promoted near the camera keeps its clothes;
  - at the 80 m switch and through the band, an impostor's colour matches its body's.

  The PR carries forward CHAR-07's, CHAR-08's, CHAR-25's, CHAR-28's and CHAR-29's person checks.
- **⚠ PSO change, recorded for a person.** Geometry's impostor pipelines change: the G-buffer and
  shadow vertex stages, the CPU and pool fetches, and the cull's segment struct. Impostor PSOs
  need a re-cook. CHAR-20's precedent was a one-time re-cook in a release note.
- **Recorded for a person, not decided:**
  - **The pick.** A salted jump consistent hash. Appending rows moves about 1/(n+1) of
    pedestrians. Reordering or removing rows moves most of them. The nine pinned values are a
    format.
  - **The record grows.** The CPU path's impostor records grow from 48 to 64 bytes, and segments
    from 32 to 48, for every impostor user: HLOD, terrain and crowds.
  - **Impostors show the bake's roughness and metallic,** not the outfit's.
  - **Bake white.** A mesh with a table needs its impostor baked white. Its unseeded members'
    impostors then show white. This is documented, not detected.
  - **The look owns a member's tint.**
  - **Tints are in 0..=1.**
  - **Group counts.** Up to 17 a variant a mesh, all on the CPU path unless a group reaches 256
    placements.
  - **Not in v1:** hair and face presets (CHAR-34).

**R16. Docs.** These are listed at the end.
- **Character rendering.**
  - Module spec:
    - Implementation status: a new paragraph, the CHAR-07 paragraph's note, and "Still to do";
    - Data formats: the variant table bullet's "Built";
    - Integration points: geometry and population;
    - Interface requests: population's answer.
  - Build spec: the WP; "Where the code stands"; the Level now row; CHAR-27's one sentence; CHAR-32
    to CHAR-34 appended.
- **Geometry**, because R9 changes what it has built: a paragraph in its module spec's
  Implementation status, and a clause on its build spec's GEOM-16 bullet.
- **`progress.md`**: rows 17 and 19, and sections 17 and 19.
- **`docs/what-to-use.md`**: the crowd row.
- **`docs/guide/` and the `make-a-game` skill are unchanged.** No guide page covers 3D crowds, as
  CHAR-07 to CHAR-29 ruled. The what-to-use row carries the seed and bake instructions.

**R17. Open sections.** Nothing here decides an Open item:
- the spec's open question on vertex animation textures is untouched;
- the PR must not edit:
  - in the character rendering spec: the LOD table, the Data formats CVars line, "Risks and open
    questions", Design decisions, Human review required, the Testing table, the Performance
    budgets table or the Definition of done boxes;
  - geometry's Open items.

## The full WP (replaces the CHAR-26 outline in `docs/game-engine/build/rendering/character-rendering.md`)

````markdown
### CHAR-26 Crowd appearance from the agent seed

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-07, CHAR-08, CHAR-28 | todo |

**Goal.** A pedestrian wears one variant of its archetype, picked by its agent's
`appearance_seed`, in every form it takes:
- **The table.** A variant table (`CrowdVariantTable`, RON) lists outfits and up to 256 rows of an
  outfit and a tint. It is bound to a crowd mesh, the archetype.
- **The pick.** `appearance_variant` is a salted jump consistent hash of the seed. It depends on
  nothing else, so it is the same in every form, on every frame and on every platform.
- **Crowd bodies** wear the row's outfit and tint through their GPU scene instance.
- **The character a pedestrian is promoted to** wears the same, through the entity's
  `CrowdCharacter`.
- **Impostors** take the row's colour as a tint on their group, which geometry's impostor draw
  multiplies into the albedo.

Over a 60 s walk through every form, no pedestrian shows a frame in another look. Parts, skin on
crowds, and hair and face presets are CHAR-32 to CHAR-34. Ruling:
`reviews/p5/char26-expansion-ruling.md` (R1 to R17).

**Read first.** The ruling. Module spec:
- Implementation status (CHAR-07, CHAR-08, CHAR-19, CHAR-20, CHAR-25, CHAR-28, CHAR-29);
- What to build 14 and 16; Crowds;
- Data formats (the variant table);
- Integration points (geometry, population); Interface requests;
- Performance budgets (the identity pop row); Testing;
- Invariants (7); Known traps; Human review required; CHAR-D4.

In this build spec: CHAR-07, CHAR-08, CHAR-25, CHAR-28 and CHAR-29, with their `Built`
paragraphs. Geometry's spec: the GEOM-16, GEOM-23, GEOM-24 and GEOM-25 paragraphs. Population's
spec: the `PopulationMember` sketch. Code:
- `euc_char_render`:
  - `src/crowd.rs`: `CrowdDesc`, `MeshEntry`, `Member`, `CrowdState`, `Crowds::spawn`, `instance`,
    `instances`, `impostor_members`, `destroy`, `group_key`, `remove_groups`,
    `remove_mesh_groups`, `decide`;
  - `src/feature.rs`: `ExtractedCharacter`, `ExtractedCrowd`, `EcsCharacter`, `extract`,
    `update_scene`, `sync_ecs`, `sync_crowds`, `apply_debug_view`, `apply_crowd_debug_view`, and
    the extraction unit tests;
  - `src/components.rs`, `src/lib.rs`, `Cargo.toml`;
  - `tests/crowd_impostors.rs` (the bent tube, its atlas and `bake_impostor` call, `Rig`,
    `capture`, `covered`), `tests/crowd_fade.rs` (`InstanceIds` coverage), `tests/ecs.rs` and
    `tests/ecs_tiers.rs` (the ECS world, the promotion toggle);
- `euc_renderer::scene`: `InstanceOverrides`, `set_overrides`, `overrides`, `set_material`,
  `material_of`, `material`, `material_flags`, `MATERIAL_FLAG_TRANSLUCENT`, `pose`, `slot`;
- `euc_geometry`: `src/impostor.rs` (`Group`, `set_group`, `set_range`, `set_opacity`,
  `INSTANCE_STRIDE`, `SEGMENT_BYTES`, `IMPOSTOR_SEGMENT_WGSL`, the three fetches, `Placement`,
  `ImpOut`, `vs_impostor`, `fs_impostor`, the CPU cull's records, the segment table,
  `group_caster_runs`) and `tests/impostor.rs`;
- `euc_geometry_build::impostor::BakeMaterial`;
- `euc_population`: `PopulationMember::appearance_seed`, `MemberHooks::spawned`;
- `euc_math::mix64` and `splitmix64`.

**Change.**
- `euc_char_render`:
  - `src/appearance.rs` (new): `CrowdVariantTable`, `CrowdVariant`, `from_ron`, `to_ron`,
    `validate`, `appearance_variant`, `APPEARANCE_SALT`, `CROWD_VARIANTS_VERSION`,
    `MAX_CROWD_VARIANTS`, `MAX_CROWD_OUTFITS`, and two unit tests.
  - `src/crowd.rs`:
    - `CrowdVariantsId`, `CrowdLook`, `CROWD_GROUP_VARIANT_SHIFT`, `CrowdDesc::seed`;
    - each member's own material, seed and variant;
    - the variant store;
    - the methods below;
    - the group collection in `decide`, with tints;
    - `grouped` as a key set;
    - the module doc's paragraph;
    - one unit test.
  - `src/components.rs`: `CrowdCharacter::seed`.
  - `src/feature.rs`:
    - `Option<&CrowdCharacter>` in the character extract;
    - `ExtractedCharacter::appearance`;
    - the looks in `sync_ecs`, kept in `EcsCharacter`;
    - the seed in `sync_crowds`;
    - the look's tint on both debug view restores;
    - one unit test.
  - `src/lib.rs`: the module, the exports, `CharacterError::UnknownVariants` and `Variants`, and
    the crate doc's list of what is built.
  - `Cargo.toml`: `serde` and `ron` from the workspace under `[dependencies]`, with one comment.
- `euc_geometry`:
  - `src/impostor.rs`: the group tint, exactly as ruling R9 lists;
  - `tests/impostor.rs`: one new test.
- Tests: new `euc_char_render/tests/crowd_variants.rs`. The unit tests are named under Tests. No
  existing test changes.
- `engine/Cargo.lock`: `euc_char_render`'s dependency list.
- Docs, as Step 9 lists.

No crate, third-party crate, settings row, golden, baseline or budget row is added or changed.
`euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_world_render`, `euc_animation`, `euc_population`
and `euc_client` are not changed.

**API.**

```rust
// euc_char_render::appearance
pub const CROWD_VARIANTS_VERSION: u32 = 1;
pub const MAX_CROWD_VARIANTS: usize = 256;
pub const MAX_CROWD_OUTFITS: usize = 256;
/// Mixed into the seed so appearance does not follow other uses of it ("appearan").
pub const APPEARANCE_SALT: u64 = 0x6170_7065_6172_616e;
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrowdVariantTable { pub version: u32, pub outfits: Vec<String>, pub variants: Vec<CrowdVariant> }
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrowdVariant { pub outfit: u16, /** Linear, each in 0..=1. */ pub tint: [f32; 3] }
impl CrowdVariantTable {
    /// Parses and validates; never panics.
    pub fn from_ron(text: &str) -> Result<Self, CharacterError>;
    /// The one canonical form.
    pub fn to_ron(&self) -> String;
    pub fn validate(&self) -> Result<(), CharacterError>;
}
/// The row `seed` wears in a table of `variants` rows (ruling R5, exactly); `None` for 0.
pub fn appearance_variant(seed: u64, variants: u16) -> Option<u16>;

// euc_char_render::crowd
/// Shift of `variant + 1` (1..=256) in the key of a crowd mesh's impostor group of members wearing
/// that variant (CHAR-26). Members without a look keep CHAR-08's, CHAR-25's and CHAR-28's keys.
pub const CROWD_GROUP_VARIANT_SHIFT: u32 = 40;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CrowdVariantsId(pub u32);
/// What a seed wears on a crowd mesh: its row, the row's outfit, and the instance tint (alpha 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdLook { pub variant: u16, pub material: MaterialId, pub tint: [f32; 4] }
pub struct CrowdDesc { /* …, */ pub seed: Option<u64> } // `new`: None
impl Crowds {
    pub fn add_variants(&self, scene: &GpuScene, table: &CrowdVariantTable, outfits: &[MaterialId])
        -> Result<CrowdVariantsId, CharacterError>;
    /// Binds a table to a crowd mesh and applies it to the mesh's members now. Bake the mesh's
    /// impostor with a white base colour.
    pub fn set_variants(&self, scene: &mut GpuScene, mesh: CrowdMeshId,
                        variants: Option<CrowdVariantsId>) -> Result<(), CharacterError>;
    pub fn variants(&self, mesh: CrowdMeshId) -> Option<CrowdVariantsId>;
    /// The look of `seed` on `mesh`: what the crowd path, the ECS character path and a game that
    /// promotes characters by hand all wear.
    pub fn look(&self, mesh: CrowdMeshId, seed: u64) -> Option<CrowdLook>;
    pub fn set_seed(&self, scene: &mut GpuScene, id: CrowdId, seed: Option<u64>)
        -> Result<(), CharacterError>;
    pub fn seed(&self, id: CrowdId) -> Option<u64>;
    pub fn variant(&self, id: CrowdId) -> Option<u16>;
    /// The key of the impostor group the member was placed in at the last decision.
    pub fn impostor_group(&self, id: CrowdId) -> Option<u64>;
}

// euc_char_render::components
pub struct CrowdCharacter { /* …, */ pub seed: Option<u64> } // `new`: None

// euc_char_render
pub enum CharacterError { /* …, */ UnknownVariants(CrowdVariantsId), Variants(String) }

// euc_geometry::Impostors
/// Multiplies group `key`'s albedo by `tint` (linear RGB). `[1.0; 3]`, the default, kept across
/// `set_group`, changes nothing. An error for a component that is not finite or is negative, or
/// for a group that is not set.
pub fn set_tint(&self, key: u64, tint: [f32; 3]) -> Result<(), String>;
pub fn tint(&self, key: u64) -> Option<[f32; 3]>;
```

If a name or signature must differ to fit the code, change the spelling, not the meaning, and
say so in the PR. `appearance_variant`'s body is ruling R5's, character for character.

**Steps.**
1. **The table and the pick** (R4, R5): `src/appearance.rs`, the two dependencies, and its unit
   tests. Run `cargo test -p euc_char_render --lib` first. Write the pinned values from the first
   run, then never change them.
2. **The geometry tint** (R9): `Group::tint`, `set_tint`, `tint`, the records, segment and fetches,
   and `fs_impostor`. Then run every existing `euc_geometry` test unchanged, with and without
   `EUC_RHI_WEB_PROFILE=1`, before adding `a_group_tint_multiplies_its_albedo_and_nothing_else`.
   If an existing one fails, stop (stop condition 1).
3. **Binding and bodies** (R6, R7): the variant store, `add_variants`, `set_variants`, `look`, the
   member's look in `spawn`, `set_seed`, `variant` and `seed`. Then
   `crowd_members_wear_their_variant`.
4. **Impostor groups** (R9): the one-pass collection, `grouped` as a key set, the variant keys and
   tints, and `impostor_group`. Then every existing `crowd_impostors`, `crowd_shadows` and
   `crowd_fade` test unchanged, then the crowd unit test and
   `impostor_groups_split_by_variant_and_carry_its_colour`.
5. **ECS** (R7, R8): `CrowdCharacter::seed`, the extract and both syncs. Then
   `extraction_reads_the_seed` and `ten_thousand_seeds_keep_their_variant_through_promotion`.
6. **Debug views** (R10). Then `debug_views_restore_the_variant_tint`.
7. **The colour and the walk**: `each_form_shows_the_variant_colour`, then
   `no_identity_pops_over_a_60_s_walk`, the gate.
8. **Checks**: every command under Done when, the web profile runs included.
9. **Docs** (R16):
   - **Character rendering module spec.**
     - A new Implementation status paragraph, "Done (crowd appearance from the agent seed,
       CHAR-26, in review)", in the terms above, with the measured numbers. It records the items
       of ruling R15 for a person, the PSO note among them. It is provisional on CHAR-07, CHAR-08,
       CHAR-25 and CHAR-28 (and ANIM-11).
     - In the CHAR-07 paragraph, "no seed or palette yet" becomes "no seed or palette yet (until
       CHAR-26, below)".
     - "Still to do":
       - drop "crowd appearance from the agent seed (CHAR-26)";
       - "shadows of alpha-cut and translucent crowd parts (with CHAR-26)" becomes "crowd meshes
         with parts, alpha-cut and translucent ones and their shadows among them (CHAR-32)";
       - add "skin on crowd bodies and their `profile` colours (CHAR-33)", "variant hair cards
         and face presets (CHAR-34)" and "outfit roughness and metallic on crowd impostors".
     - Data formats: the variant table bullet gains "Built (CHAR-26): v1 is `(version: 1,
       outfits: [names], variants: [(outfit, tint)])`, 1 to 256 of each, linear tints in 0..=1,
       unknown fields refused, one canonical writer (`CrowdVariantTable`); `hair` and
       `face_preset` wait for CHAR-34. The row is `appearance_variant(seed, rows)`, a salted jump
       consistent hash."
     - Integration points:
       - the geometry row's consumed cell gains "; group tints for crowd variants
         (`Impostors::set_tint`, CHAR-26)";
       - the population row's consumed cell gains "; the seed reaches `CrowdCharacter::seed`,
         which a game sets from `PopulationMember::appearance_seed` in its `MemberHooks`
         (CHAR-26)".
     - Interface requests, the population line, gains: "Answered: `PopulationMember::
       appearance_seed` exists (POP-04); CHAR-26 reads it through `CrowdCharacter::seed`."

     Do not edit the LOD table, the Data formats CVars line, "Risks and open questions", Design
     decisions, Human review required, the Testing table, the Performance budgets table or the
     Definition of done boxes.
   - **Geometry module spec.** A paragraph after the GEOM-25 one: "Review (group tint, CHAR-26).
     `Impostors::set_tint` multiplies a group's albedo by a linear RGB tint, carried in the CPU
     path's records (64 bytes, from 48) and the pool's segments (48 bytes, from 32). White, the
     default, is bit-identical; shadows and placed instances are untouched. Impostor PSOs
     changed." Do not edit geometry's Open items.
   - **Character rendering build spec.**
     - This WP's Status and its `Built` paragraph.
     - "Where the code stands":
       - a bullet;
       - **Missing**: "crowd appearance from the seed (CHAR-26)" becomes "crowd meshes with parts
         (CHAR-32), skin on crowd bodies (CHAR-33), variant hair and face presets (CHAR-34)".
     - The Level now row gains "crowd appearance (CHAR-26)".
     - CHAR-27's Scope: after "at a clip and phase the cook names", add "(baked white for a mesh
       with a variant table, CHAR-26)".
     - CHAR-32, CHAR-33 and CHAR-34 appended after CHAR-31.
   - **Geometry build spec.** The GEOM-16 bullet in "Where the code stands" gains "; groups take
     a tint (`Impostors::set_tint`, CHAR-26, review)".
   - **`progress.md` and `docs/what-to-use.md`**, as the ruling's list says.

**Tests.** Generated neutral data only:
- meshes: CHAR-07's bar, and `crowd_impostors.rs`'s bent tube, atlas and bake, copied into the new
  file, with the bake's `BakeMaterial::base_color` at `[1.0; 4]`;
- tables built in code, with outfits named `outfit_0` and up;
- grey and coloured materials made in the test;
- no names from any game.

GPU tests return early with no adapter. Views are 60° (`REFERENCE_FOV_Y_DEG`), and
`r.char.lod_distances_m` is "1, 3, 12" unless a test says otherwise. So bodies run to 12 m, the
band to 13.2 m, and impostors start past it. "Pixels of an instance" are the `InstanceIds`
capture's pixels holding its slot + 1. "Impostor pixels" are pixels whose `Albedo` differs from
the empty scene's and whose `InstanceIds` is 0. A look's colour is the outfit's `base_color` rgb
times the tint, encoded as the `Albedo` capture stores it. Colours are compared in that encoding,
in 255ths. The test table's colours have every linear component at least 0.1. Its 64 expected
colours differ pairwise by at least 12/255 in some channel, which the test asserts, so a wrong
row cannot pass.

`euc_char_render` (unit, `src/appearance.rs`):
- `seed_picks_are_stable_spread_and_grow_gently`, with 10,000 seeds from `splitmix64` at state 0:
  - every pick for 1, 7, 64 and 256 rows is in range, and equals a second call;
  - 0 rows gives `None`;
  - at 64 rows, every row is picked between 100 and 215 times (expected 156.25);
  - from 64 to 65 rows, every seed that moves moves to row 64, and between 100 and 215 move
    (expected 153.8). The same holds from 255 to 256 rows, with between 15 and 65 moving
    (expected 39);
  - **pinned:** `appearance_variant(k, 64)` for k in 0..8, and `appearance_variant(u64::MAX,
    256)`, equal nine literals written from the first run.
- `variant_tables_round_trip_and_refuse_bad_tables`:
  - a 64-row table: `from_ron(to_ron(t)) == t`, and `to_ron` of that is byte-identical;
  - refused, one case each, with `CharacterError::Variants`:
    - version 2;
    - 0 and 257 rows;
    - 0 and 257 outfits;
    - an empty name, and a repeated name;
    - an outfit index past the list;
    - a tint of NaN, -0.1 and 1.1;
    - an unknown field;
  - 2,000 seeded single-byte changes of the table's text are each refused (non-UTF-8 counts as
    refused) or parse to a table that validates;
  - nothing panics.

`euc_char_render` (unit, `src/crowd.rs`):
- `variant_group_keys_are_distinct_and_keep_char_28_keys`:
  - for mesh indices 0..4, every CHAR-28 group and no variant, the key equals CHAR-28's
    `group_key`;
  - with variants 0..=255, all keys are distinct from each other and from those.

`euc_char_render` (unit, `src/feature.rs`):
- `extraction_reads_the_seed`:
  - an entity with `SkinnedCharacter` and a `CrowdCharacter` with a seed, and no `CrowdFrame`,
    extracts as a character with `appearance` `Some((mesh, seed))`;
  - with a `CrowdFrame` it extracts as a crowd body with the seed;
  - with a seedless `CrowdCharacter`, or none, `appearance` is `None`.

`euc_char_render/tests/crowd_variants.rs` (GPU):
- `crowd_members_wear_their_variant` (handles):
  - **Refused:**
    - `add_variants` with the wrong outfit count, an unknown `MaterialId`, or a translucent outfit
      gives `CharacterError::Variants`;
    - `set_variants` with an unknown table gives `UnknownVariants`, and with an unknown mesh
      `UnknownCrowdMesh`.
  - **A seeded member** on a mesh with a 64-row table:
    - its instance's `material_of` is the row's outfit;
    - its `overrides().tint` is `[tint, 1.0]`;
    - `variant` is `appearance_variant(seed, 64)`;
    - `seed` is its seed;
    - `look(mesh, seed)` is what it wears.
  - **Binding later.** A member spawned before the table is bound draws its `CrowdDesc::material`
    with tint 1. `set_variants` gives it its look at once, and `set_variants(None)` puts both
    back.
  - **Changing the seed.** `set_seed` changes the look, and an emission set on the instance
    survives each change.
  - **Unseeded.** An unseeded member on a mesh with a table keeps its material and tint 1.
- `impostor_groups_split_by_variant_and_carry_its_colour`:
  - **The scene.**
    - One mesh with its impostor (baked white).
    - 12 seeded members past the band, with seeds found by scanning so three distinct rows each
      wear four; for one row, two members have `cast_shadow` false.
    - 4 unseeded members.
  - **After a frame:**
    - for each row v, members are in key `k | (v + 1) << 40` (casting) or that with
      `CROWD_GROUP_NO_SHADOW`, as `impostor_group` reports;
    - `impostors.tint(key)` equals the outfit's `base_color` rgb times the row's tint, bit for
      bit;
    - the unseeded members are in key `k`, whose tint is `[1.0; 3]`.
  - **In the band.** Members moved to 12.6 m are in `k | s << CROWD_GROUP_FADE_SHIFT | (v + 1) <<
    40`, with that tint.
  - **Moving between groups.**
    - `set_seed(None)` moves a member to the unseeded group on the next frame;
    - `set_variants(mesh, None)` moves them all;
    - emptied groups are removed in the frame they empty;
    - `destroy` leaves `group_count()` 0.
  - **Variants change no form.** The same scene with no seeds has equal forms, `CrowdStats`,
    `batches()`, `impostor_stats()` and `band_stats()`.
- `each_form_shows_the_variant_colour` (the pixel check of the budget row's "palette"):
  - **The rig.** One ECS pedestrian (`SkinnedCharacter` and `CrowdCharacter` of the bent tube, a
    `CharacterPose` of the clip's rows at the frozen phase). Its seed is found so it wears row 1 of
    a two-row table. The impostor is baked white. The view is 256 × 256.
  - **The control.** Row 1's colour differs by at least 40/255 in some channel from row 0's and
    from white.
  - **As a character** at 4 m (no `CrowdFrame`) and **as a body** at 8 m: every pixel of its
    instance is within 2/255 of the look's colour, and at least 200 pixels are checked.
  - **As an impostor** at 16 m:
    - at least 95 % of its impostor pixels are within 4/255;
    - their mean is within 2/255;
    - at least 100 pixels are checked.
  - **In the band** at 12.6 m: its instance's pixels hold to the body bound, and its impostor
    pixels to the impostor bound.
  - The PR prints each form's worst and mean difference.
- `debug_views_restore_the_variant_tint`:
  - a seeded ECS crowd body and a seeded ECS character, under `r.char.debug_view` `lod`;
  - both seeds are changed while the view is on;
  - after `off`, each instance's tint is its new look's.
- `ten_thousand_seeds_keep_their_variant_through_promotion` (**the spec's 10k gate**):
  - 10 rounds, each with 1,000 ECS pedestrians of CHAR-07's bar (`SkinnedCharacter`,
    `CrowdCharacter` with a seed, `WorldTransform`), all behind the camera so nothing is drawn or
    skinned;
  - the seeds are 10,000 distinct values from `splitmix64`, and the table has 64 rows;
  - each round: a frame with a `CrowdFrame` on every entity, a frame without, and a frame with;
  - on each frame, every live form wears `look(mesh, seed)`: the material, the tint and, for
    bodies, `variant`;
  - each round ends by despawning its entities;
  - zero mismatches, and the PR prints the run's time on lavapipe.
- `no_identity_pops_over_a_60_s_walk` (**the gate**):
  - **The street.**
    - 32 ECS pedestrians of the bent tube, each with `SkinnedCharacter`, a `CharacterPose`, a
      `CrowdCharacter` with a seed, and a `WorldTransform`.
    - The 64-row table. The seeds come from `splitmix64` at state 26; at least 16 distinct rows
      are worn, which the test asserts.
    - A fixed camera at the origin looking down +Z, in a 256 × 144 view.
    - `r.char.lod2_cap` 12, and the impostor table on.
  - **The walk.** Pedestrian k walks lane x = 0.5 × (k − 15.5) m. Its z goes from 2 m to 30 m
    and back at 1.4 m/s, a triangle wave, starting 1.25 × k seconds into it. It runs 60 s of
    simulated time at 10 Hz: 600 frames after a first rendered frame.
  - **Promotion**, standing in for animation's: a pedestrian has no `CrowdFrame` (character form)
    once its distance is under 5 m, and has one again once it is over 6 m. In crowd form its
    phase advances 0.1 a frame.
  - **On every frame:**
    - `Characters::len() + Crowds::len()` is 32;
    - every live character and crowd member is found by scanning ids up to the highest spawned
      (ids grow by one a spawn), and mapped to its pedestrian by its instance's lane (`scene.pose`
      x);
    - each wears its pedestrian's look: material and tint, and for members `variant`;
    - a member whose `form` is `Impostor` has an `impostor_group` whose variant bits are the row
      + 1, and whose `tint` is the look's colour;
    - in the `Albedo` and `InstanceIds` captures, every pixel of every character and body
      instance is within 2/255 of its pedestrian's look colour.
  - **Identity pops**, as ruling R11 defines them, are counted. The count is 0.
  - **The walk exercises each switch.** Over the run:
    - at least 20 promotions and 20 demotions;
    - at least 1,000 pedestrian-frames as characters, 1,000 as bodies, 50 fading in the band and
      1,000 as impostors, some of them over the cap;
    - at least 5,000 character pixels and 5,000 body pixels checked.
  - The PR prints these counts and the run's time on lavapipe.

`euc_geometry/tests/impostor.rs` (one new test):
- `a_group_tint_multiplies_its_albedo_and_nothing_else`, with the file's slab impostor in one
  group:
  - `set_tint(key, [1.0; 3])` gives `Albedo`, `Normals`, `Depth` and a shadow view's depth
    bit-identical to no call;
  - `[0.5, 0.25, 1.0]` keeps the covered pixel set, and `Normals`, `Depth` and the shadow depth
    bit-identical;
  - its mean linear albedo per channel over covered pixels is within 1/255 of the untinted mean
    times the tint;
  - the same on the GPU pool path (`with_gpu_cull_min(1)`);
  - the tint survives a new `set_group` on the key;
  - `set_tint` on a key not set, or with a NaN or negative component, errs;
  - `tint` reads it back.

**Settings.** None changed. `cargo run -p xtask -- check-settings` passes.

**Done when.**
- `cargo test -p euc_char_render` (unit, `crowd_variants`, `crowd_impostors`, `crowd_fade`,
  `crowd_shadows`, `crowds`, `ecs`, `ecs_tiers`, `map_shadows`, and every existing test)
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test crowd_variants --test crowd_impostors --test crowd_fade`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_geometry` and `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_geometry --test impostor`
- `cargo test -p euc_lighting` and `cargo test -p euc_world_render` (unchanged)
- `cargo test -p euc_client --test crowd_frames --test population_tiers` (unchanged)
- `cargo clippy -p euc_client --no-default-features --features world,online,net --target wasm32-unknown-unknown -- -D warnings`
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`,
  `check-lockfile`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - no existing test or expectation changed; the additions are the new file, the new unit
    tests, and the one new test in `euc_geometry/tests/impostor.rs`;
  - only `euc_char_render/Cargo.toml` changed among the `Cargo.toml` files, by `serde` and
    `ron`;
  - `Cargo.lock` changed only in `euc_char_render`'s dependency list;
  - in `euc_geometry`, only `src/impostor.rs` and that test changed, as ruling R9 lists;
  - `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_world_render`, `euc_animation`,
    `euc_population` and `euc_client` are untouched;
  - no settings file, golden, baseline, budget row or protected path changed.

**Review.**
- One function picks the row, from the seed and the row count only. The crowd path, the character
  path and the impostor groups all go through `Crowds::look`. No entity id enters it.
- A look is applied in the call or the sync that changes it, before any draw, so no form shows a
  frame in another look.
- With no seeds, groups, keys, tints, forms, stats and counters are exactly CHAR-28's.
- Geometry's tint is white by default and bit-identical. Shadows, placed instances and the cull
  are untouched.
- Outfits are opaque, bound by index, and validated against the scene.
- Debug views put the look's tint back.
- No allocation per member per frame beyond the placements each group is handed. The group map
  is kept between frames.
- No Open section is edited. The LOD table, distances and caps are unchanged.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds;
CHAR-D4; Data formats; Testing; Performance budgets).
````

## Changes to existing WPs in the same PR

- **CHAR-26** is replaced by the full WP above. Its metadata row becomes
  `| P5 | M | CHAR-07, CHAR-08, CHAR-28 | todo |`, then `doing`, then `review`.
  - The `review` row has a `Built` paragraph. It says "Provisional on: CHAR-07, CHAR-08, CHAR-25
    and CHAR-28 (`review`), and through CHAR-07 ANIM-11 (`review`); it sits on CHAR-29's code".
  - Its `Still open:` list carries the R15 person check as a bullet starting `Person check:`, and
    the PSO re-cook as a second `Person check:` bullet.
- **CHAR-27**: one parenthesis added to its Scope, as Step 9 says. Nothing else changes.
- No other WP's text changes.

## New outline WPs

Appended after CHAR-31 in the build spec:

````markdown
### CHAR-32 Crowd meshes with parts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-26 | todo |

**Scope.** Filed by `reviews/p5/char26-expansion-ruling.md` (R2). A crowd mesh draws one material
for all its triangles, so a pedestrian's skin, clothes and hair cannot differ, and its variant
recolours the whole body. Draw each of a crowd mesh's submeshes (REND-37) with its own material,
as CHAR-19's characters do: one instanced draw a mesh and part. The variant table gains an outfit
per part. Alpha-cut parts are cut in `char.crowd` and the crowd shadow pipelines with CHAR-20's
coverage. Translucent parts go through the translucency queue or are refused, which is chosen when
this is expanded. Their shadows are the "Still to do" item CHAR-25 left. How parts reach the
impostor is chosen when this is expanded: one group tint colours a whole impostor, so per-part
colour needs a part mask in the bake or a bake per outfit set. Gate: a two-part crowd member draws
like its two-part character twin (CHAR-07's twin bounds); a promoted pedestrian keeps each part's
outfit; a cut part's holes show in its shadow; and with one part, frames are CHAR-26's.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds;
Data formats: the variant table; Implementation status: part materials).

### CHAR-33 Skin on crowd bodies

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-32, CHAR-02 | todo |

**Scope.** Filed by `reviews/p5/char26-expansion-ruling.md` (R2). Crowd bodies draw the standard
model, so a pedestrian's face and hands lose the pre-integrated skin its promoted character has.
Shade a crowd mesh's skin part with model 1:
- the model word with a family, from the mesh part or the variant, chosen when this is expanded;
- the bind-pose curvature per vertex reaching `vs_crowd`;
- the `SkinProfile` the character form uses.

`r.char.debug_view` `profile` then colours crowd bodies by family, as it colours characters.
Gate: a crowd body's skin part matches its character twin under the skin model's CPU twin, and a
promoted pedestrian keeps its family.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Skin;
Crowds; What to build 4 and 19).

### CHAR-34 Variant hair cards and face presets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | CHAR-10, CHAR-26 | todo |

**Scope.** Filed by `reviews/p5/char26-expansion-ruling.md` (R2). The spec's variant table names
a card groom and a face preset per row, which CHAR-26's v1 format leaves out. Add them to the
format, as a version 2 or as optional fields that default to none:
- the groom: a `HairAsset` card set (CHAR-10) drawn on the body and the promoted character;
- the face preset: morph weights (CHAR-04) set on the promoted character, since crowd bodies have
  no morph targets.

Gate: across promotion and demotion, a seed keeps its groom and face preset, and v1 tables still
load.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (What to build
16; Data formats: the variant table).
````

## Doc changes in the CHAR-26 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/rendering/character-rendering.md` | CHAR-26 replaced by the full WP (Depends on `CHAR-07, CHAR-08, CHAR-28`; status `doing`, then `review` with `Built` and its two `Person check:` bullets). "Where the code stands": a bullet "Crowd appearance (CHAR-26, review): a crowd mesh's variant table (`CrowdVariantTable`, RON) picks each member's outfit and tint by its seed (`appearance_variant`); a promoted pedestrian's character wears the same, and impostor groups take its colour as a tint"; **Missing** as Step 9 says. The Level now row gains "crowd appearance (CHAR-26)". CHAR-27's parenthesis. CHAR-32 to CHAR-34 appended after CHAR-31. Settings line unchanged |
| `docs/game-engine/modules/rendering/character-rendering.md` | Implementation status: "Done (crowd appearance from the agent seed, CHAR-26, in review)" with the measured numbers and the R15 records; the CHAR-07 paragraph's "(until CHAR-26, below)"; "Still to do" as Step 9 says. Data formats: the variant table's "Built" sentence. Integration points: the geometry and population cells. Interface requests: the population line's answer. Not the LOD table, the CVars line, "Risks and open questions", Design decisions, Human review required, the Testing or Performance budgets tables or the Definition of done boxes |
| `docs/game-engine/modules/rendering/geometry.md` | Implementation status: the "Review (group tint, CHAR-26)" paragraph after the GEOM-25 one |
| `docs/game-engine/build/rendering/geometry.md` | "Where the code stands": the GEOM-16 bullet's clause |
| `progress.md` | Status row 17: append ", group tints on impostor groups (CHAR-26, review)". Status row 19: append ", crowd appearance: each pedestrian wears its archetype's variant picked by its seed as a crowd body, as the character it is promoted to and as an impostor (CHAR-26, review)"; in its last cell, "crowd appearance (CHAR-26)" becomes "crowd parts (CHAR-32), crowd skin (CHAR-33)". Section 17: a Done bullet for the group tint. Section 19: a Done bullet with the gate's numbers (zero identity pops over 600 frames, the 10k seeds, each form's colour difference). The P5 To do line's "crowd appearance from the seed (CHAR-26)" becomes "crowd meshes with parts (CHAR-32), skin on crowd bodies (CHAR-33), variant hair and face presets (CHAR-34)". Matrix rows are unchanged |
| `docs/what-to-use.md` | The "Hundreds of animated background people in a 3D world" row gains, before the CHAR-29 clause: "; each wears a variant of its archetype picked by its seed: a `CrowdVariantTable` (RON) registered with `Crowds::add_variants` and bound with `set_variants`, the seed in `CrowdCharacter::seed` from `PopulationMember::appearance_seed` in the game's `MemberHooks::spawned`, the mesh's impostor baked white; the promoted character wears it too (CHAR-26)" |
| `docs/game-engine/modules/rendering/character-rendering.settings.ron` | Unchanged (R12) |
| `docs/guide/*`, `.claude/skills/make-a-game/SKILL.md` | Unchanged (R16) |

## Stop and report, do not decide

Stop and report it on the board and in the PR, rather than working around it, if:
1. **Geometry needs more than R9.** Any of these:
   - the tint needs a new binding, a field on `ImpostorPlacement`, a change to the cull rules, or
     a change in `euc_renderer`, `euc_lighting` or `euc_world_render`;
   - a white tint is not bit-identical;
   - an existing `euc_geometry`, `euc_lighting` or `euc_world_render` test fails;
   - the web profile refuses the pipelines.
2. **Another crate or a protected file must change.** That is: `euc_client`, `euc_population`,
   `euc_animation`, `euc_renderer` or `euc_rhi`; a `Cargo.toml` beyond `serde` and `ron` in
   `euc_char_render`; `layers.ron`, `engine/ci`, `deny.toml` or a settings file. This includes
   `check-deps`, `check-server`, `check-lockfile` or the wasm32 clippy step failing on the two
   dependencies.
3. **An existing test breaks.** Report it. Do not edit it, or change a key or a default.
4. **CHAR-07, CHAR-08, CHAR-25, CHAR-28 or CHAR-29 moves.** Their review changes the groups and
   their keys, `decide`, the member sync, the debug views or the promotion path, or the batch is
   split so one leaves the stack.
5. **A bound fails.** The 2/255 body or character bound, the 4/255 and 2/255 impostor bounds, the
   pick's spread or growth bounds, or a count the walk must reach. Report the numbers. Do not
   loosen a bound. Only the walk's lanes, speeds and view size may be changed, to reach its
   counts, and the PR says how.
6. **The 10k test is too slow.** Any round takes over two minutes on lavapipe. Report the time.
   Do not cut the seed count; more rounds of fewer entities are allowed.
7. **The query limit.** The character extract cannot take an eighth element. Nest two elements in
   a tuple, if the ECS allows it, and say so; otherwise report.
8. **An Open question blocks**, or a choice would change the LOD table, a cap, a shading-model id
   or the pinned picks after they are written.
9. **Disk.** Free disk falls under about 3 GB before `xtask ci`. Then report. Run `ci` with
   `--allow-missing deny` only if cargo-deny is the missing piece, and say so.

## Notes for the implementer

- **Order.**
  - The pure parts and geometry's tint first; neither needs the crowd code.
  - Then bodies, groups, ECS, debug views, the colour test, and the walk last.
- **Frame order.**
  - `decide` is a frame late and runs in `update_scene` after both syncs.
  - Render one frame before the first assertion.
  - Looks are written by the syncs and handle calls, so they hold on the frame that spawns a form.
  - Group tints are written in `decide`, so an impostor's colour holds on the frame its form
    turns.
- **Finding seeds.** Scan `splitmix64` outputs until `appearance_variant` gives the rows a test
  needs. Never pick a seed by hand to make a bound pass.
- **The bake.** `crowd_impostors.rs` bakes with the member's material colour. Copy it, but bake
  with `BakeMaterial::base_color` `[1.0; 4]`.
- **The walk's captures.** Capture the empty scene's `Albedo` and `InstanceIds` once before
  spawning. Map `InstanceIds` slots to instances with `scene.slot`, rebuilt each frame from the
  live forms.
- **Commit and PR.** One commit, `CHAR-26 Crowd appearance from the agent seed`, fifth in stream
  A's batch 3, on top of 14924b3a. The PR section's first lines say:
  - the WP is provisional on CHAR-07, CHAR-08, CHAR-25 and CHAR-28 (and ANIM-11), and sits on
    CHAR-29;
  - it changes `euc_geometry` as ruling R9 allows, with a PSO re-cook;
  - the person checks carried forward and the new one (R15);
  - the R15 records, for a person;
  - the pinned picks.
- **The board.** If the eucalyptus MCP server does not connect in the container, say so in the
  PR. The reviewer then updates the board.
