# Character rendering build spec (`euc_char_render`)

| | |
|---|---|
| Module spec | [rendering/character-rendering.md](../../modules/rendering/character-rendering.md) |
| Crates | `euc_char_render` (L3) |
| Level now | P2 (skinned hero); crowds from animation textures (CHAR-07); crowd impostors (CHAR-08); crowd shadows (CHAR-25); population tiers (CHAR-29); crowd cross-fade (CHAR-28); crowd appearance (CHAR-26); crowd switch fade (CHAR-31); crowd parts (CHAR-32); alpha-cut crowd parts (CHAR-35); skin on crowd bodies (CHAR-33); blob shadows (CHAR-37); crowd map shadows setting (CHAR-38); part colour maps (CHAR-39); crowd part colour maps (CHAR-40); a lighter mesh per LOD (CHAR-36) |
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
- Crowds from animation textures (CHAR-07, review): `AnimTexture` (`.manimtex` v1) baked by
  `euc_client::bake_crowd_atlas`, `Crowds` members drawn one instanced draw per crowd mesh in
  `char.crowd`, and `CrowdCharacter`/`CrowdFrame` kept by `euc_client`'s `client.crowd_frames`
  while animation runs a pedestrian as a `PhaseOnly`.
- Crowd impostors (CHAR-08, review): crowd meshes name an impostor in geometry's table, members
  drawn as a body or an impostor by the LOD table and `r.char.lod2_cap`, decided in `update_scene`.
- Crowd shadows (CHAR-25, review): crowd bodies cast depth-only into the renderer's shadow views
  (`char.crowd_shadow`) and lighting's maps (CHAR-21's hook, culled per map, a crowd-only scene
  included), and impostor groups cast as their members do.
- Population tiers (CHAR-29, review): ECS characters and crowd bodies take their LOD table row
  from a `CharacterTier` component, which `euc_client`'s `client.population_tiers` writes from
  `PopulationMember.tier` and a game sets to `Player` on its pawn.
- Crowd cross-fade (CHAR-28, review): a crowd member past the impostor distance is drawn as both
  forms over `r.char.crowd_fade_pct` of it, split by the renderer's screen door, casting as its
  body; bodies keep their place under `r.char.lod2_cap` by `r.char.lod2_cap_margin_pct`.
- Crowd appearance (CHAR-26, review): a crowd mesh's variant table (`CrowdVariantTable`, RON)
  picks each member's outfit and tint by its seed (`appearance_variant`); a promoted
  pedestrian's character wears the same, and impostor groups take its colour as a tint.
- Crowd switch fade (CHAR-31, review): a crowd member the cap turns or whose tier makes it an
  impostor dissolves over `r.char.crowd_switch_frames` frames with CHAR-28's screen door, and an
  incoming body waits as its impostor so the cap stays hard.
- Crowd parts (CHAR-32, review): a crowd mesh's submeshes draw one instanced draw a part with the
  materials its outfit gives, on bodies, promoted characters and impostors baked per outfit;
  shadows draw the whole mesh.
- Alpha-cut crowd parts (CHAR-35, review): a crowd mesh part with a coverage
  (`Crowds::set_part_coverage`) is cut in `char.crowd`, the renderer's shadow views and
  lighting's maps, on the promoted character and in a masked impostor bake.
- Skin on crowd bodies (CHAR-33, review): a crowd member with a skin profile
  (`Crowds::set_skin`, or its entity's `CharacterSkin`) draws its first part with skin model 1,
  its family and its bind-pose curvature, as its promoted character does.
- Crowd clip crossfades (ANIM-27, review): a fading crowd body draws the mix of its two clips'
  palettes, blended once a frame into rows its atlas reserves and read as a one-frame clip; no
  shader change.
- Clip fades for a whole horde (CHAR-45, review): an atlas's fade rows grow to every body fading in a
  view or a shadow, where ANIM-27 stopped at 32; no shader change.
- Blob shadows (CHAR-37, review): a soft round shadow under crowd members, characters and points a
  game places (`char.blob_mask`, `char.blob_apply` at `MaterialResolve`), with no light or shadow
  map.
- Crowd map shadows setting (CHAR-38, review): `r.char.crowd_cast_shadows` off drops crowd bodies
  and impostors out of every shadow view and map.
- Part colour maps (CHAR-39, review): `Characters::set_part_maps` gives a part base-colour,
  metal-rough and emissive textures, read with glTF's semantics in `char.gbuffer` and
  `char.translucent` (group 3, bindings 4 to 6).
- Crowd part colour maps (CHAR-40, review): `Crowds::set_part_maps` gives a crowd mesh part the
  same maps, shared by its outfits and drawn through the part's record in `char.crowd`; promoted
  characters take them.
- A lighter mesh per LOD (CHAR-36, review): `Characters::set_mesh_lods` gives a mesh's
  characters a lighter near and crowd mesh on the same skeleton, with `r.char.near_cap`.
- Garments (CHAR-11, in review): `CharacterCloth` steps a `ClothSim` for one submesh, which is drawn
  where the simulation put it, with rebuilt normals, through geometry's `set_deformed`.
- Garments driven by animation (CHAR-41, in review): `euc_client`'s `client.character_cloth` steps them
  each tick from the pose, against the body's capsules, in the world's wind, and only carries those no
  frame shows.
- Two-sided parts (CHAR-51, in review): an opaque or alpha-cut part with a two-sided material draws both
  sides (`char.gbuffer.two_sided`); crowd bodies do not yet (CHAR-52).
- Cloth sheen (CHAR-44, in review): `Characters::set_part_sheen` and shading model 5, even round the
  normal, under sun, point and spot lights.
- Looks for the parts of an entity's character (CHAR-47, in review): `CharacterParts`.
- **Missing:** the hero subsurface blur, dual-quaternion skinning, occlusion culling and LOD,
  skipping unseen skinning, `CharacterLodChain`, variant hair and face presets (CHAR-34), crowd atlases in the cook (CHAR-27), hair, the `r.char.*`
  settings other than the debug view, the `char.*` surface. Settings: 16 keys, 10 live
  (`r.char.lod_distances_m`, `r.char.hero_cap`, `r.char.near_cap`, `r.char.lod2_cap`, `r.char.crowd_fade_pct`,
  `r.char.lod2_cap_margin_pct`, `r.char.crowd_switch_frames`, `r.char.blob_shadows`,
  `r.char.blob_shadow_distance_m`, `r.char.crowd_cast_shadows`): `r.char.debug_view` is read, but it is a
  `Session` setting, and those are not live until they arrive with Play.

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
| P5 | L | CHAR-05, ANIM-11 | review |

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
  exports, `src/features.rs` (`WorldFeatures::crowds`), `Cargo.toml` (one `[[test]] name =
  "crowd_frames"`, `required-features = ["world"]`, and the optional `euc_physics` dependency under
  `world`: the ruling's "Follow-up ruling: TickAlpha in euc_client"). Nothing else.
- Tests:
  - new: `euc_char_render/tests/crowds.rs`, `euc_char_render/tests/bench_crowd.rs`,
    `euc_client/tests/crowd_frames.rs`, the unit tests in `anim_texture.rs`;
  - additions: `euc_char_render/tests/ecs.rs`.

  No existing assertion changes.
- Settings: one help-text sentence on `r.char.debug_view` (R12).
- Docs as Step 9 lists.

No new crate, third-party dependency, golden or baseline, and no new crate edge but `euc_client`
to `euc_physics`, already linked under `world`. `euc_animation`,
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
  - no `Cargo.toml` `[dependencies]` changed except `euc_client`'s `euc_physics` (the follow-up
    ruling);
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

**Built (review).** Provisional on: ANIM-11 (`review`). `AnimTexture` and `.manimtex` v1
(`anim_texture.rs`), `Crowds` with atlases, crowd meshes, clip spheres, members and the
`char.crowd` pass (`crowd.rs`: `CROWD_SKIN_WGSL`, `vs_crowd`, culling and batching in `prepare`,
eight words a member), `CrowdCharacter` and `CrowdFrame` with the extract, member sync and
`Without<CrowdFrame>` on the character query, the `batch` debug view, `CrowdStats` and four
counters; in `euc_client`, `bake_crowd_atlas`, `install_crowd_frames` (`client.crowd_frames`) and
`WorldFeatures::crowds`. Differences from the text above, each recorded in the PR:
- `vs_crowd` takes a vertex's weights over their sum (and leaves a vertex with none as it is), as
  geometry's skinning takes a character's, so a body and its character twin agree on a mesh whose
  weights do not sum to one; the renderer's `skin_point` does not. Without it the twin missed by
  3 % of pixels on the test bar.
- The twin snaps a phase within four `f32` steps of a frame to that frame (`frame_pick`, and the
  shader's `crowd_pick`), so `sample_rows` at `f / frames` is frame `f` bit for bit.
- The crowd counters are reported once an animation texture has been added, so a feature with no
  crowd reports the four counters it did before and no existing assertion changes.
- `CharacterFeature::crowd_timings` (new) gives the `char.crowd` timings `bench_crowd_p5` reads, and
  `Crowds::clip(mesh, key)` (new) finds a key in a mesh's atlas for the ECS sync.
- `euc_client` gains the optional `euc_physics` dependency (follow-up ruling).
Measured: compute twin 2.4e-7 at worst; image twin 0 % coverage difference and 2/255; bake between
frames 19.3 mm worst on the biped fixture (bound 25 mm); `the_crowd_draws_headless` about 110 to
140 ms of `char.crowd` for 200 bodies at 320 × 180 on lavapipe. Person check for VER-20:
`bench_crowd_p5` on a GPU with timestamps, against the LOD2 bone-texture row (≤ 0.20 ms, hard limit
0.40 ms); on lavapipe it records nothing.

### CHAR-08 Impostors for far characters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-07, GEOM-05, GEOM-16 | review |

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

**Built.** Provisional on: CHAR-07 (`review`), and through it ANIM-11 (`review`). `Crowds` gained
`use_impostors`, `set_impostor`, `impostor`, `set_tier`, `tier`, `form`, `impostor_stats` and
`impostor_members` (an extra, for tests and tools); `crowd_posed_mesh` poses a crowd mesh on the CPU
twin for the bake; `CrowdForm`, `CrowdImpostorStats` and `CROWD_IMPOSTOR_SCOPE` are exported. The
form is decided in `update_scene`, after the ECS sync, from the main view and the frustums the last
`prepare` kept, so a form change shows one frame later; one group per crowd mesh with an impostor is
written in scope `CROWD_IMPOSTOR_SCOPE` with shadows off. `r.char.lod2_cap` is live (default 400,
0 to 2000); the counters `crowd_impostors`, `crowd_over_cap` and `crowd_no_impostor` appear once a
table is set. Tests: `tests/crowd_impostors.rs` (seven, on lavapipe) and
`ecs_crowd_members_take_impostor_form_past_the_distance` in `tests/ecs.rs`. Measured on lavapipe:
the impostor against its body from three headings, IoU 0.938 to 0.960 (gate 0.90) and mean colour
difference 0.33/255 (gate 12/255); a P5 street of 1,000 members with cap 200 splits 200 bodies and
800 impostors (125 of them over the cap), about 200 ms a frame at 640 × 360 on lavapipe. Person
check for VER-23: on a real GPU, a pedestrian's impostor against its body at the 80 m switch in a
viewport, with real crowd content. Recorded for a person, not decided (R14): the cap default (400)
against the spec's P5 number (200), and the distance gap between animation's crowd promotion and
the 80 m impostor column.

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
| P5 | M | CHAR-05, CHAR-36, PHYS-12a | review |

**Goal.** One submesh of a character is drawn where a `ClothSim` put it, with rebuilt normals and right motion
vectors, in every view and shadow map, while the rest of the character skins as before.

**Read first.** `reviews/p5/char11-expansion-ruling.md`, D1 to D13. `euc_physics/src/cloth.rs`.
`euc_geometry/src/skinning.rs`: `prepare`, `build`, `bounds`, `enclosing`. `euc_char_render/src/feature.rs`:
`place_all`, `sync_ecs`, `prepare`. `euc_physics/src/tick_interp.rs`, module docs. Module specs: "Cloth
deformation" in geometry, Goals item 12 in character rendering.

**Change.** New `euc_char_render/src/cloth.rs`, `tests/cloth.rs`, `tests/cloth_alloc.rs`. Edited: `lib.rs`,
`feature.rs` (D13), the crate's `Cargo.toml` (`euc_memory` as a dev-dependency), `Cargo.lock`, and
`euc_geometry/src/skinning.rs`. Docs: both module specs (the sketch per D7, Implementation status), both rows
in `progress.md`, this section and the three outlines below. Not `layers.ron`, `casters.rs`, `lod.rs` or any shader.

**API.**

```rust
// euc_geometry
impl Skinning {
    /// In the next prepared frame, vertices `first..` of `instance` are these, in model space, and the
    /// pass skips them. Refused, and skinned, for a run outside its mesh or a value not finite.
    pub fn set_deformed(&self, instance: InstanceId, first: u32, vertices: &[SkinnedVertex]) -> Result<(), RenderError>;
    /// A model-space sphere `bounds` also holds, until changed.
    pub fn set_extra_bounds(&self, instance: InstanceId, sphere: Option<(Vec3, f32)>);
    /// Whether `prepare` has run for `frame`, when a push would wait for the next.
    pub fn prepared(&self, frame: u64) -> bool;
}
// SkinningStats gains `deformed: u32`, vertices written; `vertices` stays those the pass skins.

// euc_char_render
pub struct ClothPart { /* .. */ }
impl ClothPart {
    pub fn vertices(&self) -> Range<u32>;
    pub fn positions(&self) -> &[Vec3];
    /// Writes `out`. Its old positions become `previous` unless `still`; its old normals stay where the
    /// triangles give none.
    pub fn rebuild(&self, positions: &[Vec3], still: bool, out: &mut [SkinnedVertex]);
}
pub struct ClothPose<'a> { pub position: WorldPos, pub rotation: Quat, pub scale: Vec3, pub rows: &'a [[f32; 12]] }
pub struct CharacterClothDesc {
    pub anchor: u16,
    pub pinned: Vec<u32>, // vertices of the character's mesh, inside the part
    pub cloth: ClothDesc, // its mesh, position, rotation and attachments are filled in
}
pub struct CharacterCloth { /* a component beside `SkinnedCharacter` */ }
impl CharacterCloth {
    pub fn new(part: Arc<ClothPart>, desc: &CharacterClothDesc, pose: &ClothPose<'_>) -> Result<Self, CharacterError>;
    /// Once a tick, after the rigid step, with the entity's `WorldTransform` and the tick's palette.
    pub fn step(&mut self, pose: &ClothPose<'_>, dt: f32, wind: Vec3, colliders: &[ClothCollider]) -> Result<(), CharacterError>;
    pub fn teleport(&mut self, pose: &ClothPose<'_>) -> Result<(), CharacterError>;
    pub fn reset(&mut self, pose: &ClothPose<'_>) -> Result<(), CharacterError>;
    pub fn hold(&mut self); // a tick without a step: the last tick's shape, still
    pub fn sim_mut(&mut self) -> &mut ClothSim;
}
impl Characters {
    pub fn cloth_part(&self, mesh: CharacterMeshId, data: &MeshData, part: u32) -> Result<Arc<ClothPart>, CharacterError>;
    /// Draws `cloth` at `alpha` between its two ticks from now on; `None` skins the part again.
    pub fn set_cloth(&self, id: CharacterId, cloth: Option<(&CharacterCloth, f32)>) -> Result<(), CharacterError>;
    pub fn cloth_stats(&self) -> ClothStats; // drawn, skinned: garments of seen characters, last frame
}
// CharacterError gains `InvalidCloth(String)`.
```

**Steps.**
1. Geometry: staged bytes in one reused buffer, taken by the next `prepare` and dropped by `set_source`,
   `release` and `remove`; the job split; `COPY_DST`; `skinned` true and `build` returning the buffer when only
   deformed vertices exist, with no empty dispatch; the extra sphere.
2. `ClothPart` and `rebuild`. A group whose sum is zero or not finite keeps the normal in `out`, which
   starts as the authored one.
3. `CharacterCloth`. Scale is uniform, finite and positive, or refused. The rest shape is the bind shape
   times that scale and the anchor row's own. `euc_math` has no matrix-to-quaternion; write a private one.
4. `set_cloth` and the per-frame store; then the ECS path: extract copies the blended positions into the
   feature's own reused buffer, reading `TickAlpha`, since the world may be gone by `render`.

**Tests.** GPU tests on lavapipe. No bound comes from a run.
- `rebuilt_normals_are_within_five_degrees`: `y = a sin(kx - φ) cos(kz)`, a 0.05, k 2π, 80 × 80 cells on
  1 m², both diagonal patterns. A face's slopes are divided differences along its legs, so each is within
  `2ak²h` of a vertex's, and any positive mix of its faces' normals is within `θ = 2√2·ak²h` = 4.0°. Assert
  `θ < 5°` and every angle, edges included, at most θ against central differences in `f64`; tangents within
  2θ. Plane: 1e-3°. Cylinder and sphere: the largest angle between a vertex and one of its faces, taken from
  the mesh and itself under 5°. Control: normals from φ = 0 against φ = 1 exceed 5°.
- `seams_share_bits_and_back_layers_do_not_cancel`; `degenerate_triangles_keep_the_last_normal`: no NaN.
- `a_flat_garment_at_rest_is_the_skinned_frame`: coordinates on 2^-10, axis-aligned, bind pose: every
  G-buffer target is bit-identical with and without the garment.
- `a_garment_draws_as_the_mesh_baked_there`: against a second character whose bind positions are the
  garment's: bit-identical G-buffer depth, shadow view and cascade; normal target within one step of its format.
- `characters_without_cloth_are_untouched`: beside a garmented character out of the shared view, their
  frame, `SkinningStats` less the garment's instance, and vertex bits equal a scene without it. The garmented
  character's own vertices outside the run are bit-identical too.
- `a_character_that_is_all_cloth_is_drawn`; `ecs_garments_draw_like_handle_ones`, and a removed one is skinned.
- `pins_stay_on_the_skeleton`: bit-equal to CPU linear skinning on a tick; between ticks within
  `r(1 - cos(θ/2)) + 1e-5` m of the frame's pose, 10° a tick, r 0.3 m.
- `frames_between_ticks_blend_and_follow_the_visual_offset`: α 0, 0.25, 1, none; an offset changes no vertex.
- `motion_is_zero_when_still_first_or_teleported`, unseen last frame or changing LOD, and exact otherwise.
- `cloth_100_km_away_is_bit_identical`: 120 ticks of a walking cape at the origin and at x = 100,000 m, on
  2^-10 m coordinates with `Renderer::set_origin` moved alike: equal vertices and G-buffer.
- `a_cape_past_the_bounds_is_seen_and_cast`: only the cape is in view, then only in a cascade. Every drawn
  vertex is in `Skinning::bounds`. Control: without the extra sphere neither shows it.
- `lods_and_bad_input_fall_back`: a lighter `Near` mesh, `Crowd`, another mesh's garment and a NaN each give the
  skinned frame bit for bit, and `cloth_stats` counts them. Each refusal of D1 and step 3 names its cause.
- `tests/cloth_alloc.rs`, no libtest harness: warm `step`, `set_cloth`, `rebuild` and `set_deformed` make 0
  allocations over 600 rounds. Device uploads are not in the count.

**Settings.** None; `sim_mut` sets the simulation's quality. **Goldens.** None added or moved.

**Done when.** `cargo test -p euc_geometry -p euc_char_render -p euc_client -p euc_env_render`, also
`-p euc_char_render` under `EUC_RHI_WEB_PROFILE=1`, and `cargo run -p xtask -- ci` pass.

**Review.** CHAR-36 and PHYS-12a are on `main`, both at `review`; PHYS-12a's VER-20 timing carries. Real-GPU
run carried to VER-23. Check that a one-frame push cannot outlive a mesh change, and the size of the
`feature.rs` diff. **Spec.** Task slicing step 10, normals and tangents only; the shading model is CHAR-44.

**Built.** `ClothPart`, `ClothPose`, `CharacterClothDesc`, `CharacterCloth`, `ClothStats`,
`Characters::cloth_part`, `set_cloth` and `cloth_stats`, `CharacterError::InvalidCloth`, and
geometry's `Skinning::set_deformed`, `set_extra_bounds`, `prepared` and `SkinningStats::deformed`. No
crate, layer edge, setting, shader, pass or golden was added. Provisional on:
CHAR-36 and PHYS-12a (both merged to `main`, at `review`); PHYS-12a's VER-20 timing carries.
- Measured on lavapipe, each against the bound its test works out: the moving sheet's normals are
  within 0.85° of 4.00° and its tangents within 0.64° of 8.00°, on both diagonals; last tick's normals
  are 17° out, which is the control. The plane is within 0.00002° of 0.001°, the cylinder within 0.001°
  of 1.9° and the sphere within 0.94° of 2.7°. Between ticks a pin is within 1.142 mm of 1.152 mm.
- A garment draws as a mesh baked at its place does: depth, shadow view and cascade bit for bit, and no
  difference in the normal target. A walking cape at 100 km has the origin's bits.
- One garment of 600 vertices allocates nothing over 600 warm rounds.
- A caller may name several vertices of one weld as pinned. One attachment is made, and every vertex at
  that place is drawn where that pin is, so a seam does not open (`a_pinned_seam_stays_closed`).
- A refused `step`, `teleport` or `reset` holds the last tick's shape, so no frame blends the two ticks
  before it again (`a_refused_step_holds_the_last_shape`).
- A `SkinningFeature` that shares the pass must be added after `CharacterFeature`. When it was added
  before, the frame is already prepared, so the garment is skinned and `cloth_stats` counts it
  (`a_shared_pass_prepared_first_skins_the_garment`).
- Normals weigh faces by area exactly (`a_normal_weighs_its_faces_by_area`), and a snap of an entity
  gives its `CharacterCloth` no motion (`an_ecs_garment_that_snaps_has_no_motion`).
- A crowd member (CHAR-07) has no garment: extraction passes over an entity with a `CrowdFrame`. Demoted
  and promoted again, a character is drawn with its garment from that frame, vertex for vertex as a new
  character given the same cloth, with no motion of its own and right counters
  (`a_demoted_character_gets_its_garment_back`). A cloth not stepped in between is first carried there
  with `teleport`.
- `cloth.rs` is a child module of `feature.rs`, so it reads the feature's state without wider
  visibility; the hooks in `feature.rs` are 12 lines.
- Ran, on lavapipe, on `main` with CHAR-07, CHAR-36 and PHYS-12a: `cargo test` for `euc_geometry`,
  `euc_char_render`, `euc_client` and `euc_env_render`; the cloth, crowd, ECS and LOD tests of
  `euc_char_render` under `EUC_RHI_WEB_PROFILE=1`; clippy on these four; and xtask's `check-plan`,
  `check-settings`, `check-deps`, `check-server`, `budgets-sync --check` and `check-code-pins`, all passing.
- Not run: the full `cargo run -p xtask -- ci`, and any real GPU.

**Still open:**
- Hard edges inside a garment are drawn smooth, since the authored edge is not kept.
- A tight fold shades in steps as wide as the mesh's cells: normals are per vertex.
- `Skinning::bounds` is one sphere around body and garment, so a cape blown far out makes a
  character's sphere large and its culling loose. `classify` measures its distance to that sphere's
  centre, so the garment also shifts that distance and can change the character's level of detail.
- The look of a garment in motion is checked in CHAR-41, and a real-GPU run is VER-23's.
- The shading model is CHAR-44; the part that follows the thread is CHAR-49.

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
| P5 | M | CHAR-16, MAT-08, CHAR-39, CHAR-40 | todo |

**Scope (as outlined).** Filed by the CHAR-16 done ruling (`reviews/done-sweep/batch27-ruling-A.md` P11). CHAR-16 holds a character's
normal map on the character (`set_normal_map`), since `euc_char_render` has no edge to
`euc_materials`. Once the GPU scene's materials have texture slots (or bindless textures land),
characters and the renderer's own skinned bin read the material's normal map, and
`set_normal_map` becomes a shim. The unpacking and frame already match materials', so the switch
is invisible in the image. The part coverage CHAR-20 holds on the character
(`set_part_coverage`: the alpha-cut texture and cutoff) is read from the material too, so
`set_part_coverage` becomes a shim (added by the CHAR-20 done ruling, `reviews/done-sweep/batch31-ruling.md` F2). `Characters::set_part_maps` (CHAR-39) and `Crowds::set_part_maps` (CHAR-40) become shims, the maps read from the part's (and each outfit's) material (`reviews/p5/char23-colour-ruling.md` R3). The crowd's part coverage (CHAR-35: `Crowds::set_part_coverage`, held per crowd mesh part) is read from each outfit's part material too, which also gives a coverage per outfit (`reviews/p5/char35-expansion-ruling.md` R15).

The material's base colour, metallic-roughness and emissive textures are read the same way (added by
KERN-53, found while writing [the 3D characters guide](../../../guide/characters-3d.md)); until then a game
gives them to each part with CHAR-39's `Characters::set_part_maps` and CHAR-40's `Crowds::set_part_maps`.

