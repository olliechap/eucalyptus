# VFX build spec (`euc_vfx`)

| | |
|---|---|
| Module spec | [rendering/vfx.md](../../modules/rendering/vfx.md) |
| Crates | `euc_vfx` (L3); `euc_vfx_graph` (L3, shared; the runtime depends on it) |
| Level now | v1 partial: GPU sprite particles from module lists |
| Next level | impacts, tracers, decals and weapon FX for the 3D slice (P3a), competitive smoke (P3b), weather (P4, VFX-12 done), hero smoke (P5) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `.mvfx` RON effects compiled to parameter blocks for one shared kernel; fixed 60 Hz GPU simulation,
  depth collision, free lists, per-view bitonic sort, soft premultiplied sprites; seeded randomness
  (same particles at 60 and 144 fps); page heap sized against binding limits; tiers and category
  budgets. `vfx.debug_view` (overdraw, emitter bounds, budget panel) and the `vfx_*` agent tools
  (VFX-02, done); the debug view is read by key but not marked live, since it is a session
  setting and the settings check refuses a live session setting. 10 of 15 settings live.
  Sprites draw interpolated toward the next step, and effects outside every view are not drawn
  and sleep after a one-second grace time (VFX-01, done).
- Sprites draw through the particle material domain in per-view runs back to front by emitter,
  lit per vertex from the renderer's forward lighting when their material is Lit, with flipbooks
  that blend frames (VFX-07, done).
- Sprites whose material is `LitPerPixel` are lit at each pixel along the material's normal, on every
  tier but Low (VFX-17, in review), and so are ribbons, beams and meshes (VFX-28, in review).
- The graph model and a compiler that fuses each effect into one kernel (VFX-03, VFX-04),
  entity attachment with ECS events and `Emitter`s (VFX-05), LOD for running effects (VFX-10)
  and pooled impact decals (VFX-08), all in review.
- Ribbons, beams and built-in mesh particles (VFX-06, done).
- The impact table: cooked (kind, surface) lookups with fallbacks, refused on any uncovered
  physics surface, and an `ImpactEvent` drain that spawns the effect and decal in the hit's
  frame and hands back the sound cue (VFX-09, done).
- Spawn parameters: an effect's user parameters set per spawn, per `Emitter` and on running
  instances through per-instance rows and a user block the fused kernel reads; the impact
  energy scale reaches effects (VFX-18, done).
- Occluding smoke: `VfxImportance::Occluding` effects carry their gameplay `SightVolume`, are
  exempt from tier, LOD, sleep, culling and category budgets, and paint a target of their own
  that a composite lays over the scene at exactly `vfx.competitive_smoke_floor` × the volume's
  opacity along every sight line (VFX-11, done).
- Weather particles: the `Wind` and `WrapVolume` modules, the frame's wind as one velocity or
  the environment's wind volume, a spawn scale on running effects, and `WeatherVfx`, which
  runs a rain, a snow and a dust effect around the camera from a `WeatherDrive` (VFX-12, done).
- **Missing:** module output links and per-effect layouts, CPU target, local-space emitters, volume renderers and meshes from the geometry module,
  mesh particle orientation state, low-res translucency, HZB culling, the `Decal` component,
  VFX lights, physics collision, async compute, a page-use view, the
  rest of the `vfx.*` surface.

## Work packages

### VFX-01 Interpolation and frustum culling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** Particles render interpolated between 60 Hz steps (smooth at 144 fps), and emitters
outside every view skip drawing (and simulation past a grace time).

**Tests.** `interpolated_position_between_steps`; `offscreen_emitter_not_drawn`; determinism test
still passes.

**Done when.** `cargo test -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** Simulation results unchanged by rendering frame rate.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-b.md` B7; record `reviews/done-sweep/VFX-01.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### VFX-02 Debug view and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** `vfx.debug_view` (overdraw, page use, emitter bounds) and `vfx.*` tools (list effects, spawn,
read budgets).

**Tests.** Golden per debug view; contract tests.

**Settings.** `vfx.debug_view` live.

**Done when.** `cargo test -p euc_vfx -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Spawning through a tool needs the session write permission.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-a.md` A8; record `reviews/done-sweep/VFX-02.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### VFX-03 Graph model

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** `euc_vfx_graph`: emitters, stages, modules, user parameters, the RON format, with `.mvfx`
version 1 converting into it.

**Tests.** Round trips; `mvfx_v1_converts`.

**Done when.** `cargo test -p euc_vfx_graph -p euc_vfx`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** New crate in `LAYERS` at L3.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-b.md` B7, with the architect's sign-off (delegated) for the `layers.ron` row and edge; record `reviews/done-sweep/VFX-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### VFX-04 Graph compiler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | VFX-03 | done |

**Goal.** Modules emit WGSL snippets fused per stage into one kernel per effect with a packed
attribute layout (Slang later, with MAT-09).

**Tests.** A compile test per module; `fused_kernel_matches_shared_kernel` on the existing effects.

**Done when.** `cargo test -p euc_vfx_graph -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** Compile errors name the module and parameter. Once cooked VFX lands, put source loading and the compiler behind an `euc_vfx` `tools` feature, so a shipping client loads only cooked effects (rule 7: no runtime shader compilation in shipping builds); `euc_vfx_graph` keeps `ships = true` until then (layer-map review, VFX-03 condition 8).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-b.md` B10; its GPU test binary (`tests/fused.rs`, L8889) ran 19.31 s in r2, so an adapter was present, with the Review line's `tools`-feature obligation copied into the vfx module spec; record `reviews/done-sweep/VFX-04.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### VFX-05 Attachment, emitters and events

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** An `Emitter` component attaches an effect to an entity or bone, stops when its owner dies,
and gameplay spawns effects with ECS events; pooling keeps spawn latency inside a frame.

**Tests.** `effect_follows_bone`, `owner_despawn_stops_emitter`, spawn latency test.

**Done when.** `cargo test -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** Gameplay never waits on the GPU.

**Built.** Design review `vfx05-attachment` (option D, under the binding layer review): effects follow entities' `euc_physics::WorldTransform`; bones are socket-follower entities, so there is no animation edge. `SpawnVfx` events drained by `VfxPlugin` in every schedule run, the `Emitter` component, `VfxWorld::sync_ecs` from the feature's extract, owner and target despawn by `is_alive` polling, pooled slots and run buffers (`reserve_instances`), and readbacks that drop the lock before waiting on the GPU. `effect_follows_bone` drives a socket-follower child directly; running it against animation's socket system waits for ANIM-19. Done-sweep fixes: a `SpawnVfx` whose effect is not loaded is dropped alone, logged and counted in `VfxStats::spawn_errors`, and the run's other events still spawn (`drain` returns the count spawned; before, its `?` returned at the first such event and lost the rest); `sync_ecs` keeps its query and its two lists in `VfxWorld` and clears them each call, so a warmed call allocates nothing (`a_warmed_sync_ecs_does_not_allocate`: 0 allocations over 100 calls with 50 emitters); and `euc_client` calls `reserve_instances(8_000)`, the spawn-requests-per-frame hard limit, when it builds the feature. Run buffers are sized for the effects loaded at that call (none at client start) and grow on a slot's first use.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/combined-pr529-review.md` X4 to X8 ("Per WP after the merge"), which closes `reviews/done-sweep/conformance-ruling-2.md` C12 to C14, with X8's module spec wording in this change and X6 filed as VFX-21; record `reviews/done-sweep/VFX-05.md`; merged in #529 (6d5dfd04), with its logs `ci-logs/sweep-batch-ci-79bd5c7c.log`, `ci-logs/sweep-batch-dbg-79bd5c7c.log`, `ci-logs/sweep-batch-targeted-7856e19f.log`, `ci-logs/sweep-batch-targeted-3c0fb178.log`, `ci-logs/sweep-batch-targeted-6dd66f74.log`, `ci-logs/sweep-batch-mutations-7856e19f.log`, each "ci ok" with no skips where it is a full run. Every dependency is `done`.

### VFX-06 Ribbons, beams and mesh particles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | VFX-04 | done |

**Goal.** Ribbon and beam renderers (tracers, trails) and mesh particles (shell casings, debris).

**Tests.** A golden per renderer.

**Done when.** `cargo test -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** Each renderer within its category budget. A lit renderer's group 1 keeps 4
vertex-visible storage buffers or fewer, so the lit pipeline stays inside WebGPU's default limit of
8 (VFX-07's stage budget); otherwise it relies on raised adapter limits.

**Built.** `Ribbon`, `Beam` and `Mesh` render modules (one render module per emitter), packed into a
new `renderer` slot of the parameter block (272 bytes); the spawn now stores each particle's spawn
number. Three particle stages beside the sprite's share its group 1 (four storage buffers) and have
lit entries; each registers with its default materials when an effect that uses it is loaded, so
the first spawn compiles nothing. A ribbon is a draw run of its own per emitter instance, gathered
oldest first by age in spawns (safe across the counter wrapping); beams and meshes batch like
sprites. Mesh particles are built-in convex shapes (box, hexagonal prism), not meshes from the
geometry module. The overdraw view counts every pixel a ribbon, beam or mesh covers. Goldens,
drawn with a material that shows the stage's uvs: `beam_golden_matches_the_cpu_twin`,
`ribbon_golden_matches_the_cpu_twin`, `mesh_golden_matches_the_cpu_twin`; and
`lit_mesh_matches_the_cpu_twin`, `renderer_registers_when_its_effect_loads`,
`every_renderer_draws_lit_with_its_default_and_in_the_overdraw_view`. Follow-ups worth a WP:
opaque, depth-writing debris and casings (P4), and compiling a (material, stage) pipeline on first
use rather than every Particle material for every stage (an interface request to materials).
Particles count against their category's budget as sprites do: a renderer changes how particles
draw, not how many there are.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-b.md` B9; record `reviews/done-sweep/VFX-06.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### VFX-07 Lit particles and flipbooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | MAT-07, REND-07, LGT-14 | done |

**Goal.** Particles lit by the clustered lights and sky, and flipbook animation with frame blending.
Every sprite draws through the material system's particle domain, so an effect names a
Particle-domain material and unlit stays the cheap default.

**Scope.** Particles bind forward lighting at group 2 through `forward_light_layout_entries` and
`ForwardLightReads` (vertex stage for per-particle lighting, using `fwd_pixel_of`).

**Read first.** `reviews/vfx07-lit-particles-flipbooks.md` (the binding design),
`reviews/lgt14-forward-lighting-v2.md`, `reviews/mat07-decal-particle-domains.md` and its
addendum, `euc_renderer/src/forward_light.rs`, `euc_materials/src/particle.rs` and `shader.rs`,
`euc_vfx/src/feature.rs`.

**Tests.**
- `euc_vfx_graph`: `flipbook_frame_at_time`, `sprite_material_and_flipbook_round_trip`,
  `flipbook_and_sprite_values_are_checked`, `emitter_params_pack_the_flipbook_like_the_wgsl`.
- `euc_materials`: `particle_modules_include_forward_lighting`, `particle_data_frame_size`,
  `lit_stage_pipelines_pick_entry_and_group_2`, `lit_entry_is_checked`,
  `lit_fallback_draws_while_compiling`, `standard_flipbook_blends_frames_and_follows_motion`,
  `the_cook_matches_the_runtime_with_lit_particle_stages`.
- `euc_vfx` unit: `run_order_is_far_to_near_and_merges_equal_draws`,
  `runs_collapse_by_draw_past_the_limit`, `sort_key_orders_runs_then_distance`,
  `twin_interpolates_like_the_rasteriser`, `sprite_stage_identifiers_are_prefixed`,
  `the_default_sprite_materials_compile_in_their_blends`.
- `euc_vfx` GPU: `lit_sprites_match_the_cpu_twin`, `lit_particles_fall_back_without_a_publisher`,
  `unlit_particles_bind_no_forward_lighting`, `lit_particles_take_the_sun_shadow` (`tests/lit.rs`);
  `flipbook_golden_matches_the_cpu_twin` (`tests/flipbook.rs`);
  `emitters_draw_back_to_front_by_material_run`, `missing_material_draws_the_default_sprite`,
  `the_cook_matches_the_runtime_for_the_sprite_stage` (`tests/runs.rs`). Every existing test passes
  with only its setup changed.

**Done when.** `cargo test -p euc_vfx -p euc_vfx_graph`; `cargo test -p euc_vfx --features tools`;
`cargo test -p euc_materials` (and `--features tools`); `cargo test -p euc_lighting -p euc_renderer`;
`cargo test -p euc_client -p euc_engine_mcp`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Unlit stays the cheap default: unlit pipelines have the one-entry group 2, and a view
with no lit run declares no `forward.*` read and builds no lit group. VFX creates no group 2 layout
desc of its own. `vfx_flipbook_frame` equals `Flipbook::frame_at` and the lit entry equals
`twin::corner_lighting` term for term. No `euc_renderer` or `euc_lighting` change; `layers.ron`
gains only the `("euc_vfx", "euc_materials")` edge. `plan_runs` never reads hash-map order, and
the runtime lock is never held across a GPU wait or with VFX's own lock.

**Built.** Design review `vfx07-lit-particles-flipbooks`. VFX registers its sprite stage
(`euc_vfx::sprite`, `vs_vfx_sprite` and lit `vs_vfx_sprite_lit`) and three default soft-dot
materials (`vfx.sprite.alpha`, `.additive`, `.premultiplied`) with the material runtime; each
emitter draws its `Sprite` material, or the default in its blend (an unknown or non-Particle name
counts in `VfxStats::material_missing`). Each view orders its visible emitters far to near by their
bounds' centres and merges neighbours with the same pipeline, group 2 and group 3 into runs
(`euc_vfx::draw`, at most 1,024, collapsing to one per draw past that); the gather keys particles by
run then distance, a one-thread `runs` scan writes one indirect draw per run, and the counters
`draw_runs`, `lit_runs`, `draw_runs_dropped` and `draw_runs_collapsed` report them. Lit materials
light each corner per vertex from the renderer's forward lighting along a normal bent by
`normal_bend`; the `Flipbook` module (over life or a fixed rate, hold or loop, optional random
start) picks two frames per particle in the vertex stage and the material blends them with
`ParticleData.frame_blend`. `VfxFeature::new` and `with_settings` take the material runtime.
Deviations from the design's tests, all in the test rigs: `lit_particles_take_the_sun_shadow`
places a (1.2, 0.08, 1.2) slat over the effect's +X half along the sun's ray at (0.6, 2.6, 0.4)
with 24 particles, because the design's slat at (0, 2.6, −0.4) shadows none of the effect under a
sun toward −Z, and it renders from (0, 1.0, 1.5) at 128 × 128 so that at least 3 shadowed and
3 lit particles each have 100 compared pixels (a 0.5 m sprite covers about 80 pixels from the
golden's camera); the flipbook control counts pixels whose nearest cover
blends, since a nearer particle can hide a farther one's blend; tests 23 to 25 live in
`tests/runs.rs`; `spawn_event_starts_same_frame` needs a device now, for the material runtime, and
returns early without one.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-b.md` B5 (doubled sample, passed), with the architect's sign-off (delegated) for its `layers.ron` edge; record `reviews/done-sweep/VFX-07.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### VFX-08 Decals and the decal pool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | MAT-07 | done |

**Goal.** Projected deferred decals (bullet holes, scorch, blood if the game wants it) with a pool
that recycles the oldest within a budget.

**Tests.** Goldens; `pool_recycles_oldest`, pool stability over 10,000 spawns.

