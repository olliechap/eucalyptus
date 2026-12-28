# TERR-03 ruling: the ground's colliders (2026-12-28)

Decision Maker (delegated by the project owner). Read at `09c35487` on `saves-batch`. Nothing was built or run.

**Ruling: TERR-03 is one WP, size M (was S). The `"terrain"` payload kind makes a height-field collider from the
tile it already decodes, on a job, and puts it in the physics world when the cell goes live. The code is in
`euc_terrain` behind a feature, `physics`, off by default. Both sides already split a quad along the same
diagonal, so nothing changes there; a test with a control holds it. Per-quad materials are in, and they need a
fix in `euc_physics`, which today reads a height field's cell materials and never uses them. Friction of resting
bodies per quad and colliders for trees are not in: they are filed as PHYS-81 and TERR-44.** No
`engine/layers.ron` edit, new crate, third-party crate, setting, file format change or golden.

## Findings that shape the ruling

- **The diagonal already agrees.** `HeightfieldTile::sample_grid` splits quad `(i, j)` from `(i + 1, j)` to
  `(i, j + 1)`. `euc_physics_format::cell_triangles(row, col)` gives `[p00, p10, p01]` and `[p10, p11, p01]`,
  with rows along Z and columns along X: the same line.
  `the_cooker_splits_a_height_field_cell_as_the_backend_does` holds the backend to it.
- **Cell materials are ignored.** `euc_physics_format::HeightField::materials` is encoded, checked and decoded,
  but `CookedShapeRef::decode` keeps materials only for a `TriMesh`. Every hit on a height field reports the
  collider's one material. A tile that filled the field in would look right and do nothing.
- **Triangle numbers differ by path.** Rays, sweeps and the character mover number a field's triangles as the
  backend does: `col * (rows - 1) + row`, plus the number of cells for the second triangle. The format's cell
  arrays are row-major. `SceneQuery::triangles` uses a running count that skips holes, which is no use as a
  number. Indexing the array directly would be wrong on all of them.
- **Contacts use the collider's one material** for friction and restitution. PHYS-02 says so for meshes too.
- **A payload kind has one owner.** A name can be registered once, so a second kind cannot also receive the
  `"terrain"` bytes.
- **The bits fit.** The tile's hole mask is one bit per quad, `qz * q + qx`, lowest bit first, in bytes. The
  format's is the same order in `u32` words. A tile height is `offset_m + q * 2^e`, so `q * 2^e` is exact in
  `f32`.
- **No crate edge is missing from the rules.** `euc_terrain` is at L3, `euc_physics` at L2, and `euc_kernel` and
  `euc_physics_format` at L0. An edge from `euc_world_physics` to `euc_terrain` would be a peer edge, which
  needs the protected `layers.ron`.
- **The budget row and its baseline already count the collider:** 0.15 ms, 0.3 ms at most, for a tile's
  activation. TERR-02 measured 0.0087 ms without it.

## Decisions

**D1. The quad diagonal stays as it is,** from `(i + 1, j)` to `(i, j + 1)`, for sampling, drawing and physics.
No code changes. A test on twisted quads compares the collider with `Terrain::sample`, and its control shows
that the other diagonal would fail.

**D2. The code lives in `euc_terrain`, in `src/collider.rs`,** and the `"terrain"` kind drives it. A crate of its
own, or `euc_world_physics`, would need `layers.ron`, and neither could receive the payload. The tile and its
collider come and go together, which one kind gives for free. About 60 lines of job handling repeat what
`euc_world_physics/src/kind.rs` does. Accept that rather than widen this WP.

**D3. A feature, `physics`, off by default, keeps physics out.** The cooks, the render features and the procgen
bake read tiles and need no physics. A game or a server that stands on terrain turns it on. With the feature on
and no colliders asked for, the kind behaves as today: turning a feature on elsewhere in a build changes nothing.

**D4. Per-quad materials are in, for queries.** Rays, sweeps, projectiles, the character mover and
`SceneQuery::triangles` report the quad's material. That is what footsteps, impacts and tyres read. The tile's
contact material is that of its heaviest layer, `layer_ids[0]`. PHYS-81 is filed for contacts.

**D5. A layer's material comes from its `surface`.** `TerrainLayer::surface` is already the value of physics'
`SurfaceType`. `TerrainColliders::from_layers` gives each layer the material with the lowest id that has that
surface, and refuses a layer whose surface no material has. `with_material` overrides one layer, for two layers
that sound alike and grip differently. No second material field on `TerrainLayer`. The map is fixed when the
kind is registered, so it does not depend on when `Terrain::set_layers` is called.