**Tests.** `character_normal_mapped.png` holds with the map read from the material, and `character_parts.png` holds with the coverage read from the material. `character_color_mapped.png` holds with the maps read from the material. A skinned glTF mesh with a base colour texture draws the texture's colours.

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

### CHAR-44 Cloth sheen shading model

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-02, CHAR-20 | review |

**Goal.** Wool, felt, velvet and brushed cotton show the soft pale edge that fuzz gives them, on any part of
a character and in any material graph, and never send back more light than arrives.

**Read first.** `reviews/p5/char41-44-ruling.md`, D9 to D14. `euc_renderer/src/shading_model.rs`, module
docs. `euc_char_render/src/teeth.rs` (the pattern), `feature.rs`: `fs_character`, `draw_wgsl`,
`set_part_maps` and the draw words in `prepare`. `euc_materials/src/leaf.rs`. `euc_lighting/src/shaders.rs`:
`BRDF_WGSL`, `shading_models_wgsl`. `euc_char_render/tests/eyes_teeth.rs`.

**Change.** New `euc_char_render/src/sheen.rs`, `tests/sheen.rs`. Edited: `euc_char_render`'s `lib.rs` and
`feature.rs`; `euc_engine_mcp/src/lib.rs` (step 5); one test in `euc_client`. Docs: the module spec's
Implementation status and the id line in Interface requests, `progress.md`, this section. No other shader,
no `layers.ron`, no `euc_lighting` or `euc_materials` source.

**API.**

```rust
/// The cloth model's id. Characters hold 1 to 3 and `euc_materials`' leaves 4.
pub const CLOTH_MODEL_ID: u8 = 5;
pub const CLOTH_PARAM_BITS: u8 = 7;
pub const CLOTH_WGSL: &str;
pub fn cloth_shading_model() -> ShadingModelDesc; // also in `shading_models()`

/// The fuzz on a fabric, seen as a pale edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClothSheen {
    /// 0 none to 1 the most; velvet about 1, wool 0.5, smooth cotton 0.1.
    pub amount: f32,
    /// 0.5 a narrow edge to 0.8 a wide bloom. Clamped to that range.
    pub roughness: f32,
}
impl ClothSheen {
    pub fn is_valid(&self) -> bool; // both finite, amount in 0..=1
    /// 1 to 127. 0 is kept for a material graph, which can only write 0, and means 0.7.
    pub fn param(&self) -> u32;
}

impl Characters {
    /// Gives part `part` (0 is the character's own) a fabric's sheen: it draws as cloth, which is
    /// never metal. `None`, or an amount of 0, goes back to the standard model. A part 0 with a
    /// skin, eye or teeth profile keeps that. A translucent part has no sheen.
    pub fn set_part_sheen(&self, id: CharacterId, part: u32, sheen: Option<ClothSheen>) -> Result<(), CharacterError>;
    pub fn part_sheen(&self, id: CharacterId, part: u32) -> Option<ClothSheen>;
}
// CharacterError gains `InvalidSheen`.
```

The model (`uses_metallic_slot: true`, `lit_from_behind: false`, no resources):

```wgsl
const CLOTH_PI: f32 = 3.14159265;

fn cloth_roughness(param: u32) -> f32 {
    let p = param & 127u;
    return select(0.5 + f32(p - 1u) / 420.0, 0.7, p == 0u);
}

// At least the share of light the lobe below sends towards a view at cosine c, and below 1.
fn cloth_albedo(c: f32, r: f32) -> f32 {
    let x = 1.0 - c;
    let t = 2.0 * r - 1.0;
    let k0 = 0.036 + t * (0.148 - 0.035 * t);
    let k1 = 0.878 + t * (-0.251 + 0.191 * t);
    let k2 = -1.843 + t * (1.490 - 1.326 * t);
    let k3 = 1.871 + t * (-1.961 + 1.484 * t);
    return k0 + x * (k1 + x * (k2 + x * k3));
}

fn cloth_direct(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, roughness: f32, slot: f32, param: u32) -> vec3<f32> {
    let nl = max(dot(n, l), 0.0);
    if (nl <= 0.0) {
        return vec3<f32>(0.0);
    }
    let nv = clamp(abs(dot(n, v)), 1e-4, 1.0);
    let r = cloth_roughness(param);
    let amount = clamp(slot, 0.0, 1.0);
    let nh = clamp(dot(n, normalize(v + l)), 0.0, 1.0);
    let inv = 1.0 / (r * r);
    let d = (2.0 + inv) * pow(max(1.0 - nh * nh, 1e-7), 0.5 * inv) / (2.0 * CLOTH_PI);
    let vis = 1.0 / (4.0 * (nl + nv - nl * nv));
    let tint = vec3<f32>(0.5) + 0.5 * clamp(base, vec3<f32>(0.0), vec3<f32>(1.0));
    let most = amount * max(tint.x, max(tint.y, tint.z));
    let keep = 1.0 - most * max(cloth_albedo(nv, r), cloth_albedo(min(nl, 1.0), r));
    return brdf_cos(n, v, l, base, roughness, 0.0) * keep + tint * (amount * d * vis * nl);
}
```

Why it holds: `cloth_albedo` is at least the lobe's own share `E` and below 1. So for a view the total is at
most `(1 - x)A + x`, where `A` is the standard model's share and `x` is at most 1, which is never more than
the larger of `A` and 1. Below a roughness of 0.5 this lobe returns over 1 at grazing angles by itself,
which is why the range stops there.

**Steps.**
1. `sheen.rs`: the constants, WGSL, description, profile, and a private CPU twin for tests if it is easier
   there.
2. `State::sheen: BTreeMap<(u32, u32), ClothSheen>`, beside `part_maps` and dropped with it. `prepare`
   writes, for a part with a sheen above 0 and no other model, the word `model_word(CLOTH_MODEL_ID, param)`
   and the amount's bits in the draw's first eye word, which only eyes use. `DRAW_WORDS` stays 9.
3. `fs_character` gains one branch, `id == CLOTH_MODEL_ID`, that writes `normal_material.w` from that word,
   after the part maps, so a metal map cannot reach it.
4. LOD submeshes: the sheen is looked up by the own part `k`, as maps and coverage are.
5. `euc_engine_mcp` gives `MaterialSurface` every model the client registers: `shading_models()` and
   `LEAF_MODEL_ID`. Today it gives skin alone, under a comment that says otherwise.
6. A material graph needs no code. One with `shading_model` 5 writes its `metallic` output into the slot, so
   that output is the sheen's amount, and parameter 0, a roughness of 0.7. Say so in `sheen.rs`'s docs.

**Tests.** `tests/sheen.rs`. Quadrature is a midpoint rule of 800 × 400 over the hemisphere, written in the
test.
- `the_albedo_bound_covers_the_lobe`: for nine roughnesses from 0.5 to 1 and 45 cosines from 1e-4 to 1,
  `cloth_albedo` is at least the quadrature of the lobe, at most 0.07 more, and below 1. The Decision
  Maker's own quadrature put it 0.0047 to 0.0643 above, at most 0.942. Control: at a roughness of 0.35 the
  lobe alone passes 1.
- `cloth_returns_no_more_than_arrives` (the white furnace): for bases 0, 0.5 and 1, surface roughness 0.3,
  0.6 and 1, five sheen roughnesses and twelve views, each channel is at most `max(1, standard) + 1e-3`.
  Control: with `keep` as 1, a white base at amount 1 passes `standard + 0.5` at a cosine of 0.05.
- `swapping_view_and_light_changes_nothing`: the model over `n·l`, both ways round, within 1e-5 relative.
- `a_lit_garment_matches_the_twin`: a sphere under one sun, against a CPU twin read from the captured
  G-buffer, by `eyes_teeth.rs`'s bound. The slot holds the amount and the word the parameter.
- `the_edge_is_pale`: on a black base at roughness 0.5 with light and view together, the twin's sheen at 75°
  from the normal is over 8 times that at 30° (the formula gives 9.07), and it is 0 head on within 1e-6.
- `parts_without_sheen_do_not_change`: a two-part character: with a sheen on part 1, part 0's pixels are
  bit-identical; with the sheen removed, every target is. Registering the model leaves skin, eye and teeth
  frames identical.
- `skin_wins_on_the_first_part`, `a_metal_map_does_not_reach_the_slot`, `a_lod_keeps_the_parts_sheen`,
  `bad_sheens_and_parts_are_refused`.
- In `euc_client`: `a_material_graph_draws_as_cloth`: model 5 in a graph with `metallic` 0.6 gives the word
  (5, 0) and the slot 0.6. The existing `every_registered_model_layout_fits` covers the id.

**Settings.** None. **Goldens.** None added. Any golden that moves is a fault: no existing content uses id
5.

**Done when.** `cargo test -p euc_char_render -p euc_lighting -p euc_client -p euc_engine_mcp`, also `-p
euc_char_render` under `EUC_RHI_WEB_PROFILE=1`, and the merge check pass.

**Review.** The reviewer runs its own quadrature of the shader text, not the test's. An agent who did not
write it opens one picture of black, red and white spheres at amounts 0, 0.5 and 1 and says whether it reads
as fabric and not as plastic or frost. The provisional id 5 is checked against `main` at merge.

**Still open.** The sheen is the same all round the normal; satin and brushed cloth, whose shine follows the
thread, are CHAR-49. Area lights, the sky and bounced light shade the fabric as plain dielectric (CHAR-50).
A graph cannot choose its sheen's roughness. Crowd bodies have none.

**Built.** As planned, in `euc_char_render`'s `sheen` module, with the CPU twin in `tests/sheen.rs`. One line
of the WGSL differs in spelling: `cloth_roughness` turns the parameter into a float before it takes 1 away, so
that 0 does not wrap. `euc_client`'s test is in `tests/look.rs`, and `euc_engine_mcp` has one that lists the ids
its material tools know. `EUC_SHEEN_SHOTS=<dir>` makes `tests/sheen.rs` write the pictures for the look check,
at sheen roughnesses 0.5, 0.7 and 0.8.
The range first ran to 1; the Decision Maker's look check (`reviews/p5/char44-review.md`) cut it to 0.8, since
above that the dark middle of black and red fabric becomes a small spot. The energy tests still cover 0.5 to 1.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), Goals item 12, the
shading model only; its word "anisotropic" is not met by this WP.

### CHAR-25 Crowd shadows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-07, CHAR-08, CHAR-21 | review |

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

**Built.** Provisional on: CHAR-07 and CHAR-08 (`review`), and through CHAR-07 ANIM-11
(`review`). As the API above: `CrowdDesc::cast_shadow`, `CrowdCharacter::cast_shadow`,
`Crowds::set_cast_shadow`, `cast_shadow` and `shadow_stats`, `CrowdShadowStats`,
`CROWD_SHADOW_PASS` and `CROWD_GROUP_NO_SHADOW`, all exported. Shadow view lists follow the
G-buffer list in `char.crowd_words`; the hook's crowd part (`casters::crowd_runs`) packs each
map's entries into lighting's data buffer and is drawn with `char.crowd_map_depth`. Tests:
`tests/crowd_shadows.rs` (seven, on lavapipe), the unit test
`crowd_casters_are_culled_per_map_and_packed_after_padding`, and R8's one statement in
`impostor_groups_cast_no_shadow_and_go_on_destroy`; no other test changed. Two spellings differ
from the WP, not the meaning: geometry's counters add up over frames, so the impostor test
compares `impostor.shadow_drawn` before and after a frame instead of against 0; and the group key
is checked through `set_range`, which only a group that exists accepts. Measured on lavapipe: a
body against its character twin, coverage IoU 1.0 and depth difference 0 in a shadow view (1,861
texels) and in a sun cascade (779 texels); an impostor's shadow against its body's, IoU 0.995; a
body above the camera's frustum casts 712 cascade texels in its first frame; a pedestrian
promoted and demoted every three frames over 18 frames keeps 1.0 of its character form's cascade
coverage on every frame; on a 1,000-member street with cap 200 the forms, `impostor_stats`,
`CrowdStats` and `batches()` are equal with and without shadows, 200 bodies cast and 178 are in
the shadow view, about 79 ms a frame with shadows against 73 ms without at 640 × 360 on
lavapipe. Person check for VER-23: on a real GPU, a street of crowd bodies and impostors under a
low sun, with real crowd content: shadows hold through the 80 m switch and through a demotion,
and the cascade cost of 200 casting bodies against the 1.5 ms character row. Recorded for a
person, not decided (R12): bodies out of view that cast are not counted against
`r.char.lod2_cap`; in `euc_client` games crowd impostors cast in the renderer's shadow views but
not in lighting's maps until CHAR-30.

### CHAR-26 Crowd appearance from the agent seed

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-07, CHAR-08, CHAR-28 | review |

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

**Built.** Provisional on: CHAR-07, CHAR-08, CHAR-25 and CHAR-28 (`review`), and through CHAR-07
ANIM-11 (`review`); it sits on CHAR-29's code. As the Change list says:
- `euc_char_render`: `src/appearance.rs` (`CrowdVariantTable` with `from_ron`, `to_ron` and
  `validate`, `appearance_variant`, `APPEARANCE_SALT`); in `crowd.rs` `CrowdVariantsId`,
  `CrowdLook`, `CROWD_GROUP_VARIANT_SHIFT`, `CrowdDesc::seed`, `Crowds::add_variants`,
  `set_variants`, `variants`, `look`, `set_seed`, `seed`, `variant` and `impostor_group`, looks
  applied at once by scene writes, and `decide` collecting every impostor group by key (the
  mesh's `grouped` is now the set of keys written last frame) with variant groups tinted with
  the row's colour; `CrowdCharacter::seed`; the character extract's eighth element
  (`Option<&CrowdCharacter>`) and `sync_ecs` applying the look on spawn and on change; the two
  debug view restores; `serde` and `ron` from the workspace.
- `euc_geometry`: `Impostors::set_tint` and `tint`, the tint in the CPU path's records (64
  bytes), the pool's segments (48 bytes) and `ImpOut`, multiplied into `fs_impostor`'s albedo.
- Tests: unit tests in `appearance.rs` (2), `crowd.rs` and `feature.rs`;
  `tests/crowd_variants.rs` (6 GPU tests); geometry's
  `a_group_tint_multiplies_its_albedo_and_nothing_else`. One existing test changed only to
  compile: geometry's unit test `segment_flags_follow_the_cpu_rules` builds a `Group` literal,
  which gained `tint: [1.0; 3]`; its assertions are unchanged.

Measured on lavapipe:
- the pinned picks: `appearance_variant(k, 64)` for k in 0..8 are 44, 31, 28, 41, 14, 21, 63
  and 27, and `appearance_variant(u64::MAX, 256)` is 244;
- each form against its look's colour: the character (2890 pixels), the body (742), the band's
  body (146) and impostor (138) pixels and the impostor (177 pixels) are all within 0.4/255,
  mean 0.41/255;
- a group tint of (0.5, 0.25, 1.0) scales the slab's mean linear albedo from 0.7991 to 0.3968,
  0.1981 and 0.7991 on both the CPU and the pool path; white is bit-identical;
- 10,000 seeds through crowd, character and crowd form: 30,000 forms checked, 0 mismatches, in
  1.3 s;
- the 60 s walk: 28 promotions, 27 demotions; pedestrian-frames as characters 1041, bodies
  5059, fading 506, impostors 12594 (89 over the cap); 1,037,165 character and 904,140 body
  pixels checked; 0 identity pops, in 20.5 s.

Readings, recorded for a person:
- The walk runs with `r.char.lod2_cap` at 8, not 12: at 12 no member in view was ever over the
  cap on this walk, so the "some of them over the cap" count could not be met. Nothing else in
  the walk changed.
- The 10k test uses the bent tube, not CHAR-07's bar, as character and crowd mesh.
- The walk's pixel attribution matches each `InstanceIds` pixel to the nearest live slot's id
  colour (the renderer's `hash_color`) within 3/255; an unmatched pixel counts as a pop.

Still open:
- Person check: on a real GPU with real crowd content (one archetype, 64 variants, an impostor
  baked white), the crowd reads as varied, a pedestrian promoted near the camera keeps its
  clothes, and an impostor's colour matches its body's at the switch and through the band.
  CHAR-07's, CHAR-08's, CHAR-25's, CHAR-28's and CHAR-29's person checks carry forward.
- Person check: geometry's impostor pipelines changed (the G-buffer and shadow vertex stages,
  the CPU and pool fetches, the cull's segment struct), so impostor PSOs need a one-time
  re-cook, as CHAR-20's did.
- Recorded, not decided (R15): the pick and its pinned values are a format; the record growth
  for every impostor user; impostors show the bake's roughness and metallic; bake white, and
  unseeded members on a mesh with a table show white impostors; the look owns a member's tint;
  tints are in 0..=1; up to 17 groups a variant a mesh; hair and face presets wait for CHAR-34.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds;
CHAR-D4; Data formats; Testing; Performance budgets).

### CHAR-27 Crowd atlases in the cook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-07 | todo |

**Scope.** Filed by `reviews/p5/next-wp-after-wpart15-ruling.md` (R2). A cook step that reads a
skeleton and its `.mclip` files and writes the `.manimtex` that `euc_client::bake_crowd_atlas` makes
at load, byte for byte, packaged so a game ships atlases instead of baking at start. The resident
total is reported under `MemTag::Character` against "Animation textures resident" (≤ 32 MB, 48 MB).
The crate is chosen when this is expanded: the asset pipeline is L1 and cannot link
`euc_animation`. Gate: two cooks give the same bytes, and a cooked atlas draws the same pixels as
the baked one. And the crowd mesh's impostor: geometry's impostor step over the mesh posed by `crowd_posed_mesh` (CHAR-08) at a clip and phase the cook names (baked white for a mesh with a variant table, CHAR-26).

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Data formats;
Performance budgets).

### CHAR-28 Crowd body and impostor cross-fade

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | CHAR-08, CHAR-25 | review |

**Goal.** A crowd member no longer switches between its body and its impostor in one frame:
- **The band.** An Active or Reduced member past the impostor distance is drawn as both forms
  over a band `r.char.crowd_fade_pct` of that distance wide. The renderer's screen door splits
  each pixel between them in sixteenths, as geometry's instances do (GEOM-25), so each form keeps
  exactly the pixels the other drops. In the band the member casts as its body, whole; past it,
  as its impostor.
- **The margin.** A body keeps its place under `r.char.lod2_cap` until a member
  `r.char.lod2_cap_margin_pct` nearer than it needs one, so members at nearly equal distance do
  not trade forms.

The table, its distances and the cap are unchanged. Ruling:
`reviews/p5/char28-expansion-ruling.md` (R1 to R16).

