# VFX build spec (`euc_vfx`)

| | |
|---|---|
| Module spec | [rendering/vfx.md](../../modules/rendering/vfx.md) |
| Crates | `euc_vfx` (L3); `euc_vfx_graph` (L3, shared; the runtime depends on it) |
| Level now | v1 partial: GPU sprite particles from module lists |
| Next level | impacts, tracers, decals and weapon FX for the 3D slice (P3a), competitive smoke (P3b), weather (P4), hero smoke (P5) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `.mvfx` RON effects compiled to parameter blocks for one shared kernel; fixed 60 Hz GPU simulation,
  depth collision, free lists, per-view bitonic sort, soft premultiplied sprites; seeded randomness
  (same particles at 60 and 144 fps); page heap sized against binding limits; tiers and category
  budgets. `vfx.debug_view` (overdraw, emitter bounds, budget panel) and the `vfx_*` agent tools
  (VFX-02, review); the debug view is read by key but not marked live, since it is a session
  setting and the settings check refuses a live session setting. 8 of 15 settings live.
  Sprites draw interpolated toward the next step, and effects outside every view are not drawn
  and sleep after a one-second grace time (VFX-01, review).
- Sprites draw through the particle material domain in per-view runs back to front by emitter,
  lit per vertex from the renderer's forward lighting when their material is Lit, with flipbooks
  that blend frames (VFX-07, review).
- The graph model and a compiler that fuses each effect into one kernel (VFX-03, VFX-04),
  entity attachment with ECS events and `Emitter`s (VFX-05), LOD for running effects (VFX-10)
  and pooled impact decals (VFX-08), all in review.
- Ribbons, beams and built-in mesh particles (VFX-06, review).
- The impact table: cooked (kind, surface) lookups with fallbacks, refused on any uncovered
  physics surface, and an `ImpactEvent` drain that spawns the effect and decal in the hit's
  frame and hands back the sound cue (VFX-09, review).
- **Missing:** module output links and per-effect layouts, CPU target, user parameters on
  running effects, local-space emitters, volume renderers and meshes from the geometry module,
  mesh particle orientation state, low-res translucency, HZB culling, the `Decal` component,
  VFX lights, spawn parameters (VFX-18), physics collision, smoke rules, async compute, a page-use view, the
  rest of the `vfx.*` surface.

## Work packages

### VFX-01 Interpolation and frustum culling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** Particles render interpolated between 60 Hz steps (smooth at 144 fps), and emitters
outside every view skip drawing (and simulation past a grace time).

**Tests.** `interpolated_position_between_steps`; `offscreen_emitter_not_drawn`; determinism test
still passes.

**Done when.** `cargo test -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** Simulation results unchanged by rendering frame rate.

### VFX-02 Debug view and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** `vfx.debug_view` (overdraw, page use, emitter bounds) and `vfx.*` tools (list effects, spawn,
read budgets).

**Tests.** Golden per debug view; contract tests.

**Settings.** `vfx.debug_view` live.

**Done when.** `cargo test -p euc_vfx -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Spawning through a tool needs the session write permission.

### VFX-03 Graph model

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** `euc_vfx_graph`: emitters, stages, modules, user parameters, the RON format, with `.mvfx`
version 1 converting into it.

**Tests.** Round trips; `mvfx_v1_converts`.

**Done when.** `cargo test -p euc_vfx_graph -p euc_vfx`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** New crate in `LAYERS` at L3.

### VFX-04 Graph compiler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | VFX-03 | review |

**Goal.** Modules emit WGSL snippets fused per stage into one kernel per effect with a packed
attribute layout (Slang later, with MAT-09).

**Tests.** A compile test per module; `fused_kernel_matches_shared_kernel` on the existing effects.

**Done when.** `cargo test -p euc_vfx_graph -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** Compile errors name the module and parameter. Once cooked VFX lands, put source loading and the compiler behind an `euc_vfx` `tools` feature, so a shipping client loads only cooked effects (rule 7: no runtime shader compilation in shipping builds); `euc_vfx_graph` keeps `ships = true` until then (layer-map review, VFX-03 condition 8).

### VFX-05 Attachment, emitters and events

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** An `Emitter` component attaches an effect to an entity or bone, stops when its owner dies,
and gameplay spawns effects with ECS events; pooling keeps spawn latency inside a frame.

**Tests.** `effect_follows_bone`, `owner_despawn_stops_emitter`, spawn latency test.

**Done when.** `cargo test -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** Gameplay never waits on the GPU.

