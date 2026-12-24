# Character colour maps without MAT-08 (Decision Maker, delegated, 2026-12-23)

Asked by stream A, relayed from the "Write guides for 3D games" thread: on main a skinned
character ignores its base-colour texture and draws its material's plain colour. Read at
local/batch5 8cda43820.

## Findings

- `fs_character` (`euc_char_render/src/feature.rs`, `DRAW_WGSL`) and `fs_char_translucent`
  (`parts.rs`) take the surface from `gbuffer_pixel` / `materials[..]`, the GPU scene's
  `MaterialParams`, which hold factors only (`scene.rs:189`). Nothing samples a colour,
  metal-rough or emissive texture. The report is right.
- `euc_client::spawn_scene` skips skinned meshes ("spawn it with Characters::spawn_parts"). The
  game registers the part materials through `pbr_from_ir`, so those materials name textures,
  but only `euc_materials`' bins read them, and characters do not draw in those bins.
- MAT-08 (`materials-shaders.md`) is `todo`, L. It depends on RHI-12 (XL, todo), which depends on
  RHI-11 (XL, todo). That is months away. CHAR-23 (`todo`) waits on it.
- CHAR-16 (normal map, per character) and CHAR-20/CHAR-35 (coverage, per part / per crowd mesh
  part) already set the interim pattern: the character holds the texture, and the shim is
  filed in CHAR-23.

## R1. Build it now, without MAT-08

Yes. Do not wait. Every game with textured modelled characters hits this, and the CHAR-16
pattern fits it without new crate edges, layer changes or crates. Do roughness/metal and
emissive in the same WP as colour. They are the same three-line change in the same shader and
bind group, and doing them together costs one layout change and one PSO re-cook instead of two.
Occlusion maps, a second UV set, texture transforms, per-part normal maps and an ECS component
are out of scope (see R2 Limits).

Crowds go in a second WP (CHAR-40), since their binding and draw-word path is different. Both
WPs are filed now.

## R2. CHAR-39 Colour, metal-rough and emissive maps on character parts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-16, CHAR-20 | todo |

**Goal.** A character's part draws its base-colour, metallic-roughness and emissive textures as
the standard PBR material does, so a textured glTF character looks textured. A frame with no
maps draws bit for bit what it drew before.

**API** (`euc_char_render`, new `src/part_maps.rs`, re-exported from `lib.rs`):

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartMaps {
    /// sRGB texture; RGB multiplies the material's base colour (and the tint). Alpha ignored:
    /// opacity stays the coverage's (PartCoverage).
    pub base_color: Option<Texture>,
    /// Linear; G multiplies roughness, B multiplies metallic (glTF).
    pub metallic_roughness: Option<Texture>,
    /// sRGB; RGB multiplies the material's emissive. The instance emission is still added after.
    pub emissive: Option<Texture>,
}
impl PartMaps { pub fn base_color(t: Texture) -> Self; pub fn is_empty(&self) -> bool; }