**Read first.** The ruling. Module spec: Implementation status (CHAR-08, CHAR-25, CHAR-29); LOD
selection; Crowds; Invariants; Known traps; Human review required. In this build spec: CHAR-08,
CHAR-25 and CHAR-29, with their `Built` paragraphs. GEOM-24 to GEOM-26 in the geometry build
spec. Code:
- `euc_char_render`:
  - `src/crowd.rs`: `CrowdForm`, `CrowdImpostorStats`, `MeshEntry::grouped`, `Member`,
    `CrowdState`, `Verdict`, `group_key`, `prepare`, `entry_words`, `push_entry`,
    `remove_groups`, `remove_mesh_groups`, `decide`, `VS_CROWD_WGSL`;
  - `src/feature.rs`: `DRAW_WGSL` (`vs_deformed`, `fs_character`), `KEYS`, `update_scene`,
    `apply_setting`, `counters` (CHAR-25's latch);
  - `src/lod.rs`: `classify`, `distances_m`;
  - `tests/crowd_impostors.rs` (`rig`, `Rig::set`, `capture`, `covered`,
    `a_member_is_a_body_or_an_impostor_never_both`) and `tests/crowd_shadows.rs`
    (`shadow_depth`, `crowd_counter_names`);
- `euc_geometry`: `band_share`, `Impostors::set_group`, `set_range` and `set_opacity`,
  `ImpostorRange`, and in `src/impostor.rs` the WGSL `door`, `faded_out`, `fs_impostor` and
  `fs_impostor_shadow`;
- `euc_renderer::shaders`: `DRAW_FADE`, `draw_entry`, `draw_slot`, `draw_fade`, `screen_door`,
  `mesh_faded_out`, `finish`, `fs_gbuffer`.

**Change.**
- `euc_char_render`:
  - `src/crowd.rs`:
    - each member's share and `placed`;
    - in `decide`, the shares (R3), the cap key (R7), fading under the cap (R6), the fading groups
      (R4) and `held`;
    - `prepare`'s body test (R5) and `entry_words`' share;
    - `grouped` over 17 groups;
    - `draw_slot` in `vs_crowd` and `vs_crowd_depth`;
    - the API below, `cap_key`, the default constants, and the module doc;
    - two unit tests.
  - `src/feature.rs`:
    - the `fs_character` discard;
    - the two keys in `KEYS` and `apply_setting`;
    - the counters and their latch;
    - the module doc's sentence on crowd fades.
  - `src/lib.rs`: the exports, and the crate doc's list of what is built.
- Tests: new `euc_char_render/tests/crowd_fade.rs`; R11's two statements in
  `a_member_is_a_body_or_an_impostor_never_both`. No other test changes.
- Settings: the two rows of R12, `live: true`.
- Docs, as Step 7 lists.

No `Cargo.toml`, crate, third-party dependency, golden, baseline or budget row changes.
`euc_geometry`, `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_animation` and `euc_client` are
not changed.

**API.**

```rust
// euc_char_render::crowd
/// Shift of the impostor's share (1..=15, sixteenths) in the key of a crowd mesh's group of
/// members fading in their cross-fade band (CHAR-28). Such groups never cast.
pub const CROWD_GROUP_FADE_SHIFT: u32 = 33;
/// The cross-fade band and the cap margin at the last decision (CHAR-28).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdBandStats {
    /// Members drawn as both forms, in their band.
    pub fading: u32,
    /// Bodies the margin kept under `r.char.lod2_cap` over a nearer newcomer.
    pub held: u32,
}
impl Crowds {
    /// The impostor's share, in sixteenths, of a member drawn as both forms at the last
    /// decision; 0 when it is drawn as one.
    pub fn band_share(&self, id: CrowdId) -> Option<u32>;
    pub fn band_stats(&self) -> CrowdBandStats;
}
```

If a name or signature must differ to fit the code, change the spelling, not the meaning, and
say so in the PR.

**Steps.**
1. **The settings and the pure parts** (R3, R7, R12): the keys, the constants, `cap_key`, and
   the share helper (`band_share(d - D, D * pct / 100.0, slot)`). Then the unit tests, and
   `cargo test -p euc_char_render`. Every existing test must pass unchanged at this step.
2. **The band** (R3 to R6): shares in `decide`, fading groups, `prepare` and the words, the
   shader lines. Then R11's two statements, and `a_member_walking_through_the_band_keeps_its_
   pixels` and `the_band_loses_at_most_a_share_a_frame`.
3. **Shadows and the cap** (R6, R8): the body test in the shadow lists and `map_members`, and
   fading under the cap. Then `a_fading_member_casts_its_body_and_takes_a_cap_place`.
4. **The margin** (R7): `placed`, the key, `held`. Then
   `ten_members_at_the_cap_change_form_at_most_once`, the gate.
5. **Counters** (R10). Then the counter part of the shadow test.
6. **Checks**: every command under Done when, the web profile run included.
7. **Docs** (R15):
   - **Module spec.**
     - A new Implementation status paragraph, "Done (crowd cross-fade and cap margin, CHAR-28,
       in review)", in the terms above, with the measured numbers. It records the items of
       ruling R14 for a person, and is provisional on CHAR-07, CHAR-08 and CHAR-25 (and
       ANIM-11).
     - In the CHAR-08 paragraph, after "stay bodies", add: "(with a cross-fade band past the
       impostor distance and a margin at the cap since CHAR-28, below)".
     - "Still to do":
       - "a cross-fade and a cap margin at the crowd impostor switch (CHAR-28)" becomes "a fade
         at the crowd cap switch and at a tier change (CHAR-31)";
       - the list of read `r.char.*` settings gains `r.char.crowd_fade_pct` and
         `r.char.lod2_cap_margin_pct`.
     - "LOD selection", after the P5 budgets paragraph, one paragraph: "Crowd bodies and their
       impostors (CHAR-28): an Active or Reduced crowd member past the impostor distance is drawn
       as both forms over a band `r.char.crowd_fade_pct` of that distance wide, split pixel by
       pixel by the renderer's screen door as geometry's instances are, and casts as its body
       until it leaves the band. A body keeps its place under `r.char.lod2_cap` until a member
       `r.char.lod2_cap_margin_pct` nearer needs it. Neither changes the table."

     Do not edit the LOD table, the Data formats CVars line, "Risks and open questions", Design
     decisions, Human review required or the Definition of done boxes.
   - **Build spec.**
     - This WP's Status and its `Built` paragraph.
     - "Where the code stands":
       - a bullet;
       - "Settings: 9 keys, 3 live (…)" becomes "Settings: 11 keys, 5 live
         (`r.char.lod_distances_m`, `r.char.hero_cap`, `r.char.lod2_cap`,
         `r.char.crowd_fade_pct`, `r.char.lod2_cap_margin_pct`)".
     - The Level now row gains "crowd cross-fade (CHAR-28)".
     - CHAR-31 appended after CHAR-30.
   - **`progress.md` and `docs/what-to-use.md`**, as the ruling's list says.

**Tests.** Generated neutral data only: `crowd_impostors.rs`'s bent tube, atlas, bake and rig
(copied into the new file, with `crowd_shadows.rs`'s `shadow_depth` and `crowd_counter_names`),
grey materials, no names from any game. GPU tests return early with no adapter. Views are 60°
(the reference field of view), so screen-size distances are distances to the tube's sphere
centre. Unless a test says otherwise, `r.char.lod_distances_m` is set to "1, 2, 6". That puts
the impostor column at 6 m, and the default band at 6 to 6.6 m, where a 2 m tube in a 256 × 256
view is about 70 rows tall.

Coverage comes from captures:
- an `Albedo` capture's pixels that differ from the empty scene's;
- a body's pixels are those of the `InstanceIds` capture that differ from the empty scene's.
  The G-buffer holds `slot + 1` for a body and 0 for an impostor, as for nothing.

Twins:
- B, the body: a rig whose member is `Player`, so it is a body at any distance;
- I, the impostor: a rig whose member is `Minimal`, so it is an impostor at any distance;
- F, the fading member: an `Active` member.

All three have the same transform, clip, frozen phase and heading.

`euc_char_render` (unit, `src/crowd.rs`):
- `cap_keys_favour_incumbents_by_the_margin`:
  - with 10%, an incumbent at 50 m keys at 45 m: a newcomer at 44.9 m sorts before it, one at
    45.1 m after it;
  - with 0%, the key is the distance;
  - a NaN distance sorts after every finite one under `total_cmp`.
- `crowd_band_shares_follow_geometry`, for D = 80 and 10%:
  - 0 at 79.9 m;
  - 1 at 80 m;
  - 8 at 84 m;
  - 15 at 87.9 m;
  - 0 at 88 m;
  - 0 for every distance at 0%, and with D at 0;
  - 0 for a slot above `DRAW_FADE_MAX_SLOT`.

`euc_char_render/tests/crowd_fade.rs` (GPU):
- `a_member_walking_through_the_band_keeps_its_pixels`: F, B and I walk from 5.6 m to 7.0 m and
  back, 0.02 m a frame, in lockstep (140 frames). On every frame:
  - **No hole.** Every pixel both B and I cover is covered in F.
  - **Nothing extra.** Every pixel covered in F is covered by B or I.
  - **The form and the share.**
    - `form` is `Body` and `band_share` 0 before 6 m;
    - `form` is `Impostor` from 6 m;
    - `band_share` equals `euc_geometry::band_share(d - 6.0, 0.6, slot)` at the member's
      distance;
    - the share never changes by more than 1 between frames;
    - `form` changes exactly twice.
  - **The split.** Where B and I both cover at least 500 pixels, the share of them F draws as its
    body is within 0.08 of `(16 - s) / 16`, with s the share. It is 1 for a `Body` frame, and 0
    for an `Impostor` frame past the band.
  - On frames with a share, `band_stats().fading` is 1, `impostor_members` holds the member,
    and its body is in the batch.
  - The PR prints the B ∩ I, B \ I and I \ B pixel counts at 6.3 m.
- `the_band_loses_at_most_a_share_a_frame` (**the Scope's coverage gate**). F, B and I stand still
  at 6.2 m. B and I are captured once. The column walks instead: `r.char.lod_distances_m` is set to
  "1, 2, X" for X from 7.0 down to 5.4 and back, 0.02 a frame (160 frames), so the member passes
  through the whole band both ways.
  - With n = |B △ I|, assert n ≥ 24. Otherwise the test cannot see a pop: stop condition 6.
  - On every frame, the no-hole and nothing-extra checks above hold.
  - On every frame, `lost`, the pixels covered last frame and not this one, is at most
    `max(ceil(n / 8), 4)`. A share step moves about n/16.
  - The same walk with `r.char.crowd_fade_pct` 0 has a frame with `lost` ≥ `ceil(n / 2)`: the
    hard switch the band removes.
  - The PR prints the largest `lost` of each run.
- `a_fading_member_casts_its_body_and_takes_a_cap_place`, with a shadow view on the member, as
  `crowd_shadows.rs` makes one.
  - **Shadows.**
    - At 6.3 m (share 8): `shadow_stats()` is `{ casting: 1, shadow_drawn: 1 }`, and geometry's
      `impostor.shadow_drawn` does not grow over a frame.
    - At 6.3 m, the shadow view's depth equals B's exactly. The fade does not reach the shadow.
    - At 6.3 m, `set_range` on key `mesh | 8 << CROWD_GROUP_FADE_SHIFT` is accepted and on
      `mesh` is refused, and the scope has one group.
    - At 6.7 m: `band_share` is 0, `shadow_stats().casting` is 0, and `impostor.shadow_drawn`
      grows.
    - With `set_cast_shadow(false)` at 6.3 m: still one group at the same key, and casting 0.
  - **The cap.**
    - A member at 3 m and F at 6.3 m. With `r.char.lod2_cap` at 2, `stats().drawn` is 2,
      `band_stats().fading` is 1, `impostor_stats().impostors` is 1, and `drawn + culled +
      impostors == members + fading`.
    - With the cap at 1, F's `band_share` is 0, `fading` is 0, `over_cap` is 0 and `drawn` is 1.
  - **Tiers.** At 6.3 m, a `Minimal` member's `band_share` is 0, a `Player`'s form is `Body`,
    and a `Reduced` one's share is 8.
  - **Settings.**
    - `r.char.crowd_fade_pct` at 0 makes F at 6.3 m an impostor alone.
    - `r.char.crowd_fade_pct` at 50 makes it fade at 8.9 m.
    - For both keys, 0 and 50 are accepted, and -1, 51 and `Float(10.0)` are refused.
  - **Counters.**
    - Before any member has faded, with the table and no shadow view, `crowd_counter_names` is
      CHAR-08's seven exactly.
    - After a frame with F in its band, `crowd_fading` (1) and `crowd_cap_held` (0) appear.
    - They stay, at 0, once F leaves the band.
- `ten_members_at_the_cap_change_form_at_most_once` (**the Scope's cap gate**):
  - Ten members on a 40 m arc in one 96 × 96 view (headings −13.5° to 13.5°, 3° apart), at the
    default column, with `r.char.lod2_cap` at 5.
  - Each frame, member k's distance is `40 × (1 + 0.01 × sin(2π t / 23 + 0.7 k))`.
  - Over 300 frames after the first:
    - each member's `form` changes at most once;
    - from the second decision on, exactly 5 are bodies on every frame (`stats().drawn` 5,
      `impostor_stats().over_cap` 5);
    - `band_stats().held` is above 0 on some frame.
  - The same run with `r.char.lod2_cap_margin_pct` at 0 has more than 20 form changes, so the
    test can see the trade it prevents.
  - Then, at the default margin:
    - an impostor member moved to 30 m is a body on the next frame, and exactly one incumbent
      becomes an impostor;
    - one moved to 37 m (within the margin) stays an impostor;
    - one set to `Player` is a body on the next frame.

`euc_char_render/tests/crowd_impostors.rs`: R11's two statements.

**Settings.** `r.char.crowd_fade_pct` (Int 0 to 50, default 10, `%`) and
`r.char.lod2_cap_margin_pct` (Int 0 to 50, default 10, `%`) are added with `live: true`, as R12
writes them. No other row changes. `cargo run -p xtask -- check-settings` passes.

**Done when.**
- `cargo test -p euc_char_render` (unit, `crowd_fade`, `crowd_impostors`, `crowd_shadows`, `ecs`,
  `ecs_tiers`, `crowds`, `bench_crowd`, and every existing test)
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test crowd_fade --test crowd_impostors --test crowds`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_geometry --test impostor` (unchanged)
- `cargo test -p euc_client --test crowd_frames --test population_tiers` (unchanged)
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - the only edit to an existing test is R11's two statements, and no expectation changed;
  - no `Cargo.toml` changed;
  - `euc_geometry`, `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_animation` and
    `euc_client` are untouched;
  - the settings file gained exactly the two rows;
  - no golden, baseline, budget row or protected path changed.

**Review.**
- Each pixel both forms cover shows exactly one. The body drops `screen_door < s/16` through
  `mesh_faded_out`, and the impostor's group at opacity `s/16` keeps exactly those. The share is
  decided once a frame in `decide`.
- Character draws and non-fading bodies take the new discard with a share of 0.
- Fading groups never cast. The shadow view lists and `map_members` carry plain entries, so no
  fade reaches a shadow.
- The cap stays a hard count. Players come first, and fading bodies take places.
- With both settings at 0, forms, groups, keys, stats and counters are CHAR-08's and CHAR-25's.
- The table's rows, distances and cap default are unchanged, and no Open section is edited.
- Nothing is allocated per member per frame beyond the placements each group is handed, as
  CHAR-08's groups are.

**Built.** Provisional on: CHAR-07, CHAR-08 and CHAR-25 (`review`), and through CHAR-07 ANIM-11
(`review`); it sits on CHAR-29's code. As the Change list says, in `euc_char_render` only:
- `crowd.rs`: each member's `share` and `placed`; `decide` gives Active and Reduced members past
  the column their share from `euc_geometry::band_share` (`crowd_band_share`), sorts body
  candidates by `cap_key` (an incumbent's distance less the margin), drops the share of a fading
  member past the cap, counts `held`, and writes up to 17 groups a mesh (fading ones keyed
  `mesh | s << CROWD_GROUP_FADE_SHIFT`, at opacity `s / 16`, casting none); `prepare` draws a body
  for a `Body` member or a fading one, the G-buffer list's word 0 a `draw_entry(slot, 0, share)`
  and the shadow lists' and `map_members`' plain slots; `vs_crowd` and `vs_crowd_depth` read
  `draw_slot`. `Crowds::band_share`, `Crowds::band_stats` and `CrowdBandStats` are new.
- `feature.rs`: `fs_character`'s `mesh_faded_out` discard, the two keys in `KEYS` and
  `apply_setting` (0..=50, `Int` only), and `crowd_fading` and `crowd_cap_held` behind their
  latch.
- Tests: two unit tests (`cap_keys_favour_incumbents_by_the_margin`,
  `crowd_band_shares_follow_geometry`), `tests/crowd_fade.rs` (4 GPU tests), and R11's two
  statements in `a_member_is_a_body_or_an_impostor_never_both`. No other test changed.

Measured on lavapipe:
- the walk through the band (256 × 256): no hole and nothing extra on any of 141 frames; at
  6.3 m the twins share 1162 pixels, 26 are the body's alone and 2 the impostor's alone; the
  body's share of the common pixels is within 0.0065 of `(16 - s) / 16` on every frame;
- the column walk: |B △ I| is 27 pixels; the most pixels lost in a frame is 4 with the band
  (the bound is 4) and 21 with `r.char.crowd_fade_pct` at 0;
- the cap: with the margin, none of the ten members changes form over 300 frames and `held`
  reaches 5; with margin 0 they change form 262 times.

Two readings, recorded for a person:
- The walk test's "the share never changes by more than 1 between frames" is read on the
  impostor's share of the member's pixels (0 as a body, the share in the band, 16 past it):
  geometry's `band_share` steps from 15 to 0 at the band's far end, which is one sixteenth of
  the pixels.
- The column walk runs in a 384 × 384 view, as stop condition 6 allows: at 256 × 256 the
  twins differ by 33 pixels and one frame lost 6, over the bound of 5, from the screen door's
  spread over so few pixels.

Person check for VER-23 (R14): on a real GPU with TAA, the band reads as a dissolve, the shadow
swap at the band's far end is not seen, and bodies and impostors do not visibly trade places at
the cap. CHAR-07's, CHAR-08's, CHAR-25's and CHAR-29's person checks carry forward. Recorded for
a person, not decided: the two defaults (10% band, 10% margin); fading bodies count under
`r.char.lod2_cap`; the shadow switches at the band's far end; cap and tier switches still pop
until CHAR-31; incumbency survives a camera cut.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (LOD
selection; Crowds).

### CHAR-29 Population tiers on ECS characters and crowd bodies

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-05, CHAR-07, CHAR-08, POP-04 | review |

**Goal.** ECS characters and crowd bodies take their LOD table row from a `CharacterTier`
component. `euc_client`'s `client.population_tiers` writes it from population's
`PopulationMember.tier`, and a game marks its player's pawn `Player`. Then:
- a Minimal pedestrian in crowd form is an impostor at any distance;
- a Reduced one never takes LOD0;
- the pawn keeps the player row;
- the tier follows a pedestrian through every promotion and demotion between its character and
  crowd forms, from the first frame of each.

Character rendering still links no population crate. Ruling:
`reviews/p5/char29-expansion-ruling.md` (R1 to R14).

**Read first.** The ruling. Module spec: Implementation status (CHAR-05, CHAR-07, CHAR-08,
CHAR-18); LOD selection; the Public API sketch's `CharacterQuery`; Integration points
(population, animation); Invariants; Known traps. In this build spec: CHAR-05, CHAR-07, CHAR-08
and CHAR-18, with their `Built` paragraphs. Population's spec: Fidelity tiers and the
`PopulationMember` sketch. Animation's spec: the ANIM-11 paragraph (`AnimLodPin`). The runtime
kernel spec: "Game client". Code:
- `euc_char_render`:
  - `src/lod.rs`: `CharacterTier`, `classify`, `assign`;
  - `src/feature.rs`: `extract`, `ExtractedCharacter`, `ExtractedCrowd`, `update_scene`,
    `sync_ecs`, `sync_crowds`, `classify`, `Characters::set_tier` and `spawn`, and the
    extraction unit tests;
  - `src/crowd.rs`: `Crowds::set_tier`, `CrowdState::prepare` (`kept_main`) and `decide`;
  - `src/components.rs`;
  - `tests/ecs.rs` (`crowd_setup`, `cube_impostor`,
    `ecs_crowd_members_take_impostor_form_past_the_distance`) and `tests/crowd_impostors.rs`
    (how `r.char.lod2_cap` is set);
- `euc_client`: `src/character_poses.rs`, `src/crowd_frames.rs`, `src/lib.rs`, `Cargo.toml`
  and `tests/crowd_frames.rs`;
- `euc_population`: `src/member.rs`, `src/agent.rs` (`PopTier`), `src/plugin.rs`
  (`install_population`, `population_tick`), `tests/tiers.rs` (its world and planner);
- `euc_ecs`: `add_fn_system_to`, `schedule_report`, and `ExecutorMode::Deterministic`.

**Change.**
- `euc_char_render`:
  - `src/components.rs`: `impl Component for CharacterTier`, and the module doc.
  - `src/feature.rs`:
    - `tier` on both extracted structs, read in both extract queries;
    - `set_tier` on spawn and on change in `sync_ecs` and `sync_crowds`;
    - `Characters::set_tier`'s rustdoc;
    - the unit test `extraction_reads_the_tier`.
  - `src/crowd.rs`: `Crowds::set_tier`'s rustdoc only.
  - `src/lib.rs`: the crate doc's list of what is built.
- `euc_client`:
  - `Cargo.toml`: `world` gains `dep:euc_population`, declared in a new
    `[target.'cfg(not(target_arch = "wasm32"))'.dependencies]` table; native dev-dependency
    `euc_world`; a `[[test]]` row for `population_tiers` with `required-features = ["world"]`.
  - New `src/population_tiers.rs`.
  - `src/lib.rs`: the module and re-exports, gated
    `#[cfg(all(feature = "world", not(target_arch = "wasm32")))]`.
- Tests: new `euc_char_render/tests/ecs_tiers.rs` and `euc_client/tests/population_tiers.rs`.
  No existing test changes.
- `engine/Cargo.lock`: `euc_client`'s dependency list.
- Docs, as Step 6 lists.

No `layers.ron`, `engine/ci`, `deny.toml`, settings file, third-party crate, golden, baseline or
budget row changes. `euc_population`, `euc_animation`, `euc_ecs`, `euc_geometry`,
`euc_renderer`, `euc_rhi` and `euc_char_render/Cargo.toml` are not changed.

**API.**

```rust
// euc_char_render (components.rs): the LOD table row of an entity's SkinnedCharacter or
// CrowdCharacter. Absent: Active. The game writes `Player` on its pawn;
// `euc_client::install_population_tiers` writes the rest from population (CHAR-29).
impl Component for CharacterTier {}

// euc_client, feature `world`, not on wasm32 (population_tiers.rs)
/// The `Extract` system that writes character entities' `CharacterTier` from population.
pub const POPULATION_TIERS: &str = "client.population_tiers";
/// The LOD table row of a population tier: Active, Reduced and Minimal as themselves; Virtual
/// (never on a live entity) as Minimal.
pub fn character_tier(tier: euc_population::PopTier) -> euc_char_render::CharacterTier;
/// What `write_population_tiers` reuses from frame to frame.
#[derive(Debug, Default)]
pub struct PopulationTierScratch { /* private */ }
/// Writes the `CharacterTier` of every entity with a `PopulationMember` and a
/// `SkinnedCharacter` or `CrowdCharacter`, in entity order, where it is missing or differs.
/// Leaves `Player` alone and never removes the component. Returns how many it wrote.
pub fn write_population_tiers(world: &mut World, scratch: &mut PopulationTierScratch) -> u32;
/// Adds `POPULATION_TIERS` to `Extract`, once per world, with no ordering anchor.
pub fn install_population_tiers(world: &mut World);
```

If a name or signature must differ to fit the code, change the spelling, not the meaning, and
say so in the PR.

**Steps.**
1. **The component and the extract** (R3, R4): `impl Component`, `tier` on both extracted
   structs, and the extract queries. Then `extraction_reads_the_tier`, and
   `cargo test -p euc_char_render`. Every existing test must pass unchanged.
2. **The sync** (R4): `set_tier` on spawn and on change in both syncs. Then
   `tests/ecs_tiers.rs` in the order listed under Tests. Run `a_tier_follows_the_pedestrian_
   through_promotion_and_demotion` last: it is the gate.
3. **The client's dependency** (R5): the `Cargo.toml` lines, then
   `cargo tree -p euc_client -e normal` (native: `euc_population` listed) and
   `cargo tree -p euc_client --target wasm32-unknown-unknown --no-default-features --features world,online,net -e normal`
   (no `euc_population`). Then `cargo run -p xtask -- check-deps`, `check-server` and
   `check-lockfile`. If any fails, stop (stop condition 2).
4. **The bridge** (R6): `src/population_tiers.rs` and `src/lib.rs`. Then
   `euc_client/tests/population_tiers.rs`, and the ci wasm32 step
   `cargo clippy -p euc_client --no-default-features --features world,online,net --target wasm32-unknown-unknown -- -D warnings`.
5. **Checks**: every command under Done when, the web profile run included.
6. **Docs** (R13):
   - **Module spec.**
     - A new Implementation status paragraph, "Done (population tiers on ECS characters and
       crowd bodies, CHAR-29, in review)", in the terms above. It records the three items of
       ruling R12 for a person, and is provisional on CHAR-07 and CHAR-08 (and ANIM-11).
     - In the CHAR-05 paragraph, "ECS characters have no tier field yet, so they are `Active`"
       gains "(until CHAR-29, below)".
     - In the CHAR-08 paragraph, "ECS members stay `Active` until CHAR-29" becomes "ECS
       members take their entity's `CharacterTier` (CHAR-29, below)".
     - "Still to do": drop "tiers from population on ECS characters and crowd bodies
       (CHAR-29)".
     - The Integration points population row's "Character rendering consumes" cell gains: ";
       the tier reaches extract as a `CharacterTier` component, which `euc_client`'s
       `client.population_tiers` writes (CHAR-29)".

     Do not edit the LOD table, "Risks and open questions", Design decisions, Human review
     required or the Definition of done boxes.
   - **Runtime kernel spec** (`docs/game-engine/modules/core/runtime-kernel.md`): a paragraph
     "Review (population tiers, CHAR-29)" after the CHAR-07 paragraph. It says:
     - natively, `world` links `euc_population`, a target dependency left out of wasm32
       because population does not build there;
     - `install_population_tiers` adds `client.population_tiers` to `Extract`, an exclusive
       system with no anchor, which writes each character entity's `CharacterTier` from
       `PopulationMember.tier` and leaves `Player` alone;
     - the test is `tests/population_tiers.rs`.
   - **Build spec**:
     - this WP's Status and its `Built` paragraph;
     - "Where the code stands": a bullet;
     - the Level now row gains "population tiers (CHAR-29)".
   - **`progress.md` and `docs/what-to-use.md`**, as the ruling's list says.

