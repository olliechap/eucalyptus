# CHAR-11 Cloth shading: expansion ruling (2026-12-23)

Decision Maker (delegated by the project owner). Read on the scratch join `414a8a6f6`: `main`, PR 1146,
PR 1140 (CHAR-36) and `origin/claude/project-thread-w4e0l5` (PHYS-12a).

**Ruling: ready, M, one session, one commit.** It may be built on this join now. It merges only after
CHAR-36 and PHYS-12a are on `main`. No new crate, layer edge, setting, shader, pass or golden.

**Replaces** in `char11-ruling.md`: the "not ready" ruling, D1, D2, D3, D4, D5, the replacement text for
CHAR-11, and "Must be true before an implementer starts". **Stands:** D6 and the CHAR-44 outline.

## Findings

- `ClothSim::positions()` is in `ClothMesh`'s own order; welding (equal bits, with -0 as 0) is internal
  to `build.rs`. A `ClothMesh` made from the drawn mesh's vertices needs **no particle map**.
- The mesh cook (`optimize_mesh`) numbers vertices by first use, submesh by submesh. A submesh that shares
  no vertex with an earlier one is therefore **one contiguous run**. It also merges bit-equal vertices
  across submeshes, so sharing is possible and must be checked.
- `geo.skin` takes jobs of `(src, count, dst)`. An instance can be two jobs around a run, with no shader change.
- `Device::write_buffer` lands before the next submit, so it lands before `geo.skin` and every draw.
- `Skinning::build` returns `None` when the pass has no vertices, and `SKINNED` lacks `COPY_DST`. Both
  would lose a character that is all cloth.
- Every reader (G-buffer, translucent queue, the renderer's shadow views, lighting's maps through
  `casters.rs`) draws from the one skinned buffer and culls by `Skinning::bounds`. Right vertices and right
  bounds are enough for all of them.
- `euc_char_render` already depends on `euc_physics` (L3 to L2). `euc_physics` names no renderer type.
- Rebuilding a 600-vertex, 1,102-triangle cape took 7.2 µs on one core here (a scratch probe).
- Agents cannot approve a golden (`docs/agents.md`), so one would park this WP on a person.
- The join left **two table rows** under CHAR-11, one naming PHYS-12, which no longer exists.

## Decisions

D1. **One submesh is the garment.** The simulated vertices are the run of one submesh. It may hold several
separate pieces. Everything else skins as now. A submesh that shares a vertex with another, is not one run,
or is over `MAX_CLOTH_VERTICES` is refused with the vertex or count named. One garment part a character.

D2. **Pins follow the skeleton.** Pinned vertices are named by the caller. Each tick they are skinned on the
CPU, linearly, with the tick's palette, and given to `set_attachment`. The cloth's frame is the entity's pose
times one anchor joint's row, turned rigid, so a cape carried by its joint starts at rest. All
`set_attachment` calls come **before** `set_frame` or `teleport`, since both place anchors at the targets
they already have. A pin is drawn at its skinned position, not at a round trip through the simulation. Pin
one vertex of a weld only.

D3. **Drawn positions are kept in the character's model space.** At each tick the step turns the simulated
positions into model space with that tick's pose, and keeps the last two ticks. A frame draws their
`lerp` at `TickAlpha`, exactly the last tick's bits at 1 or with none. This makes `VisualOffset`, netcode
shifts, origin moves and 100 km cost nothing. It bends a free vertex's path by at most `r(1 - cos(θ/2))` in a
tick that turns the character θ at radius r (1.1 mm at 0.3 m and 10°). Accepted.

D4. **CPU upload, no pass.** In `prepare`, geometry splits the instance's job around the run and writes the
run into `SKINNED` with one `write_buffer`: position, normal, uv, previous position, tangent, 64 bytes a
vertex. Cost bound: 64 B × vertices a garment (38,400 B for 600; 1 MiB at the cap), at most 64 garments a
frame at the default LOD caps, one write each.

