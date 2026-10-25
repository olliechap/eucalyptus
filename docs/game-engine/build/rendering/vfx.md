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
- **Missing:** the graph and compiler, CPU target, user parameters, entity attachment and owner
  auto-stop, ECS events, lit particles, flipbooks, ribbon, mesh and volume renderers, low-res
  translucency, HZB culling, LOD for running effects, decals,
  VFX lights, `ImpactTable`, physics collision, smoke rules, async compute, a page-use view, the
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
| P3a | L | VFX-03 | todo |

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
| P3a | L | VFX-04 | todo |

**Goal.** Ribbon and beam renderers (tracers, trails) and mesh particles (shell casings, debris).

**Tests.** A golden per renderer.

**Done when.** `cargo test -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** Each renderer within its category budget.

### VFX-07 Lit particles and flipbooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | MAT-07, REND-07, LGT-14 | todo |

**Goal.** Particles lit by the clustered lights and sky, and flipbook animation with frame blending.

**Tests.** Goldens; `flipbook_frame_at_time`.

**Done when.** `cargo test -p euc_vfx -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** Unlit stays the cheap default.

### VFX-08 Decals and the decal pool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | MAT-07 | todo |

**Goal.** Projected deferred decals (bullet holes, scorch, blood if the game wants it) with a pool
that recycles the oldest within a budget.

**Tests.** Goldens; `pool_recycles_oldest`, pool stability over 10,000 spawns.

**Done when.** `cargo test -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** Decals never write normals on surfaces that opt out.

### VFX-09 Impact table and weapon effects

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | VFX-05, VFX-06, VFX-08, PHYS-02 | todo |

**Goal.** An `ImpactTable` asset maps (surface type, impact kind) to effect, decal and sound, with a
cook validation that every surface has an entry; muzzle flash, tracer and impact effects for the
slice's weapons are game content that uses it.

**Tests.** `impact_table_covers_every_surface`; spawn latency from hit to first frame.

**Done when.** `cargo test -p euc_vfx -p euc_audio`; `cargo run -p xtask -- ci`.

**Review.** The engine ships only neutral example entries.

### VFX-10 Significance and LOD for running effects

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | VFX-05 | todo |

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

## Module rules for implementers

1. Cosmetic randomness is seeded; the same seed gives the same particles at any frame rate.
2. Gameplay never reads particle state back from the GPU.
3. Game-specific effects are game content; the engine ships neutral examples.