**Tests.** Generated neutral data only: `tests/ecs.rs`'s cube mesh, atlas and `cube_impostor`
(copied into the new file), grey materials, no names from any game. GPU tests return early with
no adapter, and ran on lavapipe here. The views are 60° (`REFERENCE_FOV_Y_DEG`), so the
table's metres are screen-size metres. The four column distances are 4, 15, 50 and 120 m,
measured to each cube's centre along the view.

The table's cells:

```text
            4 m       15 m      50 m       120 m
Active      Hero      Near      Crowd      Impostor
Reduced     Near      Crowd     Crowd      Impostor
Minimal     Impostor  Impostor  Impostor   Impostor
Player      Hero      Hero      Near       Crowd
```

`euc_char_render` (unit, `src/feature.rs`):
- `extraction_reads_the_tier`: an entity without a `CharacterTier` extracts as `Active`, as
  a character and as a crowd body; one with `Minimal` extracts as `Minimal` in each; one with a
  `CrowdFrame` appears only in the crowd list, with its tier.

`euc_char_render/tests/ecs_tiers.rs` (GPU):
- `ecs_characters_take_their_tier_row`:
  - 16 ECS characters, one per tier and column, plus one at 4 m with no `CharacterTier`;
  - after one frame, `Characters::lod` is the table's cell for each, and the extra entity is
    `Hero`;
  - `Characters::tier` equals each entity's component;
  - the 16 tiers then rotate (Active → Reduced → Minimal → Player → Active), and after one frame
    every LOD is its new cell;
  - removing one component makes that character `Active` on the next frame;
  - with `hero_cap` 1 (`set_lod_chain`), the `Player` at 15 m keeps `Hero`, and the `Active`
    one at 4 m drops to `Near`.
- `ecs_crowd_bodies_take_their_tier_row`:
  - the same 16 placements as crowd bodies (`CrowdCharacter` and `CrowdFrame`), with the
    crowd mesh's impostor in geometry's table;
  - after a first frame, `Crowds::form` is `Impostor` exactly for the LOD3 cells (Active and
    Reduced at 120 m, and every Minimal), and `impostor_stats().impostors` is 6;
  - no `Player` member is an impostor;
  - with `r.char.lod2_cap` at 1 and these three members in view, the `Player` at 50 m stays a
    body, and the `Active` at 4 m and `Reduced` at 15 m become impostors, counted in
    `over_cap`.
- `a_tier_follows_the_pedestrian_through_promotion_and_demotion` (**the gate**):
  - for each tier, one entity with `SkinnedCharacter::new`, `CrowdCharacter::new`, that
    `CharacterTier` and a `WorldTransform` at 15 m, the crowd mesh with its impostor;
  - after one rendered frame, a `CrowdFrame` is inserted and removed every 3 frames over 24
    frames;
  - on every frame in character form, the live character (the last spawned id) has
    `tier == Some(t)` and `lod` equal to the 15 m cell;
  - on every frame in crowd form, the first included, the live member has `tier == Some(t)`,
    and its form is `Impostor` if and only if `t` is `Minimal`;
  - the same run at 120 m: every crowd-form frame is `Impostor` for Active, Reduced and Minimal,
    and `Body` for Player;
  - a tier changed from `Active` to `Minimal` while in crowd form gives `Impostor` on the next
    frame, and the following promotion gives a character at `Impostor` LOD.

`euc_client/tests/population_tiers.rs` (`required-features = ["world"]`):
- `tiers_follow_population_members` (CPU):
  - entities with a `PopulationMember` of each `PopTier` and a `SkinnedCharacter` or
    `CrowdCharacter` get `character_tier`'s value, with `Virtual` as `Minimal`;
  - a member with neither component gets none;
  - an entity with a game's `CharacterTier::Reduced` and no member is untouched;
  - a `Minimal` member with `Player` stays `Player`; once `Player` is removed, the next run
    writes `Minimal`;
  - a changed `member.tier` is written on the next run;
  - a run with nothing changed returns 0.
- `population_tick_retiers_reach_the_character_tier` (CPU):
  - population installed as `tests/tiers.rs` installs it (a planner that stays, hooks that add
    a `CrowdCharacter` in `spawned`);
  - an agent is promoted by a source at a Minimal-tier distance, and after `Extract` its
    entity's `CharacterTier` is `Minimal`;
  - the source moves within the Active distance, and after the band and dwell the entity's
    `CharacterTier` is `Active` on the frame after population's retier;
  - the source then leaves and the member is demoted, and `Extract` still runs without a
    panic.
- `installs_once_and_adds_no_ambiguity` (CPU):
  - `install_population_tiers` twice adds one system;
  - in a Deterministic world with `install_character_poses`, `install_crowd_frames` and
    `install_population_tiers`, `run_label(ScheduleLabel::Extract)` runs;
  - `schedule_report(ScheduleLabel::Extract).ambiguities` is empty, and no entry of
    `unresolved` belongs to `client.population_tiers`.
- `a_member_s_tier_reaches_the_character_feature` (GPU, returns early with no adapter):
  - a renderer with `CharacterFeature` and an entity with a `Minimal` `PopulationMember`, a
    `SkinnedCharacter` and a `WorldTransform`;
  - after `Extract` and one frame, `characters.tier(CharacterId(0))` is `Minimal` and its
    `lod` is `Impostor`;
  - with a `CrowdCharacter` and a `CrowdFrame` added (the crowd rig of `tests/crowd_frames.rs`),
    the crowd member's `tier` is `Minimal`.

**Settings.** None changed. `cargo run -p xtask -- check-settings` passes.