**Done when.** `cargo test -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** Decals never write normals on surfaces that opt out.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-b.md` B10; record `reviews/done-sweep/VFX-08.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### VFX-09 Impact table and weapon effects

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | VFX-05, VFX-06, VFX-08, PHYS-02 | done |

**Goal.** An `ImpactTable` asset maps (surface type, impact kind) to effect, decal and sound, with a
cook validation that every surface has an entry; muzzle flash, tracer and impact effects for the
slice's weapons are game content that uses it.

**Tests.** `impact_table_covers_every_surface`; spawn latency from hit to first frame.

**Done when.** `cargo test -p euc_vfx -p euc_audio`; `cargo run -p xtask -- ci`.

**Review.** The engine ships only neutral example entries.

**Built.** `euc_vfx::impact`: `ImpactTableSource` (RON), `ImpactTable::cook` and `validate`
against `physics_surfaces(&MaterialTable)` and the kinds gameplay sends, `lookup` and
`lookup_batch` (surface chain outside, kind chain inside, then the default), `Impacts::bind` and `fire`, and `ImpactPlugin` with
`ImpactHandle`, `ImpactEvent` and `ImpactSound`. `DecalPool::spawn_scaled` sizes marks by the
energy curve. Tests: `impact_table_covers_every_surface`, `impact_table_covers_every_kind`,
`the_cook_refuses_a_broken_table`, `lookups_keep_the_surface_and_relax_the_kind_first`, `binding_names_every_unresolved_asset`,
`impact_spawns_in_the_hit_frame` (a hit sent in `Tick` is fired, its effect spawns in that
frame's first step at the hit with +Z along the normal, its decal is placed and its cue heard)
and `a_failed_part_does_not_stop_the_burst`. Only `EXAMPLE_IMPACT_TABLE`'s neutral entries
ship; muzzle flashes and tracers are game content built on `SpawnVfx` and the beam and ribbon
renderers. The energy scale reaches effects through `energy_scale` (VFX-18). Not built:
a `bench_impact_lookup` budget, the `vfx.*` impact validation tool and lookup log, and cooking
tables in the asset pipeline. The VFX-06 review's nits 1 and 2 are fixed here: the stale
`stages` comment, and a failed renderer registration is retried on the next prepare.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-b.md` B2 (sample, passed), with VFX-24 filed; record `reviews/done-sweep/VFX-09.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### VFX-10 Significance and LOD for running effects

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | VFX-05 | done |

**Goal.** A significance manager ranks emitters by distance, screen size and importance and changes
LOD of running effects, so a spawn storm stays in budget.

**Tests.** The spawn storm test; `lod_change_keeps_live_particles`.

**Done when.** `cargo test -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** Gameplay-relevant effects (smoke that blocks sight) are never culled by significance.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-b.md` B9 to B14; record `reviews/done-sweep/VFX-10.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### VFX-11 Competitive smoke rules

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | VFX-10, VFX-18 | done |

**Goal.** Smoke that blocks sight draws, on every client and whatever the player's tier or
settings, exactly `vfx.competitive_smoke_floor` × the gameplay volume's opacity along every sight
line: never more than the volume (so nobody sees less than the server and bots) and never less
than the floor (so low settings never see through). Today gameplay smoke is `Critical`, so it is
never culled, but over budget its LOD halves its spawn rate, `vfx.tier` scales it, it sleeps when
offscreen, its opacity is whatever its particles add up to, and nothing reads
`vfx.competitive_smoke_floor`.

**Read first.** Module spec: Smoke grenades and competitive fairness, Significance and budgets,
What to build items 7 and 17, Determinism, Invariants 4 and 5, Known traps, Human review
required, design decision VFX-D6, the `vfx.competitive_smoke_floor`, `vfx.tier` and
`vfx.lowres_translucency` rows. `reviews/rhi22-io12-vfx18-vfx11-expansions-review.md`,
section 4. `euc_vfx/src/world.rs` (`VfxImportance`, `plan_step`, LOD, sleep, tier scale,
`VfxBudgets`), `src/attach.rs` (`SpawnVfx`, `Emitter`, `sync_ecs`), `src/feature.rs` (the sprite
draw in the translucent slot, scene depth, soft particles), `src/draw.rs`; `euc_renderer`'s graph
(`create_texture`); `euc_math/src/lib.rs` (`WorldPos`, `Vec3`, `Quat`); post's competitive
profile (POST-03).

**Change.**
- `euc_math`: `SightVolume`, `SightShape` and `optical_depth`, the one model of a sight-blocking
  volume that gameplay's line of sight, bots' perception (GAME-32) and this WP share.
- `euc_vfx`: `VfxImportance::Occluding`; `Occluder`; `SpawnVfx::occluder`, `Emitter::occluder`;
  `Vfx::set_occluder`, `Vfx::occluders`; significance, LOD, sleep and tier handling of occluding
  effects; the occluding accumulation target and composite; `VfxBudgets` rows; new `VfxError`
  variants; the setting read.
- Module spec: the Smoke grenades and competitive fairness section gets rules 1 to 6 below; the
  Significance section names `Occluding`; Implementation status. Math spec: Implementation
  status. The `vfx.competitive_smoke_floor` row.

**API.**

```rust
// euc_math
/// A sight-blocking volume in world space: a uniform medium inside a sphere or an oriented box.
/// Gameplay owns it; VFX draws it.
#[derive(Clone, Copy, Debug, PartialEq)] // and serde, as euc_math's other public types
pub struct SightVolume {
    pub centre: WorldPos,
    pub shape: SightShape,
    /// Optical depth along the core line: a sphere's diameter, a box's shortest axis through
    /// its centre. Opacity along a line is 1 − exp(−depth).
    pub core_depth: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SightShape {
    Sphere { radius: f32 },
    Box { half_extents: Vec3, rotation: Quat },
}

impl SightVolume {
    /// Optical depth of the segment `from` → `to` inside the volume: extinction × the length of
    /// the segment inside the shape. Uses only + − × ÷ and sqrt, so it is bit-identical on every
    /// target; 0 for a segment that misses.
    pub fn optical_depth(&self, from: WorldPos, to: WorldPos) -> f32;
}

// euc_vfx
pub enum VfxImportance {
    Normal,
    LocalPlayer,
    Critical,
    /// Draws a gameplay sight-blocking volume under the competitive smoke rules.
    Occluding,
}

/// The gameplay volume an occluding effect draws, and the colour it has where no particle is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Occluder {
    pub volume: euc_math::SightVolume,
    /// Linear RGB.
    pub colour: [f32; 3],
}

pub struct SpawnVfx { /* … existing fields … */ pub occluder: Option<Occluder> }
pub struct Emitter { /* … existing fields … */ pub occluder: Option<Occluder> }

pub struct VfxBudgets {
    // … existing fields …
    pub occluding_effects: u32,
    pub occluding_particles: u32,
}

pub enum VfxError {
    // … existing variants …
    /// `Occluding` with no `occluder`, or an occluder on another importance.
    OccluderMismatch,
    NotOccluding(VfxInstanceId),
}

impl Vfx {
    /// Replaces a running occluding effect's volume; drawn from the next frame.
    pub fn set_occluder(&self, id: VfxInstanceId, occluder: Occluder) -> Result<(), VfxError>;
    /// The occluding effects running now, for tools and tests.
    pub fn occluders(&self) -> Vec<(VfxInstanceId, Occluder)>;
}
```

**The rules** (they go into the module spec's Smoke grenades and competitive fairness section):
1. **Occluding effects.** `VfxImportance::Occluding` marks an effect that draws a gameplay
   sight-blocking volume. It carries that volume (`Occluder`): the same `euc_math::SightVolume`
   gameplay uses for server line of sight and bots' perception. Gameplay owns it and updates it
   (`Vfx::set_occluder`, or `Emitter::occluder`, which updates in place without a restart)
   whenever its volume grows, moves or thins; VFX never animates it. An occluding spawn without
   an occluder, or an occluder on another importance, is refused (`OccluderMismatch`; logged on
   the event path) and draws nothing.
2. **Opacity is analytic.** For each pixel, the drawn opacity of all occluding effects together
   is exactly `vfx.competitive_smoke_floor` × (1 − exp(−τ)), where τ is the sum of
   `optical_depth` over every occluder whose volume meets the view, along the pixel's view ray
   from the near plane to the first opaque surface (scene depth). Nothing else changes it: not
   particle count, tier, LOD, budgets, render resolution, or when this client started the
   effect. This holds along every sight line, including to a target standing inside the volume
   and from a camera inside it.
3. **Particles are paint.** An occluding effect's particles never draw into the scene directly.
   They accumulate (premultiplied) into a target of their own at the frame's render resolution.
   The composite, after every other VFX draw in the translucent slot, gives the smoke the
   particles' colour where they cover a pixel and the occluder's `colour` elsewhere, at rule 2's
   opacity. Outside every volume it draws nothing.
4. **The same paint everywhere.** An occluding effect ignores `vfx.tier`, never changes LOD,
   never sleeps offscreen, is never culled, and lights the same way on every tier: its particles
   take no tier-dependent lighting input (no shadow cascades, no per-pixel or fallback path that
   depends on the tier). It is not charged to its category's budget; `VfxBudgets` reports
   occluding effects and particles separately. Its particles are seeded like every effect's
   (module rule 1); a client that starts it late shows younger paint, which changes colour
   detail, never opacity.
5. **Resolution.** The accumulation and the composite run at the frame's render resolution, never
   on a low-resolution translucency path (`vfx.lowres_translucency`, VFX-13). How low render
   resolution may go in competitive play is post's competitive profile, not VFX's.
6. **Who sets the floor.** `vfx.competitive_smoke_floor` stays `Game` scope with no `player:`
   field: the game's configuration sets it, the same for every player of a build, and no menu
   offers it. It becomes live. 1 (the default) draws exactly the gameplay volume. A per-match
   value from a server waits for session settings.

**Steps.**
1. `SightVolume::optical_depth`: segment–sphere and segment–oriented-box intersection lengths,
   times `core_depth` / the core length. No transcendental functions.
2. Significance: `Occluding` effects are skipped by tier scaling, LOD changes, sleep and culling,
   and charged to the occluding counts, not their category's.
3. `Occluder` on `SpawnVfx` and `Emitter`; `sync_ecs` updates a changed occluder in place, as it
   does `Emitter::params` (VFX-18); `set_occluder`; `occluders`.
4. Drawing: occluding effects' particles draw into a transient RGBA16F target
   (`create_texture`, made only in frames with a visible occluding effect); the visible
   occluders go in a storage buffer (CPU-culled by their volume against the view, never by
   particle bounds); a composite reads scene depth and that target and writes rule 2's opacity
   and rule 3's colour over the scene. Its WGSL computes τ with the same intersection maths as
   `optical_depth`, and a CPU twin test holds them together.
5. Read `vfx.competitive_smoke_floor` when the feature is made and when settings change.
6. Docs: the rules into the module spec; Implementation status of both modules; the setting row
   (`live: true`; help: "Opacity of gameplay smoke as a fraction of the gameplay volume's, along
   every sight line. 1 draws exactly the volume.").

**Tests.**
- `sight_volume_optical_depth` (euc_math): through a sphere's centre gives `core_depth`; tangent
  and missing segments give 0; a segment ending inside gives its share; along a box's shortest
  axis gives `core_depth`, and a rotated box agrees with the unrotated one in its own frame; from
  inside; reversed endpoints give the same bits; two calls give the same bits.
- `smoke_fairness_across_tiers` (lavapipe): one occluding effect (a sphere with `core_depth` for
  0.95 opacity), the same seed, in four sessions at tiers low to ultra, the low one with every
  category budget at 0. The camera is outside and looks through the volume along a 9×9 grid of
  sight lines. Each pixel's opacity is recovered from two renders over an opaque black and an
  opaque white backdrop, reading linear scene colour before post. On every line, every session is
  within 1/255 of floor × (1 − exp(−τ)) from `optical_depth`, and of the others.
- `smoke_floor_holds_to_a_target_inside`: an opaque box 1 m inside the volume. At its pixels the
  opacity is floor × (1 − exp(−τ to its surface)) within 1/255, less than the full chord gives.
- `smoke_never_hides_more_than_its_volume`: with the effect's particles spawned well beyond the
  volume, sight lines passing 0.05 m outside the shape have opacity 0 within 1/255.
- `camera_inside_the_smoke`: from the volume's centre, each line's opacity matches τ from the
  camera.
- `competitive_floor_setting_is_read`: a floor of 0.5 halves the opacity on every sampled line; a
  floor of 0 gives a frame equal, bit for bit, to the same frame with no occluding effect.
- `occluding_smoke_never_lods_or_sleeps`: under the spawn storm and offscreen for 5 s it stays at
  LOD 0, keeps spawning, is never culled or asleep, and is charged to the occluding counts.
- `occluding_paint_matches_across_tiers`: its particles, read back with the tool readback, are
  bit-identical across the four tier sessions after 2 s.
- `occluder_updates_apply_without_restart`: `set_occluder` and a changed `Emitter::occluder` grow
  the sphere; the instance id and particles persist; the opacity follows the new volume from the
  next frame.
- `occluder_mismatch_refused`: `Occluding` without an occluder, and an occluder on a `Critical`
  spawn, are refused and draw nothing.

**Settings.** `vfx.competitive_smoke_floor` gets `live: true` and the help in Steps 6. Key,
default, range and scope do not change.

**Done when.**
- `cargo test -p euc_math -p euc_vfx`; `cargo run -p xtask -- check-settings`;
  `cargo run -p xtask -- ci`.
- The module spec has rules 1 to 6 in its Smoke grenades and competitive fairness section and
  `Occluding` in Significance and budgets; both modules' Implementation status;
  `progress.md`'s VFX and math rows; this build spec's Where the code stands; status `review`.

**Review.**
- Rules 1 to 6 hold as written; the delegated reviewer signs off the rules and the budget
  exemption (module spec, Human review required).
- Opacity depends only on the occluders, the floor and scene depth, never on particles.
- Seeded particles (rule 1); gameplay reads its own volume and never particles (rule 2); the
  example effects stay neutral (rule 3); no game names in the engine.
- `optical_depth` is bit-identical across targets (no transcendental functions).

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): occluding smoke's opacity is exactly the gameplay volume's, and particles only paint colour inside it (rules 2 and 3), met: `fs_smoke`'s opacity is floor × (1 − exp(−τ)) from the occluders and scene depth only; `smoke_fairness_across_tiers`, `smoke_never_hides_more_than_its_volume` and `box_and_overlapping_volumes_match_the_twin` pass on lavapipe (L10347). Whether the look is right is a taste check, carried below.
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-21): Person check: Ollie confirms the look (rules 2 and 3): occluding smoke's opacity is exactly the gameplay volume's, and particles only paint colour inside it.
- Person check (delegated, Decision Maker, 2026-11-21): rule 4's lighting, occluding smoke takes no shadows and no tier-dependent lighting, met: `plan_view` (`feature.rs`:2710 to :2727) draws every occluding run with the unlit pipeline on every tier, so no shadow cascade or tier path is bound; `occluding_paint_matches_across_tiers` passes (L10347).
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-21): Person check: time vfx.smoke_paint and vfx.smoke_composite with four screen-filling occluders on one real GPU, at 1440p and 4K, against the competitive firefight budget (≤ 0.8 ms for all VFX). A result over budget goes to a person as a cost question (paint cap, VFX-22); it never changes opacity.
- Sign-off (delegated, Decision Maker, 2026-11-21): rules 1 to 6 and the budget exemption, given: `reviews/done-sweep/batch12-ruling-a.md` A5.

**Built.** `SightVolume` and `optical_depth` in `euc_math`; `Occluding` effects drawing an analytic
volume through the smoke paint and composite passes, on every tier and whatever the budgets, from
spawn to stop and whether or not the heap has room for their particles. Deviations: no serde on
`SightVolume`, lit occluding paint draws unlit, the lavapipe composite is the CPU twin, and
`StepJob::occluding` and `DrawKey::occluding` are public.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-a.md` A5, with the delegated sign-off its Review line asks for (rules 1 to 6 and the budget exemption), two person checks met (delegated), the look carried to VER-23 and the timing to VER-20, and VFX-22 filed; record `reviews/done-sweep/VFX-11.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### VFX-12 Weather particles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WTHR-05, VFX-04 | done |

**Goal.** Rain, snow and dust fall around the camera, as thick as the weather says and pushed by
the wind: an effect can follow the wind field, stay in a box that travels with the camera, and
have its spawn rate turned up and down while it runs; and a small controller starts, feeds and
stops the three weather effects from one plain description of the weather.

This WP was "Weather particles and physics collision" (size L). Collision against physics
SDFs and the CPU scene is VFX-20: it is a different interface (physics and lighting's distance
fields) and is reviewed on its own.

**Read first.** Module spec: What to build 13, "Integration points" (the environment and
time-weather rows: VFX takes wind and rain rates as data, with no crate edge to either),
task slicing step 12. `euc_vfx_graph`: `v1.rs` (the parameter block), `compile.rs`
(`emit_builtin`, `force_order`), `graph.rs` (lowering). `euc_vfx`: `feature.rs` (`SIM_WGSL`,
`SHARED_KERNEL_WGSL`, the `vfx.simulate` pass), `world.rs` (`plan_step`), `tests/fused.rs`.
`euc_env_render`'s `WindVolume` and `WindTexture` (the wind volume's layout), and
`euc_weather`'s `WeatherState` and `WindField::sample` (what a game feeds in).