**D6. One batch of one part per tile,** at the cell's middle on X and Z and at `height_offset_m` on Y, with
`height_min` 0 and `height_step` 2^e. The large part of a height is then in the batch's `f64` origin, not in the
heights.

**D7. `surface_at` keeps returning `u16`,** and `SurfaceType` stays where it is. A type that changed with a
feature would be worse. This closes the point TERR-11 left open.

## Replacement text for the build spec

Replace the TERR-03 entry in `docs/game-engine/build/world/terrain-foliage.md` with:

### TERR-03 The ground's colliders

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-02, PHYS-06b | todo |

**Goal.** Things stand on streamed terrain. While a cell is active, its ground is a height field in the session's
`PhysicsWorld`: the same surface that `Terrain::sample` reads and LOD 0 draws, with its holes, and with each
quad's physics material on every query hit.

**Read first.** `reviews/terr03-ruling.md`. Module spec: "Collision, nav and surface exports", "Threading and
memory", invariants 1, 3 and 7. `euc_terrain/src/payload.rs` and `tile.rs`. `euc_world_physics/src/kind.rs`, whose
pattern this follows. `euc_physics_format`'s `HeightField`. `euc_physics/src/cooked.rs`, `static_batch.rs`, and
`material_of` in `query.rs`. PHYS-02 and PHYS-06b in the physics build spec.

**Change.**
- `euc_physics`: `src/cooked.rs`, `src/query.rs`, `src/world.rs`, `src/static_batch.rs`: a cooked height field's
  cell materials reach query hits. `tests/materials.rs`.
- `euc_terrain/Cargo.toml`: feature `physics = ["dep:euc_kernel", "dep:euc_physics", "dep:euc_physics_format",
  "dep:tracing"]`, not a default. The crate names itself in its dev-dependencies with the feature on, as
  `euc_physics` does for `test-faults`.
- `euc_terrain/src/collider.rs` (new, under the feature): the tile's batch, the preparing job, `TerrainColliders`
  and `StreamedGround`. `src/payload.rs`: the kind drives them. `src/types.rs`: `TerrainError::NoSurfaceMaterial`.
- `euc_terrain/tests/colliders.rs` (new), `tests/bench_activation.rs`.
- `euc_terrain_cook/tests/colliders.rs` (new): cells streamed with their ground. The feature and `euc_physics` are
  dev-dependencies there.

**API.**

```rust
// euc_terrain, feature `physics`
/// How the ground is put into physics.
#[derive(Clone, Debug)]
pub struct TerrainColliders { /* private */ }

impl TerrainColliders {
    /// Every quad has the default material.
    pub fn new() -> TerrainColliders;
    /// Each layer's material is the one with the lowest id whose `surface` is the layer's.
    /// A layer with a surface that no material has is refused.
    pub fn from_layers(layers: &[TerrainLayer], materials: &MaterialTable)
        -> Result<TerrainColliders, TerrainError>;
    #[must_use]
    pub fn with_material(self, layer: TerrainLayerId, material: PhysicsMaterialId) -> Self;
    /// The collision layer of the ground: 0 unless set.
    #[must_use]
    pub fn on_layer(self, layer: CollisionLayer) -> Self;
    /// The `user_tag` of every hit on the ground: 0 unless set.
    #[must_use]
    pub fn with_user_tag(self, tag: u32) -> Self;
}

impl TerrainTileKind {
    /// Leaf tiles also bring their colliders. A far tile never does.
    #[must_use]
    pub fn with_colliders(self, colliders: TerrainColliders) -> TerrainTileKind;
}

/// `register_payload_kinds`, with the ground in physics.
pub fn register_payload_kinds_with_colliders(
    activation: &mut Activation, grid: GridDesc, colliders: TerrainColliders,
) -> Result<(), WorldError>;

/// The resource that says which cells have their ground in physics.
#[derive(Debug, Default)]
pub struct StreamedGround { /* private */ }
impl StreamedGround {
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_;     // ascending
    pub fn batch(&self, cell: CellId) -> Option<StaticBatchId>;
    pub fn memory_bytes(&self) -> usize;
    /// Times physics refused a tile's batch, each logged with why.
    pub fn refused(&self) -> u64;
}

// euc_terrain, always
TerrainError::NoSurfaceMaterial { layer: String, surface: u16 }
```