**Done when.**
- `cargo test -p euc_char_render` (unit, `ecs_tiers`, `ecs`, `crowd_impostors`, `crowd_shadows`,
  `crowds`, `characters`, and every existing test)
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test ecs_tiers --test ecs`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_client --test population_tiers --test crowd_frames --test character_poses`
- `cargo test -p euc_population --test tiers` (unchanged)
- `cargo clippy -p euc_client --no-default-features --features world,online,net --target wasm32-unknown-unknown -- -D warnings`
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`,
  `check-feature-tests`, `check-lockfile`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - no existing test or expectation changed;
  - `euc_char_render/Cargo.toml` is unchanged, and its dependency tree has no `euc_population`;
  - `euc_client`'s wasm32 tree has no `euc_population`;
  - `Cargo.lock` changed only in `euc_client`'s dependency list;
  - `layers.ron`, `engine/ci`, `deny.toml` and every settings file are untouched;
  - no golden, baseline, budget row or protected path changed.

**Review.**
- Character rendering links no population crate. The only edge added is
  `euc_client` → `euc_population`, native only, under `world`.
- An entity without a `CharacterTier` behaves exactly as before.
- The tier is applied on spawn, after every form switch and on change, so a pedestrian never
  shows a frame at another tier's row after the first rendered frame.
- The bridge writes only on change, leaves `Player` alone, never removes the component, skips
  members with no character component, and reuses its scratch.
- The bridge is exclusive, has no anchor, and adds no ambiguity.
- No animation component is written.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (LOD
selection; Integration points: population).

**Built.** Provisional on: CHAR-07 and CHAR-08 (`review`), and through CHAR-07 ANIM-11
(`review`); it sits on CHAR-25's code. As the API above: `CharacterTier` is a component, both
extracts read it and both syncs apply it; `euc_client` gains `install_population_tiers`,
`write_population_tiers`, `character_tier`, `PopulationTierScratch` and `POPULATION_TIERS`
under `world`, native only, with `euc_population` as a target dependency (the one new crate
edge, `euc_client` → `euc_population`; `cargo check -p euc_client --target
wasm32-unknown-unknown --no-default-features --features world` still builds). Tests: the unit
test `extraction_reads_the_tier`, `euc_char_render/tests/ecs_tiers.rs` (three, on lavapipe) and
`euc_client/tests/population_tiers.rs` (four); no existing test changed. One expectation in
the WP did not match the code and was written as the code is: with `hero_cap` 1, CHAR-05's
`assign` keeps the hero for the nearest player, so the `Player` at 4 m keeps `Hero` and the
`Player` at 15 m drops to `Near` with the `Active` one at 4 m. Measured on lavapipe: all 16
cells for ECS characters and for crowd bodies (6 impostors), the cap keeping the player's body,
and each tier through a promotion and a demotion every three frames over 24 frames at 15 m and
120 m, every frame on its cell. Person checks carried forward: CHAR-07's and CHAR-08's for
VER-20 and VER-23. Recorded for a person, not decided (R12): every native `world` client links
`euc_population`, `euc_world` and `euc_nav`, used or not; an unpinned Minimal pedestrian in
character form draws its own mesh at LOD3 until single-character impostors exist; `Virtual`
maps to `Minimal`.

### CHAR-30 Crowd impostor shadows in the client's lighting maps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | CHAR-25, GEOM-34 | blocked: GEOM-34 |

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

Stopped (2026-12-18) under `reviews/p5/char30-coverage-ruling.md` R4. The client wiring is
built and kept on the local branch `local/char-30-wip` (86ab1b54). The member's cascade shadow
never drops, but its impostor's averages 0.738 of the body's at 2048 texels and 0.784 at 4096,
against the bound [0.8, 1.25]. GEOM-34 locates and fixes that first. A person may instead
accept another bound (Human review), which removes the dependency. Ruling:
`reviews/p5/next-wp-after-char31-ruling.md` (R14).

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds;
Integration points: geometry, lighting-gi).

### CHAR-31 Crowd fade at the cap and tier switches

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | CHAR-28, CHAR-29 | review |

**Goal.** A crowd member that `r.char.lod2_cap` turns, or whose tier makes it an impostor where
its distance would not, dissolves between its body and its impostor over
`r.char.crowd_switch_frames` frames. It uses CHAR-28's complementary screen door, and comes back
the same way. The cap stays a hard count: an incoming body waits as its impostor until an
outgoing one has faded. Ruling: `reviews/p5/next-wp-after-char26-ruling.md` (R1 to R16).

**Read first.** The ruling. Module spec:
- Implementation status (CHAR-08, CHAR-25, CHAR-28, CHAR-29, CHAR-26);
- LOD selection, and its CHAR-28 paragraph;
- Crowds; Invariants; Known traps; Human review required.

CHAR-28 and CHAR-29 in this build spec, with their `Built` paragraphs, and
`reviews/p5/char28-expansion-ruling.md` R3 to R8. Code:
- `euc_char_render`:
  - `src/crowd.rs`: `Member`, `CrowdState`, `Candidate`, `cap_key`, `Verdict`,
    `crowd_band_share`, `decide`, `band_share`, `band_stats`, the defaults and the unit tests;
  - `src/feature.rs`: `KEYS`, `update_scene`, `apply_setting`, `counters` and its latches;
  - `tests/crowd_fade.rs`, `tests/crowd_impostors.rs`, `tests/ecs_tiers.rs`,
    `tests/crowd_shadows.rs`, `tests/crowd_variants.rs`;
- `euc_renderer/src/shaders.rs` (`DRAW_FADE_MAX_SLOT`, `draw_entry`);
- `euc_geometry/src/impostor.rs` (`band_share`).

**Change.**
- `euc_char_render`:
  - `src/crowd.rs`:
    - `Member::switch_t` and `Member::decided`;
    - `CrowdState::switch_frames`, `switch_stats` and `DEFAULT_CROWD_SWITCH_FRAMES`;
    - `switch_share`;
    - `decide`'s step 3: the timers, admission, waiting and cuts (R3 to R6);
    - `Crowds::switch_share`, `switch_stats` and `CrowdSwitchStats`;
    - the rustdoc of `CrowdForm::Impostor`, `band_share` and `CrowdBandStats::fading` (R7).
  - `src/feature.rs`:
    - the key in `KEYS` and `apply_setting` (R10);
    - the three counters behind their latch (R9).
  - `src/lib.rs`: exports, and the crate doc's list of what is built.
- Tests:
  - new: `euc_char_render/tests/crowd_switch.rs`, and unit tests in `src/crowd.rs`;
  - R13's one-statement pins, only in tests that fail.
- `docs/game-engine/modules/rendering/character-rendering.settings.ron`: R10's row.
- Docs as Step 8 lists.

No `Cargo.toml`, shader, crate, third-party dependency, golden, baseline or budget row changes.
`euc_geometry`, `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_animation`, `euc_population` and
`euc_client` are not changed.

**API.**

```rust
// euc_char_render::crowd
/// A crowd's cap and tier switches of the last decision (CHAR-31).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdSwitchStats {
    /// Members drawn as both forms by their switch timer rather than their band.
    pub switching: u32,
    /// In view, members with a place under `r.char.lod2_cap` drawn as their impostor alone
    /// until an outgoing body has faded.
    pub waiting: u32,
    /// Out-fades cut short for a player or a lowered cap.
    pub cut: u32,
}
impl Crowds {
    /// The member's timed share, 0..=16, at the last decision; `None` for an unknown id.
    pub fn switch_share(&self, id: CrowdId) -> Option<u32>;
    pub fn switch_stats(&self) -> CrowdSwitchStats;
}
/// The impostor's share in sixteenths `t` decisions into a switch of `frames` (R4):
/// 0 at 0, 16 at `frames`, otherwise `clamp(t * 16 / frames, 1, 15)`.
pub(crate) fn switch_share(t: u32, frames: u32) -> u32;
pub(crate) const DEFAULT_CROWD_SWITCH_FRAMES: u32 = 16;
```

If a name or signature must differ to fit the code, change the spelling, not the meaning, and
say so in the PR.

**Steps.**
1. **The setting and the timer.** Add R10's row, `KEYS`, `apply_setting`, `switch_share`, its
   unit test, and the member fields, with no behaviour yet. Then run
   `cargo test -p euc_char_render`. Every existing test must pass.
2. **Step 3 of `decide`** (R3 to R6), and the stats. Run `cargo test -p euc_char_render`. Pin
   exactly the tests R13 allows, one statement each, and record each name for the PR. Stop
   under stop condition 3 if R13's limits are crossed.
3. **The cap and tier tests**: `a_member_the_cap_turns_fades_out_then_the_newcomer_fades_in`,
   `a_member_made_minimal_fades_out_and_back_in` and
   `the_switch_loses_at_most_a_share_a_frame`.
4. **Shadows and the at-once cases**: `a_switching_member_casts_its_body_whole` and
   `players_new_and_unseen_members_switch_at_once`.
5. **Counters** (R9): `switch_counters_appear_once_a_member_switches`.
6. **ECS and the street**: `a_tier_component_change_fades_the_crowd_body` and
   `a_p5_street_walk_keeps_the_cap_on_every_frame`.
7. **Checks**: every command under Done when, the web profile run included.
8. **Docs** (R15):
   - Module spec:
     - a new Implementation status paragraph, "Done (crowd fade at the cap and tier switches,
       CHAR-31, in review)", after CHAR-26's, in the terms above. It carries the measured
       numbers, R14's person check and its records, and "Provisional on CHAR-28 and CHAR-29
       (and CHAR-07, CHAR-08, CHAR-25 and ANIM-11), all in review";
     - in the CHAR-28 paragraph, "cap and tier switches still pop until CHAR-31" becomes "cap
       and tier switches still pop until CHAR-31, below";
     - in LOD selection, append to the "Crowd bodies and their impostors (CHAR-28)" paragraph:
       "A member the cap turns, or whose tier makes it an impostor, dissolves the same way over
       `r.char.crowd_switch_frames` frames, and a body coming in under the cap waits as its
       impostor until one going out has faded, so the cap stays a hard count (CHAR-31).";
     - "Still to do":
       - drop "a fade at the crowd cap switch and at a tier change (CHAR-31)";
       - add "a crowd switch fade timed in seconds rather than frames";
       - add "a fade for crowd members that spawn or enter the view past the cap";
       - add `r.char.crowd_switch_frames` to the list of settings that are read.

     Do not edit the LOD table, "Risks and open questions", Design decisions, Human review
     required, the CVars line or the Definition of done boxes.
   - Build spec:
     - this WP's Status and its `Built` paragraph;
     - "Where the code stands": a bullet after CHAR-26's, "Crowd switch fade (CHAR-31,
       review): a crowd member the cap turns or whose tier makes it an impostor dissolves over
       `r.char.crowd_switch_frames` frames with CHAR-28's screen door, and an incoming body
       waits as its impostor so the cap stays hard";
     - the settings line becomes "Settings: 12 keys, 6 live", with `r.char.crowd_switch_frames`
       added to the list;
     - the Level now row gains "crowd switch fade (CHAR-31)".
   - `progress.md` and `docs/what-to-use.md`, as the ruling's list says.

**Tests.** Generated neutral data only: CHAR-28's tube, its atlas and its baked impostor, grey
materials, and no names from any game. GPU tests return early with no adapter, and ran on
lavapipe here. "The share" of a frame is the impostor's share of the member's pixels: 0 as a
body, `band_share` when drawn as both, 16 as its impostor alone. "Holes and extras" are CHAR-28's
`holes_and_extras` against a body twin (tier `Player`) and an impostor twin (tier `Minimal` from
before its first frame). F is `r.char.crowd_switch_frames`.

`euc_char_render` (unit, `src/crowd.rs`):
- `switch_shares_step_at_most_a_share_a_frame`:
  - at F 16, `switch_share(t, 16) == t` for t in 0..=16;
  - at F 8: 0, 2, 4, …, 14, 16;
  - at F 4: 0, 4, 8, 12, 16;
  - for every F in 1..=60: it is monotone in t, 1..=15 strictly inside, 0 at 0 and 16 at F,
    and consecutive values differ by at most `ceil(16 / F)`.

`euc_char_render/tests/crowd_switch.rs` (GPU, on CHAR-28's rig with the column at 80 m unless
said):
- `a_member_the_cap_turns_fades_out_then_the_newcomer_fades_in`. `r.char.lod2_cap` is 1, and
  there are two Active members in view, each with its two twins. Incumbent I is at 30 m.
  Newcomer N starts at 50 m and moves to 20 m, more than the margin nearer. From that decision:
  - I's share is exactly 1, 2, …, 15 on decisions 1 to 15, then 16 on decision 16;
  - on decisions 1 to 15, N's share is 16 and `switch_stats().waiting == 1`;
  - from decision 16, N's share is exactly 15, 14, …, 1, then 0 on decision 31 (N is admitted
    on the decision I's body stops drawing);
  - over all 31 decisions, `bodies()` is at most 1 every frame, and holes and extras are 0 for
    both members every frame;
  - `over_cap` counts I while it fades and not N while it waits;
  - at F 0, the same move gives the CHAR-28 result in one frame.
- `a_member_made_minimal_fades_out_and_back_in`. One Active member at 40 m; `set_tier(Minimal)`.
  - Its share is exactly 1..=15, then 16; `form` is `Impostor` from the first of those frames.
  - `set_tier(Active)` brings it back exactly 15..=1, then 0, with `form` `Body` only at 0.
  - Holes and extras are 0 every frame.
  - At F 4, the shares are 4, 8, 12, 16.
  - Reduced to Minimal behaves the same. Minimal past the band does not fade, since its
    distance share is already 16.
- `the_switch_loses_at_most_a_share_a_frame`. As CHAR-28's `column_walk`, but the member stands
  still and its tier toggles Active, Minimal, Active, with 20 frames after each toggle, in a
  384 × 384 view. Then:
  - the most pixels lost from one frame to the next is at most `max(ceil(n / 8), 4)`, where n is
    |B △ I|;
  - at F 0, the same run loses at least `ceil(n / 2)` in one frame;
  - n is at least 24.
- `a_switching_member_casts_its_body_whole`. With CHAR-28's shadow view and a member at share 8
  of a tier switch:
  - `shadow_stats()` is `{ casting: 1, shadow_drawn: 1 }`;
  - its shadow depth equals its body twin's, texel for texel;
  - `impostor.shadow_drawn` does not grow;
  - its share 8 group's range has `shadows: false`;
  - at 16, its casting group casts (`impostor.shadow_drawn` grows) and `shadow_drawn` is 0.
- `players_new_and_unseen_members_switch_at_once`:
  - under cap 1, with one member fading out and a player coming in, the player is a body on the
    first frame, the out-fade is cut (`cut == 1`, its share 16), and `bodies()` is 1;
  - a member spawned past the cap is its impostor alone on its first decision;
  - a member out of every kept frustum that turns Minimal has share 16 on the next decision;
  - lowering the cap below the holding count cuts the farthest out-fades first, and `bodies()`
    never exceeds the cap;
  - with no table, every member is a body at once, and the next decision with a table and a
    kept view switches at once.
- `switch_counters_appear_once_a_member_switches`:
  - a scene that never switches on a timer reports exactly the counter names it reported before
    CHAR-31;
  - after one timed switch, `crowd_switching`, `crowd_switch_waiting` and `crowd_switch_cut`
    appear;
  - they stay, at 0, once nothing switches.
- `a_tier_component_change_fades_the_crowd_body`, on an ECS world built as `tests/ecs_tiers.rs`
  builds one. A crowd entity at 40 m gets `CharacterTier::Minimal`, then `Active` 20 frames
  later. Its shares follow `a_member_made_minimal_fades_out_and_back_in`'s sequences.
- `a_p5_street_walk_keeps_the_cap_on_every_frame`:
  - 1,000 members of two meshes with impostors, between 5 and 200 m, 10% Minimal and 20%
    Reduced, cap 200, a 320 × 180 view;
  - the camera walks 0.5 m a frame for 90 frames, and every 10 frames 20 members toggle
    Active ↔ Minimal;
  - every frame: bodies in view (`stats().drawn`) are at most 200, and `cut` is 0;
  - every member in a kept frustum on two consecutive frames changes its share by at most 1;
  - `switching` and `waiting` are above 0 on some frame;
  - at F 0, the same walk has at least one member whose share changes by more than 1 between
    frames (printed and asserted);
  - each run's lavapipe time is printed, not asserted.

Existing tests: R13's pins only.

**Settings.** `r.char.crowd_switch_frames` added, live (R10). `cargo run -p xtask --
check-settings` passes.

**Done when.**
- `cargo test -p euc_char_render` (unit, `crowd_switch`, `crowd_fade`, `crowd_impostors`,
  `crowd_shadows`, `crowd_variants`, `ecs_tiers`, `ecs`, `crowds`, and every existing test)
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test crowd_switch --test crowd_fade`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_geometry --test impostor` (unchanged)
- `cargo test -p euc_client --test crowd_frames --test population_tiers` (unchanged)
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - every existing test passes, and the only edits to existing tests are R13's pins, each named
    in the PR;
  - `crowd_fade.rs`'s band tests pass unpinned;
  - the only settings change is R10's row, and no `Cargo.toml` changed;
  - no shader, `euc_geometry`, `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_animation`,
    `euc_population` or `euc_client` file changed;
  - no golden, baseline, budget row or protected path changed.

**Review.**
- Distance is never timed: with `r.char.crowd_switch_frames` at any value, CHAR-28's band, and its
  hard switch at `r.char.crowd_fade_pct` 0, are unchanged.
- At 0, every decision is CHAR-28's.
- Bodies drawn in view never exceed `r.char.lod2_cap` on any frame. Incoming bodies wait; only a
  player or a lowered cap cuts an out-fade.
- The drawn share is `max(distance share, timed share)`, so the timer and the band compose with
  no jump.
- A switching member casts as its body, whole, until its body stops drawing.
- Players, new members, members entering or leaving the view, meshes with no impostor and slots
  over `DRAW_FADE_MAX_SLOT` switch at once.
- Nothing is allocated per member per frame in `decide`'s step 3.


**Built.** Provisional on: CHAR-28 and CHAR-29 (`review`), and through them CHAR-07, CHAR-08 and
CHAR-25 (`review`) and ANIM-11 (`review`); it sits on CHAR-26's code. As the Change list says:
- `euc_char_render`: in `crowd.rs` `DEFAULT_CROWD_SWITCH_FRAMES`, `CrowdSwitchStats`,
  `switch_share`, `Member::switch_t`, `timed`, `decided`, `seen`, `holding` and `out_fade`,
  `CrowdState::switch_frames`, `decide`'s step 3 (`settle_switches`, `cut_out_fade`),
  `Crowds::switch_share` and `switch_stats`, and the rustdoc of `CrowdForm::Impostor`,
  `band_share` and `CrowdBandStats::fading`; in `feature.rs` the key, `apply_setting` (Int
  0..=60) and the three counters behind their latch; the export in `lib.rs`.
- Tests: the unit test `switch_shares_step_at_most_a_share_a_frame`; `tests/crowd_switch.rs` (8
  GPU tests).
- Existing tests pinned under R13, one statement each (`r.char.crowd_switch_frames` 0, with the
  comment R13 gives), all of which pass at 0 with their assertions unchanged:
  `an_impostor_member_looks_like_its_body` and `the_cap_keeps_the_nearest_bodies`
  (`crowd_impostors.rs`), `cap_run` (`crowd_fade.rs`, for
  `ten_members_at_the_cap_change_form_at_most_once`) and `no_identity_pops_over_a_60_s_walk`
  (`crowd_variants.rs`: it captures twice a frame, so a timer would step between its albedo and
  its id capture). Four, under R13's eight. CHAR-28's band tests pass unpinned.

Measured on lavapipe:
- a cap swap at cap 1: the incumbent's share 1, 2, …, 15 on decisions 1 to 15 and 16 from 16;
  the newcomer 16 (waiting) on 1 to 15, then 15 down to 0 on decision 31; at most one body and
  no hole or extra pixel on every decision; at 0 the same move swaps in one frame;
- a tier switch: 1..=15 then 16 to Minimal and 15..=1 then 0 back, and 4, 8, 12, 16 at 4 frames;
  holes and extras 0 on every frame;
- at 384 × 384, |B △ I| 148 pixels: the most lost in one frame is 15 with the switch fade
  (bound 19) and 138 at 0;
- the street walk (1,000 members, two meshes, cap 200, 90 frames): at most 200 bodies on every
  frame, no cut, and no member well inside the view stepped more than one sixteenth a frame;
  at 0 a member stepped 16. About 3.6 s a run.

Readings, recorded for a person:
- The tests use CHAR-28's rig, whose impostor column is at 6 m: the cap swap is 3 m and 5 m to
  2 m, and the tier switches are at 4 m, in place of the ruling's 30, 50, 20 and 40 m. The
  street walk uses a column at 80 m.
- A member that starts drawing a body without being a cap candidate (a Minimal member whose
  timer has not reached its impostor's end and whose distance brings it back into its band) is
  admitted after the candidates, or waits, the same way. Without it the street walk drew 201
  bodies on one frame. R6 named only the candidates.
- A timer at its impostor's end stays there when `r.char.crowd_switch_frames` changes, rather
  than being clamped (R4 clamps); a timer inside a switch is clamped.
- The "no table" case is tested through the no-view path (a member's first frame), which takes
  the same branch of `decide`.
- The street rig has a second crowd mesh (the tube again, with the same impostor).

Still open:
- Person check (VER-23): on a real GPU with real crowd content and TAA on, a camera walking the
  P5 street at 60 fps and at 120 fps: cap swaps and a pedestrian turned Minimal at 40 m read as
  dissolves; a newcomer's wait as its impostor is not noticed; the shadow's switch at the end
  of the fade is not seen. CHAR-07's, CHAR-08's, CHAR-25's, CHAR-28's, CHAR-29's and CHAR-26's
  person checks carry forward.
- Recorded for a person, not decided (R14): the default of 16 frames; the timer counts frames,
  not seconds, so its length depends on the frame rate; the cap stays hard, so a swap takes
  2F − 1 decisions and a newcomer waits as its impostor; out-fades are cut for a player or a
  lowered cap; members that spawn, enter the view or leave it switch at once.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (LOD
selection; Crowds).

### CHAR-32 Crowd meshes with parts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-26, CHAR-31 | review |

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


**Built.** Provisional on: CHAR-26 and CHAR-31 (`review`), and through them CHAR-07, CHAR-08,
CHAR-25, CHAR-28, CHAR-29 (`review`) and ANIM-11 (`review`). As the Change list says:
- `euc_char_render`: in `crowd.rs` `MAX_CROWD_PARTS`, `CrowdRenderBatch::part`, the part ranges on
  `MeshEntry` and its outfit impostors, `Member`'s part instances, `add_mesh`'s part limit,
  `spawn` and `despawn` as models of n parts (rolled back on an error), `add_part_variants`
  (`add_variants` now calls it), the outfit lists kept beside each table's rows, `set_variants`'
  part-count check and its clearing of outfit impostors, `look_parts`, `parts`,
  `part_instances`, `set_outfit_impostor` and `outfit_impostor`, the member's impostor (its
  outfit's, else its mesh's) wherever `decide` asks whether it has one and which its group
  places, the group tint (the row's tint alone over an outfit's bake), the largest part slot in
  the fade limit, `apply_look` per part, and `prepare`'s G-buffer list mesh by mesh and part by
  part with batches split on (mesh, part); the shadow lists still push one whole-mesh entry from
  part 0's slot. In `feature.rs` the promoted character's parts (`apply_character_parts`, after
  `apply_character_look` in both ECS syncs). The export in `lib.rs`.
- Tests: `tests/crowd_parts.rs` (8 GPU tests). No existing test was edited or pinned: every
  existing `euc_char_render` test passes unchanged (R12).

Measured on lavapipe:
- the two-part bar against its two-part character twin, CHAR-07's four poses: 0.0000 of covered
  pixels differ and channels by at most 2 in the Normals, Depth and Albedo captures;
- ten members of the three-part bar: batches (part, first, count) (0, 0, 10), (1, 10, 10),
  (2, 20, 10), `stats().batches` 3 and `drawn` 10; a three-part member's shadow against the same
  mesh without submeshes, 0 of 1,844 texels differ in the renderer's shadow view and 0 of 822 in
  lighting's cascade, with equal `shadow_stats`;
- each part's interior (1,837 to 3,152 pixels at 512 × 512) on the body, the band at share 8, the
  switch at share 8 and the promoted character, for rows 0 and 1: worst 0.5/255; on the impostor
  with its outfit's bake: median within 0.5/255 and 100% of pixels nearer their own part's colour;
- without an outfit bake, a row-1 impostor's group is tinted grey times the row's tint
  exactly, and both parts' medians are within 0.5/255 of it; with B's bake the tint is the row's
  tint exactly and each part shows its own colour; unset, it goes back;
- a two-part member walking through the band and switching at 40 m: no hole or extra pixel on 105
  frames, and each part's body share of the common pixels within 0.0108 of its sixteenths (142
  part splits);
- 64 seeds over a four-row table through crowd, character and crowd again: 192 forms, 0
  mismatches of part materials or tint; on one seed the last crowd frame and the first character
  frame differ by 0/255 in each part's interior; a three-part character takes the look on parts 0
  and 1 and part 0's material on part 2, and a seed of `None` puts every part back;
- the split bar with one-material outfits, and with no table, against the same bar without
  submeshes: 0 differing pixels in Albedo, Normals and Depth.

Readings, recorded for a person:
- The tests' bakes use `atlas_px` 2048 (R5's stop condition allows up to 2048). At 1024 the
  switch form at 5 m showed a part pixel 1.52/255 from its colour, where the bake's texels blend
  the two parts across the 2-pixel interior margin.
- `apply_character_parts` gives a character part past the look the look's part 0, and with no
  look every part `SkinnedCharacter::material`, as R7 says; it runs only for character meshes of
  more than one part, so one-part characters are CHAR-26's path.
- The colour-test tiers follow CHAR-28's and CHAR-31's rigs (column at 6 m): the band and
  impostor forms at 6.3 m, the switch at 5 m; the 40 m switch uses a column at 60 m, and its
  check captures twice a decision, so it runs `r.char.crowd_switch_frames` at 32.
- The board (the eucalyptus MCP server) is not reachable from this container, so CHAR-32's
  board status and the CHAR-30 note are left for the reviewer.

Still open:
- Person check (VER-23): on a real GPU with real parted crowd content, outfits read per part on
  bodies, the promoted character and impostors with their own bake, and impostor colours match
  bodies through the band and a cap switch.
- Person check (VER-20): `bench_crowd_p5` with a three-part mesh, on a GPU with timestamps,
  against the LOD2 bone-texture row (≤ 0.20 ms, hard limit 0.40 ms). Parts make n draws and n×
  entries.
- The person checks of CHAR-07, CHAR-08, CHAR-25, CHAR-28, CHAR-29, CHAR-26 and CHAR-31 carry
  forward.
- Recorded for a person, not decided (R13): `MAX_CROWD_PARTS` is 8; n parts cost n draws a view,
  n slots a member and n entries in the crowd list; one bake an outfit, about three atlases each
  at the sizes CHAR-08 bakes; outfits without a bake fall back to the mesh's white bake, tinted as
  part 0; the row's tint multiplies every part; a character mesh with fewer parts than the crowd
  mesh takes the first ones; later parts have their own instance ids; translucent crowd parts are
  refused or drawn opaque, and alpha-cut ones wait for CHAR-35.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds;
Data formats: the variant table; Implementation status: part materials).

### CHAR-33 Skin on crowd bodies

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-32, CHAR-35, CHAR-02 | review |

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


**Built.** Provisional on: CHAR-32 and CHAR-35 (`review`), and through them CHAR-07, CHAR-08,
CHAR-25, CHAR-26, CHAR-28, CHAR-29, CHAR-31 (`review`) and ANIM-11 (`review`). As the Change list
says:
- `euc_char_render`: in `crowd.rs` `Crowds::set_skin` and `skin`, the member's profile, the
  link to the feature's `Characters` (set by `CharacterFeature::new` and `with_characters`, and
  by `crowds()` for a feature made by `Default`; profiles set before the link are recorded when
  it is made), each mesh's bind-pose curvature computed in `add_mesh`, the part-0 G-buffer word
  with the family, `CrowdRenderBatch::skin`, `BatchDraw`'s first curvature,
  `CROWD_SKIN_MODEL_WGSL` and `CROWD_SKIN_MODEL_CUT_WGSL` (`vs_crowd_skin_model` and
  `vs_crowd_skin_model_cut`, copies of `vs_crowd` and `vs_crowd_cut` with the curvature at
  location 6), and the curvature vertex layout. In `feature.rs` `Characters::record_skin_family`
  (the family tail of `set_skin`, which `Crowds::set_skin` calls with the crowd lock released),
  the `char.crowd_curvature` vertex buffer (written when a skin batch draws and a mesh was added,
  freed with the feature's buffers), the pipelines `char.crowd_skin_model` and
  `char.crowd_skin_model_cut`, `build_crowd` picking the pipeline by `(cut, skin)` and drawing a
  skin batch with `base_vertex` 0 and the pool bound at its mesh, the skin table written when a
  crowd skin batch draws and imported by `build_crowd` when no character has, and the crowd
  extract reading `CharacterSkin`. `CharacterSkin`'s rustdoc and the crate doc.
- Tests: `tests/crowd_skin.rs` (7 GPU tests) and the unit test
  `crowd_skin_model_vertex_is_vs_crowd_but_its_curvature`. No existing test, WGSL text, bind
  group layout, `Cargo.toml`, settings file or other crate changed: every existing
  `euc_char_render` test passes unchanged (R14). The R6 fallback was not needed: the offset draw
  passes on lavapipe and under the web profile with no validation error.

Measured on lavapipe:
- the headed bar against its character twin in family 5, CHAR-07's four poses (a 128 × 128 view
  0.9 m from the posed head): 0.0000 of covered pixels differ and channels by at most 2 in
  Albedo, Normals and Depth; the words differ on 0.0000 of the pixels both cover; every head
  pixel's slot is within 0.00 f16 steps of `curvature_slot(1 / 0.09)`;
- the face as a crowd body with no character in the scene: worst relative error 0.00235 against
  the skin model's CPU twin (bound 0.0034), 602 skin pixels, 44 lit past the terminator; the same
  face as a character has 602;
- bytes: no profile, never given and given then `None`, with `r.char.debug_view` `off` and
  `profile`: Albedo, Normals, Depth, Emissive and InstanceIds, the G-buffer's words and slots, a
  shadow view and the cascade are bit-identical; with A's profile, 45 pixels change word and 0
  pixels or texels change outside them, and the split bar's batches are equal;
- the head cut by the checker: the crowd and the twin each keep 0.500 of the head, every kept
  pixel `(1, 5)` with its slot, the batch `{ cut: true, skin: true }`;
- five ECS pedestrians in families 3, 7, 11, 15 and none, crowd, character, crowd, character,
  crowd: 10 promotions and 0 family mismatches; the family-7 head (314 pixels) is within the CPU
  twin's bound on the last crowd frame and the first character frame; family 9 and no component
  show the next frame;
- `profile`: the family-2 crowd head [255, 225, 25] equals the family-2 character's, family 9 is
  [250, 190, 212], a member without a profile is grey [187, 187, 187], and `off` restores the
  crowd's albedo byte for byte.

**⚠ PSO change.** Two new pipelines, `char.crowd_skin_model` and `char.crowd_skin_model_cut`,
with a new vertex buffer layout (the curvature at slot 1, location 6). No new bind group layout.
Every existing pipeline's shader text, layouts and states are unchanged. Character PSOs need a
one-time re-cook (R16).

Readings, recorded for a person:
- `CharacterFeature` derives `Default`, so the link is made in `new`, `with_characters` and the
  first `crowds()` call rather than in `Default` itself; a `Crowds` handle is only reachable
  through `crowds()`, so every handle game code holds is linked.
- The board (the eucalyptus MCP server) is not reachable from this container, so CHAR-33's board
  status is left for the reviewer.

Still open:
- Person check (VER-23): on a real GPU with real crowd content, pedestrians' faces and hands read
  as skin, as the promoted character's do. A promotion and a demotion show no shading pop on the
  skin. The dissolve into the impostor (whose skin is its bake's) is not noticed at 80 m.
- Person check (VER-20): `bench_crowd_p5` with skin on part 0 of a three-part mesh, on a GPU with
  timestamps, against the LOD2 bone-texture row (≤ 0.20 ms, hard limit 0.40 ms). A skin batch
  fetches one more vertex attribute.
- The person checks of CHAR-07, CHAR-08, CHAR-25, CHAR-26, CHAR-28, CHAR-29, CHAR-31, CHAR-32 and
  CHAR-35 carry forward.
- Recorded for a person, not decided (R16): the PSO change above; the profile is the
  pedestrian's (`CharacterSkin` or `Crowds::set_skin`), not the variant table's or the mesh's, so
  a game that wants skin to follow the seed picks it in its hook; skin goes on the first part
  only, as for characters; crowd impostors shade skin parts with the bake's albedo, with no
  pre-integrated falloff; under `profile`, a crowd body's later parts and members without skin
  stay grey, while a character's later parts show their material; `Characters::skin_family_conflicts`
  does not count crowd members; curvature is the bind pose's, in mesh units, so a scaled member
  keeps its unscaled curvature; skin batches draw with `base_vertex` 0 and the pool bound at the
  mesh; `vs_crowd` now has three pinned copies (`vs_crowd_cut`, `vs_crowd_skin_model`,
  `vs_crowd_skin_model_cut`), which ANIM-27 must change with it or fold into one function at the
  cost of a re-cook.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Skin;
Crowds; What to build 4 and 19; Implementation status: CHAR-02, CHAR-32, CHAR-35).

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

### CHAR-35 Alpha-cut crowd parts and their shadows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-32, CHAR-20, CHAR-25 | review |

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


**Built.** Provisional on: CHAR-32 and CHAR-25 (`review`), and through them CHAR-07, CHAR-08,
CHAR-26, CHAR-28, CHAR-29, CHAR-31 (`review`) and ANIM-11 (`review`). As the Change list says:
- `euc_char_render`: in `crowd.rs` a coverage per mesh part on `MeshEntry`, `set_part_coverage`,
  `part_coverage`, `part_domain` and the `pub(crate)` coverage counter, `CrowdRenderBatch::cut`,
  `BatchDraw`'s cut draw (its coverage and its 256-byte record in `char.crowd_cuts`),
  `CROWD_CUT_WGSL` (`vs_crowd_cut`, a copy of `vs_crowd` reading the cutoff from
  `crowd_cut.x`), the shadow lists split per part for meshes with a cut part (one draw a part
  for the uncut parts, then one entry a cut part), and the map frame's cut entries, cut draws and
  uncut ranges. In `casters.rs` the cut runs (members only in `instances`), `record_crowd`'s
  uncut ranges for split meshes and `record_crowd_cuts`, and `MapPipelines`' cut pipeline,
  layout and white coverage. In `feature.rs` the `char.crowd_cut` layout, the `char.crowd_cuts`
  buffer (written in `prepare` when the records change, freed in `destroy`), the pipelines
  `char.crowd_cut`, `char.crowd_depth_cut` and `char.crowd_map_depth_cut`, `build_crowd` and
  `build_crowd_shadow` switching pipeline and group 3 a cut draw, and the promoted character's
  crowd-given coverage (applied on a look change and on spawn, and again when the counter moves).
  The crate doc and the rustdoc of the coverage API (with the masked bake recipe).
- Tests: `tests/crowd_cut_parts.rs` (8 GPU tests), and the unit tests
  `crowd_cut_vertex_is_vs_crowd_but_its_cutoff` and
  `cut_parts_add_map_entries_but_count_members`. No existing test, WGSL text, `Cargo.toml`,
  settings file or other crate changed: every existing `euc_char_render` test passes unchanged
  (R13).

Measured on lavapipe:
- the carded bar against its cut character twin, CHAR-07's four poses: 0.0000 of covered pixels
  differ and channels by at most 2 in Albedo, Normals and Depth; with the checker both keep
  0.500 to 0.510 of R (5,590 to 15,655 pixels), with all-below 0.000 and with no coverage 1.000;
- its shadow against the twin's: IoU 1.0000 and depth gap 0 in the renderer's shadow view (card
  shadow region 2,280 texels) and in lighting's cascade (1,587 texels), uncut, checker and
  all-below; the region keeps 1.000, 0.500 and 0.000 in both;
- bytes: never cut, cut then `None`, and a cutoff of 0 are bit-identical in Albedo, Normals,
  Depth, InstanceIds, a shadow view and the cascade; with a second mesh beside it, cutting the
  card changes 423 pixels, all inside R, and 0 texels outside the card's shadow region in the
  shadow view and the cascade;
- each form of a cut member at 6.3 m (R 4,991 pixels; the switch at 5 m, 7,960): body 0.501,
  band 0.501 (agreement 0.996), switch 0.500 (0.997), impostor 0.499 (0.992) and promoted
  character 0.501 (1.000);
- no hole or extra pixel through the band and a 40 m switch on 105 frames;
- the masked impostor's shadow keeps 0.503 of the unmasked bake's card shadow region (2,314
  texels), against the cut body's 0.497;
- 16 seeds through crowd, character and crowd again: 32 promotions, 0 coverage mismatches; on one
  seed the last crowd frame and the first character frame differ in 0 of R's 4,014 pixels.

**⚠ PSO change.** Three new pipelines: `char.crowd_cut`, `char.crowd_depth_cut` and
`char.crowd_map_depth_cut`, and one new layout, `char.crowd_cut`. Every existing pipeline's
shader text, layouts and states are unchanged. Character PSOs need a one-time re-cook (R15).

Readings, recorded for a person:
- The twin test draws at 512 × 512, the ruling's largest view: at 256 the pose (0.3, 2.2) left R
  at 1,398 pixels, under the 1,500 floor. The bakes use `atlas_px` 2048 and `supersample` 2.
- The board (the eucalyptus MCP server) is not reachable from this container, so CHAR-35's board
  status is left for the reviewer.

Still open:
- Person check (VER-23): on a real GPU with real crowd content (hair cards, lace), cut parts read
  as cut on bodies, the band and switch, the promoted character and outfit impostors, with the
  holes in shadows under a low sun. A cut part at 80 m does not shimmer more than its impostor.
- Person check (VER-20): `bench_crowd_p5` with one cut part on a three-part mesh, on a GPU with
  timestamps, against the LOD2 bone-texture row (≤ 0.20 ms, hard limit 0.40 ms). A cut batch
  discards in the fragment stage, which loses early depth.
- The person checks of CHAR-07, CHAR-08, CHAR-25, CHAR-26, CHAR-28, CHAR-29, CHAR-31 and CHAR-32
  carry forward.
- Recorded for a person, not decided (R15): the PSO change above; the coverage belongs to the
  crowd mesh part, not the outfit, so every outfit of a mesh shares a part's cut (CHAR-23 is the
  long-term fix); a mesh with u uncut and c cut parts draws u + c shadow draws a view and holds
  1 + c shadow entries a casting member; the impostor's holes are only as fine as its bake, and
  the game passes the coverage texels to the bake; a promoted character's crowd-given coverage is
  owned by the feature while the look applies and follows the look; a coverage with cutoff 0 does
  nothing on a crowd part; cut parts cull back faces in the G-buffer and cast both faces, as
  characters' cut parts do; crowd impostors' holes reach lighting's maps only with CHAR-30.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds;
Implementation status: part domains, CHAR-32).

### CHAR-41 Garments driven by animation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-11, CHAR-18 | review |

**Goal.** A game dresses an animated character once. After that the client steps the garment every tick
against the character's body, in the world's wind, at the player's cloth quality, and does almost nothing
for a garment nobody sees.

**Read first.** `reviews/p5/char41-44-ruling.md`, D2 to D8. `euc_char_render/src/cloth.rs`, all of it.
`euc_client/src/character_poses.rs` (the pattern to copy) and `crowd_frames.rs`. `euc_animation/src/ecs.rs`:
`AnimationPlugin::install`, `placement_of`, `model_placement_of`, `palette_system`; `ragdoll.rs`:
`CapsuleEnd`, `RagdollRig`. `euc_physics/src/cloth.rs`: `ClothCollider`, `ClothQuality`; `tick_interp.rs`:
`drawn_snaps`. `euc_weather/src/lib.rs`: `WindField::sample`. `euc_gameplay/src/shake.rs`:
`ShakeSettingsFeed`.

**Change.** New `euc_client/src/character_cloth.rs`, `tests/character_cloth.rs`,
`tests/character_cloth_alloc.rs`. Edited: `euc_client`'s `lib.rs`, `character_poses.rs` (step 1) and
`Cargo.toml` (`dep:euc_weather` under `world`; `euc_client` is L5 and `euc_weather` L3, so `layers.ron` does
not change); `euc_char_render`'s `cloth.rs` and `lib.rs` (`cloth_uses`); `euc_physics`' `cloth.rs`
(`ClothQuality::from_value`). Docs: the guide (`docs/guide/characters-3d.md`), both module specs'
Implementation status, `progress.md`, this section.

**API.**

```rust
// euc_physics
impl ClothQuality {
    /// `physics.cloth_quality` from its value; `High` when missing or unknown.
    pub fn from_value(value: Option<&SettingValue>) -> ClothQuality;
}