**Change.** `euc_vfx_graph`: `v1.rs` (`Wind`, `WrapVolume`, two `vec4`s more in the parameter
block), `graph.rs`, `modules.rs`, `compile.rs`. `euc_vfx`: `src/weather.rs` (new),
`src/feature.rs` (the wind in the step uniform, the wind volume binding, the shared kernel),
`src/sprite.rs` (the block's layout), `src/world.rs` (spawn scale), `src/lib.rs`,
`assets/weather_*.mvfx` (three neutral examples), `tests/weather.rs` (new).

**API.**

```rust
// euc_vfx_graph: two Update modules
EmitterModule::Wind { response_per_s: f32 }          // v += (wind(x) - v) * (1 - exp(-k dt))
EmitterModule::WrapVolume { half_extents_m: [f32; 3] } // keeps x in a box about the effect
pub const fn force_order::WIND: u8 = 5;

// euc_vfx
pub struct VfxWind { pub velocity_m_s: Vec3, pub volume: Option<WindVolumeRef> }
pub struct WindVolumeRef { pub texture: Texture, pub min_corner: WorldPos, pub extent_m: Vec3 }
impl Vfx {
    pub fn set_wind(&self, wind: VfxWind);
    pub fn wind(&self) -> VfxWind;
    pub fn set_spawn_scale(&self, id: VfxInstanceId, scale: f32) -> Result<(), VfxError>;
}
pub fn wind_response(velocity: Vec3, wind: Vec3, response_per_s: f32, dt: f32) -> Vec3;
pub fn wrap_volume(position: Vec3, centre: Vec3, half_extents: Vec3) -> Vec3;
pub fn terminal_velocity(gravity: Vec3, wind: Vec3, response_per_s: f32) -> Vec3;

pub struct WeatherDrive { pub rain_mm_per_h: f32, pub snow_mm_per_h: f32, pub dust: f32, pub wind_m_s: Vec3 }
pub enum WeatherLayer { Rain, Snow, Dust }
pub struct WeatherEffects { pub rain: Option<VfxSystemId>, pub snow: Option<VfxSystemId>, pub dust: Option<VfxSystemId> }
pub fn weather_intensity(layer: WeatherLayer, drive: &WeatherDrive) -> f32;   // 0..=1
pub struct WeatherVfx { /* the three running effects */ }
impl WeatherVfx {
    pub fn new(effects: WeatherEffects, seed: VfxSeed) -> Self;
    pub fn update(&mut self, vfx: &Vfx, camera: WorldPos, drive: &WeatherDrive) -> Result<(), VfxError>;
    pub fn instance(&self, layer: WeatherLayer) -> Option<VfxInstanceId>;
    pub fn stop(&mut self, vfx: &Vfx);
}
pub const EXAMPLE_RAIN_EFFECT: &str; pub const EXAMPLE_SNOW_EFFECT: &str; pub const EXAMPLE_DUST_EFFECT: &str;
```

**Steps.**
1. `Wind`: a force between the accelerations and the damping that pulls the velocity toward the
   wind where the particle is, exactly over the step. With `Gravity` it gives a terminal
   velocity of `wind + gravity / response`, so one number sets how fast rain or snow falls.
   The wind is the frame's `VfxWind`: one velocity, or the environment's wind volume (a 3D
   `Rgba32Float` texture read with `textureLoad` and blended by hand, clamped at its edges).
2. `WrapVolume`: after the step, a particle that left the box about the effect's origin comes
   back in on the far side. The box moves with the effect, so a camera-following effect keeps
   its density however fast the camera goes.
3. Both in the parameter block and the shared kernel, and in the fused kernel with the same
   result; `local_bounds` of a wrapped emitter is its box.
4. `set_spawn_scale`: an instance's spawn counts times a factor, applied at the next step.
5. `WeatherVfx`: each layer's effect is started at the camera when its intensity rises above
   zero, moved with the camera, scaled by its intensity and stopped (its particles finishing)
   when the intensity is zero. Intensity: rain and snow as the square root of the rate over a
   full rate (50 and 10 mm/h), dust as its level times the wind's speed over 10 m/s.
6. Three example effects in the `Weather` category: rain as beams, snow and dust as sprites.

**Tests.** `euc_vfx_graph`: the modules lower both ways, bad values are refused, the fused
code. `weather.rs` unit tests: the response and wrap formulas, terminal velocity, intensities,
the controller's starts, scales and stops on a CPU world. `tests/weather.rs` (GPU): particles in
wind reach `terminal_velocity` and match `wind_response` step by step on a fixed seed; a wind
volume with two halves blows each half its own way; a wrapped effect keeps every particle in
its box while the effect moves 200 m; the fused and shared kernels agree; the spawn scale halves
the live count; the example rain's count follows the rain rate.

**Settings.** None. `vfx.budget.weather.particles` already caps the category.

**Done when.** `cargo test -p euc_vfx_graph -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** `euc_vfx` has no edge to `euc_weather` or `euc_env_render` (`check-deps`). The same
seed gives the same particles at 60 and 144 fps with wind on. No game content in the examples.

**Built (review).** As above. Choices made
here, for a person to confirm:
- **Split.** The outline was size L with two interfaces; collision is VFX-20.
- **No crate edge.** The module spec says the weather reaches VFX as data through the
  environment. `WetnessParams` and the `wind_volume` graph resource are not published yet, so the
  data comes in through the `Vfx` handle (`set_wind`, `WeatherVfx::update`) and the game does
  the wiring: `WeatherState` to a `WeatherDrive`, `EnvironmentHandle::wind_texture` to a
  `WindVolumeRef`. `layers.ron` is unchanged.
- **Wind as a pull toward the wind**, not a force added to the velocity: one number sets both
  how fast a particle picks up the wind and, with gravity, how fast it falls.
- **Wrap, not respawn.** Particles in a camera box are wrapped in world axes, so a fast camera
  never outruns its rain. The box does not turn with the effect.
- **Intensity curves** (square root of the rate over 50 and 10 mm/h; dust by wind over 10 m/s)
  and the example effects' rates and sizes were chosen here.
- **The parameter block grew** from 272 to 304 bytes for every emitter. The fused update
  functions take one more argument (`o`), which a module registered outside the engine with
  hand-written calls to them would notice; none exists.
- The sprite stage's shared prelude changed with the block, so a game reruns its PSO cook once.

Still open:
- Weather under roofs, splashes and the gust: VFX-23, in review.
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-21): VFX-12: time the rain example (8,192 particles) and the weather step on the reference GPU against vfx's budget rows.
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-21): VFX-12: run cargo test -p euc_vfx on real GPU hardware and look at the three example effects in a game, in wind and while moving fast.
- Person check (delegated, Decision Maker, 2026-11-21): confirm the intensity curves and that the weather data arrives through the Vfx handle until the environment publishes WetnessParams: met; the curves are documented, clamped constants (weather.rs:36 to :42, intensity_follows_the_rates_and_the_wind at ci L10211) a game can bypass with set_spawn_scale, and the handle keeps euc_vfx free of euc_weather and euc_env_render (layer check L13513). The hand-off to WetnessParams is recorded in ENV-09. reviews/done-sweep/batch14-ruling-c.md C3.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-c.md` C3 (sample, passed), with person check 2 met (delegated), check 1 carried to VER-23, the GPU cost carried to VER-20, VFX-23 filed and the hand-off added to ENV-09; record `reviews/done-sweep/VFX-12.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### VFX-20 Physics collision for particles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VFX-12 | done |

**Goal.** Rain, snow and dust stop on the surfaces physics knows about, on screen and off it.
Today particles collide only with the main view's depth buffer (`CollideDepth`), so rain falls
through a roof the camera is not looking at, and weather wrapped around the camera pours through
every surface behind it. After this WP an emitter with `CollideScene` collides with a
**scene field**: a top-down height field around the camera, filled from physics' `SceneQuery` by
at most `vfx.cpu_collision_queries` downward rays a frame, uploaded as a texture the simulation
samples. Rain can die where it lands, snow can rest. The field is the CPU-scene half of the
spec's collision; the global-SDF half needs lighting's distance fields, which do not exist yet
(see Split).

**Split.** The outline was the global SDF from lighting for GPU particles and `VfxCollisionQuery`
over physics for flagged emitters. Lighting has no global distance field (LGT's SDF tracing is
not built) and physics offers ray, shape and overlap queries, not distance fields. This WP builds
the physics half; GPU collision against a global SDF stays open until lighting publishes one, and
is listed as Still open rather than a new WP, since its shape depends on lighting's.

**Read first.** Module spec: What to build 16, the `VfxCollisionQuery` sketch, the physics and
lighting rows of Integration points, the `vfx.cpu_collision_queries` setting. VFX-12 above (the
weather effects and the wrap box). `euc_physics::query` (`SceneQuery::raycast`, `Ray`,
`QueryFilter`, `RayHit`): the public query API only. `euc_vfx_graph`: `v1.rs` (`CollideDepth`,
the parameter block), `graph.rs`, `modules.rs`, `compile.rs` (`GpuEmitContext`, the kernel
contract). `euc_vfx`: `feature.rs` (`SIM_WGSL`, `collide`, the step uniform, the sim layout),
`weather.rs` (the example effects).

**Change.** `euc_vfx_graph`: `v1.rs` (`CollideScene`; the collide slot's `x` becomes flags),
`graph.rs`, `modules.rs`, `compile.rs` (`GpuEmitContext::bool`, the contract). `euc_vfx`:
`src/collision.rs` (new: the query trait, the physics adapter, `SceneField`), `src/feature.rs`
(the field texture at sim binding 10, two `vec4`s in the step uniform, `collide_scene`, the
kill flag), `src/lib.rs`, `src/settings.rs` (`vfx.cpu_collision_queries`), the three weather
examples (`CollideScene`), `tests/collision.rs` (new). Docs: this WP, the VFX module spec's
Implementation status, `vfx.settings.ron` (`live: true`), `progress.md`.

**API.**

```rust
// euc_vfx_graph: one Update module
/// Collides with the runtime's scene field: a particle that crosses the highest surface below
/// it this step lands on it, or dies when `kill`.
EmitterModule::CollideScene { bounce: f32, friction: f32, kill: bool }

// euc_vfx::collision
pub struct VfxRay { pub origin: WorldPos, pub dir: Vec3, pub max_dist: f32 }
pub struct VfxRayHit { pub position: WorldPos, pub normal: Vec3, pub distance: f32 }
/// Off-screen collision queries (module spec sketch); the field casts through it.
pub trait VfxCollisionQuery: Send + Sync {
    fn raycast_batch(&self, rays: &[VfxRay], out: &mut [Option<VfxRayHit>]);
}
/// Over one physics snapshot: solids only, the layers a game gives.
pub struct PhysicsCollision { /* Arc<SceneQuery>, QueryFilter */ }
impl PhysicsCollision { pub fn new(scene: Arc<SceneQuery>, layers: LayerMask) -> Self; }
impl VfxCollisionQuery for PhysicsCollision { .. }

/// A square of `SCENE_FIELD_CELLS`² cells of `SCENE_FIELD_CELL_M` about the camera, each the
/// height of the highest surface a ray down its centre hits, or none.
pub struct SceneField { .. }
impl SceneField {
    pub fn new(cells: u32, cell_m: f32) -> Self;
    pub fn recentre(&mut self, camera: WorldPos);          // cells that move in go stale
    pub fn refresh(&mut self, query: &dyn VfxCollisionQuery, budget: u32) -> u32; // rays cast
    pub fn height(&self, at: WorldPos) -> Option<f64>;
}
impl Vfx {
    pub fn set_collision_query(&self, query: Option<Arc<dyn VfxCollisionQuery>>);
    pub fn scene_field_height(&self, at: WorldPos) -> Option<f64>;
}
```

**Steps.**
1. Graph: `CollideScene` in v1 and the registry (bounce and friction 0 to 1, `kill`). The
   parameter block keeps its size: the collide slot's `x` becomes flags (1 depth, 2 scene), `w`
   the kill. `CollideDepth` and `CollideScene` in one emitter share bounce and friction, so the
   compile refuses two different pairs. The fused kernel emits `collide_scene(...)`.
2. `SceneField`: a toroidal grid (a cell keeps its texel as the window moves, so moving one
   cell re-casts one row). `recentre` snaps the window to whole cells around the camera and marks
   the cells that came in stale. `refresh` casts up to `budget` rays: stale cells first, nearest
   the camera first, then the oldest cast cells in turn, so a field over a still camera keeps
   refreshing for moving bodies. Rays start `SCENE_FIELD_TOP_M` above the camera and reach
   `SCENE_FIELD_DEPTH_M` down. A cell holds the hit's height, or none.
3. The feature: with a query set and a live emitter that has `CollideScene`, the prepare
   re-centres on the last camera, refreshes within `vfx.cpu_collision_queries` and uploads the
   changed field (R32Float; none is −1e30); otherwise no ray is cast. The step uniform gains the
   field's corner, cell size, size and texel offset; binding 10 holds the field (a 1×1 texture
   with none).
4. `collide_scene` in `SIM_WGSL`: the particle's cell; when the particle is at or below the
   cell's height and was above it before this step's move, it lands on the surface (velocity
   reflected about up with `bounce`, sideways kept by `1 − friction`), or, with `kill`, dies (a
   private flag the update reads, so no kernel signature changes). A particle that starts under a
   surface (indoors) is never lifted onto it.
5. The three weather examples collide: rain and dust die where they land, snow rests.
6. Counters: `scene_field_rays` (cast this frame), `scene_field_cells` (cells with a height).

**Tests.**
- Unit (`collision.rs`): a field over a mock query fills stale cells nearest first within the
  budget; re-centring by one cell re-casts one row and keeps the rest; `height` reads the right
  cell either side of a cell edge and at negative coordinates; the physics adapter hits a box in
  a `PhysicsWorld` (solids, not sensors).
- Graph: `CollideScene` packs flags, refuses bounce outside 0..1 and a second pair that differs
  from `CollideDepth`'s; the fused kernel calls `collide_scene` and matches the shared kernel.
- `tests/collision.rs` (lavapipe; numbers, read back with `read_particles`):
  `rain_dies_on_a_roof_off_screen`: a falling effect over a physics roof, the camera looking away:
  with the field no particle is below the roof after the fall time, and without it most are.
  `snow_rests_on_the_roof`: with `kill: false, bounce: 0, friction: 1` particles stay at the
  roof's height (within a step's fall) and keep there. `particles_under_a_roof_are_not_lifted`:
  an effect spawned under the roof falls to the floor of the field's column untouched by it.
  `no_query_no_rays`: with no query or no colliding emitter, `scene_field_rays` is 0.

**Settings.** `vfx.cpu_collision_queries` (256) becomes live: the field's rays a frame.

**Done when.** `cargo test -p euc_vfx -p euc_vfx_graph`, `cargo run -p xtask -- ci`.

**Review.** Physics is read only through `SceneQuery::raycast`; no `euc_physics` change. The
query count is bounded per frame. A field that is not set casts nothing. No particle is moved up
through a surface it was under. The sim kernel's shared text changes, so every effect's
simulation pipeline is new: cooked PSOs are cooked again.

**Built.** As the Steps above. On lavapipe, with the camera looking away from a 12 m
physics roof: 200 particles falling with `CollideScene(kill: true)` are all gone by step 58 and
were all above the roof at step 20, while without a query all 200 fall below it; with
`kill: false, bounce: 0, friction: 1` every particle rests within 2 cm of the roof's top and stays;
particles spawned under the roof fall past it untouched; the fused and shared kernels give the
same positions within 1e-4 with bounce; with no query, or no colliding effect, no ray is cast.
- Provisional on: VFX-12 (done).
- **The CPU scene as a top-down height field.** The spec's CPU path was per-particle
  `SceneQuery` rays for flagged emitters, but GPU particle positions never come back to the CPU
  (module rule 2), so rays cannot follow particles. The field turns the same budget of rays into
  something the GPU samples for every particle at once, on screen and off it, at the cost of
  seeing only the first surface of each column. That is what weather needs (roofs, ground,
  awnings); sideways collision off screen is the global distance field's job.
- **Crossing, not inside.** A particle collides only when it crosses its cell's surface in a step,
  so effects spawned indoors or under a bridge are never lifted onto the roof above them.
- **Shared bounce and friction.** The parameter block keeps its 304 bytes: the collide slot's `x`
  is now flags (1 depth, 2 scene) and `w` the kill; an emitter with both modules must give one
  pair. Existing effects' blocks are byte-identical.
- **Kill without a signature change.** `collide_scene` sets a private flag the update reads, so
  fused update functions keep their arguments; the field's uniforms are copied to private
  variables before any thread returns (GEOM-27's lavapipe fault).
- **Field constants**: 64 × 64 cells of 1 m (64 m about the camera, wider than the examples'
  24 m boxes), rays from 60 m above the camera reaching 200 m down; 4,096 cells refresh in 16
  frames at the default 256 rays. These were chosen here and are constants, not settings, until
  a game needs them changed.
- **Wiring.** A game hands `Vfx::set_collision_query` a `PhysicsCollision` over the frame's
  `PhysicsWorld::query()` snapshot; VFX does not reach into the ECS for physics. With no query
  nothing is cast and `CollideScene` does nothing.
- The examples collide: rain and dust die where they land, snow rests.
- The simulation kernel's shared text changed (the step uniform, binding 10, `collide_scene`), so
  every effect's simulation pipeline is new: cooked PSOs are cooked again.

Still open:
- **Global distance field collision** (the spec's GPU path off screen): lighting has no global SDF
  yet and physics offers none, so sideways collision off screen waits for lighting's distance
  fields. Not filed as a WP: its shape depends on lighting's.
- Splashes where rain dies (collision events that spawn child effects) stay VFX-23's.
- The field holds one surface per column: particles under a roof that is in the field fall through
  the floor beneath it off screen.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server did not connect, so the board was not updated.
- (Carried to VER-23, batch43-ruling-b.md P1.) Person check: run `tests/collision.rs` and the `euc_vfx` suite on real GPU hardware, and look at
  the rain example under a roof in a game. No golden is added.
- Person check (delegated, Decision Maker, 2026-12-08): decided, reviews/done-sweep/batch43-ruling-b.md P7. Person check: confirm the height-field reading of the spec's CPU collision (above), and the
  field's size, cell and ray reach.

**Spec.** What to build 16; the `VfxCollisionQuery` sketch; task slicing step 12.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-b.md` row 6; record `reviews/done-sweep/VFX-20.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d and 1ba55f37, docs-only since). Every dependency is `done`. Carried to VER-23: see its Person-check lines.

### VFX-13 Low-res translucency, OIT and async compute

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | REND-09, REND-14 | todo |

**Scope.** Half-resolution translucency with upsample, order-independent transparency, simulation on
the async queue.

**Review.** From VFX-07: group 0 stays the full-resolution view, so `fwd_pixel_of` and the froxel
grid stay right; the low-res pass binds a max-reduced scene depth of the target's size at group 2
binding 1, which `fwd_scene_view_depth` already scales by its own size; per-vertex lighting costs
the same at any resolution. Occluding effects (VFX-11) never take the low-resolution path: their
accumulation and composite stay at render resolution (rule 5).

**Spec.** Task slicing step 12.

### VFX-14 Hero smoke and volumes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | VFX-13 | todo |

**Scope.** Sparse-grid smoke simulation, volume rendering, opacity shadow maps. Check the licence of
any VDB library before adding it.

**Spec.** Task slicing step 13.

### VFX-15 v3: GPU-side spawning and significance

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | VFX-14, RHI-18 | todo |

**Scope.** Work-graph spawning, GPU significance, fires that interact with wind and weather.

**Spec.** Evolution path v3.

### VFX-16 Move the `vfx_*` agent surface into `euc_vfx`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | MCP-15 | done |

**Scope.** The `vfx_*` tools live in `euc_engine_mcp/src/vfx.rs` today. Move them into `euc_vfx`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_engine_mcp --test vfx`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-b.md` B4 (sample, passed), with the Done when line added; record `reviews/done-sweep/VFX-16.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### VFX-17 Per-pixel lit particles and normal-mapped flipbooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VFX-07 | review |

**Goal.** A few large particles (a fireball, hero smoke) are lit at each pixel with a normal map, so
a light close to one shows as a spot rather than a wash, and a flipbook's relief turns with the light.

**Read first.** Module spec: Implementation status (VFX-07, VFX-11, VFX-27), Performance.
`reviews/p5/vfx17-ruling.md`. VFX-07's Built paragraph. `euc_materials/src/{material,particle,shader,
compile,runtime}.rs`; `euc_vfx/src/{sprite,feature}.rs`; `euc_vfx/tests/{lit,flipbook,smoke}.rs`.

**Change.**
- `euc_materials`: the variant; the varying and `fs_material_particle_lit`; `normal` read in the
  Particle domain when the lighting is `LitPerPixel` (it still warns otherwise); the second pipeline,
  its manifest label and its cook records; `ParticleDraw`.
- `euc_vfx`: the sprite stage's pixel part; tier choice; counters; the CPU twin.
- Docs: module specs of vfx and materials-shaders (Implementation status), `progress.md`, and the
  guide or `what-to-use` page that lists particle lighting, if one does.

**API.**

```rust
// euc_materials
pub enum ParticleLighting { Unlit, Lit, Volume, VolumeIsotropic, LitPerPixel }