**Steps.**
1. **Cell materials in `euc_physics`.** `CookedShapeRef::decode` also keeps a height field's `materials`, one per
   cell, in the backend's order: cell `(row, col)` at `col * (rows - 1) + row`. Attaching a cooked field and
   preparing a batch both pass them to the query entry. `QueryEntry::material_of(id)` reads `id % cells` for a
   height field, which covers both triangles and their back faces, and `id` for a mesh as now.
   `exact_hit` and `ray_hit` take a field's material from the triangle's number. In `ray_hit`'s fallback to the
   backend's own ray, that number is `hit.subshape`. `RayHit::feature` does not change.
   `CookedShapeRef::triangle_materials` stays a mesh's only. A `ColliderDesc` that gives a field
   `triangle_materials` is still refused.
2. **`SceneQuery::triangles`** passes a field's own triangle number instead of the running count. The order of the
   triangles does not change: columns outside, rows inside, first triangle then second.
3. **The tile's batch.** Rows are the tile's Z and columns its X. `scale` is `[size, 1, size]`, heights are the
   tile's `u16`s, `height_min` is 0 and `height_step` is `height_scale_m`. The hole bytes go into words, or `None`
   when nothing is cut. The materials are each quad's layer looked up in `TerrainColliders`. The batch's origin is
   the cell's middle on X and Z and `height_offset_m` on Y. The part has no offset or turn, and `layer_ids[0]`'s
   material. When every quad has one same material, the part takes that one and the field's `materials` is `None`.
4. A layer that `TerrainColliders` does not know gets the default material, with one warning per layer id that
   names it.
5. **`on_loaded_staged`.** The tile is decoded and staged as now. With colliders on, a missing `PhysicsWorld` fails
   the load and says so. The kind copies what step 3 needs, about 50 KB, and a `Background` job tagged
   `MemTag::Physics` builds, encodes and prepares the batch for that world's region grid, or for its origin when
   it has no grid. With no workers, or in an ordered job mode, it is done on the spot.
6. **`staged_ready`** says yes when the job has ended. An error fails the cell. One about regions names
   `physics.region_size_m`. A panicked job is an error too.
7. **`on_activate`.** The tile goes into `Terrain`. Only if `Terrain` took it does its batch go in, after the batch
   the cell already has comes out: a data layer's tile replaces both. A batch that physics refuses is logged and
   counted, and the tile stays.
8. **`on_deactivate`** takes the batch out with the tile. `on_unloaded` cancels a job that has not started, and a
   job frees the batch where one can.
9. Docs, below.

**Tests.** Seeded, and each with the control named here.

In `euc_physics/tests/materials.rs`, on a field of 5 by 8 samples, so that rows and columns cannot be swapped
unnoticed, with a different material in every cell and one hole:
- `a_height_fields_hits_report_the_cells_material`: a ray and a ball's sweep in both triangles of every cell, and
  a capsule's sweep over 5 cells, for a collider and for a batch part. The hole's cell is missed.
- `triangle_queries_carry_each_cells_material`: every triangle's material is that of the cell its middle is in,
  with the hole before most of them.
- `a_height_field_without_cell_materials_keeps_one`.

In `euc_terrain/tests/colliders.rs`:
- `the_collider_is_the_sampled_surface`: a tile whose heights go up and down by 1 m from sample to sample, 150 km
  out on a region grid. 2,000 rays straight down, on quad middles, on edges and at random: each is within 1 mm of
  `Terrain::sample`. Control: at every quad's middle the other diagonal's height is at least 0.1 m away.
- `neighbours_leave_no_gap`: 500 rays on the edge that two tiles share and 1 on the corner that four do, all hit,
  within 1 mm.
- `every_quad_reports_its_layers_material`: 4 layers, 16,384 rays, one a quad at its middle. Cut quads are
  missed. The material's `surface` equals `Terrain::surface_at`.
- `a_layers_material_is_found_by_its_surface`: the lowest id wins, `with_material` overrides it, and an unknown
  surface is refused by the layer's name.
- `a_hero_tile_gets_its_collider`: 513 samples, 200 rays within 1 mm.
- `spheres_rest_on_the_ground` (the gate): 1,000 balls of 0.25 m dropped from 1 m on four tiles of seeded ground
  with grades up to 20%. Balls do not touch each other, and have an angular damping of 5. After 300 steps at
  60 Hz, the distance from each ball's middle to the nearest of the triangles around it, worked out by the test
  from the tiles, is the radius within 1 cm, and no ball is under the ground. Measure it as this distance, not
  as a height above `sample`: on a slope the two differ. Control: the test fails with the batch 2 cm lower.