// euc_char_render
/// How the last prepared frame used the garment of an entity's character.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClothUse {
    pub entity: Entity,
    /// A view or shadow map saw the character, at a LOD and from a mesh that draw its garment.
    pub shown: bool,
}
impl Characters {
    /// Replaces `out` with one entry an entity that wore a `CharacterCloth` in the last prepared
    /// frame, sorted by entity. One without an entry has not been drawn yet.
    pub fn cloth_uses(&self, out: &mut Vec<ClothUse>);
}

// euc_client
/// The `Tick` system that steps garments, after `anim.sockets`. A game's system that changes a pose
/// after animation goes before it.
pub const CHARACTER_CLOTH: &str = "client.character_cloth";

/// A capsule of the body, in the space of its joint, in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClothCapsule { pub joint: u16, pub from: Vec3, pub to: Vec3, pub radius: f32 }

/// What a character's garment rests on, and how much of the wind reaches it.
#[derive(Clone, Debug, PartialEq)]
pub struct ClothBody {
    pub capsules: Vec<ClothCapsule>,
    /// 1 in the open, 0 indoors: the game sets it.
    pub wind_share: f32,
}
impl Component for ClothBody {}
impl ClothBody {
    pub fn new(capsules: Vec<ClothCapsule>) -> Self; // wind_share 1
    /// The capsules of a ragdoll rig, which most characters already have.
    pub fn from_ragdoll(rig: &RagdollRig) -> Self;
}

/// The player's cloth quality, published by a settings listener and read each tick. Clones share it.
#[derive(Clone, Debug, Default)]
pub struct ClothQualityFeed { /* Arc<AtomicU8> */ }
impl ClothQualityFeed {
    pub fn publish(&self, quality: ClothQuality);
    pub fn publish_from(&self, get: &dyn Fn(&str) -> Option<SettingValue>);
    pub fn latest(&self) -> ClothQuality; // High before the first
}

/// Counts of the last tick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharacterClothStats { pub stepped: u32, pub carried: u32, pub errors: u32, pub last_error: Option<String> }
impl Resource for CharacterClothStats {}

/// Adds `CHARACTER_CLOTH` to `Tick`, once a world. Install it after `AnimationPlugin`.
pub fn install_character_cloth(world: &mut World, characters: &Characters, quality: &ClothQualityFeed);

/// Dresses an animated entity: makes its cloth at rest at the pose it has now, and inserts it and `body`.
pub fn wear_garment(
    world: &mut World,
    entity: Entity,
    part: &Arc<ClothPart>,
    desc: &CharacterClothDesc,
    body: ClothBody,
) -> Result<(), CharacterError>;
```

**Steps.**
1. One private helper gives an entity's skeleton: its `AnimGraphInstance`'s, else its `MotionMatcher`'s
   database's, as `anim.palette` does. `write_character_poses` uses it too. Today it asks for an
   `AnimGraphInstance`, so a matched character gets a palette and no `CharacterPose`.
2. `cloth_uses`. `Garment::ecs: bool` becomes `Option<u64>`, the entity. `draw` records, for each ECS
   garment, whether the character was seen, at `Hero` or `Near`, and drawn from the garment's mesh. A
   position that is not finite does not make it unshown.
3. The system, exclusive, `.after("anim.sockets")`, the last of animation's systems. Its scratch keeps the
   query states, the rows, the capsules' last centres and, by entity, the snap count and the tick it last
   handled. For each entity with `CharacterCloth`, `SkinnedCharacter`, `Pose` and a skeleton, without
   `CrowdFrame`:
   - Rows: `Pose::write_palette` at `model_placement_of`, relative to `WorldPos::ORIGIN`, from the entity's
     **`Pose`**. Never from `CharacterPose`, which is a frame's blended pose and is a tick old here.
   - `ClothPose`: the entity's `WorldTransform` and `SkinnedCharacter::scale`.
   - Capsules: `Pose::model_transforms`, then `placement_of` and the scale, about the entity's origin. The
     shape is `ClothShape`'s capsule, turned to lie along `to - from`. The velocity is the centre's move
     over `dt`; it is zero on a first tick and on any tick that carries.
   - Wind: `WindField::sample` at the entity, altitude 0, at `WorldClock::seconds()` (0 with no clock),
     times `wind_share`. No field is no wind.
   - `dt`: `PhysicsWorld`'s `tick_dt()`, as `anim.evaluate` takes it.
4. What each garment does this tick:

   | Case | Calls |
   |---|---|
   | Shown, or never drawn yet | `step` |
   | First tick with it, a changed snap count, a tick missed (it was a crowd member), or a move over `CLOTH_CARRY_DISTANCE_M` | `teleport`, then `step` as above |
   | Drawn before and not shown | `teleport` only: no simulation; it hangs as it did and its pins stay on the body |
   | A refused call | counted, `last_error` names the entity; the cloth holds, and the tick goes on |

   `ClothPose` is refused for a scale that is not uniform. A garment whose positions stop being finite is
   `reset`.
5. The steps run with `SimJobs`' `parallel_chunks_mut`, one garment a part; with no `SimJobs`, on the
   caller. Everything read from the world is copied to the scratch first. Quality is set with
   `sim_mut().set_quality`.
6. Guide: a "Give it a cape" section (submesh, pins, anchor, `ClothBody::from_ragdoll`, `wear_garment`, the
   installer and the settings listener), and line 147 loses its CHAR-41 clause.

**Tests.** `tests/character_cloth.rs`, on lavapipe where a frame is needed. The character is a generated
skinned figure with a 20 × 30 cape and a walking clip. No bound comes from a run.
- `the_cape_follows_the_ticks_pose`: after each tick every pin in model space is, bit for bit, the CPU skin
  of the entity's `Pose`. At `TickAlpha` 0.5 `CharacterPose` differs from it by more than 1 mm at a pin at
  least once in the walk. Control: stepping from `CharacterPose` fails the first check.
- `the_body_keeps_the_cape_out`: over 300 walking ticks no particle that is not a pin, nor beside one, is
  deeper than 1 mm inside any capsule at the tick's end. Control: with an empty `ClothBody` some particle is
  over 20 mm inside.
- `capsules_move_with_scale_and_facing`: at scale 1.5 and `ModelFacing(PI)` each collider's ends are the
  joint's world transform applied by hand, within 1e-4 m; its velocity is the centre's difference over `dt`.
- `wind_and_shelter`: with no `WindField` and with `wind_share` 0 the cape has the same bits; with 1 in 8
  m/s its lower edge moves downwind by more than a tenth of its length in 2 s.
- `quality_reaches_the_simulation`: a published `low` and `high` give the bits of a `ClothSim` set to each
  by hand.
- `a_snap_carries_the_cape`: after `PreviousTransform::snap` and a 10 m move (under the 16 m that carries by
  itself), the cape's shape about its anchor before that tick's step is the last tick's within 1e-4 m.
  Control: with the snap check off it is not.
- `an_unseen_cape_costs_no_step`: turned out of every view it is `carried`, its pins still on the body bit
  for bit; the tick after the frame that shows it again counts it `stepped`. One never drawn is stepped.
- `a_crowd_member_is_left_alone_and_carried_back`; `a_refused_garment_does_not_stop_the_others`.
- `a_matched_character_is_posed`: a `MotionMatcher` with no graph gets a `CharacterPose` and a stepped
  garment.
- `workers_do_not_change_a_bit`: 12 characters, 120 ticks, with 0, 1 and 4 workers: equal positions.
- `installs_once`, and no garment means no write to the world but the stats.
- `tests/character_cloth_alloc.rs`, no libtest harness: warm ticks with 1 and with 16 characters make the
  same number of allocations, and at most four.

**Settings.** None new. `physics.cloth_quality` says `live: true` today and only `ClothSim`'s own tests read
it; with this WP that is true. **Goldens.** None.

**Done when.** `cargo test -p euc_client -p euc_char_render -p euc_physics`, `cargo run -p xtask --
check-server`, and the merge check pass.

**Review.** Two parts.
- Code: the pose is the tick's; nothing here can reach a state hash, snapshot or server; the lock on
  `Characters` is held only to copy `cloth_uses`. Report the measured cost of 40 capes at `Medium` and at
  `High`, with the machine, against the 0.6 ms target; VER-20 decides it, not this WP.
- **Look** (D12 of `reviews/p5/char11-expansion-ruling.md`): `EUC_CAPE_SHOTS=<dir>` makes the test write
  PNGs of standing, walking, running, a sharp turn, a stop and a landing, from behind and from the side,
  eight frames each. An agent who did not write the code opens them and says in the PR what it saw: the cape
  hangs from the shoulders, trails and settles, does not cross the body, does not flicker or jump. A failure
  goes back; it is not a golden.

**Still open (write these down, do not build them).** The ground and walls do not hold a cape: only the body
does. A garment that comes back into view starts from the shape it left with. No limit on how many garments
step in a tick. A garment can pass through itself: `ClothSettings::self_collision` is off by default.

**Built.** `euc_client`'s `character_cloth` (feature `world`), as planned, with these differences, all
accepted in `reviews/p5/char41-review.md`:
- `CharacterCloth::positions()` was added so that a test or a game can read the simulated shape.
- `the_body_keeps_the_cape_out` has a wind of 5 m/s from behind, which presses the cape on the body, and a
  running pace besides walking.
- `a_snap_carries_the_cape` compares the shape after the tick's step, not before it.
- A garment that was refused is carried on its next good tick, so it does not sweep across the gap.
- A capsule's radius follows the entity's scale and not a joint's own scale.
- `wear_garment` places the garment on the rest pose when the character has no pose yet.
- The look check's side camera is three-quarter, since a cape seen edge-on is a line.

Cost of 40 capes, all stepped, as the median of a whole tick on 4 vCPUs of an Intel Xeon at 2.10 GHz
(release build; without capes the tick takes 0.10 ms):

| Quality | 3 workers | No workers |
|---|---|---|
| `Medium` | 1.6 ms | 4.9 ms |
| `High` | 2.6 ms | 8.5 ms |

The target is 0.6 ms, so this is over it; VER-20 decides. The look was accepted by the Decision Maker
(2026-12-27, `reviews/p5/char51-review.md`) from pictures taken after CHAR-51, on lavapipe: the cape hangs
from the shoulders, trails, settles and does not cross the body, flicker or jump. Not judged: a real GPU,
frames between ticks, running faster than 4 m/s, and wind.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), Goals item 12;
[physics.md](../../modules/simulation/physics.md), Cloth.

### CHAR-42 Garments on lighter meshes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-36, CHAR-41, CHAR-43 | review |

**Goal.** A character with a lighter mesh at the near LOD keeps its simulated cape there. One simulation,
made from the full mesh, moves the garment of every mesh the character is drawn from.

**Read first.** `reviews/p5/char41-44-ruling.md`, D20 to D22. `euc_char_render/src/cloth.rs`; `feature.rs`:
`CharacterLods`, `set_mesh_lods`, `lod_mesh`, `own_part`, `place_all`; `tests/mesh_lods.rs`.
`euc_asset_pipeline/src/mesh.rs`: `simplify_mesh`, whose vertices are always vertices of the full mesh.

**Change.** `euc_char_render`'s `cloth.rs` and `lib.rs`; `tests/cloth.rs`, new `tests/cloth_lods.rs`,
`cloth_alloc.rs`; `euc_client`'s `garment.rs` (step 5). Docs: the spec's status, the guide, `progress.md`,
this section. Not `lod.rs`, the LOD table, caps or hysteresis, `feature.rs` beyond a line or two, or any
shader.

**API.**

```rust
/// The garment's submesh in a lighter mesh of the same character.
#[derive(Clone, Copy)]
pub struct ClothLodMesh<'a> {
    pub mesh: CharacterMeshId,
    /// What `add_mesh` made the mesh from.
    pub data: &'a MeshData,
    pub part: u32,
}
impl Characters {
    /// `cloth_part`, drawn from these lighter meshes too. Refuses what `cloth_part` refuses of each, one
    /// mesh twice, and a vertex too far from the full garment to follow it, which it names.
    pub fn cloth_part_with_lods(
        &self,
        mesh: CharacterMeshId,
        data: &MeshData,
        part: u32,
        lods: &[ClothLodMesh<'_>],
    ) -> Result<Arc<ClothPart>, CharacterError>;
}
impl ClothPart {
    /// Whether the garment is drawn from the simulation on `mesh`.
    pub fn draws(&self, mesh: CharacterMeshId) -> bool;
}
```

**Steps.**
1. What `rebuild` needs (mesh, first vertex, triangles, normal groups, authored vertices, tangents) moves
   into a private `Surface`. A `ClothPart` has its own and one for each LOD. `rebuild`'s signature and bits
   do not change.
2. Binding, made once with the part. For each **place** of a LOD's garment (a weld, not a vertex, so seams
   stay closed) the nearest point on the full garment's bind triangles: three corners, three weights, and
   what is left over, held in the triangle's own frame (first edge, normal, their cross). Only triangles
   that face the way of one of the place's authored normals count, so a lining does not take the outside; if
   none does, all count. Equal distances take the lower triangle. The left-over may be at most a tenth of
   the garment's bind sphere's radius.
3. Drawing. `draw` picks the surface of the mesh `c.drawn` names. For a LOD it places each vertex from its
   three simulated corners, plus the left-over turned with the triangle (nothing when the triangle is flat),
   then rebuilds. `Garment::vertices` has room for the largest surface from the start.
4. A change of mesh is no motion of the cloth's own, as CHAR-36 has it for the body: the garment is `still`
   on that frame. The culling sphere stays the simulated positions', which hold a LOD's vertices to within
   the left-over; grow it by the largest one. `cloth_uses` counts a character on a bound LOD as shown.
5. `GarmentDef` gains `lods: [(mesh: "ranger_lod1", material: "cape")]`, default empty, still version 1, and
   `Garment` the found list.

**Tests.** `tests/cloth_lods.rs`. No bound comes from a run.
- `a_simplified_lod_follows_exactly`: a LOD whose vertices are a subset of the full garment's draws each at
  that vertex's simulated position within 5e-6 m, over a swinging cape.
- `an_authored_lod_follows_the_surface`: a LOD of other vertices on a flat sheet, 5 mm off it. Bent on a
  cylinder of radius 0.5 m, each vertex is within `h²/(8R)` (h the full mesh's longest edge) plus 0.1 mm of
  the cylinder 5 mm out.
- `a_rigid_move_moves_a_lod_rigidly`: any rotation and shift, the left-over included, within 1e-5 m.
- `a_lod_seam_stays_closed` and `a_lining_stays_inside`: the second with two layers 2 mm apart. Control:
  without the facing rule a lining vertex binds to the outside.
- `the_near_mesh_draws_its_garment`: at `Near` `cloth_stats` counts it drawn, not skinned, and `cloth_uses`
  shows it. Control: `cloth_part` alone skins it, as `lods_and_bad_input_fall_back` has today, which still
  passes.
- `changing_mesh_is_no_motion`; `every_drawn_vertex_is_in_the_bounds`; `each_refusal_is_named`.
- `garments_without_lods_do_not_change`: CHAR-11's tests pass as they are.
- `cloth_alloc.rs`: warm frames that alternate between two meshes allocate nothing.

**Settings.** None. **Goldens.** None.

**Done when.** `cargo test -p euc_char_render -p euc_client`, also `-p euc_char_render` under
`EUC_RHI_WEB_PROFILE=1`, and the merge check pass.

**Review.** Report the time to bind 600 LOD vertices to 1,102 triangles, and `MAX_CLOTH_VERTICES` to twice
as many triangles; over a second in release, sort the triangles along one axis first. Nothing here changes
which LOD a character gets.

**Built.** As planned. The triangles are sorted along the garment's longest axis from the start, since a search
through all of them grows with the square of the garment. Binding took, in release on one core of a 2.10 GHz Xeon,
2.4 ms for 600 vertices to 1,102 triangles and 292 ms for 16,384 (`MAX_CLOTH_VERTICES`) to 32,258. Differences:
- The tests of binding and placing (`an_authored_lod_follows_the_surface`, `a_rigid_move_moves_a_lod_rigidly`,
  `a_lod_seam_stays_closed`, `a_lining_stays_inside`) are unit tests in `src/cloth.rs`: they need shapes that no
  simulation makes. `the_search_misses_nothing` holds the sorted search to a plain one.
- A frame of the renderer allocates, so `cloth_alloc.rs` cannot count frames that change mesh.
  `changing_mesh_makes_no_room`, a unit test, checks instead that a garment's lists keep their place and capacity.
- `Garment::lods` is a list of (mesh, submesh). `GarmentDef::check` prepares the lighter meshes as the cook does
  too, and `a_lighter_mesh_wears_the_garment` binds one that `simplify_mesh` made.
- What is left over keeps its length where a joint's scale has grown the garment.

**Still open.** Nothing: the cut to the skinned mesh past `Near` is CHAR-48's, built.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), LOD selection.

### CHAR-43 Authored garments

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-41, CHAR-44 | review |

**Goal.** An artist paints where a cape is held, names it by its material, and writes a short text file
beside the model. The game loads the pair, and no vertex number appears in code.

**Read first.** `reviews/p5/char41-44-ruling.md`, D16 to D19. `euc_asset_pipeline/src/mesh.rs`:
`optimize_mesh`, `vertex_key`; `ir.rs`: `SceneIr`, `Submesh`; `content.rs`: `Content::scene`,
`Content::text`. `euc_char_render/src/appearance.rs` (the RON pattern). `euc_animation/src/ragdoll.rs`:
`CapsuleEnd`, `RagdollRig::new`. `euc_client/src/scene_spawn.rs`: `mesh_data_from_ir`.

**Change.** New `euc_client/src/garment.rs`, `tests/garment.rs`. Edited: `lib.rs`; the guide. Docs: the
module spec's Implementation status and Data formats, `progress.md`, this section. No importer, cooked
format, cache key, processor or crate changes: the file is `<name>.garment.ron`, which cooks as RON data
today, and the painted colours are already in the cooked mesh.

**The file (version 1).** Every field of `cloth` may be left out, and is then `ClothDesc::new`'s.

```ron
(
    version: 1,
    mesh: "ranger",            // may be left out when the scene has one skinned mesh
    material: "cape",          // the submesh with this material is the garment
    anchor: "spine_03",
    pinned: Painted(channel: Red, over: 0.5),
    // or: Weighted(joints: ["clavicle_l", "clavicle_r"], over: 0.9)
    cloth: (density: 0.4, bend_compliance: 0.3, thickness: 0.015),
    sheen: Some((amount: 0.5, roughness: 0.6)),
    body: [
        (joint: "spine_03", end: Joint("neck_01"), radius: 0.15),
        (joint: "thigh_l", end: Offset((0.0, -0.40, 0.0)), radius: 0.09),
    ],
)
```

**API.**

```rust
pub const GARMENT_VERSION: u32 = 1;

pub enum PaintChannel { Red, Green, Blue, Alpha }
pub enum GarmentPins {
    /// Vertices whose painted colour is over the value.
    Painted { channel: PaintChannel, over: f32 },
    /// Vertices whose weights on these joints add up to more than the value.
    Weighted { joints: Vec<String>, over: f32 },
}
pub struct GarmentCapsule { pub joint: String, pub end: CapsuleEnd, pub radius: f32 }
/// `ClothDesc`'s tunable values, each optional.
pub struct GarmentCloth { /* stretch_compliance, max_stretch, bend_compliance, substeps, density,
                             thickness, friction, self_collision, damping, air_drag */ }

/// A garment as authored: a `.garment.ron` file. Unknown fields are refused.
pub struct GarmentDef { /* the fields above */ }
impl GarmentDef {
    pub fn from_ron(text: &str) -> Result<Self, GarmentError>;
    pub fn to_ron(&self) -> Result<String, GarmentError>;
    /// Finds it in the scene as loaded. Needs no GPU, so a game's tests can check its files.
    pub fn bind(&self, scene: &SceneIr, skeleton: &Skeleton) -> Result<Garment, GarmentError>;
}

/// A garment found in its scene.
pub struct Garment {
    /// Its mesh in `SceneIr::meshes`, and its submesh there.
    pub mesh: usize,
    pub part: u32,
    /// For `wear_garment`.
    pub desc: CharacterClothDesc,
    pub body: ClothBody,
    /// For the part's `PartLook`.
    pub sheen: Option<ClothSheen>,
}
// GarmentError names what is wrong and where: the field, joint, material or vertex.
```

**Steps.**
1. The types, with `validate` in `from_ron`: version, finite values, radii above 0, `over` in 0..1, at most
   `MAX_CLOTH_COLLIDERS` capsules, and `cloth` by `ClothDesc`'s own rules.
2. `bind`. The submesh by its material's name; none, or two, is an error that lists the names there are. The
   anchor and the joints by `Skeleton::find`. `pinned` holds every vertex of the submesh the rule picks, by
   its number in the mesh as loaded; the simulation already joins those at one place. No vertex picked, or
   all of them, is an error. `Painted` on a mesh without colours is an error that says so. Capsule ends are
   found as `RagdollRig::new` finds them.
3. The run rule, here as well as in `ClothPart`, so it is found without a GPU: a submesh that shares a
   vertex with another names the vertex, its position and the other material, and says to separate the
   pieces in the modelling tool.
4. Guide: "Give it a cape" uses the file. How to paint the pins, name the material, and check the file in a
   test.

**Tests.** Scenes are built in the test as glTF bytes with `COLOR_0` and skins, so no asset is added.
- `the_cook_renumbers_and_the_pins_follow`: the scene is loaded loose and from a cooked package. The pinned
  vertices' positions are the same set, which is the authored set; the vertex numbers differ. Control: the
  loose numbers used on the cooked mesh pick other positions.
- `painted_and_weighted_pins_pick_what_is_authored`, the threshold included: a value equal to `over` is not
  picked. Colours are stored in 16 bits, so test values stay 2^-14 clear of it.
- `each_mistake_is_named`: one case for every refusal above; the message holds the offending name.
- `the_file_round_trips`, `unknown_fields_and_versions_are_refused`, `left_out_values_are_the_defaults`.
- `an_authored_cape_is_the_coded_one`: `bind`, `cloth_part` and `wear_garment` give, over 60 ticks, the bits
  of the same garment named in code.
- `capsules_match_a_ragdolls`: the same joints, ends and radii as a `RagdollProfile` give
  `ClothBody::from_ragdoll`'s capsules.

**Settings.** None. **Goldens.** None.

**Done when.** `cargo test -p euc_client -p euc_asset_pipeline` and the merge check pass.

**Review.** No vertex number crosses the file. A model with no garment file loads as before.

**Built.** As planned; `validate` is public and a game may call it on a `GarmentDef` made in code. A file of a later
version is refused for its version, whatever new fields it has. The refusals also cover a mesh whose garment has
a vertex no triangle uses between its own, and one over `MAX_CLOTH_VERTICES`. `cloth` is checked by making the
smallest cloth of its values, so the rules are `ClothSim::new`'s and are written once. `ClothSheen` gained serde.
`euc_client`'s `world` feature names `ron` and `serde` directly; it linked both already through
`euc_char_render`. The review found that a garment whose edge
lies on the body's binds from the source files and is refused in the cooked game, where the cook joins the two:
`GarmentDef::check` is `bind` on both, for a game's test, and the error and the guide say to move the edge a
millimetre off. The nine tests are in `tests/garment.rs`. The importer puts a skin's joints in an order of its
own, so the tests, as a game must, find joints by name.

**Still open.** One garment a character. The cook does not check a garment file against its model: the
pipeline is below the crates that know garments, so a game's test does. No preview in the studio.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), Goals item 12.

### CHAR-47 Materials and looks per part on ECS characters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | CHAR-19, CHAR-20, CHAR-39, CHAR-44 | review |

**Goal.** An entity's `SkinnedCharacter` can wear a red cape over a grey coat. Filed by
`reviews/p5/char41-44-ruling.md`, D15: today an ECS character draws its whole mesh in one material, and the
per-part calls need a `CharacterId` that an entity's character never gives out. So the garments CHAR-41
steps could have neither a colour nor a sheen of their own.

**Read first.** `euc_char_render/src/feature.rs`: `sync_ecs`, `apply_character_parts`,
`apply_character_coverage`, `set_part_materials`, `set_part_maps`; `components.rs`.

**Change.** `euc_char_render`'s `components.rs`, `feature.rs`, `lib.rs`; new `tests/ecs_parts.rs`. Docs: the
guide's "Not built yet" and texture paragraphs, `draw-a-crowd.md`'s link to them if it changes, the module
spec's status, `progress.md`.

**API.**

```rust
/// One part of a character: its material, maps, coverage and sheen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartLook {
    /// `None` is the `SkinnedCharacter`'s material.
    pub material: Option<MaterialId>,
    pub maps: PartMaps,
    pub coverage: Option<PartCoverage>,
    pub sheen: Option<ClothSheen>,
}