/// A stage's part for materials lit at each pixel. Appended to their modules only.
pub struct ParticlePixelStage {
    pub wgsl: String,
    /// A vertex entry returning `ParticlePixelVarying`.
    pub entry: String,
}
pub struct ParticleVertexStage { /* as now */ pub pixel: Option<ParticlePixelStage> }
```

The runtime call that resolves a draw takes whether per-pixel lighting is allowed. `ParticleDraw`
gains `per_pixel: bool`. The manifest label is `materials.<material>.particle.<stage>_pixel`; it must
stay under the existing label parser, and `<stage>_pixel` is refused as a stage's own name.

**Steps.**
1. Enum, varying, entry and compile; assert the pinned hashes first.
2. Stage API and checks (empty entry, an entry name already used), the two pipelines, cook records.
3. Sprite tangent and pixel entry, with the CPU twin beside it.
4. Tier choice, occluding rule, counters.
5. Tests, docs, gate.

**Tests.** The tolerance is VFX-07's: `|gpu - twin| <= 2e-3 + 1e-2 * |twin|` per channel.
- Near light: a point light 0.25 m in front of the centre of a 2 m sprite. Inverse square alone makes
  the centre `(0.25^2 + 1 + 1) / 0.25^2 = 33` times the corner. The frame matches the per-pixel twin at
  every covered pixel; the per-vertex twin, as a control, fails the same tolerance at the centre.
- Normal map: a tilted constant normal matches the twin, and the unmapped twin fails.
- Flat map: a constant (0, 0, 1) normal is within the tolerance of an unconnected pin.
- Handedness: a normal tilted to +X is brighter with the light on the +`u` side than on the other, and
  the same for +Y towards decreasing `v`; again with the sprite rotated 90 degrees and with `u` flipped.
- Flipbook: two frames tilted opposite ways, at blends 0, 0.5 and 1, match the twin of the blended
  normal; at 0.5 the result is symmetric about the centre within the tolerance.
- Far from the origin: the near-light case at 100 km gives the origin case's frame within the tolerance.
- Target size: the same view at half resolution matches the twin (D6).
- Low: the frame is bit-identical to the same graph as `Lit`. Low to High and back compiles nothing.
- Occluding: smoke paint with this material is bit-identical at every tier, with spawn scale held at 1.
- Fallback: ribbon, beam and mesh draws of this material equal `Lit`, and `per_pixel` is false.
- Existing: `standard_modules_hash_as_before_virtual_textures` passes unedited, and a PSO cook of the
  standard library has the records it had before.
- Counters, permutation count and the `normal` warning for the other four modes.

**Settings.** None. The live `vfx.tier` chooses; the material opts in.

**Goldens.** None. Every check is against a twin or another frame of the same run.

**Done when.** `cargo test -p euc_materials -p euc_vfx`; `xtask ci`; status `review`.

**Review.**
- Real-GPU run: carried to VER-23.
- Person check, carried to VER-20: the fragment cost on the reference machine. `bench_explosion_hero`
  with its fireball set to `LitPerPixel` stays within the spec's row (target 2.0 ms, hard limit 2.5 ms).
  Nothing on lavapipe says anything about this, and the hand-in must not suggest it does.

**Built.** As the Steps above, to `reviews/p5/vfx17-ruling.md` (D1 to D10). A material whose
`lighting` is `LitPerPixel` compiles with `ParticlePixelVarying` and a second fragment entry,
`fs_material_particle_lit`, in the same module; every other module keeps its text, and
`standard_modules_hash_as_before_virtual_textures` passes unedited. The sprite stage's pixel part
(`euc_vfx::sprite`, `vs_vfx_sprite_pixel`) adds the tangent, which follows increasing `u`; the
fragment lights the pixel along the graph's normal in that frame with `fwd_direct(..).diffuse` plus
the ambient irradiance over π, at `fwd_pixel_of(in.world)`, before any branch. Both pipelines are
built with the material. `MaterialRuntime::particle_draw(material, stage, allow_per_pixel)` picks
one, and `VfxFeature` allows per pixel on every `vfx.tier` but Low. `pixel_lit_runs` counts those runs;
`lit_runs` still counts every lit one.

On lavapipe, as shares of the tolerance (1 would fail; `tests/pixel_lit.rs`, no golden):
- A light 0.25 m in front of a 2 m sprite: all 4,356 covered pixels match the per-pixel twin, worst
  0.08. At the centre the frame's red is 2.55, and the per-vertex twin's is 0.14.
- At half the target size all 1,156 match, worst 0.08. At 100 km the frame matches the origin's, worst 0.00.
- A normal tilted to +X or +Y, upright and turned 90 degrees, lit from either side: all 4,356 match in
  each of the eight frames, worst 0.07; the twin without the map fails at 2,780 to 4,314 of them. Each frame
  is brighter than the unmapped sprite with the lamp on the side it leans to and darker on the other.
  A flat map is within 0.03 of an unconnected pin.
- A flipbook of two opposite tilts matches at blends 0, 0.5 and 1 (2,916 pixels each, worst 0.07). At
  0.5 no pixel differs from its mirror image; at 0 and 1 all do.
- Twelve overlapping sprites under the lit goldens' lights: 438 pixels, 184 under two or more, worst
  0.15.
- Low is bit-identical to the same graph as `Lit`, and Low to Medium, High, Ultra and back compiles
  nothing. Occluding smoke paint is bit-identical on all four tiers. Ribbons, beams and meshes are
  bit-identical to `Lit`.

A cook of the standard library with the default VFX materials and all four stages, written before the
change and after it, is the same file byte for byte. The full `xtask ci` has not run; the merging
thread runs it. What ran: `cargo test -p euc_materials -p euc_vfx`, both again with `--features tools`,
clippy with `-D warnings` on the changed crates and their direct users, `cargo fmt`, and the
`check-plan`, `check-settings`, `check-deps`, `check-code-pins` and `budgets-sync --check` tasks.
- Provisional on: nothing. VFX-07 is done. PR 1138 re-pins the particle module hashes; this WP edits
  none of them.
- **The sprite stage has no rotation, stretch or `u` flip**, which D5 and the Handedness test name: its
  quads are upright and face the camera, and only mesh particles turn or stretch. The tangent comes from
  the quad's own `u` and `v` directions (`vfx_quad_tangent`), so it will follow them if they are added.
  The 90 degree case in `euc_vfx` rolls the camera, which turns the quad in the world. The rotated and
  `u`-flipped quads are drawn by a test stage in `euc_materials` (`a_tilted_normal_follows_the_quads_u_and_v`).
- **Corner normals cancel at a quad's centre when `normal_bend` is 1.** There the fragment uses the
  direction to the viewer, as the unbent normal does.
- **While a material's own pipeline compiles, its fallback is lit per vertex**: the fallback module is
  the standard one, which must stay as it was (D2, D10).
- **`<stage>_pixel` is refused as a name for every stage**, with a pixel part or without.

Still open:
- `MaterialGraph::validate` takes a graph alone, which has no lighting mode, so it warns that a
  `LitPerPixel` material's `normal` is not read. Compiling, the runtime and the cook know the mode and do
  not warn.
- Pixel entries for ribbons, beams and meshes: built (VFX-28). ~~Volume lighting at the pixel~~: dropped by VFX-28's ruling. The volume's
  cells are 64 pixels wide with soft slices, so a particle's corners already sample it as finely as it varies.
- No shipped effect or standard material uses the mode (D10), and no guide page lists particle lighting.

Person check:
- (Delegated, Decision Maker, 2026-12-23: carried to VER-23.) Run `tests/pixel_lit.rs` and the `euc_vfx` and `euc_materials` suites on real GPU
  hardware; they ran on lavapipe only. No golden is added.
- (Delegated, Decision Maker, 2026-12-23: carried to VER-20.) The fragment cost on the reference machine, `bench_explosion_hero` with its
  fireball set to `LitPerPixel`, against the spec's row (target 2.0 ms, hard limit 2.5 ms). It is not
  measured.
- (Delegated, Decision Maker, 2026-12-23: met,
  reviews/p5/rendering-batch-signoffs.md 5.) `ParticleLighting::LitPerPixel`, `ParticleVertexStage::pixel` and `particle_draw`'s new argument are
  outside the VFX crates; confirm them with the materials owner.

### VFX-18 Spawn parameters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | VFX-04 | done |

**Goal.** An effect's settable user parameters (`ParamDecl` in `.mvfx` v2) take values per spawn
(`SpawnVfx`), per `Emitter` and on a running instance, on the fused and the shared kernel alike,
with no allocation on the spawn path. The impact table's energy scale reaches effects through
them, and gameplay can fit an effect's spawn shape to a volume. Today the runtime loads only a
lowered `VfxSystem` (`VfxWorld::load` rebuilds the kernel from `VfxGraph::from_v1`), so an
effect's user parameters and their bindings are gone at load and every value is its default.

**Read first.** Module spec: Implementation status (the VFX-03, VFX-04, VFX-05 and VFX-09
paragraphs), Public API sketch (`SpawnVfx::params`, `set_param`), Impact system, Determinism,
Invariants 1, 3 and 6, Human review required, Integration points (the gameplay-framework row).
`reviews/vfx09-pr225-review.md` (B3). `euc_vfx_graph/src/graph.rs` (`ParamDecl`, `ParamValue`,
`Input::User`, `lower`, `validate`), `src/compile.rs` (`compile_kernel`, `GpuEmitContext`,
`emit_emitter`, `FusedKernel`), `src/modules.rs` (the built-in modules' `emit_gpu`);
`euc_vfx/src/world.rs` (`load`, `spawn`, `plan_step`, `StepJob`, the parameter blocks and
`param_base`, the CPU spawn schedule), `src/attach.rs` (`SpawnVfx`, `Emitter`, `sync_ecs`),
`src/feature.rs` (`Vfx`, the parameter buffer upload, fused and shared dispatch), `src/impact.rs`
(`Impacts::bind`, `fire`), `src/agent_surface.rs` (`vfx_spawn`, `vfx_list_effects`).

**Change.**
- `euc_vfx_graph`: `ParamId`, `VfxParamValue`, `MAX_USER_PARAMS`; the `GpuEmitContext` expression
  accessors and folded-parameter tracking; `FusedKernel` lists the user parameters it reads at run
  time (by slot) and those a module folded; lowering one emitter with given values.
- `euc_vfx`: `VfxParams`, `MAX_SPAWN_PARAMS`, `ParamInfo`; `SpawnVfx::params`, `Emitter::params`;
  `Vfx::load_graph`, `Vfx::set_param`, `Vfx::params_of` and their `VfxWorld` equivalents;
  per-instance rows, spawn schedule and user block; new `VfxError` variants;
  `VfxStats::param_rows` and `param_errors`; `Impacts` passes `energy_scale`; two neutral
  example effects; the `vfx_spawn` and `vfx_list_effects` tools.
- Built-in modules read their per-particle inputs through the expression accessors: start speed,
  cone and radial velocity, start size, lifetime, gravity, drag, sphere radius, box extents,
  colour.
- Module spec: the API sketch (`SpawnVfx::params: VfxParams`; `set_param` returns `Result` and
  takes `VfxParamValue`).

**API.**

```rust
// euc_vfx_graph
/// A user parameter's id: FNV-1a 32 of its name, as `ImpactKind`. Loading refuses two names
/// with one id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ParamId(pub u32);
impl ParamId {
    pub const fn from_name(name: &str) -> Self;
}

/// A value a running effect can take. Curves, choices and materials stay compile-time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum VfxParamValue {
    Float(f32),
    Int(i32),
    Bool(bool),
    Vec3([f32; 3]),
    Color([f32; 4]),
}