D5. **`euc_char_render` rebuilds normals and tangents, on the CPU**, in model space. Normals are
area-weighted and summed over vertices at one position whose authored normals point the same way (positive
dot with the group's first), so seams agree and a doubled back layer does not cancel its front. Tangents
come from the UV gradient per vertex, made orthogonal, with the authored sign; a mesh without them stays zero.
Hard edges inside a garment become smooth; say so in the docs.

D6. **Motion.** `previous` is the model position written in the frame before, drawn with last frame's
transform. It is this frame's own position, so no cloth motion, when the garment was not drawn from the
simulation last frame, and after `Characters::teleport`. Rigid motion is kept in the first case.

D7. **No trait.** `ClothDeformSource`, `ClothDeform` and `set_cloth_source` are dropped from the spec's
sketch. Geometry takes a push, as it does poses and morph weights, that holds for one prepared frame only.
So nothing given means skinned, and stale vertices cannot be drawn.

D8. **Level of detail.** A garment is drawn from the simulation when the character is seen, is at `Hero` or
`Near`, and is drawn from the mesh the garment was made from. Otherwise the whole mesh is skinned. The
switch is a cut with no streak. LOD table, caps and hysteresis do not change. Crowd bodies have no garment.

D9. **Bounds.** The sphere of the drawn positions joins the posed sphere in `Skinning::bounds`, before
visibility is decided. So a cape outside the authored bounds is seen, skinned and cast, and lighting's maps
get it with no change to `casters.rs`.

D10. **Bad input.** A wrong count, another mesh or a value that is not finite skins the garment that frame and
is counted. It never draws part of a garment and never fails the frame.

D11. **Who steps it.** The caller, once a tick, through `CharacterCloth::step`. The system that does this for
animated entities in `euc_client` is CHAR-41. CHAR-11's own user is the ECS component a game adds.

D12. **No golden.** Baked-mesh and rest-pose bit identity prove more. The look of a cape in motion is checked in
CHAR-41 by a reviewing agent who did not write it, from frames it opens; no golden there either.

D13. **Keep `feature.rs` hooks under 40 lines** (PR 1144 rewrites `extract`, `update_scene`, `prepare` and
splits `build`): a `State` field, one call each in `extract`, `update_scene` and after `place_all`, one line
in `teleport`. No change to the extract query, `CharacterStats` or `build`. The store drops characters that
are gone by itself. Whichever of PR 1144 and CHAR-11 merges second rebases; neither depends on the other.

## Replacement text for CHAR-11

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-05, CHAR-36, PHYS-12a | todo |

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

**Review.** Provisional on CHAR-36 and PHYS-12a (both `review`); PHYS-12a's VER-20 timing carries. Real-GPU
run carried to VER-23. Check that a one-frame push cannot outlive a mesh change, and the size of the
`feature.rs` diff. **Spec.** Task slicing step 10, normals and tangents only; the shading model is CHAR-44.

## Follow-ups to file as outlines

- **CHAR-41 Garments driven by animation** (P5, M; CHAR-11): `euc_client::install_character_cloth`, a `Tick`
  system after `physics.sync_out` and `anim.evaluate`. It steps each `CharacterCloth` from the tick's pose,
  with capsules on joints as colliders, wind, `physics.cloth_quality` and `SimJobs`; teleports on a
  `drawn_snaps` change; holds or resets garments nobody sees. It carries the look check of D12.
- **CHAR-42 Garments on lighter meshes** (P5, M; CHAR-41): one simulation on a LOD's mesh, and a blend at the switch.
- **CHAR-43 Authored garments** (P5, M; CHAR-11): the submesh, pins, anchor and cloth values come through the cook.

**Merge order.** PR 1140 and the physics branch, then CHAR-11, which needs nothing from PR 1146. Whoever
resolves the join deletes the duplicate CHAR-11 row and adds the missing blank line before CHAR-36.

## Must not

Add a renderer type to `euc_physics` or an edge to `layers.ron`; let a server link `CharacterCloth`; step cloth in
`extract` or `prepare`; change `SKIN_WGSL` or the LOD table; build CHAR-41 to CHAR-44 here; mark an Open section Decided.

Note (2026-12-23): the sheen outline was CHAR-40 when this was written and is CHAR-44 now, because
CHAR-40 went to crowd textures on `main`. CHAR-36 and PHYS-12a have merged since, both at `review`.