/// The looks of a character's parts, by submesh of its mesh, beside a `SkinnedCharacter`. Parts past the
/// list draw in the character's material. Share one between characters that dress alike.
#[derive(Clone, Debug, PartialEq)]
pub struct CharacterParts(pub Arc<[PartLook]>);
impl Component for CharacterParts {}
```

**Steps.**
1. Extract copies the `Arc`. `sync_ecs` compares it with the last one by pointer, then by value, and applies
   it at spawn and on a change through the existing calls. Entries past the mesh's parts are ignored, and so
   is an invalid coverage or sheen: extraction never fails a frame.
2. Removed or shortened: the parts it had set go back to the character's material and to no maps, coverage
   or sheen.
3. A character that wears a crowd look (`CrowdCharacter` with a seed) keeps the crowd's materials, coverage
   and maps, and this component is ignored. When the look goes away, the component applies.

**Tests.** `an_entitys_parts_draw_like_the_handles`: every G-buffer target is bit-identical to a
`spawn_parts` character given the same looks. `a_change_and_a_removal_reach_the_frame`.
`a_crowd_look_wins_and_gives_way`. `short_long_and_bad_lists_do_no_harm`.
`a_character_without_the_component_is_untouched`: bit-identical, with no new GPU-scene instance.
`a_garment_keeps_its_parts_look`: with a `CharacterCloth` on part 1, drawn from the simulation and skinned.

**Settings.** None. **Goldens.** None.

**Done when.** `cargo test -p euc_char_render -p euc_client` and the merge check pass.

**Review.** An unchanged component costs a pointer compare a frame and no upload. CHAR-23 later reads the
maps and the coverage from the material; the material and the sheen here stay.

**Built.** As planned, plus `CharacterParts::new`. `a_garment_keeps_its_parts_look` is in `tests/cloth.rs`, whose
rig it needs; the rest are in `tests/ecs_parts.rs`. A material id the scene never gave out falls back to the
character's own. The id of a material that was removed cannot be told from a live one: the part draws in the
default material until the scene gives that id to the next material added, and then in that one. A game must not
insert a look that names a removed material. One fault found on the way and mended: after a crowd look went away, a
change of the character's own material reached only its first part.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), part materials
(CHAR-19).

### CHAR-48 Garments ease into the skinned mesh, and pins follow the body's skinning

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-42 | review |

**Goal.** A cape does not jump when its character walks out of cloth range, and its collar stays on the
shoulders of a character skinned with dual quaternions. Split from CHAR-42 by
`reviews/p5/char41-44-ruling.md`, D21; both halves need the same thing, a CPU skin with the character's own
method.

**Read first.** `euc_geometry/src/skinning.rs`: `SKIN_WGSL` (`skin_linear`'s and `skin_dq`'s rules),
`skin_point_dq`, `instance_method`. `euc_char_render/src/lod.rs`: `classify`, `classify_from`,
`LOD_HYSTERESIS`; `cloth.rs`: `ClothPart::skin`, `draw`.

**Change.** `euc_geometry/src/skinning.rs`; `euc_char_render`'s `cloth.rs`, `lod.rs` (one pure function),
`feature.rs` (one stored value); `euc_client/src/character_cloth.rs`; their tests. Not the LOD table, caps
or hysteresis, nor any shader. Docs: the spec's status, `progress.md`, CHAR-11's "Still open".

**API.**

```rust
// euc_geometry
/// Position, normal and tangent of one vertex skinned on the CPU from joint rows, by `geo.skin`'s rules for `method`.
pub fn skin_vertex_rows(
    vertex: &SkinnedVertex, joints: [u16; 4], weights: [f32; 4], rows: &[[f32; 12]], method: SkinningMethod,
) -> [Vec3; 3];