/// User parameters one fused kernel reads at run time, one `vec4` each.
pub const MAX_USER_PARAMS: usize = 16;

impl GpuEmitContext<'_> {
    /// A WGSL expression for the input: a literal when it is a constant, a read of the
    /// instance's user block when it is bound to a user parameter.
    pub fn float_expr(&self, name: &str) -> Result<String, VfxCompileError>;
    pub fn vec3_expr(&self, name: &str) -> Result<String, VfxCompileError>;
    pub fn color_expr(&self, name: &str) -> Result<String, VfxCompileError>;
    // `input`, `float` and `vec3` keep their signatures and return the default value; reading
    // a user-bound input through them marks that parameter folded for this effect.
}

// euc_vfx
pub const MAX_SPAWN_PARAMS: usize = 8;

/// Values for an effect's user parameters, held inline: no allocation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VfxParams { /* up to MAX_SPAWN_PARAMS (ParamId, VfxParamValue) */ }
impl VfxParams {
    /// Sets or replaces a value. `TooManyParams` past `MAX_SPAWN_PARAMS`.
    pub fn set(&mut self, id: ParamId, value: VfxParamValue) -> Result<(), VfxError>;
    /// Builder form of `set`; an overflow is kept and refused when spawned (`TooManyParams`).
    pub fn with(self, id: ParamId, value: VfxParamValue) -> Self;
    pub fn get(&self, id: ParamId) -> Option<VfxParamValue>;
    pub fn iter(&self) -> impl Iterator<Item = (ParamId, VfxParamValue)> + '_;
}

pub struct SpawnVfx { /* … existing fields … */ pub params: VfxParams }
pub struct Emitter { /* … existing fields … */ pub params: VfxParams }

/// One user parameter of a loaded effect.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamInfo {
    pub name: String,
    pub id: ParamId,
    pub default: euc_vfx_graph::ParamValue,
    /// False for curves, choices, materials and parameters a module folds.
    pub settable: bool,
}

pub enum VfxError {
    // … existing variants …
    UnknownParam { system: VfxSystemId, param: ParamId },
    ParamType { param: ParamId, expected: euc_vfx_graph::ParamType },
    /// A curve, choice or material, or a parameter a module folds (named).
    ParamNotSettable { param: ParamId, reason: String },
    TooManyParams,
}

impl Vfx {
    /// Loads an effect graph and keeps its user parameters.
    pub fn load_graph(&self, graph: &VfxGraph) -> Result<VfxSystemId, VfxError>;
    /// Sets a running effect's parameter, from the next fixed step.
    pub fn set_param(&self, id: VfxInstanceId, param: ParamId, value: VfxParamValue)
        -> Result<(), VfxError>;
    pub fn params_of(&self, system: VfxSystemId) -> Vec<ParamInfo>;
}

pub const EXAMPLE_IMPACT_EFFECT: &str; // `impact.example`, declares `energy_scale`
pub const EXAMPLE_VOLUME_EFFECT: &str; // `volume.example`, declares `volume_extent`
```

`Vfx::load(&VfxSystem)`, `Vfx::spawn` and `VfxModule` keep their signatures.

**Steps.**
1. Graph load path. `VfxWorld::load_graph` validates with the built-in registry, as `load` does;
   lowers at defaults for the shared kernel and the draw rows; compiles the fused kernel from the
   graph itself (not through `from_v1`); and keeps each `ParamDecl` with its `ParamId` and
   bindings. It refuses two names with one `ParamId`, and more than `MAX_USER_PARAMS` parameters
   read at run time by the fused kernel (folded ones do not count). `load(&VfxSystem)` stays, for
   effects with no user parameters. Loaders that want parameters (the tools' `content/vfx/`
   reader) use `load_mvfx` and `load_graph`. Effects using registered modules still do not load
   at run time; that stays in Still to do.
2. Settable: float, int, bool, vec3 and colour. Curves, choices and materials give
   `ParamNotSettable`; so does a parameter every use of which a module folded, naming the module.
   An unknown name gives `UnknownParam` and a wrong type gives `ParamType`.
3. Where the values go. An instance whose values all equal the defaults uses the loaded effect's
   rows, schedule and user block, so effects that never set a value cost nothing. An instance
   with any non-default value gets, per emitter, its own parameter-block row (lowered with its
   values), its own copy of the CPU spawn schedule (so rate and burst parameters work) and its
   own user-block entry (one `vec4` per run-time parameter, indexed through its jobs). The fused
   kernel reads `vfx.user`; the shared kernel and the draw read the row, with no change to their
   WGSL. Rows and entries are pooled and come back when the instance ends.
4. Timing and determinism. Values given at spawn apply from the first step. `set_param` between
   steps applies from the next fixed 60 Hz step: at the step boundary, only instances changed
   since the last step have their rows and entry rewritten, in their existing storage. The same
   calls give the same particles at 60 and 144 fps (rule 1). Values belong to the instance on the
   CPU and are never read back (rule 2). A change of LOD keeps them.
5. `Emitter::params`. `sync_ecs` compares an `Emitter` with the one it spawned from: when only
   `params` differ, it sets the changed values in place, from the next step; any other change
   restarts as today.
6. The event path. A `SpawnVfx` drained from ECS has no caller: a bad parameter is logged once per
   (effect, parameter), counted in `VfxStats::param_errors`, and spawned at its default.
7. Energy scale. `Impacts::bind` records, for each cue's effect, whether it declares a settable
   float `energy_scale`; `fire` passes the cue's energy-curve value as `energy_scale` only to
   those. Other effects spawn as before; this is not an error.
8. Neutral examples: `impact.example` binds start size and burst count to `energy_scale`;
   `volume.example` binds the box start shape to `volume_extent` (vec3 half-extents). No game
   names. A game's own effects, such as a smoke grenade fitted to its gameplay volume, are game
   content; the volume as a sight-blocking occluder is VFX-11's.
9. Tools: `vfx_spawn` takes an optional `params` object (name to a number, bool or array);
   `vfx_list_effects` lists each effect's parameters with `settable`. Tool names and versions do
   not change; each tool gains a contract example using the new field.
10. Docs.

**Tests.**
- `spawn_params_reach_the_particles` (lavapipe): two instances of one effect with different
  `start_speed` and `tint`. Their particles differ as the values say, and the fused and shared
  kernels agree within VFX-04's tolerances (ages and random values bit for bit, sizes and
  lifetimes within one part in a million, positions within 1e-6 m after 1.5 s).
- `set_param_applies_from_the_next_step`: a value set between steps 10 and 11 gives identical
  particles at 60 and 144 fps; a value set between two 144 fps frames of one step changes nothing
  until the next step.
- `defaults_share_rows`: 1,000 default instances add no rows; one instance with a value adds one
  row per emitter and stopping it returns them; `set_param` every step for 600 steps on one
  instance leaves `param_rows` unchanged after the first step.
- `emitter_param_change_does_not_restart`: changing `Emitter::params` keeps the instance id and
  its live particles and applies from the next step; changing `Emitter::system` restarts.
- `impact_energy_scales_the_effect`: the example table's (large, default) cue bound to
  `impact.example`; impacts at 100 J and 2,000 J give instances whose `energy_scale` is 0.5 and
  1.5, and the 2,000 J burst spawns three times as many particles; an effect without
  `energy_scale` spawns as before.
- `volume_extent_shapes_the_spawn`: every particle of `volume.example` with `volume_extent`
  (2, 1, 3) spawns inside that box, on both kernels.
- `bad_params_refused`: an unknown name, a wrong type, a curve, a folded parameter and a ninth
  value each return their error from `Vfx::spawn` or `set_param`; the event path logs, counts
  `param_errors` and spawns at defaults.
- `param_id_collisions_refused`: a graph declaring `costarring` and `liquid` (one FNV-1a 32 hash)
  is refused at load.
- `fused_kernel_matches_shared_kernel` gains a case with set parameters.
- Unit tests of the accessors: a constant gives a literal, a user-bound input gives a user-block
  read, and `float` on a user-bound input marks it folded.

**Settings.** None.

**Done when.**
- `cargo test -p euc_vfx_graph -p euc_vfx`; `cargo test -p euc_engine_mcp` (contract examples);
  `cargo run -p xtask -- ci`.
- Module spec: the API sketch as in Change; Implementation status (user parameters on spawns,
  `Emitter`s and running instances; the energy scale on effects); Still to do drops both VFX-18
  items and keeps "effects using registered modules at run time". This build spec's Where the
  code stands and the VFX-09 Built note; `progress.md`'s VFX row; status `review`.

**Review.**
- Seeded and frame-rate independent (rule 1); no GPU readback for gameplay (rule 2); the example
  effects stay neutral (rule 3).
- No allocation on the spawn path; spawns that set nothing cost nothing; `set_param` rewrites in
  place.
- The fused kernel's prelude gains the user block: a compiler change touching shared shader code
  (module spec, Human review required), signed off by the PR's reviewer.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-b.md` B7, with the human review its Review line asks for cited from `reviews/vfx18-pr275-review.md`:8 and :42; record `reviews/done-sweep/VFX-18.md`, on `main` 022822a3 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### VFX-19 CPU particles on the canvas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | REND-19 | done |

**Goal.** A 2D game spawns and steps sparks, debris, dust and smoke on its own tick from seeded
streams, and pushes them to the canvas as pixel-snapped quads with REND-19's blend modes, from a
crate a 2D build links without the 3D stack.

**Read first.** The VFX spec's Crate(s) field and scope (this is not the GPU particle system and not
its CPU simulation target); `euc_vfx/Cargo.toml` (it depends on `euc_physics` and `euc_materials`,
which KERN-16 keeps out of a 2D build, so it cannot host this); `euc_client/Cargo.toml` (`world`)
and KERN-16's closure list in `xtask`; `engine/layers.ron` (the `euc_vfx` → `euc_renderer` peer
edge is the pattern); `euc_renderer`'s canvas after REND-19 (`CanvasQuad`, `CanvasBlend`,
`CanvasFrame`, REND-18's `rotated`); `euc_math::HashRng`; the math spec's 2D convention.
Background (optional, outside this repository): 2D note 11.

**Change.** A new crate `engine/crates/rendering/euc_vfx_canvas` (`side = "client"`, `ships =
true`, workspace package keys and lints like `euc_vfx`), depending on `euc_math`, `euc_reflect`,
`serde` and `euc_renderer` only; `engine/Cargo.toml` (member and `[workspace.dependencies]`); `engine/layers.ron`
(`"euc_vfx_canvas": 3` and the peer `("euc_vfx_canvas", "euc_renderer")`, with a comment naming
VFX-19); `euc_renderer`'s `CanvasBlend`, which REND-19 merged without serde, gains
`Serialize`, `Deserialize` and `Reflect` derives (the renderer already depends on `euc_reflect`;
`serde` joins its dependencies) so `CanvasParticleDesc` can carry it; the VFX spec's Crate(s),
Depends on, scope paragraph and Implementation status; the renderer spec's Used by (the new edge)
and Pixel canvas subsection (the derives); `progress.md` VFX row.

**API.**

```rust
// euc_vfx_canvas
/// How one kind of particle moves and looks over its life, as data: a game keeps it in a RON
/// file or an asset and the studio can edit it, so it holds no GPU handle (the texture is given
/// to `add_kind`). Distances are world metres (x right, y down, the math spec's 2D convention),
/// times seconds, angles radians from +x toward +y (clockwise on screen); `push_quads` turns
/// metres into canvas pixels with the `pixels_per_metre` it is given. Frame rectangles are
/// texels, drawn one texel to a pixel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct CanvasParticleDesc {
    /// Frames over life, in order, as x, y, width and height in texels; one entry for a still
    /// sprite.
    pub frames: Vec<[u32; 4]>,
    /// Life, min and max.
    pub life: [f32; 2],
    /// Launch speed, min and max.
    pub speed: [f32; 2],
    /// Launch direction and the spread either side of it.
    pub angle: f32,
    pub spread: f32,
    /// Acceleration, y down.
    pub gravity: [f32; 2],
    /// Fraction of speed lost per second, as `exp(-drag * dt)`.
    pub drag: f32,
    /// Spin, min and max, radians per second.
    pub spin: [f32; 2],
    /// Tint over life: evenly spaced keys in linear RGBA, interpolated.
    pub tint: Vec<[f32; 4]>,
    pub blend: CanvasBlend,
}

/// A kind ready to draw: its description and the canvas texture its frames are in.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasParticleKind {
    pub desc: CanvasParticleDesc,
    pub texture: CanvasTexture,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ParticleKindId(pub u32);

/// Every live particle of a game's canvas, with a fixed capacity.
pub struct CanvasParticles { /* private */ }
impl CanvasParticles {
    pub fn new(seed: u64, capacity: usize) -> Self;
    pub fn add_kind(&mut self, kind: CanvasParticleKind) -> ParticleKindId;
    /// Spawns `count` at `at`; `angle` overrides the kind's direction (an emitter's facing).
    pub fn burst(&mut self, kind: ParticleKindId, at: [f32; 2], count: u32, angle: Option<f32>);
    /// Moves, ages and retires particles by `dt`.
    pub fn step(&mut self, dt: f32);
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    /// Particles not spawned because the capacity was full, since creation.
    pub fn dropped(&self) -> u64;
    /// Pushes one quad per particle, oldest first, with its top-left at
    /// `floor(position × pixels_per_metre) - floor(origin × pixels_per_metre) - size / 2` (snapped in world space, as GAME-33's camera snaps); `origin` is the
    /// world point, in metres, at the canvas's top-left.
    pub fn push_quads(&self, frame: &mut CanvasFrame, origin: [f32; 2], pixels_per_metre: f32);
}

/// A steady source: `rate` particles a second at `at`, carrying the fraction between steps.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasEmitter {
    pub kind: ParticleKindId,
    pub rate: f32,
    pub at: [f32; 2],
    pub angle: Option<f32>,
    carry: f32,
}
impl CanvasEmitter {
    pub fn new(kind: ParticleKindId, rate: f32, at: [f32; 2]) -> Self;
    pub fn step(&mut self, particles: &mut CanvasParticles, dt: f32);
}
```

**Steps.**
1. The crate and its edges, as in Change. `euc_vfx_canvas` never depends on `euc_vfx`, and
   `euc_vfx` does not depend on it.
   Stepping (`burst`, `step`, the emitter) uses `euc_math` types only and lives in its own
   module; only `push_quads` and `CanvasParticleKind` touch `euc_renderer`, so the stepping can
   later move to a crate without the renderer if a game needs it on a server.