In `euc_terrain_cook/tests/colliders.rs`, on `ScriptedIo`:
- `the_ground_comes_and_goes_with_its_cell`, with 0 and 2 workers: no hit before the cell is `Active`, a hit in
  the tick it is, none after it leaves, and the physics state hash is the one from before. Both runs' hits are
  equal.
- `a_server_has_the_ground_and_far_tiles_have_none`.
- `a_cell_without_a_physics_world_fails`, and without `with_colliders` it loads as today.
- `a_layers_tile_replaces_the_base_tiles_collider`: one batch after the switch, at the new height.
- `unloading_while_the_job_waits_leaves_nothing`.

`bench_tile_activation` now includes the collider, prepared on the spot, so that one number is the row's.

**Settings.** None. **Goldens.** None change. If a physics golden or state hash moves, stop: step 1 changes only
what a hit reports.

**Done when.**
- `cargo test -p euc_physics -p euc_terrain -p euc_terrain_cook -p euc_world_physics`.
- `cargo check -p euc_terrain`, and `cargo tree -p euc_terrain -e normal` shows no `rapier3d`.
- `cargo test --release -p euc_terrain --test bench_activation -- --ignored --nocapture` prints a median under
  0.3 ms. Record it in **Built** with the 0.15 ms target. If it is over 0.3 ms, stop and report where the time
  goes. Do not edit the row or `verify/baselines` (protected).
- `cargo run -p xtask -- ci --affected --test-jobs 4`.

**Review.** The tick thread copies and inserts, and nothing else that grows with the tile. No hit on a mesh or on
a field without cell materials changes. The gate measures distance to triangles. Nothing in the default build of
`euc_terrain` names physics.

**Not in scope.** Colliders for trees and rocks (TERR-44). Friction and restitution per quad (PHYS-81). Far tiles.
A tile edited while its cell is live. Water. Turning the feature on in a game or in the engine tools.

**Still open.** A hero tile has 16 times the quads, so its collider is outside the 0.15 ms row. Record its time in
**Built**. No row covers it.

**Spec.** Terrain-foliage: Task slicing step 4, the physics row of Integration points, invariants 1 and 7.

## Changes elsewhere

- **File TERR-44, Tree and rock colliders** (P4, M, depends on TERR-03, TERR-08 and TERR-10, `todo`). Scope:
  solid foliage types get a capsule or a convex collider as parts of one static batch per cell, `Soft` and `None`
  types get none, and a removed instance's part leaves the batch in the tick of its `FoliageRemoved`. Settle first
  where a type's shape is authored. Check that the id is still free when you file it.
- **File PHYS-81, Contacts read the triangle's material** (P4, M, depends on PHYS-02 and TERR-03, `todo`). Scope:
  friction and restitution of a contact with a mesh or a height field come from the triangle it touches, and
  contact events name that material. Settle first what it costs a step, and that a surface without materials
  costs nothing more. Check the id as above.
- **Module spec, `terrain-foliage.md`.** Implementation status: the collider export. Replace the
  `collider_desc()` sketch: the tile hands out no physics type, and the `physics` feature builds the batch. In
  the `TerrainLayer` sketch, drop `physics: AssetRef<PhysicsMaterial>`: a layer's material is found by its
  `surface`. In "Surface types", say that queries report the quad's material and contacts use the tile's until
  PHYS-81. Invariant 7 gains: "The `physics` feature's payload kind is the one place that holds a prepared batch
  and its handle." TERRAIN-D7 stays: no tile stores a handle.
- **Module spec, `physics.md`.** Beside the PHYS-02 paragraph: cooked height fields report a material per cell.
- **Build spec.** In TERR-11's Built notes, mark the `surface_at` and per-quad points as answered by TERR-03. In
  TERR-02's, the collider half of the bench. Remove "Colliders" from the later work packages in the module docs
  of `euc_terrain/src/lib.rs`, and correct the docs of `TerrainLayer` on the physics material.
- **`progress.md`**: the terrain and physics rows.
- No page in `docs/guide/` describes 3D terrain, so none changes. Give
  `register_payload_kinds_with_colliders` a doctest that shows the whole set-up.
- Put this file at `reviews/terr03-ruling.md`.

## Must not

- Edit `engine/layers.ron`, `verify/baselines` or any other protected path.
- Turn `physics` on by default, or on a normal dependency of a cook or a render crate.
- Store a physics type or handle in `HeightfieldTile` or `Terrain`.
- Change the diagonal, the `MTRT` tile format or the `.mphys` format.
- Change `RayHit::feature`, or the order of `SceneQuery::triangles`.
- Make the ground a triangle mesh, or prepare a batch in `on_activate`.
- Loosen the 1 cm gate.