**Built.** Design review `vfx05-attachment` (option D, under the binding layer review): effects follow entities' `euc_physics::WorldTransform`; bones are socket-follower entities, so there is no animation edge. `SpawnVfx` events drained by `VfxPlugin` in every schedule run, the `Emitter` component, `VfxWorld::sync_ecs` from the feature's extract, owner and target despawn by `is_alive` polling, pooled slots and run buffers (`reserve_instances`), and readbacks that drop the lock before waiting on the GPU. `effect_follows_bone` drives a socket-follower child directly; running it against animation's socket system waits for ANIM-16, which the animation build spec does not list yet.

### VFX-06 Ribbons, beams and mesh particles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | VFX-04 | review |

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

### VFX-07 Lit particles and flipbooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | MAT-07, REND-07, LGT-14 | review |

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

### VFX-08 Decals and the decal pool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | MAT-07 | review |

**Goal.** Projected deferred decals (bullet holes, scorch, blood if the game wants it) with a pool
that recycles the oldest within a budget.

**Tests.** Goldens; `pool_recycles_oldest`, pool stability over 10,000 spawns.

**Done when.** `cargo test -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** Decals never write normals on surfaces that opt out.

### VFX-09 Impact table and weapon effects

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | VFX-05, VFX-06, VFX-08, PHYS-02 | review |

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
renderers. Not built: the energy scale on effects (VFX-18),
a `bench_impact_lookup` budget, the `vfx.*` impact validation tool and lookup log, and cooking
tables in the asset pipeline. The VFX-06 review's nits 1 and 2 are fixed here: the stale
`stages` comment, and a failed renderer registration is retried on the next prepare.

### VFX-10 Significance and LOD for running effects

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | VFX-05 | review |

**Goal.** A significance manager ranks emitters by distance, screen size and importance and changes
LOD of running effects, so a spawn storm stays in budget.

**Tests.** The spawn storm test; `lod_change_keeps_live_particles`.

**Done when.** `cargo test -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** Gameplay-relevant effects (smoke that blocks sight) are never culled by significance.

### VFX-11 Competitive smoke rules

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | VFX-10 | todo |

**Goal.** Smoke that blocks sight has opacity floors and identical density on every client, so no
setting gives an advantage.

**Tests.** The fairness test (same occlusion at every quality tier).

**Done when.** `cargo test -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** A person reviews the rules (module spec: human review).

### VFX-12 Weather particles and physics collision

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WTHR-05, VFX-04 | todo |

**Scope.** Rain, snow and dust driven by weather and wind; collision against physics SDFs and the CPU
for off-screen particles.

**Spec.** Task slicing step 12.

### VFX-13 Low-res translucency, OIT and async compute

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | REND-09, REND-14 | todo |

**Scope.** Half-resolution translucency with upsample, order-independent transparency, simulation on
the async queue.

**Review.** From VFX-07: group 0 stays the full-resolution view, so `fwd_pixel_of` and the froxel
grid stay right; the low-res pass binds a max-reduced scene depth of the target's size at group 2
binding 1, which `fwd_scene_view_depth` already scales by its own size; per-vertex lighting costs
the same at any resolution.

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
| P3a | S | MCP-15 | review |

**Scope.** The `vfx_*` tools live in `euc_engine_mcp/src/vfx.rs` today. Move them into `euc_vfx`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

### VFX-17 Per-pixel lit particles and normal-mapped flipbooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | VFX-07 | todo |

**Scope.** `ParticleLighting::LitPerPixel`, a fragment entry `fs_material_particle_lit` on
`particle_lit_inputs_layout_desc` (no layout change), and the particle domain reading the `normal`
pin in the billboard's tangent frame (a tangent varying). Froxel lookup scaled to full-resolution
pixels under VFX-13. Low tier falls back to per-vertex. A per-material opt-in for few, large
particles: fireballs and hero smoke.

**Spec.** `reviews/vfx07-lit-particles-flipbooks.md`, Follow-up WPs.

### VFX-18 Spawn parameters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | VFX-04 | todo |

**Scope.** User parameters set per `SpawnVfx` and on running instances and `Emitter`s, folded
into the parameter block or a per-instance block the fused kernel reads; the impact table's
energy scale reaching effects through it (VFX-09 sizes only decals); the smoke volume shape as a
spawn parameter. The milestone is a placeholder for a person to set.

**Spec.** Public API sketch (`set_param`); Impact system; gameplay-framework row of Integration
points (smoke volume shape); `reviews/vfx09-pr225-review.md`, B3.

### VFX-19 CPU particles on the canvas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | REND-19 | review |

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

## Module rules for implementers

1. Cosmetic randomness is seeded; the same seed gives the same particles at any frame rate.
2. Gameplay never reads particle state back from the GPU.
3. Game-specific effects are game content; the engine ships neutral examples.