impl Characters {
    pub fn set_part_maps(&self, id: CharacterId, part: u32, maps: Option<PartMaps>)
        -> Result<(), CharacterError>;   // UnknownCharacter, then UnknownPart, as set_part_coverage
    pub fn part_maps(&self, id: CharacterId, part: u32) -> Option<PartMaps>;
}
pub fn apply_part_maps(...)  // CPU twin, below
```

Maps are held **per part**, as coverage is, not per character as the normal map is. glTF
characters often have several materials (body, head, hair). A single-part character uses part 0.
`Some(PartMaps::default())` is the same as `None`. The texture belongs to the game: the feature
neither frees it nor streams it.

**Shader.**
- Sample all three with `textureSample` at the top of `fs_character`, `fs_char_translucent` and
  any other fragment that includes `DRAW_WGSL`, before any branch (the GEOM-27 lavapipe rule).
  Use the existing `char.normal_map` sampler.
- Apply the maps right after `gbuffer_out(..)` and before the model branches:
  - albedo.rgb times the texel;
  - normal_material.z times G, and normal_material.w times B;
  - emissive.rgb becomes `material.emissive * texel + instance_emission`.

  So the skin curvature and the eye mask still overwrite `.w`, and `eye_surface` and the
  profile debug view see the mapped albedo.
- Each map is applied only when its presence bit is set. Use bits 1, 2 and 3 of draw word 7
  (bit 0 is still the two-channel flag). `DRAW_WORDS` stays 9. A part without a map takes the
  exact old value through the branch, not by multiplying by a white texel.

**Bindings and PSO (allowed).**
- `char.normal_map` gains bindings 4, 5 and 6 (`TEXTURE_2D`, fragment). Binding 3 stays unused
  there, so the shared fragment source does not clash with `char.crowd_cut`'s uniform at 3.
- `char.crowd_cut` gains the same 4, 5 and 6.
- Crowd draws bind the `white` stand-in at 4 to 6, with their bits 0 (`vs_crowd*` already passes
  `vec2(0, 0)`).
- `draw.maps(..)` and the `bound` check grow to cover the three textures.
- ⚠ PSO change: every pipeline built on either layout needs a re-cook (`char.gbuffer`,
  `char.depth_cut`, `char.translucent`, `char.crowd*`, `char.crowd*_cut`). No vertex format
  change. No material hash change. No setting.
- Nothing is added to `MaterialParams`, `euc_renderer` or `layers.ron`.

**Tests.**
- Unit: `apply_part_maps` twin (factor × texel, G/B, emissive with instance emission added, and
  no-map exactly equal to its input); the refusals; the presence bits in the draw words; and a
  WGSL check that bindings 4 to 6 are in both layouts.
- GPU (lavapipe, `tests/part_maps.rs`):
  - a two-colour checker base-colour map on a one-part character, with the G-buffer albedo at
    two texels against the twin;
  - an MR map moving G-buffer roughness and metallic;
  - an emissive map;
  - a two-part character with a map on part 1 only (part 0 unchanged);
  - a translucent part with a colour map;
  - `set_part_maps(.., None)` after `Some` returning the no-map bytes;
  - a frame with no maps that is byte-identical with or without the feature's new bindings.
- Goldens: `character_normal_mapped.png` and `character_parts.png`, and every crowd test, pass
  unchanged. No re-bless. One new golden, `character_color_mapped.png` (colour, MR and emissive
  maps), blessed on lavapipe. Its approval into `goldens` is a person check (delegated: the
  Decision Maker at review).

**Docs (same change).**
- The CHAR-39 entry in the build spec.
- The module spec's Implementation status, and its Limits: uv0 only, occlusion map not read,
  no `KHR_texture_transform`, colour alpha ignored.
- The character-rendering row in `progress.md`.
- CHAR-23's Scope and Tests: see R3.
- Carry the extra three samples per character pixel to VER-20, as CHAR-16's was carried.

**How a game sets it (guide).** The guide page on modelled characters gets a short "textures"
section. That is the page the "Write guides for 3D games" PR adds; if that PR has not merged,
use the nearest existing page and let that PR move it. The section says to do the following
for each submesh `i` of the skinned `MeshIr` (part `i` of `spawn_parts`), with its
`MaterialIr`:
1. Register the material as now (`pbr_from_ir`).
2. Upload `base_color_texture` and `emissive_texture` as sRGB, and
   `metallic_roughness_texture` as linear. Use `upload_cooked_texture`, or `device` for raw
   RGBA8. Keep each `Texture`.
3. Call `Characters::set_part_maps(id, i, Some(PartMaps { .. }))`.
4. For `AlphaMode::Mask(c)` or `Blend`, also pass the same base-colour texture as the part's
   `PartCoverage` (`cut(tex, c)` or `opacity(tex)`). The coverage reads only alpha, so one
   texture serves both.
5. Pass the normal texture to `set_normal_map` as now.

Update the `make-a-game` skill if it lists what characters need. No `euc_client` helper and no
change to `spawn_scene` in this WP.

## CHAR-40 Colour, metal-rough and emissive maps on crowd parts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-39, CHAR-35 | todo |

`Crowds::set_part_maps(mesh, part, Option<PartMaps>)` and `part_maps`, held per crowd mesh part
as CHAR-35's coverage is.
- Every outfit of the part shares the maps. The outfit's material factor and the look's tint
  multiply them, which is glTF's factor × texture.
- A promoted pedestrian's character takes the mesh's maps on its matching parts while it wears
  the look, as coverage does (`look_parts`), so promotion does not change its colours.
- A crowd part with maps binds them in group 3, with its presence bits in a 16-byte per-part
  uniform record like CHAR-35's cutoff record (`.y`), drawn through the record-reading vertex
  stage in the G-buffer only. Shadow and depth draws of uncut parts stay on their current
  pipelines.
- Parts without maps draw exactly as before. Every existing crowd test and golden is unchanged.
- The impostor bake already takes `BakeMaterial::base_color_texture`. The guide's crowd page
  says to pass the same texels there.

Tests: one textured crowd part against the CPU twin; promotion keeping the colours; no-map
frames bit-exact. PSO note: the same layouts as CHAR-39, so no further re-cook beyond CHAR-39's
if both land in one batch.

## Batch

Neither joins batch 5. Its full gate is running now at 8cda43820, and adding commits voids it
for no gain, since CHAR-39 still has to be written. Batch 5 goes as CHAR-37 and CHAR-38. CHAR-39
starts now on top of it and heads batch 6, with CHAR-40 after it (2 of 6).

Exception: if batch 5's running gate fails and CHAR-39 is already at `review` when the rerun
starts, CHAR-39 may join that rerun (3 of 6). CHAR-40 does not.

## R3. Relation to MAT-08 and CHAR-23 (no conflict)

- CHAR-39's maps use exactly `euc_materials`' standard semantics (`base_color_factor *
  base_color_map`, `metal_rough_map` G/B, `emissive_factor * emissive_map`, sRGB colour and
  emissive). So when CHAR-23 reads the material's maps the switch is invisible, as CHAR-16's
  was.
- CHAR-23's Scope (as widened by the guides PR) gains one sentence: "`Characters::set_part_maps`
  (CHAR-39) and `Crowds::set_part_maps` (CHAR-40) become shims, the maps read from the part's
  (and each outfit's) material." Its Tests gain: "`character_color_mapped.png` holds with the
  maps read from the material." Its Depends-on gains CHAR-39 and CHAR-40. Whichever of the
  guides PR and CHAR-39 lands second merges its sentence into the other's; neither drops the
  other's.
- When the material path lands, base-colour alpha folds into opacity there. Until then coverage
  owns opacity, which is why CHAR-39 ignores colour alpha (no double alpha).
- CHAR-39 adds nothing MAT-08 would have to undo: no `MaterialParams` slots, no crate edge, no
  layer change. Group 3's bindings 4 to 6 go away, or become the bindless reads, in CHAR-23.

Nothing here marks an Open section Decided.