// euc_char_render
impl CharacterLodChain {
    /// How much of a garment is the simulation's at `distance`: 1 up to 0.8 of the distance where the table
    /// leaves the near LOD, 0 from 0.9 of it, smooth between.
    pub fn cloth_share(&self, tier: CharacterTier, distance: f32) -> f32;
}
impl CharacterCloth {
    /// How the pins are skinned from the next tick on: the character's own method. Linear until set.
    pub fn set_skinning(&mut self, method: SkinningMethod);
}
// `ClothUse` gains `skinning: SkinningMethod`. `ClothStats` gains `eased`, those drawn with a share below 1.
```

**Steps.**
1. `skin_vertex_rows`, line for line the shader's, both methods. `ClothPart::skin` becomes a call to it.
2. `cloth_share`. It must be 0 before a character can come back to `Near`, which hysteresis puts at 1/1.1 =
   0.909 of the edge. The edge depends on the tier; `Minimal` has none and gives 0.
3. `classify` stores each character's share. In `draw`, a share of 1 is today's path bit for bit. Between,
   position, normal and tangent are mixed with the vertex skinned from the character's rows this frame, and
   normal and tangent made unit length again. At 0 the garment is skinned and not shown, so CHAR-41 stops
   stepping it.
4. The client system calls `set_skinning` with the method `cloth_uses` reports.

**Tests.**
- `cpu_rows_match_the_pass`: both methods, against `Skinning::read`, by the tolerance the crate's CPU
  reference tests use.
- `the_share_ends_before_the_lod_does`: for each tier and for distances at every 0.1% round the edge, a
  share above 0 means `Hero` or `Near` with and without hysteresis. It is 1 at 0.8 of the edge, 0 at 0.9,
  and never rises.
- `walking_away_moves_no_vertex_far`: a held cape blown 0.4 m off its skinned place, the character stepped
  away 1 cm a frame through the band. No vertex moves in model space by more than `1.5 × 0.4 × 0.01 / (0.1 ×
  edge) + 1e-4` m a frame, the steepest slope of the curve. Control: without the easing one moves over 0.3
  m.
- `up_close_nothing_changes`: at a share of 1 the frame is bit-identical to CHAR-42's.
- `pins_stay_on_a_dual_quaternion_body`: a pin weighted to two joints with one at 90° is within 1e-4 m of
  the drawn body's vertex. Control: linear is over 50 mm away on the same arm (CHAR-11 measured up to 88
  mm).
- `cloth_alloc.rs`: a warm frame inside the band allocates nothing.

**Settings.** None. **Goldens.** None.

**Done when.** `cargo test -p euc_geometry -p euc_char_render -p euc_client`, also `-p euc_char_render`
under `EUC_RHI_WEB_PROFILE=1`, and the merge check pass.

**Review.** An agent who did not write it opens eight frames of a caped character walking through the band.

**Built.** As planned, with `Skinning::palette_rows`, which copies the palette a character is drawn with this frame.
- `ClothUse::skinning` carries the method. Before a garment's first frame the tick takes what its mesh is set to
  (`mesh_skinning`), and linear where that is nothing (`pins_follow_the_characters_method`, in `euc_client`).
- A warm frame in the stretch is held to no allocation as CHAR-42's change of mesh is, by
  `changing_mesh_makes_no_room`, for the reason given there. The palette goes into a list the store keeps.
- The other tests are in `euc_geometry/tests/skinning.rs`, `src/lod.rs` and `tests/cloth_lods.rs`. The farthest a
  vertex moved in a frame of `walking_away_moves_no_vertex_far` is 11.3 mm, of 12.2 allowed.
- The look check's pictures come from `easing_shots_for_the_look_check` (`EUC_CAPE_SHOTS=<dir>`).

**Still open.** A morph target moves a skinned garment and not a simulated one, so one that has morphs still
changes by the morph's reach where the skinned mesh takes over. A character pushed out of `Near` by the caps, not by distance, still cuts: more than 64
characters near the camera.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), LOD selection.

### CHAR-49 Sheen that follows the thread

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | CHAR-44, REND-15 | todo |

**Scope.** Outline, filed by `reviews/p5/char41-44-ruling.md`; expand before starting. The rest of Goals
item 12's "anisotropic sheen": satin, silk and brushed cloth, whose shine runs across the thread. It needs a
tangent per pixel, which only REND-15's extended target can hold: two octahedral bytes or an angle, and an
amount, as the cloth model's `extra_gbuffer_bytes`. Where the target is missing the model shades as
CHAR-44's. It needs its own energy bound.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), Goals item 12.

### CHAR-50 Cloth sheen under lamps with area, the sky and bounced light

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | CHAR-44 | todo |

**Scope.** Outline, filed by `reviews/p5/char41-44-ruling.md`; expand before starting. CHAR-44's fabric has
its pale edge only under sun, point and spot lights. In shade, where the sky is most of the light, it looks
plain. MAT-26 has the same gap for leaves: whichever is expanded first makes the hook for a model's own
indirect light, and the other uses it. `cloth_albedo` is the term an even sky needs.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), Goals item 12.

### CHAR-51 Two-sided character parts draw both sides

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | CHAR-20 | review |

**Goal.** An opaque or alpha-cut part of a character whose material is two-sided is seen from both sides, as the
scene's other meshes are: the inside of a cape, a skirt, a hair card.

**Read first.** `reviews/p5/char51-ruling.md`. `euc_char_render/src/feature.rs`: `make`, `build`'s `char.gbuffer`
pass, `Draw::two_sided`, `fs_character`. `euc_renderer/src/shaders.rs`: `gbuffer_pixel`.

**Change.** `euc_char_render/src/feature.rs`; new `tests/two_sided.rs`; `engine/ci/web-storage-targets.ron` by its
tool, on the ruling's D4. Docs: the module spec's Part domains paragraph, the guide, `progress.md`, this section.
No shader, no layout, no other crate.

**Steps.**
1. Make `char.gbuffer.two_sided`: `char.gbuffer` with `CullMode::None`. Pass the culling in; do not read it from
   the label.
2. In the G-buffer pass, a draw with `two_sided` uses it. Shadow views do not change. A pipeline change does not
   bind groups again that are still valid.
3. The doc of `Draw::two_sided` says what it now does for each domain.
4. Guide, "Give it a cape": the cape's material must be two-sided (`double_sided`), or its inside is not drawn.

**Tests.** `tests/two_sided.rs`, reading the G-buffer.
- `one_sided_parts_do_not_change`: a one-sided sheet from behind draws nothing, and from the front every target has
  the same bytes with a two-sided part drawn before it, after it, and not at all, where that part does not cover it.
- `a_two_sided_sheet_draws_from_behind`: from behind it covers the pixels it should, its normal faces the camera
  (the front's, negated, within the target's precision), and colour, roughness, metallic and emission are the
  front's.
- `a_two_sided_cape_shows_its_inner_side`: a simulated garment on a character, seen from the body's side. Control:
  with the flag off, those pixels are not the cape's.
- `a_cut_part_is_cut_from_behind_too`: the same texels are dropped from both sides.
- `a_normal_map_turns_with_the_side`: from behind, the mapped normal is the front's at the same point, negated.
- `skin_keeps_its_model_from_behind`: the model word and the curvature are the front's.
- `the_flag_is_read_live`: setting and clearing it on the material changes the next frame, with no respawn.
- `a_closed_two_sided_box_looks_the_same`: from outside, every target has the one-sided box's bytes.
- `both_sides_have_motion`: a moving sheet from behind writes the motion vectors its positions give.

**Settings.** None. **Goldens.** None added. One that moves may do so only where a two-sided part's inner side now
shows; bring it back with both pictures.

**Done when.** `cargo test -p euc_char_render -p euc_client`, also `-p euc_char_render` under
`EUC_RHI_WEB_PROFILE=1`, `cargo run -p xtask -- web-storage`, and the merge check pass.

**Review.** The code is checked against the ruling. The look is CHAR-41's: its strips are all shot again on top of
this.

**Built.** `char.gbuffer.two_sided` is `char.gbuffer` with no culling, and the G-buffer pass draws each part
with the one its material's flag asks for, read each frame. No shader, layout or other pipeline changed. The
nine tests above are in `tests/two_sided.rs` and pass on lavapipe. Found by CHAR-41's pictures: a cape blown up
behind a falling character was missing for three ticks, with its shadow on the ground.

**Still open.** Crowd bodies draw one side (CHAR-52). `PbrMaterialData::keep_normal` has no effect on a character:
the back's normal always turns. A closed body marked two-sided costs the raster of its hidden faces, and shows its
inside when the camera is in it.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), Goals item 12.

`web-storage` passes on the whole stack (687 pipelines in 174 tests, none over 8 storage buffers in a stage). The
listed tests already make `char.gbuffer.two_sided`, since the feature builds all its pipelines at once, so
`engine/ci/web-storage-targets.ron` did not change and D4's approval was not needed.

### CHAR-52 Two-sided crowd bodies

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | CHAR-51 | todo |

**Scope.** Outline, filed by `reviews/p5/char51-ruling.md`; expand before starting. `char.crowd`, `char.crowd_cut`,
`char.crowd_skin_model` and `char.crowd_skin_model_cut` always cull back faces, so a two-sided skirt or hair card
loses its inside when its character becomes a crowd member. Decide whether that is worth four more pipelines at those
distances, check what the crowd impostor's bake does with two-sided parts, and measure a horde before and after.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), Goals item 12.

### CHAR-36 A lighter mesh for each level of detail

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-05 | review |

**Goal.** A character mesh can name a lighter mesh for the near and the crowd LOD, on the same
skeleton, so a far character stops costing its full mesh. Ruling: `reviews/char36-ruling.md`.
CHAR-25 to CHAR-35 are taken by the crowd packages that follow CHAR-07.

**Tests.** `euc_char_render/tests/mesh_lods.rs`:
`a_character_draws_a_lighter_mesh_at_each_lod`, `a_horde_skins_only_the_meshes_it_draws`,
`morph_weights_follow_a_character_through_its_lods` and `lods_that_do_not_fit_are_refused`. In
`lod.rs`: `a_horde_at_the_camera_overflows_to_the_crowd` and
`a_character_on_an_edge_does_not_flicker`. Geometry's
`a_released_instance_holds_no_vertices_and_morphs_are_shared`.

**Done when.** `cargo test -p euc_char_render -p euc_geometry`; `cargo run -p xtask -- ci`.

**Built.** `Characters::set_mesh_lods`, `mesh_lods` and `drawn_mesh`, `CharacterLods`,
`CharacterLodMesh`, `CharacterLodChain::near_cap` (`r.char.near_cap`, live, default 56) and
`LOD_HYSTERESIS`. Geometry's `Skinning` gained `set_source`, `release`, `add_released`,
`set_shared_morphs` and `still_morphs`.
- `bench_horde` on a software driver (lavapipe), 200 bodies of 14,000, 5,000 or 1,800 triangles, 127
  in view: skinned vertices fall from 889,508 to 204,408, and the median frame from 296 ms to 55 ms
  (201 to 52 ms in an earlier run). A GPU is not measured.

**Still open:**
- A character only a shadow map sees competes for hero and near places by distance with those a
  camera sees, as heroes did before. Ranking the camera's first would swap meshes as it turns.
- The competitive limit of 16 characters at LOD0 and LOD1 is CHAR-12's.
- Every LOD is skinned in its own pose. Bodies that share baked animation are CHAR-07.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), LOD selection.

### CHAR-37 Blob shadows under characters and crowd members

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-07, CHAR-08, CHAR-25, REND-19, ANIM-27 | review |

**Goal.** A crowd mesh, a character or a point a game names can carry a cheap soft round shadow:
a disc darkening the ground under it. It needs no light and no shadow map, so it holds in shade,
at night, past `r.shadow.distance_m` and under impostors. A pedestrian keeps its blob in every
form: body, band, switch, impostor and promoted character. Overlapping blobs darken once. A frame
with no blob draws exactly what it drew before. Filed for game feedback (a crowd with no
shadows looks like it floats). Ruling: `reviews/p5/feedback17-ruling.md` (R1 to R9).

**Design.**
- Two passes at `InsertionPoint::MaterialResolve`, after the G-buffer is complete and before
  lighting. `char.blob_mask` draws one instanced box per blob (inside faces, no depth test) into
  a render-size `R8Unorm` transient, `char.blob_mask`, with `BlendMode::Max`. Each fragment
  rebuilds the world point from `gbuffer.depth`, reads `gbuffer.normal` and writes the coverage;
  the sky writes nothing. `char.blob_apply` is one full-screen triangle that multiplies
  `gbuffer.albedo`'s colour by `1 − mask`; alpha, the material occlusion, is kept.
- Coverage is `strength × disc × height × facing`: `disc = 1 − smoothstep(0, 1, d)` for `d` the
  horizontal distance over the radius (REND-19's soft disc profile, computed); `height` falls
  linearly to 0 at `below_m` under the centre and `above_m` over it; `facing =
  smoothstep(0.2, 0.5, n·up)`, the decals' default angle fade. `blob_coverage` is the CPU twin.
- The centre is the model transform's translation of the member or character: the feet.
- Blobs are listed on the CPU each frame and culled per view that is not a shadow view, by the
  blob's own box (not the body's) and by `r.char.blob_shadow_distance_m`, fading over its last
  tenth. Records are 32 bytes, relative to the scene origin.

**API.** `BlobShadow { radius_m, strength, below_m, above_m }` (`new`: 0.6, 0.5 m, 0.25 m;
`validate`), `blob_coverage`, `BlobShadowStats { listed, drawn }`, `BlobShadows` (`add`,
`set_position`, `set`, `remove`, generational `BlobId`), `Crowds::set_blob_shadow` and
`blob_shadow` per crowd mesh, `Characters::set_blob_shadow` and `blob_shadow`, the
`CharacterBlobShadow` component (an entity with a `CrowdCharacter` and none takes its crowd
mesh's blob, so a promoted pedestrian keeps it), `CharacterFeature::blob_shadows` and
`blob_stats`, `BLOB_MASK_PASS`, `BLOB_APPLY_PASS`, `BLOB_MASK`. A faded character's blob is drawn
at its opacity.

**Settings.** `r.char.blob_shadows` (on by default) and `r.char.blob_shadow_distance_m` (10 to
500, default 100), both live, no tier values.

**Tests.** Unit (`src/blob.rs`): `blob_coverage_matches_the_soft_disc`,
`blob_coverage_fades_with_height_and_facing`, `blobs_are_culled_by_view_and_distance`,
`blob_records_pack_relative_to_the_origin`, `blob_shadow_setters_refuse_bad_values`. GPU
(`tests/blob_shadows.rs`): `a_blob_darkens_the_floor_under_a_member`,
`overlapping_blobs_darken_once`, `walls_and_ground_out_of_reach_are_untouched`,
`no_blob_adds_no_pass_and_changes_no_byte`, `every_crowd_form_has_its_blob`,
`a_pedestrian_keeps_its_blob_through_promotion`, `characters_and_game_blobs_draw`,
`the_distance_setting_fades_and_culls`, `blobs_change_no_form_on_a_p5_street`.

**Done when.** `cargo test -p euc_char_render` with every existing test unchanged;
`EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test blob_shadows --test crowds`;
`--features tools`; `euc_client --test crowd_frames`; `check-settings`, `check-deps`,
`check-server`, `check-plan`; the batch's `xtask ci`.

**Built.** As designed. The feature declares no new resource uses, so the order of features is
unchanged and the passes run after every G-buffer pass by insertion point; `BlobShadow` derives no
`Reflect` or serde, as the crate's other value types; counters `blob_listed` and `blob_drawn`
appear once a blob was listed. Measured on lavapipe: floor pixels match the twin within one sRGB
step and untouched pixels are bit-identical; with no blob drawn, or the setting off, no pass is
added and the frame is byte-identical; a 1,000-member street keeps every form and stat, drawing
548 records (about 38 ms against 58 ms a frame at 640 × 360, printed, not asserted). New
pipelines `char.blob_mask` and `char.blob_apply` and their two layouts; no existing pipeline
changes.

Recorded for a person, not decided (ruling R7): whether `r.char.crowd_cast_shadows` (CHAR-38)
should be off and blobs on at the low tier or the web profile; whether the 0.6 strength and the
100 m distance suit real content. Person checks (VER-23): a horde under overcast light reads as
grounded; a blob under a body that also casts a sun shadow does not look doubled; the cost of 400
blobs on the web profile against CHAR-25's map cost.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds: Blob
shadows; Implementation status: blob shadows, CHAR-37).

### CHAR-38 A setting for crowd map shadows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | CHAR-25, CHAR-37 | review |

**Goal.** One switch drops crowd bodies and crowd impostors out of every shadow view and map, for
low tiers, phones and the web, without game code. Paired with a blob (CHAR-37), the horde still
reads as grounded. Ruling: `reviews/p5/feedback17-ruling.md` (R4).

**Scope.** `r.char.crowd_cast_shadows`: Toggle, default true, section "Crowds", `cost: [Gpu]`,
`player: Machine`, live, no tier values; its help says to give the crowd mesh a blob when it is
off. A member casts when its own `cast_shadow` is set and the setting is on;
`Crowds::cast_shadow(id)` still returns the member's own flag. Off: `shadow_stats().casting` is 0,
`char.crowd_shadow` is not added, the map hook's crowd runs are empty, and every member's
impostor group carries `CROWD_GROUP_NO_SHADOW`. Changing the setting re-keys the groups once, as
`set_cast_shadow` does. Promoted pedestrians are characters and still cast (CHAR-21).

**Tests.** `the_crowd_cast_setting_turns_crowd_shadows_off_and_back` in `tests/crowd_shadows.rs`
(off: an empty shadow view, an empty cascade and no-shadow groups; on: CHAR-25's groups, keys and
cascade coverage exactly; a member set false stays false; a blob still draws), and the
web-profile run of the file.

**Done when.** As CHAR-37, with `check-settings`. No existing expectation changes.

**Built.** As scoped: `CrowdState::cast_off`, read where each member's own flag is read (the
renderer's shadow views, the map hook's bodies and cut parts, the impostor groups). Measured on
lavapipe, and under `EUC_RHI_WEB_PROFILE`: off, the shadow view and the cascade hold no crowd
texel, `casting` is 0, the impostor member's group has `CROWD_GROUP_NO_SHADOW` and
`char.crowd_shadow` is not added; back on, the shadow view's and the cascade's depth, `casting`
and the group key equal the first run's exactly. Recorded for a person (ruling R7): whether the
low tier or the web profile should turn it off with blobs on.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Settings;
Implementation status).

### CHAR-39 Colour, metal-rough and emissive maps on character parts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-16, CHAR-20 | review |

**Goal.** A character's part draws its base-colour, metallic-roughness and emissive textures as
the standard PBR material does, so a textured glTF character looks textured. A frame with no
maps draws bit for bit what it drew before. Filed from the "Write guides for 3D games" report
that a skinned character ignores its colour texture; ruling `reviews/p5/char23-colour-ruling.md`
(delegated, Decision Maker, 2026-12-23): build it now rather than wait for MAT-08.

**Scope.** `PartMaps { base_color, metallic_roughness, emissive }` (`src/part_maps.rs`), held per
part as coverage is: `Characters::set_part_maps(id, part, Option<PartMaps>)` (refusing an unknown
character, then a part past its mesh's parts) and `part_maps`; `Some(PartMaps::default())` is
`None`; the textures are the game's. glTF semantics, `euc_materials`' standard maps: the colour
texel multiplies the base colour and tint, G multiplies the roughness and B the metallic, and the
emissive texel multiplies the material's emissive, with the instance's emission added after.
Colour and emissive are uploaded sRGB and metal-rough linear. Colour alpha is not read (coverage
owns opacity). The three maps are sampled before any branch in `fs_character` and
`fs_char_translucent` with the normal map's sampler and applied right after `gbuffer_out`, each
only when its presence bit (bits 1, 2 and 3 of draw word 7) is set. Group 3 of `char.normal_map`
and `char.crowd_cut` gains bindings 4, 5 and 6; crowd draws and map casters bind the white
stand-in there. `DRAW_WORDS` stays 9. Out of scope: occlusion maps, a second UV set,
`KHR_texture_transform`, per-part normal maps, an ECS component, crowd parts (CHAR-40).
⚠ PSO change: every pipeline on either layout is re-cooked; no vertex format, material hash or
setting change.

**Tests.** Unit: the `apply_part_maps` twin (factor × texel, G and B, emissive with the instance
emission added, no map leaving the input), the presence bits beside the two-channel bit, and the
WGSL and layout bindings 4 to 6. GPU (`tests/part_maps.rs`): a two-colour checker's albedo against
the twin; a metal-rough and an emissive map moving their G-buffer channels to the twin; a map on
part 1 leaving part 0's bytes alone; clearing to `None` (and to an empty set) returning the plain
frame's bytes; white maps drawing the plain bytes; a translucent part's colour map; the
refusals; and the `character_color_mapped.png` golden. `character_normal_mapped.png`,
`character_parts.png` and every crowd test pass unchanged.

**Done when.** The tests pass on lavapipe and under `EUC_RHI_WEB_PROFILE`, with the full gate.
Person check (delegated, the Decision Maker at review): approving `character_color_mapped.png`
into `goldens`; approved (`reviews/p5/batch5-merge-ruling.md`). Carried to VER-20: the three extra samples on every character pixel, against the
character fragment budget, as CHAR-16's was.

**Built.** As scoped. `group3_entries` builds group 3 for every bind site (the G-buffer, depth
cut, translucent, crowd and map-caster draws). Measured on lavapipe: the checker's two colours
within 0.012 (linear) of the twin over more than 60% of the square, the rest its filtered seams;
roughness, metallic and emissive within 2e-3 of the twin; unmapped parts, cleared maps and white
maps byte-identical to the plain frame.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Parts;
Implementation status).

### CHAR-40 Colour, metal-rough and emissive maps on crowd parts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-39, CHAR-35 | review |

**Goal.** A crowd mesh's parts draw CHAR-39's maps, so a textured crowd looks as its promoted
characters do. Ruling `reviews/p5/char23-colour-ruling.md` (CHAR-40).

**Scope.** `Crowds::set_part_maps(mesh, part, Option<PartMaps>)` and `part_maps`, held per crowd
mesh part as CHAR-35's coverage is. Every outfit of the part shares the maps; the outfit's
material factor and the look's tint multiply them. A promoted pedestrian's character takes the
mesh's maps on its matching parts while it wears the look (`look_parts`), so promotion does not
change its colours. A crowd part with maps binds them in group 3, with its presence bits in a
16-byte per-part uniform record like CHAR-35's cutoff record (`.y`), drawn through the
record-reading vertex stage in the G-buffer only; shadow and depth draws of uncut parts keep
their pipelines. Parts without maps draw exactly as before. The impostor bake already takes
`BakeMaterial::base_color_texture`; the crowd guide page says to pass the same texels there.

**Tests.** One textured crowd part against the CPU twin; promotion keeping the colours; no-map
frames bit-exact; every existing crowd test and golden unchanged.

**Done when.** The tests pass on lavapipe and under `EUC_RHI_WEB_PROFILE`, with the full gate.

**Built.** As scoped. A record's `.x` is now the cutoff's bits and `.y` the part's map bits, the
uniform read as `vec4<u32>` by `vs_crowd_cut` and `vs_crowd_skin_model_cut` (the cutoff
bitcast, so a small bit pattern is never a float); the map-only parts' records follow the cut
parts' in `char.crowd_cuts`, with a cutoff of 0, and only the G-buffer list draws them through
the record (`gbuffer_cut_of`); shadow and map lists still cut only alpha-cut parts. A change of
maps bumps the coverage epoch, so promoted characters take it on the next frame, and leaving a
look clears them. The CPU twin is held through the character path: the tests compare a mapped
crowd card with its mapped character twin (`apply_part_maps`, CHAR-39). Measured on lavapipe, in
`tests/crowd_cut_parts.rs`: the crowd and twin cards agree on every covered pixel to 2 channel
steps in albedo, normals, depth, roughness-metal and emissive, mapped and mapped and cut, at two
poses; cleared and white maps leave every G-buffer capture byte-identical; a promoted
pedestrian's card changes no pixel by more than 2 steps (0 of 1,004). The vertex stages' text
changed, so the cut pipelines re-cook again (CHAR-39 already re-cooked them; one batch).

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds).

### CHAR-45 Clip fades for a whole horde

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | ANIM-27 | review |

**Goal.** ANIM-27 blends at most `CROWD_CLIP_FADE_ROWS` (32) bodies an atlas a frame, and the rest cut.
A horde that changes animation together still mostly cuts, which is what the game that asked for the
blend saw. Filed by `reviews/engine-feedback-3-ruling.md`.

**Scope.**
- Rows for every body `r.char.lod2_cap` lets through, not 32 an atlas. The ruling puts 200 bodies of
  60 joints at about 1.2 MB; measure it.
- Rows only for bodies drawn in a view or a shadow. Culled ones take rows in ANIM-27.
- A body keeps its row until its fade ends. In ANIM-27 rows go in id order each frame, so a lower id
  that starts a fade can take another body's row and make it jump mid-fade.
- Measure `prepare`'s CPU cost with 200 bodies fading.

No shader change is expected.

**Tests.** 200 bodies of one atlas start a fade on the same frame and all of them blend; a fading body
out of every view and shadow takes no row; a body in the middle of its fade keeps blending when bodies
with lower ids start theirs.

**Done when.** `cargo test -p euc_char_render`; `cargo run -p xtask -- ci`.

**Built (review).** In `euc_char_render`'s `crowd.rs` and the one call in `feature.rs`; no shader,
pipeline, layout, setting or public name changes.
- **Rows grow to the fades.** An atlas starts with ANIM-27's 32 rows a half. When more of its bodies
  fade at once it is made again with the next power of two that holds them, last frame's blended rows
  included, so motion goes on across the change; it never shrinks. A crowd
  that rarely fades keeps ANIM-27's memory. `r.char.lod2_cap` bounds the bodies in view that have an
  impostor to turn into; it does not bound members without one, or bodies out of view that a shadow
  map draws, and each of those that fades takes a row too. The limit left is `MAX_ANIMTEX_DIM` (8,192 rows with the atlas's own).
- **Only drawn bodies take a row:** in a view, a shadow view, or one of the shadow maps lighting drew
  last frame, as characters are found. `fading` less the other counts is the bodies nothing draws. One
  first seen in the middle of its fade has no motion from its clip on that frame.
- **No jump mid-fade.** Where an atlas cannot grow, bodies that had a row keep it, and one left out
  draws its frame's clip until its fade ends, even if a row comes free.

Measured in a release build on a shared cloud processor, 200 bodies of a 60-joint atlas all fading:
0.25 to 0.35 ms a frame for the whole step, 1.6 ms on the frame the atlas grows (61 rows of its own),
and 1.47 MB of
reserve (256 rows a half) against the 1.2 MB estimated for 200 exactly. The rows uploaded are 576 KB
a frame while all 200 fade. Growing makes and uploads the whole atlas again, so its cost follows the
atlas's size, and fades that start over several frames can grow it more than once (64, 128, 256).

Tests (`tests/crowd_clip_fades.rs`): `a_horde_that_changes_clip_together_blends_to_the_last_body` (200
bodies of one atlas, growing with 20 already fading, bit for bit the normals, depth and motion of the
same bodies over ten atlases that never grow), `a_fading_body_nothing_draws_takes_no_row` and
`a_body_keeps_its_row_until_its_fade_ends`; the unit test `fade_reserve_fits_the_texture_limit` covers
the sizes. `fades_over_the_rows_draw_their_frame_s_clip` lost its 34-body case, which now blends, and
checks the same thing on an atlas that cannot grow. The unit test
`fades_leave_nothing_behind` covers two older faults the review found: rows uploaded every frame
after the last fading bodies were despawned, and one frame of wrong motion when an impostor became a
body in the middle of a fade. Each new rule was removed in turn and a test failed.

Provisional on ANIM-27. Ruling: `reviews/engine-feedback-3-ruling.md`.

Still open:
- Person check: a horde changing between idle, walk and attack over 0.2 s, on a real GPU.
- A body out of every view that a shadow map first reaches in the middle of its fade casts its frame's
  clip for one frame, as the maps are last frame's.
- Not measured: 1,000 or more bodies fading that only shadow maps draw. That decides whether bodies
  out of view need a cap, and whether bodies in view should take rows first where an atlas is full.
- A game cannot reserve rows at load to avoid the frame an atlas grows on; to add if one asks.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), Crowds; ANIM-27.

## Module rules for implementers

1. Characters go through the standard material and lighting paths; no private lighting.
2. Every skinning path has a CPU reference within tolerance.
3. Silhouettes stay readable: LOD changes never shrink a silhouette past the table's limit.

### CHAR-46 A crowd mesh with bounds of its own

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | CHAR-38 | review |

**Goal.** From a game's feedback list, entry 5. A crowd's baked animation moves its vertices far outside the still mesh, so people vanished at the screen's edge. The game padded the mesh with stray points.

**Built (review).** `Crowds::add_mesh_with_bounds(device, scene, mesh, atlas, Some((centre, radius)))`
takes the sphere the game knows its animation stays in. `None`, and `add_mesh`, work it out as before.

**Tests.** `a_crowd_mesh_can_bring_its_own_bounds` in `euc_char_render`'s `tests/crowds.rs`.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md).