2. Each spawn draws its life, speed, angle and spin from `HashRng::new(seed)`, with `a` the spawn
   index (counted over the system's life, dropped spawns included) and one `StreamId` per field as
   `purpose`. So a dropped or retired particle never shifts another's values.
3. `step`: semi-implicit Euler (velocity from gravity, drag as `exp(-drag * dt)`, then position),
   age, then retire the dead with a stable `retain`, so drawing stays in spawn order. Storage for
   `capacity` particles is allocated in `new`; `burst`, `step` and `push_quads` allocate nothing
   beyond the frame's quad list.
4. `push_quads`: the frame from the life fraction, the tint from the keys, rotation by REND-18's
   `rotated` about the quad's centre, `blended(kind.blend)`, and the top-left at
   `floor(position × pixels_per_metre) - floor(origin × pixels_per_metre) - size / 2` (integer `size / 2`), so particles snap with tiles and
   sprites when the camera slides by part of a pixel. A `pixels_per_metre` that is not finite and
   positive draws nothing, and nor does a particle whose position is not finite.
5. A full buffer drops new spawns and counts them; it never evicts.
6. Cosmetic only: no simulation reads it. Results repeat on one machine and build, but are not
   bit-identical across platforms (it uses the platform's `exp`, `sin` and `cos`); the spec says
   so.

**Tests.**
- `same_seed_same_particles` (two runs of 120 steps give equal quads).
- `stepping_in_halves_matches_whole_steps_closely` (two 1/120 s steps against one 1/60 s step,
  within 0.5 px at 16 pixels per metre over a second, documented as the integrator's tolerance).
- `spawns_do_not_shift_when_one_is_dropped`.
- `gravity_is_y_down_and_angle_zero_moves_right`.
- `particles_retire_at_end_of_life`.
- `full_capacity_drops_and_counts`.
- `quads_snap_to_whole_pixels_and_carry_blend` (at 16 pixels per metre, a particle at 1.5 m draws
  at pixel 24 with the origin at 0).
- `emitter_rate_carries_fractions` (rate 1.5 over 4 steps of 1 s gives 6).
- `desc_round_trips_through_ron` (a `CanvasParticleDesc` written and read back is equal).

**Settings.** None.

**Done when.** `cargo test -p euc_vfx_canvas`; `cargo tree -p euc_vfx_canvas -e normal` lists none of
KERN-16's 2D-forbidden crates (`euc_char_render`, `euc_lighting`, `euc_env_render`,
`euc_materials`, `euc_vfx`, `euc_physics`, `euc_geometry`, `euc_weather`, `rapier3d`);
`cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.**
- No graph and no GPU code; no `thread_rng` or wall clock; nothing in a sim crate depends on it.
- The spec states it is separate from the GPU system's CPU simulation target.
- `engine/layers.ron` is protected: the architect (or a delegated reviewer's protected-area review)
  approves the row and the peer edge, and both module specs name the edge.

**Built.** `engine/crates/rendering/euc_vfx_canvas` with the API above, its workspace member and
dependency, and the `layers.ron` row and `("euc_vfx_canvas", "euc_renderer")` peer edge, each with
a VFX-19 comment. Spawning and stepping live in `sim.rs`, on `euc_math` and the description's
motion fields; `blend` splits off if the stepping moves to a crate without the renderer.
`CanvasBlend` derives `Serialize`, `Deserialize` and `Reflect` in `euc_renderer`'s
`canvas/blend.rs`, which gains its `serde` dependency. `cargo tree -p euc_vfx_canvas -e normal`
lists none of KERN-16's 2D-forbidden crates. Tested by the nine tests above and
`spin_turns_quads_clockwise_about_their_centre`. A kind id this system did not hand out spawns
nothing. The VFX spec's Crate(s), Depends on, scope and Implementation status, the renderer spec's
Used by and Pixel canvas subsection, and the `progress.md` VFX row say so.
Review fixes (`reviews/vfx19-pr267-review.md`): quads snap in world space, as GAME-33's
`FollowCamera2d` does (R1; the plan's `round((position - origin) × pixels_per_metre)` drifted a
pixel against tiles in 15 of 32 sub-pixel camera positions); `burst` spawns up to the free space
and counts the rest as dropped at once, and an emitter skips a rate times step that is not finite
and positive (R2); `push_quads` skips broken scales, origins and positions (N1); the slide test compares against `euc_gameplay_topdown::world_to_px` (a dev-dependency) at three positions on both axes with an odd frame, and fails with the old rounding put back (R3); the crate denies the
determinism lints (N2); launch headings use `euc_math::det` (N4). Added tests:
`quads_snap_with_the_camera_when_it_slides_by_part_of_a_pixel`,
`a_huge_burst_into_a_full_set_is_counted_at_once`, `an_emitter_ignores_a_broken_rate_or_step`,
`broken_positions_and_scales_draw_nothing`, `drag_slows_by_its_exponential`,
`headings_spread_either_side_and_streams_are_separate` and
`retiring_keeps_the_survivors_in_spawn_order` (N3). Follow-ups: an `euc_vfx_canvas` row in
`server::LEAN` (N5); the floor rule in `euc_math`, shared by the camera, sprites and particles, a
per-kind draw scale, and age offsets for spawns within one emitter step (N6).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-a.md` A5, with the architect sign-off for `engine/layers.ron` (`reviews/vfx19-pr267-review.md`:9 and :164) and the commands outside ci in `ci-logs/done-sweep/extra-b22.log` (exit 0, clean); record `reviews/done-sweep/VFX-19.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### VFX-21 Measure the reserved instance pool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VFX-05 | done |

**Scope.** Since VFX-05 the client reserves `VFX_SPAWNS_PER_FRAME_LIMIT` (8,000) instance slots
when it builds the feature (`euc_client` `features.rs`). `plan_step`, `rank`, `apply_params`,
`sync_ecs`'s follow loop and `stats` each walk every slot, so an idle frame now costs in
proportion to 8,000 rather than to the high-water mark. Add a bench of an idle frame and of a
40-effect frame with 8,000 reserved slots, measured against the 0.35 ms CPU-per-frame target
(module spec, budgets). If the walk shows, keep a dense list of live slots and walk that. Off the
P3b → P4 gate. Filed by the review of the VFX-05 fix (`reviews/combined-pr529-review.md` X6).

**Built.** Batch 6b-2 (`plans/p4m-b6b-plan.md`). The walk showed, so the world keeps
`live`, a sorted list of live slot indices (marked on spawn, removed on release, `next_live`
as a cursor for walks that mutate). `plan_step`, `rank`, `stats`, the unpainted and
live-emitter walks, `draw_candidates`, `particle_runs`, `apply_params`, `reserve_params` and
`sync_ecs`'s follow loop walk it. Bench `tests/bench.rs`: `bench_reserved_idle` and
`bench_reserved_40_effects`, each at 8,000 and at 64 reserved slots. Release medians on a
4-vCPU cloud host (`ci-logs/p4m/b6b2-benches-7b8823d.log`), main's walk then this one: idle at 8,000 slots 0.0706 →
0.0001 ms, 40 effects at 8,000 slots 0.0733 → 0.0036 ms; at 64 slots 0.0007 → 0.0001 ms idle and
0.0027 → 0.0037 ms with 40 effects (keeping the list). An idle frame no longer grows with the
reservation, and all four are far inside the 0.35 ms target. Every `euc_vfx` test passes
unchanged.
- Review S4: `reserve_instances` reserves the live list too, so spawning into a reservation
  never grows it (`a_reservation_holds_the_live_list_too`).
- Re-taken at 237bcba1 with the VER-26 guard, each bench alone in its process
  (`ci-logs/p4m/b6b2-r2-benches-237bcba.log`): idle 0.0002 ms at 8,000 and at 64 slots, 40
  effects 0.0048 ms at 8,000 and 0.0057 ms at 64. Still far inside the target.

Still open:
- Person check: the reserved-pool benches on the reference runner. Carried to VER-20 (batch-m2-ruling.md).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row VFX-21; MARK WITH CARRY, the reserved-pool benches carried to VER-20; record `reviews/done-sweep/VFX-21.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### VFX-22 Validate occluders and cap occluding paint

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VFX-11, GAME-47 | done |

**Goal.** Off the P3b → P4 gate. Filed by the VFX-11 done ruling (`reviews/done-sweep/batch12-ruling-a.md` A5) for
`reviews/vfx11-pr279-review.md` N2, N3 and N6. Refuse (`VfxError`) an occluder with a non-finite
centre, extents or `core_depth`, a negative size or a non-unit rotation, on spawn and
`set_occluder`, with `euc_math`'s `SightVolume` validity rule, the one gameplay applies (GAME-47), and say "unit" in `SightShape`'s doc. Put a fixed, Game-scope cap on occluding
paint particles and a bound on the composite's per-pixel occluder loop (over the cap, paint drops
and occluders stay). Free a view's `smoke_buffers` entry when the view goes away. GAME-32's done
review reads this with it.

**Tests.** A NaN occluder is refused and the frame equals the frame with no smoke; over the cap,
opacity is unchanged against the twin; a dropped view frees its buffer.

**Spec.** [vfx.md](../../modules/rendering/vfx.md) (smoke grenades and competitive fairness).

**Built (review).** `Occluder::is_valid` is `SightVolume::is_valid` (GAME-47's rule) plus a finite, non-negative colour. `VfxWorld::spawn`, `Vfx::spawn` and `set_occluder` refuse an invalid occluder with `VfxError::InvalidOccluder` and keep a running volume; the ECS paths log it and count it in `occluder_errors` (an `Emitter` changed to a bad volume ends its effect, as a mismatch does). A refused `Emitter` is tried again every frame, so it spawns once a slot frees, but it is logged and counted once until it spawns or its `Emitter` changes (review M2; `VfxWorld::refused_emitters` keeps the change tick of each refusal). `SightShape::Box`'s doc says the rotation is a unit quaternion. Occluding paint has its own Game-scope cap, `vfx.occluding_particles` (default 200,000, the same on every tier, live): an occluding effect over it runs with no particles and its volume draws in its flat colour, counted in `unpainted_occluders`. The composite's per-pixel loop is bounded: at most `MAX_OCCLUDERS` (64) occluding effects run at once, a spawn past it is refused with `VfxError::TooManyOccluders` so every running volume is drawn, and the shader also clamps its count to 64. A view's `smoke_buffers` entry records the frame it last drew and is freed two frames after its view goes away, as the lighting feature frees its per-view state; stale `smoke_draws` go with it. Tests in `tests/smoke.rs`: `invalid_occluders_are_refused` (seven bad volumes on spawn, `set_occluder` and the `Emitter` path), `occluders_past_the_composite_bound_are_refused`, `a_refused_emitter_is_counted_once_and_spawns_when_a_slot_frees` (ten frames of one refusal count one; a changed emitter and a NaN one count once each), `occluding_paint_over_its_cap_drops_and_the_volume_stays`, and on the GPU `a_nan_occluder_draws_nothing` (the frame equals the frame with no smoke, every value finite), `unpainted_smoke_over_the_cap_keeps_its_opacity` (cap 0, opacity against the twin within 1/255) and `a_dropped_view_frees_its_smoke_buffer`. The review of #589 (`reviews/p4m-b2-pr589-review.md`) keeps the refusal past 64 for now: gameplay may still block sight with a 65th volume the VFX side refused, which the error and count make visible. One shared cap enforced by gameplay is filed as VFX-25.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch35-ruling-rhi.md` (MARK): #589's HOLD (M2) was met by `5102dee6` before the merge, rechecked against main there; no `euc_rhi` lines of its own (RHI-27, RHI-28 and RHI-31 each need their own architect read); record `reviews/done-sweep/VFX-22.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b35.log` (the standing rule, condition 2). Every dependency is `done`.

### VFX-23 Weather under cover, splashes and gusts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VFX-12, ENV-34 | review |

**Goal.** Filed by the VFX-12 done ruling (`reviews/done-sweep/batch14-ruling-c.md` C3), for the module's What to build item 13
("environment occlusion depth map … splash spawns on surfaces"), which no WP held. Rain and snow
are removed under the environment's top-down rain occlusion depth map (ENV-34); splashes spawn
where rain meets a surface; the `Wind` module may read the volume's gust channel (ENV-12); and
`set_wind` refuses a volume texture that is not a 3D `Rgba32Float`.

**Tests.** After any step no live particle is under a covered texel of the occlusion map: it dies, or in a wrapped
emitter comes in again at the top of its box where that is open; the air over open ground stays as full as with no map; splashes spawn on a
surface the rain meets; a gust in the volume changes the particles' velocity; a 2D or non-float
wind texture is refused.

**Spec.** [vfx.md](../../modules/rendering/vfx.md) (item 13).

**Built (review).**
- **`RainCover`** (Update). A particle whose texel of the rain occlusion map has a surface more than 0.1 m over it dies at
  the end of the step, and none starts there. In a wrapped emitter one that lands comes in again at the top of the box, if
  that is open: else rain over flat ground would thin to a fifth. The air over open ground stays as full as with no map
  (measured: 4,495 drops against 7,200 times ten sixteenths). The step reads ENV-34's `rain.occlusion` through the renderer's `RainReads`,
  so `euc_vfx` still has no edge to the environment; with no map nothing is covered. The example rain and snow have it.
- **`RainSurface { reach_m }`** (Init). A splash takes the height of the surface rain meets at its x and z, and does not
  start where that is further than `reach_m` from the effect's origin. Splashes are drawn over the same ground as the drops
  and at the same rate; no drop hands one on, so nothing is read back or passed between emitters.
  `EXAMPLE_SPLASH_EFFECT` and `WeatherLayer::Splash` run it with the rain.
- **`Wind { gust }`**. The volume's velocity already holds the gust, so the module's default of 0 leaves it as it was; above
  0 the wind is multiplied by `1 + gust × g`, `g` the volume's fourth channel.
- **`Vfx::set_wind`** returns a `Result`: a volume that is not a sampled 3D `Rgba32Float` texture is `BadWindVolume` and the
  wind stays. A volume destroyed later is read as none, and `WeatherVfx` runs on with it.
- A particle that may not start is marked, not drawn or counted, and gives its slot back at the next step. The parameter
  block is still 304 bytes; the step binds a texture and a uniform more, and no storage buffer.

**Tests.** `euc_vfx` `tests/weather_cover.rs`, on both kernels, 5 km out, with the map's publisher added after VFX:
`no_particle_lives_under_cover`, `splashes_start_on_the_surface_the_rain_meets`, `a_gust_in_the_volume_changes_the_velocity`,
`a_wind_volume_that_cannot_be_read_is_refused`. `euc_env_render` `tests/rain_map.rs`:
`rain_and_its_splashes_follow_the_drawn_map` (the example effects under the map the environment draws) and
`a_new_map_is_read_in_the_frame_that_draws_it`, which also guards how full the air is (4,300 to 4,700 drops). `euc_vfx_graph`:
`rain_modules_lower_both_ways`.

**Limits.** Cover is straight up: a drop blown in under an awning dies at its edge. Water and anything else that casts no
shadow takes no splash. Splashes, like the example rain, are unlit, so both are dark against a sky of thousands of nits
until a game gives them a lit material (VFX-27).

### VFX-24 Impact table size limits and zero scales

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VFX-09 | done |

**Goal.** Off the P3b → P4 gate. Filed by the VFX-09 done ruling (`reviews/done-sweep/batch20-ruling-b.md` B2), from the non-blocking
notes 3 and 4 of `reviews/vfx09-pr225-review.md`. The `as u16` casts in `impact.rs` silently truncate
past 65,535 cues or names, and index 65,535 equals `NONE`: refuse more than 65,534 of either
(`ImpactTableIssue::TooLarge`). `curve_ok` allows a scale of 0, which `DecalPool::spawn_scaled` then
refuses and counts as `failed`: refuse it in the cook, or treat 0 as "no mark".

**Tests.** A table one entry over the limit is refused, and a zero-scale entry gives the chosen
behaviour.

**Spec.** [vfx.md](../../modules/rendering/vfx.md) (impacts).

**Built.** `ImpactTable::cook` refuses a table with more cues, effect names or decal names than `MAX_IMPACT_TABLE_ENTRIES` (65,534) with `ImpactTableIssue::TooLarge { what, count }`. The `u16` indices are narrowed while the table is built and the size is checked after, so a table over the limit is refused before its truncated indices can be used. A NaN scale also places no mark now, where before it counted as `failed`. `Impacts::fire` spawns no decal when the cue's scale is 0: no mark at that energy is the curve's answer, not a failure, so `stats().failed` stays put. Tests: `tests/impacts.rs::a_table_over_the_index_limit_is_refused` and `a_zero_scale_leaves_no_mark_and_fails_nothing`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row VFX-24; record `reviews/done-sweep/VFX-24.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### VFX-25 One occluder cap, enforced by gameplay

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | VFX-22, GAME-47 | done |

**Scope.** VFX-22 refuses the 65th occluding effect on the VFX side, which breaks VFX-11's rule
that a client draws smoke exactly where the server's sight stops: gameplay's `SightBlocker` for
that smoke still blocks sight while the player sees through it. Filed by the review of #589
(`reviews/p4m-b2-pr589-review.md`, VFX-22 design), with the refusal kept until this lands.
1. One cap, enforced by gameplay. A single `MAX_LIVE_SIGHT_BLOCKERS`, equal to `MAX_OCCLUDERS`,
   in `euc_math` or gameplay; the server refuses (or merges) a smoke spawn past it, so no
   invisible blocker can exist and every client agrees.
2. The occluding slot frees when the gameplay volume ends, not when the game despawns the
   entity.
3. If more than 64 are wanted later, the composite's work is bounded per screen tile, not by
   how many may exist: occluders culled to the view and binned per tile, at most 64 per tile in
   a stable order, so nothing on screen is dropped.

How the cap and merging behave is a design question for a person before this starts.

**Tests.** A server refuses the spawn past the cap and no client draws or blocks it; a volume
that ends frees its slot in the same frame; with tiles, 100 smokes spread over the screen all
draw.

**Spec.** [vfx.md](../../modules/rendering/vfx.md) (Smoke grenades and competitive fairness),
[gameplay-framework.md](../../modules/gameplay/gameplay-framework.md) (sight blockers).

**Built.** Items 1 and 2, on the "server refuses past 64" option (no merging), which
the review of #714 accepted; decided (delegated, 2026-12-08, `reviews/done-sweep/batch44-ruling-a.md` VFX-25): refuse past 64, no merging.
- `euc_math::MAX_LIVE_SIGHT_BLOCKERS` is 64 and `euc_vfx::MAX_OCCLUDERS` is defined as it; a VFX
  test checks the composite shader's constant matches.
- The cap is structural. `SightBlocker`'s field is private (a `compile_fail` doctest shows a bare
  one does not build), so a blocker comes only from `euc_gameplay::spawn_sight_blocker` on the
  authority, which `euc_gameplay_net::make_networked_smoke` now calls (it takes the `SmokeSpawn`
  and returns the refusal), or from `follow_sight_blocker`, a client's copy of what the authority
  accepted.
- `spawn_sight_blocker` refuses an invalid spawn (`InvalidSmoke`), one that starts before the
  sight tick (`SmokeStartsInThePast`, so the cap checked at the sight tick holds at every earlier
  drawn tick), and one while 64 are live (`TooManySightBlockers`). Each refusal is logged and
  counted in the `SightBlockerStats` resource. A blocker is live from spawn until `end_tick`, so
  a finished one frees its slot before it is despawned; one not started yet counts.
- `sight_blockers_at` and `smoke_volumes_at` count only the first 64 live blockers, ordered by
  every bit of the spawn data (start tick, centre, shape, depth, timings), never by entity. This
  binds only on a client following an authority that skipped the cap; `follow_sight_blocker`
  then logs it and counts it in `followed_past_cap`.
- On the client, `draw_smoke` removes the `Occluding` `Emitter` at the first drawn tick from the
  blocker's `end_tick`, so VFX's `sync_ecs` ends the effect and frees the slot in that frame's
  extract. The removal is one way: a game must not add the emitter back.

Tests:
- `euc_gameplay/tests/sight.rs`: `smoke_past_the_cap_is_refused_and_an_ended_volume_frees_its_slot`
  (also the backdated refusal and the counts), `sight_and_drawing_count_the_same_smokes_past_the_cap`
  (a client following past the cap), and `the_cap_breaks_ties_on_the_spawn_data`.
- `euc_gameplay_net/tests/sight.rs`: `networked_smoke_past_the_cap_is_refused_on_the_server`
  (66 networked spawns: the server refuses two and replicates none of them; the client holds 64).
- `euc_client/tests/client_smoke.rs`: `an_ended_volume_frees_its_occluding_slot_in_the_same_frame` (64
  running, one ends as a 65th starts: one `draw_smoke` and one `sync_ecs` admit it with no
  refusal; without the `draw_smoke` VFX refuses it), and
  `client_smoke_occluder_matches_the_server_volume_at_the_drawn_tick`, which steps one frame at a
  time near the end and expects the emitter removed exactly from `end_tick`.
- `euc_vfx`: `the_smoke_composite_matches_its_cpu_side` checks the shader constant.

Item 3 (tiles) is not built: the cap stays 64.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch44-ruling-a.md` VFX-25; record `reviews/done-sweep/VFX-25.md`. #714's S1 fixed on main (structural cap, `networked_smoke_past_the_cap_is_refused_on_the_server`).

### VFX-26 Particles in the translucency queue

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-14 | done |

**Goal.** Particles and glass are drawn in one back-to-front order. Today `vfx.draw` is its own
pass after the renderer's translucency pass, so every particle draws over every pane: a particle
behind a window draws over it. After this WP VFX submits its sprites to the renderer's
translucency queue (REND-14) as one item per visible emitter, so a particle behind a pane draws
before it and one in front after it, while particles of neighbouring emitters with the same draw
still share one indirect draw and sort among themselves as they do today. Split from REND-14.

**Read first.** Module spec: What to build 6 and 9 (sorting and translucency), the
Implementation status (VFX-07 runs, VFX-11 smoke). Renderer build spec REND-14 (its Built
paragraph). `euc_renderer`: `translucency.rs` (`TranslucentQueue`, `queue_order`,
`queue_spans`, `TranslucencyFeature::build`), `graph.rs` (`depth_test`, `read_texture`,
`add_pass`), `renderer.rs` (the per-view queue, `translucent_late`). `euc_vfx`: `feature.rs`
(`build`, `plan_view`, `build_smoke`), `draw.rs` (`plan_runs`, `sort_key`), `world.rs`
(`StepJob`, `plan_step`). `euc_materials`: `shader.rs` (`particle_pipeline`).

**Change.** `euc_renderer`: `src/translucency.rs` (a source may ask for its spans:
`TranslucentQueue::submit_ordered`), `src/lib.rs` (export), `tests/translucency.rs`.
`euc_materials`: `src/shader.rs` (particle pipelines declare a depth state, so they match the
queue's pass), `tests/particles.rs` (its pass gets the read-only depth). `euc_vfx`:
`src/feature.rs` (items at build, run table from the spans, the sort pass, the recorder, the
smoke composite and debug overlay as `After` items), `src/draw.rs` (`plan_groups`, runs from
spans), `src/world.rs` (`draw_candidates`), `tests/translucent.rs` (new). Docs: this WP, the VFX
and materials module specs' Implementation status, `progress.md`, REND-14's Still open.

**API.**

```rust
// euc_renderer::translucency
/// Called in the queue feature's build with the source's spans, in draw order: the payloads
/// of each span. Not called when the queue is not drawn (the items are then late).
pub type TranslucentOrdered = Box<dyn FnOnce(&[Vec<u32>]) + Send>;
impl TranslucentQueue {
    pub fn submit_ordered(&self, name: &'static str, setup: TranslucentSetup,
                          items: Vec<TranslucentItem>, ordered: TranslucentOrdered);
}

// euc_vfx::draw
/// One queue item of VFX: the emitter jobs that draw as one (one emitter, or past the run
/// limit every emitter with one draw), the draw, and the farthest job's centre.
pub struct DrawGroup<K = DrawKey> { pub key: K, pub records: Vec<u32>, pub centre: Vec3 }
pub struct QueueGroups<K = DrawKey> { pub groups: Vec<DrawGroup<K>>, pub collapsed: bool, pub dropped: u32 }
pub fn plan_groups<K: Copy + PartialEq>(jobs: &[RunInput<K>], camera: Vec3, max_runs: usize)
    -> QueueGroups<K>;
/// The run table from the queue's spans of group indices: each span is one run.
pub struct SpanRuns<K = DrawKey> { pub runs: Vec<K>, pub group_slots: Vec<u32>, pub dropped: u32 }
pub fn runs_from_spans<K: Copy>(groups: &[DrawGroup<K>], spans: &[Vec<u32>], max_runs: usize)
    -> SpanRuns<K>;

// euc_vfx::VfxWorld
pub fn draw_candidates(&self) -> Vec<DrawCandidate>; // record, params, position, occluding

// euc_materials
pub const PARTICLE_DEPTH: DepthState; // Depth32Float, no write, compare Always
```

**Steps.**
1. Renderer: `TranslucentSource` gains `ordered: Option<TranslucentOrdered>`;
   `TranslucencyFeature::build`, after `queue_spans`, hands each source with one its spans'
   payloads in draw order, before it adds its pass. `submit` is unchanged.
2. Materials: particle pipelines declare `Depth32Float`, no write, compare `Always`, so they
   draw in a pass with the read-only scene depth and the image is unchanged (sprites still test
   and fade against the depth they sample).
3. VFX build (per view): the CPU world's live emitter runs (`draw_candidates`: record, row,
   position, occluding) with a draw and bounds in the frustum become `RunInput`s;
   `plan_groups` orders them far to near as `plan_runs` does and returns one group per emitter,
   or one per draw past `MAX_DRAW_RUNS` (the collapse). Each group is a `Sorted` item: depth
   `SortView::depth` of its centre, tie its first record, batch the index of its `DrawKey` among
   the view's distinct keys (so equal draws merge in the queue only where nothing falls between),
   payload its index. Occluding jobs are not items: they paint the smoke target.
4. The ordered callback stores the view's spans with the frame in the shared state. VFX adds a
   compute pass `vfx.draw` (side effect, before the queue's pass): at execute, after the step, it
   builds the run table from the spans (`runs_from_spans`; past `MAX_DRAW_RUNS` the rest are
   dropped and counted), appends the smoke runs (`plan_runs` over the occluding jobs), maps
   every drawn job to its run slot, and runs the gather, the bitonic sort and the run arguments
   as before.
5. VFX's recorder (setup: read `gbuffer.depth` sampled, declare the forward reads when a lit run
   is live) binds groups 0..=3 for each span and draws the span's run with one indirect draw.
   Bind groups are made on its first span and destroyed the next frame.
6. The smoke paint pass stays a VFX pass (it now holds the read-only depth too, as its pipelines
   are particle pipelines); the smoke composite becomes an `After` item (tie 0) and the debug
   overlay another (tie 1), so both still draw after every sorted item.

**Tests.**
- Unit: `runs_from_spans` (one run per span, records mapped, the cap drops and counts);
  `plan_groups` equals `plan_runs`' order and collapse; the renderer's `submit_ordered` hands a
  source its spans split by another source's item.
- `tests/translucent.rs` (lavapipe; numbers): `a_pane_between_two_emitters_blends_between_them`:
  two flat-colour clumps on the camera's axis with a glass pane between them, over an emissive
  backdrop: each layer is measured alone over two backdrop levels as `c + t × behind`, and every
  pixel all three cover equals the CPU `over` chain far clump, pane, near clump (within
  1e-2 + 1%, the half-float frames' error) and most differ from the old chain (pane, then both)
  by more than three times that. `equal_draws_merge_unless_glass_falls_between`:
  two same-draw emitters merge into one run (`draw_runs` 1, `translucent.queue_spans` counted),
  and with a pane between them make two. `particles_without_the_queue_are_counted_late`.
- Every existing VFX test passes unchanged (`runs.rs`, `lit.rs`, `smoke.rs`, `particles.rs` and
  the rest), and `euc_materials`' and `euc_renderer`'s translucency tests.

**Settings.** None.

**Done when.** `cargo test -p euc_vfx -p euc_renderer -p euc_materials`, `cargo run -p xtask -- ci`.

**Review.** Glass alone draws as before (REND-14's test). VFX alone draws the same image as
before: one item per emitter merges back into the same runs. The order between particles and
glass comes from the queue only; VFX never names the renderer's translucency feature. Particle
PSO records change (depth state), so cooked particle PSOs are cooked again; no material module
hash changes.

**Built (review).** As the Steps above. On lavapipe: two clumps with a glass pane between them
blend far clump, pane, near clump: at the 91 pixels all three cover, every channel matches the
CPU chain built from each layer measured alone (worst 0.012, within 1e-2 + 1%), and 78 of them
are more than three times that from the old chain (pane, then both clumps). Two clumps with one
draw are one run with the pane behind them and two with it between (`draw_runs`,
`translucent.queue_spans`). Every existing VFX test passes unchanged, including the lit, flipbook,
renderer, run, smoke and weather tests, as do `euc_renderer`'s and `euc_materials`' suites.
- Provisional on: REND-14 (review).
- **The queue tells a source its spans** (`TranslucentQueue::submit_ordered`, a renderer hook of
  one optional callback). VFX's sort must run in a compute pass before the queue's render pass,
  and its run table depends on where other sources' items fall; the queue knows that only after
  every source has built. The callback runs in the queue feature's build, so VFX's own earlier
  pass reads the spans at execute. The alternatives were keying the sort per emitter (one
  indirect draw per emitter, and overlapping emitters with one material no longer sort their
  particles together) or moving the step to build (it needs the frame's time and every view's
  frustum, which only execute has).
- **Items at build, jobs at execute.** Items come from the CPU world's live runs
  (`draw_candidates`) and this frame's frustum; the step at execute then decides which jobs
  draw. An effect spawned this frame has its runs already (they are allocated at spawn), so it
  draws at once; a run that ends in the step leaves an empty span. The one lag: an effect asleep
  offscreen that comes into view is woken by the step after the items were made, so it draws
  from the next frame (its particles were frozen while it slept).
- **One item per emitter, batched by draw**, so with no glass in between the runs are exactly
  VFX-07's; the queue's depth key replaces `plan_runs`' distance (the same order in perspective;
  view depth in an orthographic view, as glass). Past `MAX_DRAW_RUNS` own runs the view submits
  one item per draw (the old collapse); spans past the limit (only possible with more than a
  thousand glass items splitting VFX's) are dropped and counted in `draw_runs_dropped`.
- **Particle pipelines declare a depth state** (`euc_materials::PARTICLE_DEPTH`, compare
  `Always`, no write), because the queue's pass holds `gbuffer.depth` read-only and every
  pipeline in it must match. The image is unchanged: sprites still hide and fade by the depth they
  sample. The RHI and graph allow sampling a texture the pass holds as a read-only depth
  attachment (wgpu treats both as reads); validation is clean.
- **Smoke** keeps its paint pass (which now holds the depth read-only too); its composite and
  then the debug overlay are `After` items, so both still draw after every translucent object.
  The overlay now draws over the smoke composite rather than under it.
- `vfx.draw` is now the gather and sort compute pass; its timing no longer includes the sprites'
  raster, which is in `renderer.translucency`.
- **PSO cook:** every particle PSO record changes (its depth state), so a game's cooked particle
  PSOs must be cooked again once. No material module's WGSL hash changes.

Still open:
- Hardware depth test for particles (compare `GreaterEqual` instead of `Always`) would reject
  hidden sprite fragments early; it can change edge pixels, so it wants a real-GPU comparison.
- VFX-13's low-resolution and OIT composites as `After` items.
- With the renderer's translucency feature disabled, particles are not drawn (counted late), where
  before they drew in their own pass.
- The `eucalyptus` MCP server did not connect, so the board was not updated.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch28-ruling.md P1. Run `tests/translucent.rs` and the `euc_vfx` suite on real GPU hardware. No golden
  is added.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P2. The renderer hook (`submit_ordered`) in `euc_renderer` and the particle depth
  state in `euc_materials` are outside the VFX crates; confirm both.

**Spec.** [vfx.md](../../modules/rendering/vfx.md); renderer build spec REND-14.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-VFX-26.md`); P2 approved; carry: a real GPU run to VER-20 (P1); record `reviews/done-sweep/VFX-26.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### VFX-27 Lit particles read the lighting volume

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-16, VFX-26 | done |

**Goal.** A lit Particle material chooses how it is lit. `Lit` stays VFX-07's per-vertex
`fwd_direct` (every directional light, the froxel's local lights unshadowed, the sun's PCF at
each vertex, the probes or the hemispheres). Two new choices read lighting's volume (LGT-16):
`Volume` lights each vertex with `fwd_volume_irradiance` along its (bent) normal, which is four
texture reads and the directional lights whatever the number of lights, with the local lights'
shadows, the probes and the sky's SH the volume carries; `VolumeIsotropic` takes the mean
radiance there (`fwd_volume_isotropic`), for sprites that scatter every way alike (smoke, dust).
So particles at weather scale get local lights, local shadows and the sky's SH instead of the
hemispheres, at a cost that does not grow with the lights. Filed by LGT-16's split.

**Read first.** Module spec: What to build 6 (lit particles), the Implementation status
(VFX-07, VFX-26). LGT-16's Built paragraph (lighting build spec) and
`euc_renderer/src/forward_light.rs` (`ForwardVolumeReads`, `forward_volume_layout_entries`,
the twin's `volume_*`) and `shaders.rs` (`FORWARD_VOLUME_WGSL`). VFX-07 and VFX-26 above;
ENV-19 (fog at bindings 10..=12). `euc_materials`: `particle.rs` (`ParticleInputs`,
the group 2 layouts, `ParticleVertexStage`), `shader.rs` (`particle_pipeline`), `compile.rs`
(the Particle domain's includes), `runtime.rs` (the stage fallbacks, `particle_draw`).
`euc_vfx`: `sprite.rs`, `renderers.rs` (the lit entries), `feature.rs` (`resolve_draws`, the
queue item's setup and recorder, the smoke paint's unlit fallback).

**Change.** `euc_materials`: `src/material.rs` (`ParticleLighting::Volume`, `VolumeIsotropic`,
`is_lit`), `src/particle.rs` (`ParticleInputs::ForwardVolume`, the volume group 2 layout and
group, `ParticleVolumeEntries`, `ParticleVertexStage::volume_entries`), `src/shader.rs`
(`particle_pipeline` picks the volume entry), `src/compile.rs` (the Particle domain includes
`FORWARD_VOLUME_WGSL`), `src/runtime.rs` (a volume fallback per stage), `src/lib.rs`,
`tests/particles.rs`. `euc_vfx`: `src/sprite.rs` and `src/renderers.rs` (volume entries of all
four stages, the twin), `src/feature.rs` (declare and bind the volume when a volume run is
live, `volume_runs`), `tests/lit.rs`. No new crate or crate edge: `euc_lighting` is already a
dev-dependency of `euc_vfx`.

**API.**

```rust
// euc_materials
pub enum ParticleLighting {
    Unlit,
    /// base × the stage's per-vertex forward lighting (VFX-07).
    Lit,
    /// base × the lighting volume's irradiance along the vertex normal / π (VFX-27).
    Volume,
    /// base × the lighting volume's mean radiance (VFX-27): isotropic scatterers.
    VolumeIsotropic,
}
impl ParticleLighting { pub fn is_lit(self) -> bool; }
pub enum ParticleInputs { Depth, ForwardLit, ForwardVolume }
/// A stage's two volume entries (VFX-27).
pub struct ParticleVolumeEntries { pub irradiance: String, pub isotropic: String }
pub struct ParticleVertexStage { /* .. */ pub volume_entries: Option<ParticleVolumeEntries> }
/// `materials.forward_volume`: binding 1 the depth, 2..=9 the forward lighting, 10..=12 the
/// fog, 13..=15 the lighting volume.
pub fn particle_volume_inputs_layout_desc() -> BindGroupLayoutDesc;
pub fn particle_volume_inputs_group(layout: BindGroupLayout, scene_depth: Texture,
    forward: Vec<BindGroupEntry>, fog: Vec<BindGroupEntry>, volume: Vec<BindGroupEntry>)
    -> BindGroupDesc;

// euc_vfx::sprite::twin
/// The volume entries' lighting at one vertex, given the volume's coefficients there.
pub fn corner_lighting_volume(light: &ForwardLight, cell: &[[f32; 4]; 4], n: Vec3,
    isotropic: bool) -> [f32; 3];
```

**Steps.**
1. Materials: the two variants. The fragment is unchanged: every lit variant sets the header's
   lit bit and multiplies base colour by the stage's `lighting`. `ParticleInputs::of` gives
   `ForwardVolume` for a volume variant on a stage with volume entries; on a stage with only a
   `lit_entry` a volume material draws per vertex (`ForwardLit`), on one with neither it draws
   with the depth-only group, as `Lit` does today.
2. Materials: the Particle domain includes `FORWARD_VOLUME_WGSL` after the fog, so a stage's
   volume entries can call it; `particle_pipeline` draws a volume material with the entry its
   variant names and the `materials.forward_volume` group 2. The `standard.particle` fallback of
   a stage with volume entries gets two more pipelines (`.volume`, `.volume_isotropic`).
3. VFX: each stage (sprite, ribbon, beam, mesh) gains `vs_vfx_<r>_volume` and
   `vs_vfx_<r>_volume_isotropic`; they light the vertex the lit entry lights, along the same
   normal (the sprite's bent one), with `fwd_volume_irradiance / π` or `fwd_volume_isotropic`.
   They compute the lighting before testing whether the vertex is live, so no uniform load sits
   in a branch some lanes left (GEOM-27's lavapipe fault).
4. VFX feature: a view with a volume run declares `ForwardVolumeReads` (and the forward
   lighting, for the directional lights), so lighting's volume pass runs only then; volume runs
   bind the volume group 2, counted in `volume_runs`. Occluding paint stays unlit (VFX-11 rule
   4), so a volume material's paint falls back to the unlit default as a lit one's does.
5. Docs: this WP, the VFX and materials module specs' Implementation status, `progress.md`.

**Tests.**
- Unit (materials): `ParticleInputs::of` for every variant and stage shape; the volume layout
  is bindings 1, 2..=9, 10..=12 and 13..=15; the option bits of every lit variant set the lit
  bit and nothing else; `particle_pipeline` draws each variant with its entry and layout.
- Unit (vfx): every stage's volume entries exist in its WGSL and run no `fwd_direct`;
  `corner_lighting_volume` is `volume_irradiance / π` and `volume_isotropic`.
- `tests/lit.rs` (lavapipe; numbers, no golden):
  `volume_sprites_match_the_cpu_twin` (lighting's feature with a point light and the sun; the
  volume captured and read back; every compared pixel of the lit sprites against the twin
  sampling the read-back volume with `volume_sample` at each corner, in both volume modes;
  controls: the per-vertex twin and the unpublished twin are wrong for most pixels);
  `a_lamp_shadow_darkens_volume_particles_only` (a shadowed lamp behind a wall: particles on
  the wall's far side are darker in volume mode than with the wall removed, and unchanged in
  per-vertex mode, which does not shadow local lights);
  `the_volume_is_read_only_by_volume_runs` (a view with only per-vertex lit runs culls
  `lighting.volume`; a volume run brings it back; `volume_runs` counts it).
- Every existing VFX and materials test passes unchanged, including
  `lit_sprites_match_the_cpu_twin` and `unlit_particles_bind_no_forward_lighting`: an unlit
  particle's frame is bit-identical with and without a lighting publisher.
- `bench_spawn_storm` lit, both modes, on a real GPU: a person check.

**Settings.** None. The volume's own (`r.light.volume`, `r.light.volume_detail`) are
lighting's.

**Done when.** `cargo test -p euc_materials -p euc_vfx`, `cargo test -p euc_lighting`,
`cargo run -p xtask -- ci`.

**Review.** No feature names another: VFX reads the volume by the renderer's contract.
Per-vertex lit and unlit pipelines keep their group 2 layouts. **Every Particle material
module's WGSL changes** (the domain now includes `FORWARD_VOLUME_WGSL`, and VFX's stages gain
entries), so every particle material module hash changes and a game's cooked particle PSOs
must be cooked again once.

**Spec.** [vfx.md](../../modules/rendering/vfx.md) (lit particles); lighting build spec LGT-16.

**Built.** As the Steps above. On lavapipe, with lighting's feature (a shadowed sun,
an unshadowed point lamp and a sky) and the volume captured and read back: lit sprites in both
volume modes match the twin, `volume_sample` of the read-back volume at each corner's pixel and
distance, then `corner_lighting_volume`, interpolated over the quad and composited, at all 438
compared pixels (184 under two sprites), worst 0.13% of the value; the twin without the volume
is wrong at every one of them and the other volume reader at 98%. With a shadowed lamp behind a
wall, 425 of 426 pixels of opaque volume-lit sprites are below half their brightness with the
lamp unshadowed (the worst 0.504), and per-vertex lit sprites are bit-identical either way. A view
with only per-vertex lit runs culls `lighting.volume`; a volume run brings it back ahead of the
translucency pass. Every existing `euc_vfx` and `euc_materials` test passes unchanged, including
`lit_sprites_match_the_cpu_twin` and `unlit_particles_bind_no_forward_lighting`.
- Provisional on: LGT-16 (done), VFX-26 (done).
- **The choice is the material's** (`ParticleLighting::Volume`, `VolumeIsotropic`), as `Lit` is:
  how a surface takes light is a material property, and an effect picks it by naming the
  material. The variants select the pipeline (its vertex entry and group 2), not a header bit,
  so the per-vertex path carries no volume code and keeps its layout; the fragment is unchanged.
- **Two entries per stage, not one entry with a uniform branch.** A stage's WGSL is also compiled
  without a material (VFX's overdraw view), so it cannot read `u_mat`; and separate entries keep
  the isotropic reader to one block read. `ParticleVolumeEntries` names them; a stage without
  them lights a volume material per vertex, so a caller's own stage keeps working.
- **A third group 2 layout** (`materials.forward_volume`, bindings 1..=15) rather than adding
  13..=15 to the lit one: per-vertex lit pipelines keep `materials.forward_lit`, and a view binds
  the volume (and keeps lighting's volume pass) only while a volume run is live.
- **Units.** `Volume` is the irradiance over π, the same quantity `Lit` gives (`direct.diffuse`
  plus the ambient irradiance over π), so a material looks the same under a uniform sky in either
  mode; `VolumeIsotropic` is the mean radiance, equal to it under a uniform sky.
- **The volume entries compute their lighting before testing liveness**, so no uniform load sits
  in a branch some lanes left (GEOM-27's lavapipe fault).
- **`lit_runs` counts every lit run**, per-vertex and volume; `volume_runs` the volume ones.
- **PSO cook: every Particle material module's hash changes** (the domain includes
  `FORWARD_VOLUME_WGSL`, and VFX's stages gain entries), so a game's cooked particle PSOs are
  cooked again once. Unlit and per-vertex lit pipelines keep their layouts and images.
- No weather default was changed: weather draws VFX's unlit default sprites, and which lit mode
  suits rain and snow needs a real GPU (below).

Still open:
- Which mode weather (rain, snow, dust) should default to, and `bench_spawn_storm` lit in both
  modes, on a real GPU; lavapipe timings are not budgets.
- The volume is coarse (64-pixel tiles, detail 2) and its sun visibility is one lookup a cell,
  so shadow edges on volume-lit particles are as coarse as a cell and move with the camera
  (LGT-16's Still open).
- ~~Per-pixel volume lighting (a fragment read for large sprites, VFX-17).~~ Dropped (VFX-28's ruling): the volume varies no faster than a
  particle's corners sample it.
- Lit occluding smoke stays unlit (VFX-11 rule 4).
- The `eucalyptus` MCP server did not connect, so the board was not updated.

Person checks:
- Run `tests/lit.rs` and the `euc_vfx` and `euc_materials` suites on real GPU hardware; the tests
  ran on lavapipe only. No golden is added.
- The new `ParticleLighting` variants, `ParticleVertexStage::volume_entries` and the
  `materials.forward_volume` layout in `euc_materials` are outside the VFX crates; confirm them
  with the materials owner.
- Cooked particle PSOs must be cooked again once (every particle material module hash changed).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch47-ruling-b.md` B10; record `reviews/done-sweep/VFX-27.md`. Carried to VER-23 (the real-GPU run) and VER-20 (`bench_spawn_storm` lit, both volume modes).

### VFX-28 Per-pixel light for ribbons, beams and meshes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VFX-17 | review |

**Goal.** A trail, a beam or a debris mesh with a normal map is lit by it, as a sprite is.
**Change.** `euc_vfx`: `sprite.rs` (`vfx_quad_tangent` to a text of its own, `QUAD_TANGENT_WGSL`; the sprite's joined text stays the same bytes), `renderers.rs` (`RIBBON_PIXEL_WGSL`, `BEAM_PIXEL_WGSL`, `MESH_PIXEL_WGSL`, entries `vs_vfx_ribbon_pixel`, `vs_vfx_beam_pixel`, `vs_vfx_mesh_pixel`; twins beside the corner twins). The stages' own texts keep their bytes.
**Rules.** The normal is the one the `_lit` entry uses. Tangents: *beam* `along`, made square to the eye, which is `cross(to_cam, side)`; `dv = -side`. *Ribbon* the same with `next - prev`, its sign that of `t` at `next` less `t` at `prev`, since `uv.x` is the particle's age and may run either way (equal ages: plus). *Mesh* from the triangle's three world corners and
UVs, so a stretched mesh is right; no new table. A dead vertex returns the collapsed clip position.
**Tests** (`tests/pixel_lit.rs`, `renderers.rs`).
- `only_the_sprite_stage_has_a_pixel_part_and_it_lights_nothing` becomes `every_stage_has_a_pixel_part_and_none_lights`; `other_renderers_draw_it_per_vertex` is replaced by the next two. This ruling allows both edits.
- `ribbons_beams_and_meshes_are_lit_at_each_pixel`: a near lamp and a tilted normal map, against the CPU twin, `|gpu - twin| <= 2e-3 + 1e-2 |twin|` (VFX-17's bound) on at least 100 pixels each; run counts are per pixel; no fallback; and the picture differs from `Lit`'s.
- `a_turned_map_turns_the_light`: the map's x and y flipped flips which side of a beam, of a ribbon each way in age, and of each face of box and prism is bright.
- `every_mesh_triangle_has_a_tangent`: UV area not 0 and handedness as the convention, on all live triangles of both shapes.
- `low_tier_draws_per_vertex`: extended to the three. Every material and stage hash pin stays as it is.
**Goldens, settings.** None. **Docs.** `vfx.md` status and Limits; volume at the pixel struck out with its reason.
**Review.** To VER-23 with VFX-17's own check; to VER-20: `LitPerPixel` debris. **The implementer must not** touch `euc_materials`, add bend to ribbons or give a shipped effect the mode.
**Ruling.** `reviews/p5/env35-42-ruling.md`, item 6.
**Spec.** [vfx.md](../../modules/rendering/vfx.md); VFX-17 above.

**Built (review).** As ruled. `QUAD_TANGENT_WGSL` is the sprite's `vfx_quad_tangent`; `VERTEX_PIXEL_WGSL` holds what the three new parts share
(`vfx_pixel_vertex`, `vfx_strip_tangent`). Every stage's own text, and the sprite's joined pixel text, keep their bytes. The CPU twins are `renderers::twin`'s
`beam_tangent`, `ribbon_tangent` and `triangle_tangent`.

Tests (lavapipe):
- `ribbons_beams_and_meshes_are_lit_at_each_pixel`: 861 pixels of a ribbon, 497 of a beam, 392 of a box and 260 of a prism match the twin at 8% of the
  tolerance or better, and nearly all differ from `Lit`'s.
- `a_turned_map_turns_the_light`: a lamp before each part's middle, and which side is bright follows the uvs alone, on a beam, on ribbon segments with `u`
  running each way (5 back, 1 forward) and on all 6 faces of the box and 8 of the prism.
- `every_mesh_triangle_has_a_tangent`, `every_stage_has_a_pixel_part_and_none_lights`; `low_tier_draws_per_vertex_and_a_tier_change_compiles_nothing` runs for all four.

Known limit: a ribbon point's tangent takes its way from the points on both sides, so where a younger particle is further through its life than its neighbours
(lifetimes far apart) `u` turns back within a segment and the relief is wrong there. Equal lifetimes never do it.

Still open:
- Carried to VER-23 with VFX-17's own check; `LitPerPixel` debris on a real GPU to VER-20.

### VFX-29 Particles meet the sea in any feature order

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XS | ENV-07 | review |

**Scope.** Filed by `reviews/p5/rendering-batch-signoffs.md` 7. `VfxFeature::uses` also declares
`UseKind::Read` of `GBUFFER_DEPTH` and `GBUFFER_NORMAL` at `InsertionPoint::Lighting`. Gates: with the
environment and VFX added in either order, a falling particle with depth collision rests on a calm sea and
not on the bed 5 m below; the client's features still order without a contradiction; no golden moves.
**Spec.** [vfx.md](../../modules/rendering/vfx.md), What to build 16.

**Built (review).** The two declared reads, in `VfxFeature::uses`. The renderer builds a reader after what
modifies the same target at the same point, so the simulation now reads the depth and the normals with the
sea in them, whatever order a game adds its features in.

- `particles_rest_on_the_sea_whichever_feature_is_added_first` is in `euc_env_render/tests/ocean.rs`, which
  already has both crates. 50 particles with `CollideDepth` fall for 3 s onto a calm sea over a bed 5 m
  down. All rest within 0.038 m of the sea in both orders. Without a sea they rest within 0.049 m of the
  bed. The test's bound is 0.1 m. Before the change, with VFX added first, all fell to the bed.
- The client's features still order: `the_surface_pass_runs_after_every_gbuffer_writer`, unedited, orders
  the client's set and the world's G-buffer writers in 500 shuffled orders, VFX among them.
- No golden moved.

Ran on lavapipe: every test of `euc_vfx` with all features, `tests/ocean.rs` and `tests/wetness.rs` of
`euc_env_render`, and `tests/client.rs` and `tests/look.rs` of `euc_client`; clippy with `-D warnings` on
`euc_vfx` and `euc_env_render`; `cargo fmt --all --check`; `check-plan`, `check-settings`, `check-deps` and
`check-code-pins`. The full `xtask ci` and `web-storage` have not run.

Still open:
- Person check: particles on the sea on a real GPU (carried to VER-23).

## Module rules for implementers

1. Cosmetic randomness is seeded; the same seed gives the same particles at any frame rate.
2. Gameplay never reads particle state back from the GPU.
3. Game-specific effects are game content; the engine ships neutral examples.
