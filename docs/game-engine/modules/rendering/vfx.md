# VFX (`euc_vfx`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-25 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | rendering |
| Layer | L3 World and systems |
| Crate(s) | `euc_vfx` (runtime: GPU simulation, rendering, spawning), `euc_vfx_graph` (graph model and compiler to GPU/CPU modules; used by runtime cook and editor) (both L3; `euc_vfx_graph` is shared and GPU-free; `euc_vfx` depends on it as a peer, never the reverse), `euc_vfx_canvas` (L3, client: CPU particles for the 2D canvas, depending on `euc_math` and `euc_renderer` only, so a 2D build links it without the 3D stack; it and `euc_vfx` never depend on each other) |
| Depends on | [renderer](renderer.md) (`euc_vfx_canvas`: the canvas's quads only), [materials-shaders](materials-shaders.md), [geometry](geometry.md) (mesh particles), [lighting-gi](lighting-gi.md) (froxel lights, `RadianceCache`, `PointLight`), [environment](environment.md) (`WaterQuery`, `WaterInteraction`, `media_density_target`), [animation](../simulation/animation.md) (no crate edge: bones and sockets as socket-follower entities' `WorldTransform`; notifies as `SpawnVfx` through gameplay's bridge), [world-partition](../world/world-partition.md) (peer: `OriginShift`), [physics](../simulation/physics.md) (collision queries via trait), [audio-engine](../audio/audio-engine.md) (`euc_audio_types` only: `SoundEventId`), core/*, assets/* |
| Used by | [gameplay-framework](../gameplay/gameplay-framework.md) (weapons, abilities, and the client-side bridges), graph-tools (studio). Via the gameplay bridge, no crate edge: [destruction](../simulation/destruction.md), [vehicles](../simulation/vehicles.md) |
| Phase first needed | P1 (stub: 2D particles), v1 by P2 (GPU particles, decals), impacts and weapon FX by P3, weather particles by P4, v2 by P5 (hero explosions, fire, smoke), v3 by P7 |
| Status | Design |

## Implementation status

**Done.** Effects are versioned RON assets (`.mvfx`, version 1): a `VfxSystem` of emitters, each a list of modules for spawn rate, bursts and duration, lifetime, sphere or box start shapes, cone or radial velocity, start size, gravity, drag, depth collision, colour and size over life, and the sprite. `VfxSystem::compile` checks every module and packs each emitter into one parameter block that a shared GPU kernel reads. The crate ships a neutral example effect for tests. `VfxFeature` simulates particles in compute at a fixed 60 Hz from `FrameInput::time`: each step resets counters, updates particles (age, gravity, drag, bounce off the main view's depth and normals), returns dead slots to a free list, and spawns into reserved slots. Each view gathers live particles, sorts them back to front with a bitonic sort, and draws camera-facing sprites into `scene.hdr` in the translucent slot with premultiplied blending, soft edges near opaque depth, and occlusion by it. Game code spawns effects with `SpawnVfx` through the `Vfx` handle. Every random value comes from the `VfxSeed` (derived with `euc_math`'s RNG) and the particle's spawn number, so the same seed gives the same particles at 60 and 144 fps. `VfxWorld` hands out 4,096-particle pages from a heap sized by `vfx.heap_mb`. The particle buffer is bound whole, so `heap_page_limit` caps the heap at what one storage binding holds (`DeviceCaps::max_storage_buffer_binding_size` from the RHI, and the largest buffer), and at the 2^24 particles the sort takes: 682 pages at the WebGPU default of 128 MiB, which lavapipe reports, and any `vfx.heap_mb` up to its 512 MB maximum where a binding may hold 512 MiB. `VfxBudgets::heap_pages` reports the size in use. The world scales detail by `vfx.tier`, and keeps each category under `vfx.budget.<category>.particles`. Over budget a new effect starts at LOD 1, then lowers lower-scoring effects of its category that are still at LOD 0, and only then are the lowest-scoring effects culled, but `Critical` effects never are. Significance for running effects (VFX-10): every step `plan_step` rescores each running effect as importance (1, 4 or 16) × screen coverage (its `bounds_m` over its distance, squared) × proximity (1 / (1 + distance)) × 2 when a view saw it at the last step, with ties broken by slot. Each capped category then lowers its lowest-scoring LOD 0 effects to LOD 1 (`Critical` ones too) and culls the lowest-scoring effects that are not `Critical` until it is back in budget. Under budget it raises the most significant lowered effects back to LOD 0 while it stays under 80% of its budget, and, when full, swaps an effect at LOD 1 with one at LOD 0 that it outscores twice over. An effect keeps its LOD for at least 30 steps before it is raised; lowering over budget never waits. A change of LOD keeps the effect's pages, capacity, record and particle numbering, so its live particles carry on and only its spawn rate halves or returns. A budget counts each effect's charge, its capacity at its LOD (half at LOD 1), so lowering an effect frees budget at once. `spawn_storm_stays_in_budget` spawns 4,000 effects in one frame across three capped categories with gameplay smoke among them and walks the camera for 120 steps: every category stays in budget after every step, the smoke is never culled, running effects change LOD, and stopping everything frees every page. The CPU 2D particles stay. `vfx.debug_view` draws in `vfx.draw` after the sprites: `overdraw` replaces each sprite with flat additive heat, `emitter_bounds` draws each running emitter's bounds (`CompiledEmitter::local_bounds`: the spawn shape, the fastest speed over the longest life, gravity and the largest sprite) in cyan and the effect's authored `bounds_m` in yellow, and `budgets` draws a bar per capped category and one for the heap pages (`budget_rows`). The feature reads the setting by key, and `Vfx::set_debug_view` sets it; it is a session setting, so it is not marked live, since the settings check refuses a live session setting (VFX-02, done). The engine MCP server's `vfx_*` tools list the built-in and `content/vfx/` effects with their emitters' bounds (`asset.read`), admit effects into a session's CPU effect world and stop them (`world.write`), list running effects and read their budgets (`world.read`), and capture an effect with a debug view (`capture`). Between steps each sprite draws where its particle will be by the next step (`interpolated_position`, the same in the sprite vertex shader), so motion is smooth at 144 fps while the steps stay the same (VFX-01, done). An effect whose emitter bounds are outside every view's frustum (`ViewFrustum`) is left out of the draw, and after `OFFSCREEN_GRACE_STEPS` (one second) it sleeps: no jobs, so its particles keep their state and it spawns nothing until a view sees it; its schedule runs on, so a burst that ends offscreen ends on time. `VfxStats` counts offscreen and sleeping effects. Culling tests each emitter's computed bounds (`local_bounds`), not its particles, and has no HZB test yet. The `vfx_*` surface lives in `euc_vfx` behind its `tools` feature and reaches a session through `euc_agent_surface`'s session access; `euc_engine_mcp` registers it (VFX-16). Each session's effect world is kept with the session and dropped with it.

**Done (graph model, VFX-03).** `euc_vfx_graph` (L3, shared, GPU-free) holds the graph model and the `.mvfx` formats; the version 1 reader and checks moved there from `euc_vfx`, which re-exports them. A `VfxGraph` (`.mvfx` version 2) has user parameters (`ParamDecl`: a name and a typed default) and emitters of module `Node`s, each a registered module in its `Stage` (Spawn, Init, Update, Render) with inputs that are constants or user parameters (`Input::Value`, `Input::User`); parameter types are float, int, bool, vec3, colour, size and colour curves, and choices. `ModuleRegistry::builtin` describes the version 1 modules (fifteen, and VFX-06's three renderers) as typed nodes (`ModuleDesc`: stage, inputs with defaults), and `VfxModule` registers more. `load_mvfx` reads either version into a checked graph (version 1 converts with `VfxGraph::from_v1`, nodes in stage order); `validate` refuses unknown modules and inputs, wrong stages, nodes out of stage order, wrong types, undeclared or duplicate user parameters and bad choices, naming the emitter, module and input. `VfxGraph::lower` turns a graph into the module list the shared kernel runs, user parameters at their defaults, and `system_from_mvfx` is the runtime's loading path; a registered module the shared kernel cannot run is refused until the compiler. Lowering is deterministic (`compile_is_deterministic`).

**Done (graph compiler, VFX-04).** `compile_kernel` in `euc_vfx_graph` turns an effect graph into one WGSL kernel: an init and an update function per emitter, with every module input folded in as a constant, and a `vfx_init` and `vfx_update` that switch on the job's emitter index. Each module emits its own code through `VfxModule::emit_gpu` and a `GpuEmitContext`: Init modules fill the new particle's position, velocity, life and size slots in that order (a second module for one slot is refused), and Update modules add forces, which run in a fixed order (accelerations, then damping, as the shared kernel applies them), before the step moves the particle; constraints such as depth collision run after it. Spawn and Render modules emit nothing, since the CPU spawn schedule and the draw's parameter block hold them. `ModuleRegistry::register_module` adds a module with code; a module registered by its description alone is refused with `NoGpuCode`. Errors name the emitter, module and input (`BadInput`, `SlotTaken`, `CpuTarget`), and the graph is checked as lowering checks it. User parameters compile at their defaults. Floats are written as the shortest decimal that parses back to the same `f32`. The runtime compiles each effect's kernel when it is loaded (`VfxWorld::kernel`) and builds its `update` and `spawn` pipelines in `prepare`. Each step then runs one dispatch group per effect with a fused kernel (up to `MAX_SIM_GROUPS` less one), each group with its jobs and step uniform at its own offset, and one group on the shared kernel for the rest; the shared kernel is now the same entry points over a `vfx_init` and `vfx_update` that read the parameter block. `Vfx::set_fused_kernels(false)` runs every effect on the shared kernel, and `Vfx::kernel_stats` counts the groups each ran and lists effects whose kernel did not build. `fused_kernel_matches_shared_kernel` runs the example fountain (colliding with a floor), a box, cone, gravity and drag effect, and a two-emitter effect both ways on lavapipe. Ages and random values match bit for bit, sizes and lifetimes to within one part in a million (a folded `mix` may round in the last place), and positions and velocities to within 1e-6 m after 1.5 s. Kernels are WGSL, not Slang, and compile at load, not at cook time. Particles keep the runtime's 48-byte layout (`PARTICLE_LAYOUT`), which every built-in module fits: there is no per-effect layout or dead-attribute stripping yet, no links between module outputs, and no parameters set on running instances.

**Done (attachment, VFX-05).** Effects follow entities and nothing else: an effect's pose is its target's `euc_physics::WorldTransform` composed with an offset, and a bone or socket is a socket-follower entity (a `ChildOf` the character whose `WorldTransform` animation writes), so `euc_vfx` has no animation edge. `SpawnVfx` is an ECS event with `at: VfxAttach` (`World { position, rotation }` or `Entity { entity, offset }`) and an optional `owner`; `VfxPlugin::install` registers `vfx.drain` in PreTick, Tick, PostTick, Extract and Frame, because events are kept for one run, so each event is drained exactly once and one sent in Tick starts in the same frame's first step. The `Emitter` component is the long-lived form: the effect lives as long as the component and its entity, follows `target` (the carrying entity by default) and ends with `on_end` (`StopSpawning` by default, so live particles finish); several effects on one owner are child entities whose `ChildOf` despawn cascades, and `emitter_instance` gives an entity's effect id. Each frame `VfxFeature::extract` calls `VfxWorld::sync_ecs` on the game thread: it starts effects for new `Emitter`s (and restarts changed ones), moves every attached effect, and stops effects whose owner or target is no longer alive (a generation-checked `World::is_alive` poll, so a reused index never revives one), whose `Emitter` was removed, or whose target lost its `WorldTransform` (it keeps its last pose). Particles already spawned stay in world space. `VfxStats` counts attached effects, those stopped as orphans or for a missing transform, and events dropped because their effect is not loaded (`spawn_errors`): such an event is dropped alone and the rest of the run's events spawn. The drain and the sync touch only the CPU world, and a warmed `sync_ecs` call allocates nothing. The client reserves the pool for 8,000 effects at start; the world walks only its live slots, so an idle frame costs the same at 8,000 reserved as at 64 (VFX-21: 0.0001 ms, `bench_reserved_idle`). `reserve_instances` pre-sizes the slot table and each slot's run buffer, and a released slot keeps its run buffer, so a warmed pool spawns without growing; `Vfx::read_alive` and `read_particles` copy out what they need and drop the handle's lock before they wait on the GPU, so a tool readback never stalls a gameplay drain. Tests: `effect_follows_entity`, `effect_follows_bone` (a socket-follower child written the way animation's socket system writes it), `effect_follows_animated_socket` (an effect on a follower that animation's `anim.sockets` places, within 0.1 mm of `Skeleton::socket_world`; `euc_animation` is a dev-dependency only, ANIM-19), `owner_despawn_stops_emitter`, `spawn_event_starts_same_frame`, `draining_a_warmed_pool_adds_no_slots`, `an_unknown_system_drops_only_its_event`, `a_warmed_sync_ecs_does_not_allocate` and the GPU `spawned_particles_stay_in_world_space`.

**Done (lit particles and flipbooks, VFX-07).** Every sprite draws through the materials module's particle domain: VFX registers its sprite stage (`euc_vfx::sprite`: `vs_vfx_sprite`, and the lit `vs_vfx_sprite_lit`) with the material runtime, and three default materials (`vfx.sprite.alpha`, `.additive`, `.premultiplied`, the built-in soft dot) draw an effect that names no material. The `Sprite` module names a Particle-domain material instance (`material`) and a `normal_bend` (default 0.5); an unknown or non-Particle name draws the default in the emitter's blend and counts in `VfxStats::material_missing`. Each view orders its visible emitters far to near by their bounds' centres and merges neighbours with the same pipeline and bind groups into runs (`euc_vfx::draw`, at most 1,024; past that one run per draw); the gather keys particles by run then distance, the sort is unchanged, and one indirect draw per run follows, counted in `draw_runs`, `lit_runs`, `draw_runs_dropped` and `draw_runs_collapsed`. A Lit material lights each sprite corner per vertex from the renderer's forward-lighting contract (the sun through its cascades, the froxel's local lights unshadowed, the probes or the sky) along the view direction bent toward the corner by `normal_bend`; a view with no lit run reads none of it. The `Flipbook` module plays a row-major atlas over each particle's life (`cycles`) or at a fixed rate (`fps`), holding or looping at the end, from frame 0 or a seeded random start; the stage picks two frames per vertex and the material blends them with `ParticleData.frame_blend`, as `standard.particle_flipbook` does (with optional motion-vector blending). Limits: no per-pixel lighting or normal maps in this mode (VFX-17 adds one), no fog, motion or reactive mask on particles, no self-shadowing, sorting by emitter centre across emitters, and glass draws before particles. Tests: `flipbook_frame_at_time`, `lit_sprites_match_the_cpu_twin`, `lit_particles_fall_back_without_a_publisher`, `unlit_particles_bind_no_forward_lighting`, `lit_particles_take_the_sun_shadow`, `flipbook_golden_matches_the_cpu_twin`, `emitters_draw_back_to_front_by_material_run`, `missing_material_draws_the_default_sprite`, `the_cook_matches_the_runtime_for_the_sprite_stage`, and the unit tests of `draw` and `sprite`.

**Done (ribbons, beams and mesh particles, VFX-06, done).** An emitter draws with one render module: `Sprite` (the default), `Ribbon`, `Beam` or `Mesh`; `VfxRenderer` names which, `CompiledEmitter::renderer` carries it, and the parameter block (272 bytes then, 304 since VFX-12) has a `renderer` slot (kind, a beam's `length_s` or a mesh's `stretch`, the mesh shape, `spin_rps`). The graph registry has the three as Render nodes, and graphs convert to and from them. Each renderer is a particle vertex stage in `euc_vfx::renderers` (`vfx_ribbon`, `vfx_beam`, `vfx_mesh`) with an unlit and a lit entry, built from the sprite's shared prelude and its group 1 (`stage_layout`: four vertex-visible storage buffers and the draw uniform), so every lit renderer stays inside WebGPU's default of eight storage buffers per stage. A stage and its default materials register when an effect that uses it is loaded (`VfxWorld::loaded_renderers`), so the first spawn compiles nothing and scenes that load none compile none of their pipelines; `particle_stages` gives all four for a PSO cook. Registering a stage compiles a pipeline for every Particle material, so a cook with all four stages makes about four times the particle records, and games rerun their PSO cook once because the sprite stage's text changed. **Ribbons** (trails): each emitter instance's ribbon is a draw run of its own (`DrawKey::chain`), the gather keys its particles by their age in spawns, oldest first (`ribbon_key`: the spawn writes the number, mod 2^24, into the particle's third vec4, and the age is the next number less it, mod 2^22, so the order survives the counter wrapping), and segment `s` joins sorted entries `s` and `s + 1` while both are in the run. Each point's side is `cross(next − previous, to camera)`, shared by the two segments that meet there; `u` is the point's normalised age and `v` runs across. The default is a strip soft across its width (`vfx.ribbon.alpha`, `.additive`, `.premultiplied`). Ribbons want a rate-spawned emitter with a fixed lifetime: when particles die mid-trail the strip joins the survivors, with mixed lifetimes `u` is not monotonic along it, a burst makes a zigzag, and spawns that coincide fall back to the camera's right for their side. **Beams** (tracers): each particle is a camera-facing strip from `length_s` (default 0.02 s) back along its velocity to where it is, at least one width long; flipbooks play on beams; the default is the sprite's soft dot, stretched. **Meshes** (casings, debris): each particle is a built-in convex solid, `Box` or `Prism` (a hexagonal prism), `size` across and `stretch` × `size` along its velocity, turned about that axis by its seeded random value and `spin_rps`; the stage collapses triangles that face away from the camera, judged at each triangle's first vertex, so a solid draws each pixel once without a depth buffer of its own, and particles still sort back to front. The default is `vfx.mesh.solid`, flat vertex colour, unlit. Each run's indirect draw takes its renderer's vertices per particle (six, or sixty for meshes) from the job-slot buffer, and the overdraw view has a pipeline per renderer: the sprite keeps its disc, and ribbons, beams and meshes count every pixel they cover (`fs_overdraw_solid`). `CompiledEmitter::local_bounds` grows by a beam's tail and a mesh's far corner. Limits: one ribbon run per emitter instance, so more than 1,024 ribbons in view collapse and drop (tracers should be beams, which batch); mesh particles are the two built-in shapes, not meshes from the geometry module, and their normals are exact only because every face normal is along the stretch axis or across it; a mesh's orientation comes from its velocity alone, so one resting under gravity stands on end and keeps spinning, and a falling one's roll pops once as its velocity turns past 0.9 of straight down; lit meshes are forward and translucent and write no G-buffer; lit beams and ribbons light along the view direction; a mesh particle runs sixty vertex invocations, a box wasting twenty-four. Tests: `beam_golden_matches_the_cpu_twin`, `ribbon_golden_matches_the_cpu_twin` (two ribbons of one effect, each joined only to itself, and one with mixed lifetimes) and `mesh_golden_matches_the_cpu_twin` (box and prism, back faces left out), drawn with a material that shows the stage's uvs, check every pixel the CPU twin (`renderers::twin`) is sure of, leave every pixel no triangle comes near untouched, and (beam and mesh) see the overdraw view cover every drawn pixel; `lit_mesh_matches_the_cpu_twin` lights each corner along its face normal through the forward-lighting twin, faces turned from the light included; `renderer_registers_when_its_effect_loads`, `every_renderer_draws_lit_with_its_default_and_in_the_overdraw_view`, `the_cook_takes_every_renderer_stage`, `mesh_shapes_are_closed_and_wound_outward`, `ribbon_keys_order_a_run_oldest_first`, and `euc_vfx_graph`'s `render_modules_*` tests.

**Done (decal pool, VFX-08, done).** `euc_vfx::decal` places impact marks through materials' decal table (`euc_materials::Decals`, MAT-07), which draws them into the G-buffer and keeps each surface's choice to take no decals or no decal normals. A `DecalSet` holds `DecalVariant`s (a Decal-domain material instance, box size, sort, angle fade and an optional `fade_start_s` lifetime); `DecalPool::spawn(set, position, normal, seed)` picks a variant by the seed, turns it by a seeded angle about the normal and centres its box on the hit with local +Z along the normal. The pool holds at most `vfx.decal_pool` decals (`DecalPool::from_settings`, read when the pool is made): past 15/16 of that the oldest start a `DECAL_FADE_S` (0.5 s) fade and are removed when faded, a spawn into a full pool removes the oldest at once, and `DecalPool::update(dt)` runs the fades. `DecalPoolStats` counts spawns, recycles and fades. The pool is one ring for every kind of mark rather than one per category; the `Decal` ECS component, attaching marks to entities, mesh decals, persistent marks through the VT stamp queue and wetness are not built. GPU tests check that pooled marks draw exactly as the same decals put in the table by hand, that a recycled mark leaves the frame and a half-faded one sits between none and full, and that a surface flagged `FLAG_NO_DECALS` is untouched; the decal pass itself is checked against its CPU twin in `euc_materials`.

**Done (impact table, VFX-09, done).** `euc_vfx::impact` turns a hit into an effect, a decal and a sound cue. An `ImpactTableSource` (RON, version 1) names surfaces with their physics `SurfaceType` ids, impact kinds (`ImpactKind::from_name`, FNV-1a 32), (kind, surface) entries with an `ImpactCue` (effect name, decal set name, sound name, an energy curve of (joules, scale) points), kind and surface fallbacks, and an optional default. `ImpactTable::cook` checks it against the surfaces the game's physics materials use (`physics_surfaces`) and the impact kinds its gameplay sends, and refuses it on any issue (`ImpactTableIssue`): a physics surface or a sent kind the table does not name (even with a default), a (kind, surface) pair no entry, fallback or default answers, unknown names, duplicate entries, kinds or surface ids, kind hash collisions, fallback loops, bad energy curves. It then resolves every pair once, keeping the surface and relaxing the kind first (surface chain outside, kind chain inside: the surface decides how a hit looks and sounds, the kind mostly its size), so `lookup` is two binary searches and an index, and `lookup_batch` does a shotgun's pellets in one call; a kind or surface the table does not name gets the default. `Impacts::bind` resolves the table's effect and decal names to loaded `VfxSystemId`s and `DecalSet`s, listing every name it cannot. `Impacts::fire` spawns the effect at the hit with its +Z along the normal, places the decal in a `DecalPool` scaled by the energy curve (`DecalPool::spawn_scaled`) and returns the `SoundEventId` for the caller to play: VFX does not play audio. The energy scale reaches an effect that declares a Float `energy_scale` parameter (VFX-18). `ImpactPlugin` drains `ImpactEvent`s through an `ImpactHandle` (the bound table and the decal pool) in the same schedule runs as `SpawnVfx`, so a hit sent in `Tick` spawns in that frame's first step, and sends each cue on as an `ImpactSound` event. The engine ships only `EXAMPLE_IMPACT_TABLE`, two neutral kinds on three surfaces; muzzle flashes, tracers and a game's impact set are game content.

**Done (canvas particles, VFX-19, done).** `euc_vfx_canvas` holds `CanvasParticles`, a fixed-capacity set of CPU particles for the 2D canvas. A kind is data: `CanvasParticleDesc` (serde and reflect, no GPU handle, so a game keeps it in RON and the studio can edit it) holds frames over life, life, speed, angle and spread, gravity, drag, spin, tint keys over life and a `CanvasBlend`; `CanvasParticleKind` pairs it with the canvas texture. Positions, speeds and gravity are metres in 2D world space (x right, y down), and the pixels-per-metre scale applies only when quads are pushed. Bursts take an optional facing, and `CanvasEmitter` is a steady rate that carries the fraction between steps. Spawning and stepping live in their own module (`sim`) on `euc_math` alone, apart from the description's `blend`, which splits off if the stepping later moves to a crate without the renderer. Each spawn draws its life, speed, angle and spin from `HashRng` with its spawn number (dropped spawns included) and one stream per field, so a dropped or retired particle never shifts another's values. `step` is semi-implicit Euler (gravity, then drag as `exp(-drag * dt)`, then position) and retires the dead in spawn order; storage is allocated once, and a full set drops new spawns and counts them (`dropped`), never evicting. `push_quads(frame, origin, pixels_per_metre)` pushes one quad per particle, oldest first: the frame and the tint from the life fraction, turned by its spin about its centre, with the kind's blend, its top-left at `floor(position * pixels_per_metre) - floor(origin * pixels_per_metre) - size / 2`, snapped in world space as the top-down camera snaps, so particles move with tiles and sprites when the camera slides by part of a pixel; one texel to a pixel. A full set drops a burst's excess at once, an emitter ignores a rate or step that is not finite and positive, and nothing is drawn for a broken scale or position. Launch headings use `euc_math::det`, so a game in strict mode gets them alike on every platform. Results repeat on one machine and build, but are not bit-identical across platforms (the platform's `exp`, and `sin` and `cos` outside strict mode); it is cosmetic and no simulation reads it. Tests: `same_seed_same_particles`, `stepping_in_halves_matches_whole_steps_closely` (within 0.5 px at 16 px a metre over a second), `spawns_do_not_shift_when_one_is_dropped`, `gravity_is_y_down_and_angle_zero_moves_right`, `particles_retire_at_end_of_life`, `full_capacity_drops_and_counts`, `quads_snap_to_whole_pixels_and_carry_blend`, `spin_turns_quads_clockwise_about_their_centre`, `emitter_rate_carries_fractions`, `desc_round_trips_through_ron`, `quads_snap_with_the_camera_when_it_slides_by_part_of_a_pixel`, `a_huge_burst_into_a_full_set_is_counted_at_once`, `an_emitter_ignores_a_broken_rate_or_step`, `broken_positions_and_scales_draw_nothing`, `drag_slows_by_its_exponential`, `headings_spread_either_side_and_streams_are_separate`, `retiring_keeps_the_survivors_in_spawn_order`.

**Done (spawn parameters, VFX-18, done).** An effect's settable user parameters (Float, Int, Bool, Vec3 and Color `ParamDecl`s in `.mvfx` version 2) take values per spawn (`SpawnVfx::params`, a `VfxParams` of at most `MAX_SPAWN_PARAMS` (8) values held inline), per `Emitter` (`Emitter::params`) and on a running instance (`Vfx::set_param`, which returns `Result` and applies from the next step). `ParamId` is FNV-1a 32 of the name, and loading refuses two names with one id. `Vfx::load_graph` loads a graph with its parameters; `params_of` lists them with their types, defaults and whether they can be set. The built-in modules read lifetime, start size, sphere radius, box extents, cone and radial speeds, gravity and drag through `GpuEmitContext` expression accessors: a literal for a constant, a read of the instance's user block for a bound parameter, so the fused kernel reads at most `MAX_USER_PARAMS` (16) of them at run time and lists the inputs a module folds (cone direction and angle) in `FusedKernel::folded`. A parameter that any of its uses folds cannot be set at run time (`params_of` reports it as not settable), so the fused and the shared kernel always agree. No built-in module reads a colour input yet, so a Color parameter is accepted and carried but changes nothing. Each effect has one row of parameter blocks at its defaults; an instance with values gets its own row and user block entry from free lists, lowered with its values at the step that applies them, and an instance that sets nothing shares the effect's row, so spawning it costs nothing more. Changing an `Emitter`'s params sets them in place without restarting the effect. A bad value on a `SpawnVfx` or `Emitter` (unknown, wrong type, not settable, not finite) is logged once per effect and parameter, counted in `VfxStats::param_errors`, and the effect spawns at its defaults. `Impacts::fire` passes the energy curve's scale as `energy_scale` when the effect declares it. `EXAMPLE_IMPACT_EFFECT` (spawn count and size follow `energy_scale`) and `EXAMPLE_VOLUME_EFFECT` (`volume_extent` sets the box shape) ship as neutral examples, and `vfx_spawn` takes `params` while `vfx_list_effects` lists each effect's parameters. Tests: `tests/params.rs` (`impact_energy_scales_the_effect`, `spawn_params_reach_the_particles`, `emitter_param_change_does_not_restart`, `set_param_applies_from_the_next_step`, `volume_extent_shapes_the_spawn` and refusals), `fused_kernel_matches_shared_kernel` with set parameters, and `spawn_sets_user_parameters` in `euc_engine_mcp`.

**Done (occluding smoke, VFX-11, done).** `VfxImportance::Occluding` marks an effect that draws a gameplay sight-blocking volume, and its `Occluder` carries that volume (`euc_math::SightVolume`, a sphere or an oriented box with a core optical depth) and a colour. `SpawnVfx::occluding`, `Emitter::occluder` (updated in place by `sync_ecs`, without a restart) and `Vfx::set_occluder` set it; `Vfx::occluders` lists them. An occluding spawn without an occluder, or an occluder on another importance, is refused with `OccluderMismatch` (logged and counted in `VfxStats::occluder_errors` on the event and `Emitter` paths); `set_occluder` on another effect is `NotOccluding`. Occluding effects ignore `vfx.tier`, stay at LOD 0, never sleep and are never culled; they are charged to `VfxBudgets::occluding_effects` and `occluding_particles`, not their category. An occluder lasts from spawn to stop, whatever its particles do: any stop mode, removing its `Emitter` and despawning its owner end it in the same frame, an effect whose emitters have finished keeps it until stopped, an `Emitter::occluder` that no longer matches its importance ends the effect, and an occluding `SpawnVfx` event at a world position with no owner is refused, since nothing could stop it (both counted in `occluder_errors`). Its opacity never depends on the heap: an occluding spawn that gets no pages, or loses them when a heap resize rebuilds the heap, keeps running with no particles and draws its volume in its flat colour (`VfxStats::unpainted_occluders`); a rebuild keeps occluding effects and re-admits only their particles. Their particles draw, unlit (a lit material falls back to the default in its blend), into a transient RGBA16F `vfx.smoke_paint` target at render resolution, made only in frames where an occluder's volume meets the view; the `vfx.smoke_composite` pass then writes floor × (1 − exp(−τ)) over the scene, τ summed over the visible occluders along each pixel's ray from the near plane to scene depth with `optical_depth`'s intersection maths in WGSL, coloured by the paint where it covers and the occluders' colours elsewhere. `vfx.competitive_smoke_floor` is read (live); a floor of 0 adds neither pass, so the frame is the one without the smoke. `tests/smoke.rs` recovers per-pixel opacity on lavapipe from black and white backdrops and holds it to the CPU twin within 1/255 across four tiers (the low one with every budget at 0), to a target inside the volume, from a camera inside it, through a turned box overlapping a sphere, and to 0 just outside it. CPU tests cover the lifetime and admission rules.

**Done (weather particles, VFX-12, done).** Three things make an effect a weather effect, and any effect may use them. The `Wind` module pulls each particle's velocity toward the wind where it is: after a time `t` the gap is `exp(-response_per_s × t)` of what it was, computed exactly over the step, so with `Gravity` a particle settles at about `wind + gravity / response` (`terminal_velocity`; 1.2 a second gives rain its 8 m/s, 9 gives snow its 1 m/s). It runs after the accelerations and before the damping (`force_order::WIND`). The wind is the frame's `VfxWind`, set with `Vfx::set_wind`: one velocity, or the environment's wind volume (`WindVolumeRef`: the 3D `Rgba32Float` texture of `[x, y, z, gust]` a texel that `euc_env_render`'s `WindTexture` is, its minimum corner as a `WorldPos` and its extent), which the kernel reads with `textureLoad`, blends between its eight nearest texels and holds at its edges. The `WrapVolume` module keeps particles in a box of given half-extents about the effect's origin, in world axes: one that leaves comes back in on the far side, after every other constraint. The box moves with the effect, so an effect that follows the camera keeps its density however fast the camera goes, and a wrapped emitter's `local_bounds` is its box. Both modules are in the version 1 module list, the graph registry, the parameter block (two `vec4`s more: 304 bytes) and the shared kernel, and emit the same code into fused kernels; the fused update functions now take the effect's origin. `Vfx::set_spawn_scale` multiplies a running effect's spawn counts from the next step (0 to 16), on top of tier and LOD.

`WeatherVfx` is a small controller over them. A game fills a `WeatherDrive` each frame (rain and snow in millimetres an hour, dust from 0 to 1, the wind at the camera) and calls `update` with the camera's position; each layer's effect (`WeatherEffects`: rain, snow, dust) is started at the camera when its intensity rises above zero, moved with the camera, scaled by its intensity, and left to finish when the intensity is zero. `weather_intensity` is the square root of the rate over a full rate for rain (50 mm/h) and snow (10 mm/h), and the dust level times the wind's speed over 10 m/s for dust. `euc_vfx` still has no crate edge to time-weather or to the environment renderer: the weather is plain numbers and the wind volume is a texture handle, and the game wires them. The engine ships three neutral examples in the `Weather` category (`EXAMPLE_RAIN_EFFECT` as beams in a 24 m box, `EXAMPLE_SNOW_EFFECT` and `EXAMPLE_DUST_EFFECT` as sprites); a game's rain is game content. `tests/weather.rs` on lavapipe: particles in wind match `wind_response` step by step on both kernels and settle at the terminal velocity; a wind volume far from the origin blows each place its own way; a wrapped effect moving 200 m at 120 m/s keeps every particle in its box; the spawn scale halves, doubles and zeroes the live count; the example rain and snow give the same particles fused, shared and at 144 fps; and the controller's rain count follows the rain rate (7,200 streaks at 50 mm/h, 2,880 at 8 mm/h).

**Weather under cover (VFX-23, review).** Rain and snow with a `RainCover` module die, and never start, under anything the environment's rain occlusion map (ENV-34) has over them; a drop that lands comes in again at the top of its `WrapVolume` box, so open air stays as full as with no map. `RainSurface { reach_m }` starts a particle on the topmost surface at its x and z, which is how the example splashes land on roofs and streets; they run as `WeatherLayer::Splash`, as many as the rain. `Wind { gust }` multiplies the wind by one plus that share of the volume's gust. `Vfx::set_wind` refuses a volume that is not a sampled 3D `Rgba32Float` texture. A view with no map covers nothing and splashes nothing. Tests: `tests/weather_cover.rs`, and `euc_env_render`'s `tests/rain_map.rs`.

Not built: collision events that spawn child effects; a box turned with the effect; and collision against distance fields, which waits for lighting's (VFX-20 built the CPU scene's half).

**Review (particles in the translucency queue, VFX-26).** Particles draw in the renderer's translucency queue (REND-14), so they sort with glass and every other translucent source: a particle behind a pane draws before it and one in front after it. At build each view submits one `Sorted` item per visible emitter (`VfxWorld::draw_candidates`: every run a sleeping effect does not skip), at its bounds' centre by `SortView`'s key, tie its counter record, batch its draw; past `MAX_DRAW_RUNS` own runs, one item per draw (`draw::plan_groups`, the old collapse). The queue merges neighbours with one draw where no other item falls between, and tells VFX its spans (`submit_ordered`); each span is one run (`draw::runs_from_spans`; spans past the limit are dropped and counted). `vfx.draw` is now a compute pass before the queue's: after the step it lays the drawn jobs into those runs, adds the smoke paint's runs, and gathers, sorts and writes the indirect draws as before; the queue's pass draws each span with one indirect draw, binding every group itself. The soft-particle depth read samples `gbuffer.depth` while the queue's pass holds it read-only. The smoke paint stays a pass of its own (it holds the depth read-only too, since its pipelines are particle pipelines); the smoke composite and then the debug overlay are `After` items, so both still draw after every translucent object. With no translucency feature drawing the queue, particles are not drawn and count in `FrameReport::translucent_late`. `vfx.draw`'s GPU time is the gather and sort only; the sprites' raster time is in `renderer.translucency`. Every sprite, lit or unlit, takes the fog in front of it (ENV-19): the queue's setup declares the renderer's `ForwardFogReads` and both group 2s bind them. The smoke paint binds the no-fog fallback, since the composite uses the paint as the smoke's tint under its own alpha; occluding smoke is not fogged yet.

**Done (lit particles read the lighting volume, VFX-27, done).** A Particle material's `lighting` is `Unlit`, `Lit` (VFX-07: each vertex lit per vertex through `fwd_direct`), `Volume` or `VolumeIsotropic`. The two volume choices light each vertex from lighting's volume (LGT-16) through the renderer's contract: `Volume` with `fwd_volume_irradiance` along the vertex's normal (the sprite's bent one) over π, `VolumeIsotropic` with `fwd_volume_isotropic`, the mean radiance, for smoke and dust. Either costs four texture reads and the directional lights a vertex whatever the number of lights, and gives particles the local lights' shadows, the probes and the sky's SH, which per-vertex lighting does not. Every renderer (sprite, ribbon, beam, mesh) has the two entries (`vs_vfx_<r>_volume`, `_volume_isotropic`), and their pipelines bind `materials.forward_volume` at group 2 (bindings 13..=15 after the lit layout). A view reads the volume only while a volume run is live, so lighting's volume pass is culled otherwise; `volume_runs` counts them (and `lit_runs` counts every lit run). Occluding paint stays unlit. Every particle material module's hash changed with this, so cooked particle PSOs are cooked again once. Weather keeps its unlit default materials; which lit mode suits rain and snow is for a real GPU. Tests: `volume_sprites_match_the_cpu_twin`, `a_lamp_shadow_darkens_volume_particles_only`, `the_volume_is_read_only_by_volume_runs`, and the unit tests `every_stage_has_volume_entries_that_read_only_the_volume` and `volume_lighting_twin_is_the_volume_readers`.

**Review (per-pixel lit sprites, VFX-17).** A Particle material whose `lighting` is `LitPerPixel` lights a sprite at each pixel, so a light close to a large sprite is a spot on it rather than a wash, and it reads the graph's `normal`, so a normal map or a flipbook of them (blended by `frame_blend`) turns with the light. The light is the quantity `Lit` gives at a corner (`fwd_direct(..).diffuse` plus the ambient irradiance over π; no specular), looked up at the pixel the point projects to, so it holds in a target of any size. The sprite stage has a pixel part (`euc_vfx::sprite`, `vs_vfx_sprite_pixel`): the same corners, bent normals and flipbook frames, and a tangent along increasing `u`. It is opt-in for each material: no default material uses it. At `vfx.tier` Low the same material draws with its per-vertex pipeline; both are built with the material, so a tier change compiles nothing. Ribbons, beams and meshes are lit the same way (VFX-28, review): a ribbon's and a beam's tangent runs along it, the way `u` grows, and a mesh's comes from each triangle's uvs. Where a ribbon's lifetimes differ so much that `u` turns back within a segment, its relief is wrong there. Light from the lighting volume stays per vertex, since the volume varies no faster. Occluding smoke stays unlit on every tier. `pixel_lit_runs` counts the per-pixel runs, and `lit_runs` still counts every lit run. The CPU twin is `sprite::twin`'s `quad_tangent`, `pixel_normal` and `perturb_normal`; `tests/pixel_lit.rs` holds frames to it on lavapipe. Its cost on a GPU is not measured (VER-20).

**Done (smoke in the fog, ENV-18).** An emitter with a `FogMedium { density_per_m, albedo }` module (a render-stage module; `CompiledEmitter::medium`) adds its particles to the fog: `vfx.fog_media` (`fog_media.rs`), at `MaterialResolve` in views that publish the renderer's media target, runs one workgroup a particle slot of those emitters' runs (`VfxWorld::particle_runs`), each live particle adding a ball as wide as itself of extinction `density_per_m` × its alpha × `(1 − (d/r)²)²`, and that times the albedo, at the fog's sample point in every froxel its box reaches (at most `FOG_MEDIA_MAX_FROXELS`). It reads the particles last frame's steps left, so the smoke in the fog trails the sprite by up to a frame. `fog_media::twin` is the CPU copy; `tests/fog_media.rs` holds it to a stand-in publisher. The particle still draws as its renderer says.

**Done (collision with the scene off screen, VFX-20).** `CollideScene { bounce, friction, kill }` collides particles with a scene field: a top-down height field of 64 × 64 one-metre cells about the camera (`euc_vfx::collision::SceneField`), each the height of the highest surface a ray down its centre hits. The CPU fills it through `VfxCollisionQuery::raycast_batch` (`PhysicsCollision` adapts a physics `SceneQuery` snapshot: solids on the given layers, never sensors), at most `vfx.cpu_collision_queries` rays a frame, stale cells nearest the camera first and then every cell in turn; it is stored toroidally, so moving one cell re-casts one row. The prepare uploads it (R32Float) only while a query is set and a running effect collides with it; the simulation samples it at binding 10. A particle that crosses its cell's surface in a step lands on it (bounce and friction as `CollideDepth`, sharing its pair) or dies with `kill`; one that starts under the surface is left alone. The weather examples collide (rain and dust die, snow rests). Counters `scene_field_rays`, `scene_field_cells`; `Vfx::set_collision_query`, `Vfx::scene_field_height`. Collision against a global distance field (sideways, off screen) waits for lighting to publish one.

**Review (particles and the sea, VFX-29).** `VfxFeature` declares that its simulation reads the G-buffer's depth and normals at `Lighting`, so the renderer builds it after every feature that draws into them there. `CollideDepth` particles rest on the drawn sea (ENV-07) in whatever order the environment and VFX are added.

**Done (impact table limits and zero-scale marks, VFX-24, done).** An impact table over the index limit is refused at cook, and a hit whose energy curve gives 0 leaves no mark and counts no failure.

**Done (occluder validation and paint cap, VFX-22, done).** An occluder that is not finite, has a negative size or a non-unit rotation is refused on spawn and `set_occluder`; occluding paint has a cap the same on every tier (`vfx.occluding_particles`), over which only paint drops; at most 64 occluding effects run, so the composite loop is bounded, and a refused `Emitter` is logged and counted once; and a gone view's smoke buffer is freed.

**Done (one smoke cap, VFX-25, done).** Gameplay owns the cap: `MAX_OCCLUDERS` is `euc_math::MAX_LIVE_SIGHT_BLOCKERS` (64), every sight blocker goes through the server's refusal past it, and sight and drawing count the same 64, so no smoke blocks sight unseen. A client removes a smoke's `Occluding` emitter once its volume ends, which frees the occluding slot that frame. Per-tile binning beyond 64 is not built.

**Still to do.** More than 64 occluding effects at once: the composite's work bounded per screen tile rather than by how many may exist (VFX-25 item 3). Once cooked VFX lands, source loading and the graph compiler move behind an
`euc_vfx` `tools` feature (VFX-04's Review line; no cooked-VFX WP exists yet). Effects using registered modules at run time (the runtime lowers with the built-in registry only); changing a parameter re-lowers the whole effect at the step boundary, which allocates, so a cheaper in-place rewrite of the affected blocks; links between module outputs, per-effect attribute layouts, Slang kernels and compiling them at cook time behind a `tools` feature, the CPU simulation target, local-space emitters (particles that move with their owner), render-interpolated attachment poses and pose interpolation across a frame's sub-steps, the `vfx.*` impact table validation and lookup log, cooking impact tables in the asset pipeline (the cook calls `ImpactTable::cook` itself today), one drain on ECS persistent event readers in place of five (an interface request to ECS), a game-thread command queue in place of the handle's mutex if the renderer gets its own thread, a spawn path with no temporary allocations at all (admission still builds small capacity lists), attach and owner fields in the `vfx_*` list output, per-pixel lit particles and normal-mapped flipbooks (VFX-17), which lit mode weather uses by default (per vertex or the volume, VFX-27; to be measured on a real GPU), flipbook import with gutters, fog, motion and reactive mask on particles, volume renderers and mesh particles drawn from the geometry module's meshes, mesh particles that keep an orientation (a rest pose, continuous roll), opaque depth-writing debris and casings, compiling a particle (material, stage) pipeline on first use rather than for every Particle material, low-resolution translucency, HZB occlusion culling of emitters, `bench_spawn_storm` against GPU frame time (it needs a baseline and GPU timing), the `Decal` component and the rest of decals (above), VFX lights, off-screen collision through physics, a per-match smoke floor from the server (it waits for session settings), lit occluding smoke that lights the same on every tier (occluding paint is unlit today, with a warning once per effect), no CPU allocations per frame on the smoke path (the occluder and visible lists, the composite's buffer bytes and the paint run list are built every frame while occluding smoke is alive, against invariant 6), async compute, a page-use view, and the rest of the `vfx.*` surface (`vfx.stats` with GPU times, `vfx.compile`, golden compares). Splash and dust are game content.

**Gone views (REND-46, done).** The VFX feature's `forget_view` frees a gone view's gather and sort buffers and their bind groups, its queued draws, and its smoke and media buffers once the renderer has not drawn it for `VIEW_KEEP_FRAMES` (8) frames. Since REND-50 (done) smoke and media have no two-frame grace of their own, so a view drawn round-robin keeps them. Tests: `tests/particles.rs`, two views then one, three times, back to the one-view counts, and a view drawn every eighth frame makes nothing per cycle; `tests/smoke.rs` `a_dropped_view_frees_its_smoke_buffer` (kept through the grace, freed after it) and `a_view_drawn_every_eighth_frame_keeps_its_smoke_buffers`.

## Purpose and scope

`euc_vfx` is the visual-effects runtime: GPU particle simulation authored as emitter/module graphs
(Niagara-class), mesh/ribbon/beam particles, decals, volumetric explosions, smoke and fire, and the
**impact system** that turns a gameplay or physics event ("bullet hit wet concrete at this normal")
into the right effect, decal and sound cue within the same frame. It must sustain a 150-participant
session at peak (thousands of tracers and impacts per second) inside a sub-millisecond
CPU budget and keep cosmetic effects seeded so every client sees the same explosion shape.

`euc_vfx_canvas` is separate: CPU particles a 2D game spawns and steps on its own tick and pushes
to the canvas as pixel-snapped quads, simulated in metres and scaled to pixels when drawn. It is
not this GPU system, nor its CPU simulation target.

VFX is purely cosmetic: nothing in it affects simulation, hit registration or gameplay state.
Dedicated servers do not link `euc_vfx`; gameplay raises `SpawnVfx` only in client builds,
rebuilt from its replicated cosmetic events.

**In scope**

- `VfxSystem` assets: graphs of emitters and modules (spawn, initialise, update, render), compiled to GPU compute (default) or CPU (rare, for gameplay-readable or tiny systems).
- Particle renderers: sprites (soft, flipbook, motion-vector flipbooks), meshes, ribbons/trails, beams, lights (spawn light entities with budget), volumetric density injection.
- Decals: VFX is the engine's decal owner. Deferred/visibility-buffer projected decals (bullet holes, blood, tyre marks, scorch), decal pools with fade, mesh decals, and the choice of which marks persist. Persistent ground marks are stamped into [terrain-foliage](../world/terrain-foliage.md)'s virtual texture, which stores them.
- Volumetric explosions, smoke and fire: sprite-based with motion-vector flipbooks (v1); sparse grid fluid sim for hero effects (v2); pre-baked VDB-class volumes (v2).
- Weapon effects: muzzle flash, tracers (GPU ribbons batched), shell ejects, impact system with surface-type lookup (`ImpactTable`).
- Event-driven spawning (`SpawnVfx`) from gameplay (including its destruction and vehicle bridges), physics collisions and animation notifies.
- Weather particles: rain, snow, dust, leaves, driven by time-weather's wind and precipitation as environment publishes them (`wind_volume`, `WetnessParams`) and by environment occlusion.
- Scalability tiers, per-category budgets, significance management (cull/LOD by distance, screen size, importance).
- Networked cosmetic determinism: same seed and event → same visual on every client.
- Collision: GPU depth-buffer and global-SDF collision; CPU `SceneQuery` for the few particles that must collide off-screen (built as the scene field, VFX-20).

**Out of scope (owned elsewhere)**

- Gameplay effects of explosions (damage, impulses): [gameplay-framework](../gameplay/gameplay-framework.md), [destruction](../simulation/destruction.md), [physics](../simulation/physics.md).
- Debris rigid bodies: [destruction](../simulation/destruction.md) (we render dust and small particles only).
- Fog and media integration: [environment](environment.md) (we write density into its media volume).
- Lighting of particles: shading uses [lighting-gi](lighting-gi.md) froxel lights and radiance cache.
- Material and shader compilation: [materials-shaders](materials-shaders.md).
- Graph editing UI and the `GraphModel` adapter: graph-tools (studio) (L6; this crate has no editor edge).
- Sounds for impacts: [audio-engine](../audio/audio-engine.md) (impact table entries reference `SoundEvent`s that gameplay plays).

## What to build

1. **VFX graph model** (`euc_vfx_graph`): emitters with stages (Spawn, Init, Update, Render), modules as typed nodes, parameters (user, system, emitter, particle), data interfaces (curves, textures, skeletal mesh surface, spline, water, wind); graph-tools (studio) wraps it in its VFX adapter.
2. **Graph compiler**: emits Slang compute kernels per emitter stage (fused modules, dead-attribute stripping) through [materials-shaders](materials-shaders.md) `ShaderCompiler`; CPU fallback compiles to a Rust interpreter bytecode for tiny systems.
3. **Particle data layout**: SoA attribute buffers per emitter, pooled in a global GPU particle heap (bindless), with alive/dead lists and indirect dispatch args.
4. **GPU simulation runtime**: per-frame spawn → init → update → compaction → sort (where needed) → indirect render, all as render-graph compute passes on async compute.
5. **Spawn system**: `SpawnVfx` event queue → batched GPU spawn requests (one upload per frame), attachment to entities (bones and sockets through animation's socket followers), lifetime management, pooling of `VfxInstance` handles.
6. **Renderers**: sprite (camera-facing, velocity-aligned, soft particles, flipbook with motion-vector blending), mesh (instanced, GPU-driven), ribbon/trail (GPU ribbon builder), beam, light spawner (to `PointLight` with budget), volumetric density splat into environment's media target.
7. **Translucency sorting and OIT**: per-emitter bitonic sort when needed; weighted blended OIT for dense smoke; low-res (half/quarter) translucency with bilateral upsample for large smoke.
8. **Lighting of particles**: per-vertex or per-particle lighting from froxel lights + radiance cache; self-shadowing via opacity shadow maps for hero smoke (v2).
9. **Decals**: projected decal component and pooled impact decals (default pool 8k), visibility-buffer decal application through materials, atlas-based for impacts, fade and recycle, wetness-aware. Marks flagged persistent (tyre tracks, scorch on ground) also go to the renderer's VT stamp queue (`VirtualTextureSystem::stamp`), and terrain stores them.
10. **Impact system**: `ImpactTable` keyed by (impact kind, `PhysicsMaterial` surface type, optional size), returning VFX, decal and sound cue; one call per hit; batch API for shotguns/explosions.
11. **Weapon FX**: muzzle flash (first-person and third-person variants, light flash with budget), GPU tracer ribbons (thousands batched), shell ejects (GPU mesh particles with depth collision).
12. **Explosions, smoke, fire**: v1 flipbook-based; v2 sparse-grid fluid sim (FLIP/semi-Lagrangian, 64³–128³ active bricks) for hero events with budget; baked VDB volumes rendered via ray-marched density.
13. **Weather particles**: camera-volume rain/snow emitters with environment occlusion depth map, wind from environment's `wind_volume` (time-weather's `WindField` sampled around the camera), rates from `WetnessParams`, splash spawns on surfaces.
14. **Significance manager**: per-category budgets (particles, emitters, overdraw), distance/screen-size/importance scoring, LOD swaps and culling, frustum and HZB culling of emitter bounds.
15. **Deterministic cosmetic seeding**: every spawn carries a seed derived from (event id, server tick, entity); GPU RNG streams per particle from seed (PCG); same inputs give same visual on all clients.
16. **Collision**: depth-buffer collision (default), global SDF collision (from lighting's distance fields, off-screen), CPU `SceneQuery` for flagged emitters (≤ 256 queries per frame).
17. **Scalability tiers** and competitive profile (reduced smoke opacity cap and screen-filling effects limit for readability).
18. **Debug views**: particle count/overdraw heatmap, emitter bounds, budget panel, impact lookups log.
19. **Agent surface**: spawn effects, list active systems, budgets, impact table validation, captures.

## How it works

### Data flow

```mermaid
flowchart LR
    GP[Gameplay / physics / destruction / animation] -->|SpawnVfx events| Q[Spawn queue<br/>ECS Tick and Frame]
    GP -->|ImpactEvent: kind, surface, pos, normal| IT[ImpactTable lookup]
    IT --> Q
    IT -->|decal request| DEC[Decal pool]
    Q --> SIG[Significance manager<br/>budgets, LOD, culling]
    SIG --> UP[Batched GPU spawn upload]
    UP --> SIM[GPU sim per emitter<br/>spawn, init, update, compact]
    SIM --> SORT[Sort / bin]
    SORT --> R[Renderers: sprite, mesh, ribbon, beam]
    SIM --> DENS[Density splat] --> ENV[environment media]
    SIM --> LGT[Light spawner] --> LGI[lighting-gi]
    LGI -->|froxel lights, radiance cache| R
    R --> TR[Translucency composite<br/>full or low res]
    DEC --> MAT[Decal application in materials]
```

### Execution model

- **Authoring → cook**: a `VfxSystem` graph is compiled at cook time into per-emitter kernels and a
  runtime descriptor (attribute layout, parameter blocks, renderer bindings). Hot reload recompiles
  only changed emitters (< 1 s target, README §2.5).
- **Per frame**:
  1. `Frame` schedule system drains `SpawnVfx` and impact events, resolves attachments (attached
     entities' `WorldTransform`), and scores significance.
  2. Spawn requests are packed into one upload buffer (`FrameAllocator`), ≤ 64 B per request.
  3. Render graph: one compute pass per emitter type, batched across instances (an emitter type
     with 500 instances is one dispatch with instance-indexed parameter blocks).
  4. Dead-particle compaction via prefix sum; indirect args written for renderers.
  5. Renderers draw via indirect calls; translucency composites after opaque lighting and before
     post (low-res pass for large smoke).
- **Tick vs frame**: VFX runs on the variable-rate `Frame` schedule using render interpolated
  transforms; events from `Tick` carry the tick index for seeding but spawn on the next frame.

### Particle memory

Global GPU particle heap (default 256 MB High): fixed-size pages of 4,096 particles; each emitter
instance gets pages on demand from a free list, returns them on death. Attributes are SoA per page
(position f32×3 camera-relative, velocity, age, lifetime, size, colour, custom). Camera-relative
positions are rebased on world-partition's `OriginShift` by a single compute pass over live pages.

### Impact system

```text
ImpactEvent { kind: Bullet9mm, surface: PhysicsMaterial id -> SurfaceType::ConcreteWet, pos, normal, energy }
  -> ImpactTable[(Bullet9mm, ConcreteWet)] or fallback chain (Bullet* , Concrete*) -> default
  -> { vfx: VfxSystem, decal: DecalSet (random pick by seed), sound: SoundEvent id, scale by energy }
```

Lookup is a flat hash table built at cook time with explicit fallbacks, O(1) per hit. Batched
lookups for shotguns (8–12 pellets) and explosions (fragment rays) share one spawn request with
sub-instances. The sound cue is returned to the caller (gameplay plays it through audio) so VFX
does not depend on the mixer.

### Significance and budgets

Score = importance × screen coverage × proximity × (1 + recently-seen bonus). Each category
(`Weapons`, `Impacts`, `Explosions`, `Ambient`, `Weather`, `Cinematic`) has caps on live
particles, emitters and estimated overdraw. Over budget: lowest-score instances first drop to LOD1
(spawn rate × 0.5, simpler renderer), then are culled. Weapons fired by or at the local player
and gameplay-critical effects are marked `Critical` and never culled, only LODed. Smoke that
blocks sight is `Occluding` (below): it is never culled, never LODed, never sleeps, ignores the
tier, and is charged to the occluding counts in `VfxBudgets`, not its category's.

### Smoke grenades and competitive fairness

Smoke that blocks sight lines is gameplay-relevant. Rule: the **gameplay** volume (for server
line-of-sight and AI perception) is a simple analytic shape owned by gameplay; the VFX is a
cosmetic rendering of it whose density is clamped so it is never more opaque than the gameplay
volume and never less opaque at its core (`opacity_floor`). Tiers cannot remove it. This prevents
"low settings see through smoke" exploits. The rules (VFX-11):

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

### Determinism

Cosmetic determinism means: given the same `SpawnVfx` (seed, params) and frame-rate-independent
simulation (fixed internal sub-step of 1/60 s for emitters marked `deterministic`), every client
produces visually identical results within float tolerance. Non-deterministic emitters (ambient)
skip sub-stepping for cost. Seeds come from replicated event IDs, so no extra bandwidth.

### Threading

CPU work is in `Frame` systems running as kernel jobs: event drain and significance (parallel per
category), upload packing. Budget ≤ 0.5 ms CPU at session peak. All simulation is GPU.

## Public API sketch

```rust
// ---------- Assets ----------
/// Cooked VFX system: emitters + compiled kernels + renderer bindings.
#[derive(Asset, Reflect)]
pub struct VfxSystem {
    pub emitters: Vec<EmitterDesc>,
    pub bounds: VfxBounds,                  // Fixed(Aabb) or Dynamic (GPU-computed, 1-frame late)
    pub category: VfxCategory,
    pub determinism: VfxDeterminism,        // Cosmetic (seeded, sub-stepped) or Free
    pub lods: SmallVec<[VfxLod; 3]>,
    pub user_params: Vec<ParamDesc>,
}

pub enum VfxCategory { Weapons, Impacts, Explosions, Ambient, Weather, Cinematic, Ui }
pub enum VfxDeterminism { Cosmetic, Free }

pub struct EmitterDesc {
    pub name: SmolStr,
    pub sim_target: SimTarget,              // Gpu, Cpu
    pub max_particles: u32,
    pub attributes: AttributeLayout,
    pub kernels: EmitterKernels,            // compiled spawn/init/update shader handles
    pub renderers: SmallVec<[RendererDesc; 2]>,
}

// ---------- Module trait (graph nodes) ----------
/// A VFX graph node. Implementations emit shader code (GPU) and/or bytecode (CPU) for one stage.
pub trait VfxModule: Send + Sync + 'static {
    fn desc(&self) -> ModuleDesc;           // name, stage(s), inputs, outputs, read/write attributes
    fn emit_gpu(&self, ctx: &mut GpuEmitContext) -> Result<(), VfxCompileError>;
    fn emit_cpu(&self, _ctx: &mut CpuEmitContext) -> Result<(), VfxCompileError> {
        Err(VfxCompileError::CpuUnsupported(self.desc().name))
    }
}

pub struct ModuleRegistry { /* name -> Box<dyn VfxModule> */ }
impl ModuleRegistry { pub fn register(&mut self, module: Box<dyn VfxModule>); }

// ---------- Runtime ----------
/// Live effect attached to the world. Handle is cheap to copy; stale handles are ignored.
#[derive(Component, Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Emitter { handle: VfxInstanceId }

/// Request to spawn an effect. Sent by gameplay (including its destruction and vehicle bridges), client builds only.
#[derive(Event, Clone)]
pub struct SpawnVfx {
    pub system: AssetRef<VfxSystem>,
    pub at: VfxAttach,                      // World { position: WorldPos, rotation: Quat } | Entity { entity, offset: Transform }
    pub seed: VfxSeed,
    pub params: VfxParams,                  // up to MAX_SPAWN_PARAMS (ParamId, VfxParamValue), inline
    pub importance: VfxImportance,          // Normal, LocalPlayer, Critical
    pub owner: Option<Entity>,              // auto-stop when owner despawns
    pub tick: u64,
}

#[derive(Clone, Copy)]
pub struct VfxSeed(pub u64);
impl VfxSeed {
    /// Derive from replicated identifiers so all clients agree without extra bandwidth.
    pub fn from_event(event_id: u64, tick: u64, entity: Entity) -> VfxSeed;
}

#[derive(Resource)]
pub struct VfxWorld { /* instance pool, page heap, queues */ }

impl VfxWorld {
    pub fn stop(&mut self, id: VfxInstanceId, mode: StopMode); // Immediate, StopSpawning
    pub fn set_param(&mut self, id: VfxInstanceId, param: ParamId, value: VfxParamValue) -> Result<(), VfxError>;
    pub fn stats(&self) -> VfxStats;
    pub fn budgets(&self) -> &VfxBudgets;
}

// ---------- Impacts ----------
#[derive(Event, Clone, Copy)]
pub struct ImpactEvent {
    pub kind: ImpactKind,                   // id from ImpactTable asset
    pub surface: SurfaceType,               // from PhysicsMaterial
    pub pos: WorldPos,
    pub normal: Vec3,
    pub energy_j: f32,
    pub seed: VfxSeed,
    pub instigator: Option<Entity>,
}

/// Cooked lookup: (impact kind, surface) -> effect, decal and sound cue, with fallbacks.
#[derive(Asset, Reflect)]
pub struct ImpactTable { /* flat hash map + fallback chains */ }

pub struct ImpactResult<'a> {
    pub vfx: Option<&'a AssetRef<VfxSystem>>,
    pub decal: Option<&'a DecalSet>,
    pub sound: Option<SoundEventId>,        // returned to caller; VFX does not play audio
    pub scale: f32,
}

impl ImpactTable {
    pub fn lookup(&self, kind: ImpactKind, surface: SurfaceType, energy_j: f32) -> ImpactResult<'_>;
    pub fn lookup_batch(&self, hits: &[ImpactEvent], out: &mut Vec<ImpactResult<'_>>);
    pub fn validate(&self, surfaces: &[SurfaceType], kinds: &[ImpactKind]) -> Vec<ImpactTableIssue>;
}

// ---------- Decals ----------
#[derive(Component, Reflect, Clone)]
pub struct Decal { pub material: AssetRef<MaterialInstance>, pub size_m: Vec3, pub fade_start_s: Option<f32>, pub sort: i8, pub channels: DecalChannels }

#[derive(Resource)]
pub struct DecalPool { /* ring buffers per category */ }
impl DecalPool {
    pub fn spawn(&mut self, set: &DecalSet, pos: WorldPos, normal: Vec3, seed: VfxSeed, attach: Option<Entity>);
}

// ---------- Collision ----------
/// Off-screen particle collision for flagged emitters. Implemented by an adapter over physics `SceneQuery`.
pub trait VfxCollisionQuery: Send + Sync {
    fn raycast_batch(&self, rays: &[RayQuery], out: &mut [Option<RayHit>]);
}

// ---------- Plugin ----------
pub struct VfxPlugin { pub heap_mb: u32, pub decal_pool: u32 }
impl EnginePlugin for VfxPlugin { /* events, components, cvars, RenderFeature, agent surface */ }

#[derive(thiserror::Error, Debug)]
pub enum VfxCompileError {
    #[error("module {0} has no CPU implementation")]
    CpuUnsupported(SmolStr),
    #[error("attribute {attr} read before written in emitter {emitter}")]
    UninitialisedAttribute { emitter: SmolStr, attr: SmolStr },
    #[error("shader compile failed: {0}")]
    Shader(String),
}
```

`SurfaceType` comes from [physics](../simulation/physics.md) `PhysicsMaterial`; `SoundEventId`
from [audio-engine](../audio/audio-engine.md)'s server-safe `euc_audio_types` (no mixer dependency).

## Data formats and schemas

- **VFX graph source** (`.mvfx`, RON): emitters, nodes, links, parameter defaults; diff-friendly for agents and merges.
- **Cooked VFX** (binary): attribute layouts, compiled shader IDs per backend, renderer bindings, LOD descriptors; versioned via `euc_reflect` migrations.
- **Flipbooks**: atlases (a row-major grid of frames in one 2D texture, BC7 sRGB) and optional motion-vector atlases (a linear texture, rg = displacement to the next frame), cooked by the asset pipeline. Authoring rules:
  - an atlas's width is divisible by `columns` and its height by `rows`;
  - frames are powers of two of at least 16 px, so the cook's 2×2 box mips and 4×4 BC7 blocks never straddle frames down to the 4 px level;
  - each frame keeps a border of at least 2 px at mip 0 that is transparent or edge-extruded, since VFX insets no UVs;
  - the colour atlas cooks as `TextureUsage::Color` (BC7 sRGB) and a motion atlas as `TextureUsage::Linear`, with the same grid.
- **Volumes**: VDB-class sparse volumes imported (OpenVDB via converter) to cooked sparse bricks (8³ R8/R16F).
- **ImpactTable** (RON source → cooked hash): `{entries: [{kind, surface, vfx, decals, sound, energy_curve}], fallbacks: {surface: parent}}`.
- **Network**: none owned. Cosmetic events ride on gameplay's replicated events (`SpawnVfx` is reconstructed client-side from them); VFX needs only the event id and tick for seeding.
- **CVars** (prefix `vfx.`): `vfx.tier`, `vfx.heap_mb` (256), `vfx.decal_pool` (8192), `vfx.max_lights` (64), `vfx.lowres_translucency` (bool), `vfx.cpu_collision_queries` (256), `vfx.competitive_smoke_floor` (1.0), `vfx.budget.<category>.particles`.

## Integration points

| Module | VFX consumes | VFX provides |
|---|---|---|
| [renderer](renderer.md) | `RenderGraph`, `PassBuilder`, `RenderFeature`, `View`, `GpuScene`, `FrameContext`, `VirtualTextureSystem::stamp`, forward-lighting contract (`ForwardLightReads`, group 2 via materials) | VFX render feature; reactive mask writes for post; `VtStamp`s for persistent marks |
| [materials-shaders](materials-shaders.md) | `ShaderCompiler`, `Material`, `MaterialInstance`, `MaterialDomain` (particle, decal, volume) | Particle material domain requirements; decal channel layout |
| [geometry](geometry.md) | Instanced cluster rendering for mesh particles | — |
| [physics](../simulation/physics.md) | `SceneQuery` (via `VfxCollisionQuery` adapter), `PhysicsMaterial` surface types, `CollisionEvent` (spawn hooks) | — |
| [lighting-gi](lighting-gi.md) | Froxel light lists, `RadianceCache` bindings, mesh distance fields for SDF collision | Spawned `PointLight`s (budgeted) |
| [environment](environment.md) | `WaterQuery`, rain occlusion depth map, `media_density_target`, `wind_volume`, `WetnessParams` (rain and snow rates) | Smoke/fire density splats; `WaterInteraction` events for splashes |
| [time-weather](../world/time-weather.md) | No crate edge: wind and rain/snow rates arrive as data through environment (`wind_volume`, `WetnessParams`) | — |
| [gameplay-framework](../gameplay/gameplay-framework.md) | `SpawnVfx` and `ImpactEvent` sent from `GameplaySet::Output` in client builds (smoke volume shape as a spawn parameter); no gameplay types | `SpawnVfx`, `ImpactEvent`, `ImpactTable` lookups returning sound cues |
| [destruction](../simulation/destruction.md), [vehicles](../simulation/vehicles.md) | No crate edge: a client-side gameplay bridge turns `DestructionEvent` and `VehicleTelemetry` into `SpawnVfx` | — |
| [animation](../simulation/animation.md) | No crate edge: bones and sockets as socket-follower entities' `WorldTransform`; notifies arrive as `SpawnVfx` from gameplay's client-side bridge | — |
| [world-partition](../world/world-partition.md) | `OriginShift` | — |
| [terrain-foliage](../world/terrain-foliage.md) | — (no crate edge) | Persistent mark stamps through the renderer's VT stamp queue; terrain stores them |
| [post-upscaling](post-upscaling.md) | — | Reactive mask contribution, heavy-frame hints for DRS |
| [audio-engine](../audio/audio-engine.md) | `SoundEventId` type only | Sound cue IDs in `ImpactResult` (caller plays them) |
| graph-tools (studio) | — | `VfxSystem`, `Emitter`, `VfxModule` and the `euc_vfx_graph` model for its VFX adapter |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `vfx.*` commands |

**Interface requests**

- To [physics](../simulation/physics.md): `PhysicsMaterial` must expose a stable `SurfaceType` id (u16) usable as a lookup key by VFX and audio.
- To [environment](environment.md) (same batch, agreed): `media_density_target` render-graph resource that VFX writes before fog injection (already in `EnvironmentOutputs`).
- To [renderer](renderer.md): a translucency stage with optional low-resolution target and bilateral upsample, plus a reactive-mask target. The VT stamp queue for persistent marks is answered (`VirtualTextureSystem::stamp`).
- To [gameplay-framework](../gameplay/gameplay-framework.md): replicated cosmetic events must carry a stable `event_id: u64` for `VfxSeed::from_event`.

## Performance budgets

Console-baseline reference. VFX GPU share: ≤ 1.5 ms single-player typical, ≤ 2.5 ms during a
large explosion (DRS absorbs spikes), ≤ 1.0 ms competitive.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| CPU per frame, session peak (40 players firing in view) | ≤ 0.35 ms | 0.5 ms | `euc.vfx.*` spans, `bench_150_firefight` |
| GPU sim + render, typical city | ≤ 1.0 ms | 1.5 ms | per-pass timers, `bench_city_day` |
| GPU, large explosion + smoke at 30 m | ≤ 2.0 ms | 2.5 ms | `bench_explosion_hero` |
| GPU, competitive firefight | ≤ 0.8 ms | 1.0 ms | `bench_150_firefight` |
| Live GPU particles (High) | 2M | 4M | `vfx.particles` metric |
| Spawn requests per frame | 4,000 | 8,000 | `bench_spawn_storm` |
| Tracers per frame (batched ribbons) | 2,000 | 4,000 | `bench_tracers` |
| Impact lookup (CPU) | ≤ 40 ns | 100 ns | `bench_impact_lookup` |
| Event → first visible frame latency | same frame for `Frame`-schedule events; next frame for `Tick` events | +1 frame | `test_spawn_latency` |
| Decals live (pool) | 8,192 | 16,384 | metric |
| Graph hot reload (single emitter) | ≤ 0.5 s | 1 s | editor test |
| GPU particle heap (High) | 256 MB | 384 MB | RHI memory tags |

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `bevy_hanabi` | latest (verify at implementation time; MIT/Apache) | 1 (study + prototype) | P2 prototype of GPU particle graph concepts: modules, spawners, GPU sim in WGSL | Bevy-coupled; no impact system, no significance, no deterministic seeding, limited renderers | Use as design reference and for a P2 spike only; implement `euc_vfx` in-house from v1 behind our API. Why: tight coupling to our render graph, budgets and netcode seeding |
| OpenVDB / NanoVDB (MPL-2.0 / Apache-2.0) via converter | latest | 1 (tools only) | Importing baked volumetric explosions from DCC tools | C++; not for runtime | Convert to our sparse brick format at cook time |
| EmberGen / Houdini exports (tools, commercial) | — | Content source | Flipbooks and volumes authoring | Licensed tools | Import paths only |
| `rand_pcg` (via `euc_math` `Rng`) | latest | 0 | CPU seeding | — | Through `euc_math` |
| Published techniques | — | 2 | Motion-vector flipbooks, weighted blended OIT (McGuire & Bavoil 2013), GPU ribbons, sparse-grid smoke (Wrenninge / "Fluid simulation for VFX") | — | In-house |

No open-source runtime covers Niagara-class GPU graphs plus an impact system at our scale; the
runtime is in-house from v1. Third-party code is limited to importing volumes.

## Everything needed to be fully operational

- **Graph compiler** integrated with the materials shader toolchain, with stable kernel caching
  in the derived-data cache and PSO pre-compilation (no runtime hitches on first spawn).
- **Standard module library** (≥ 60 modules): spawn rate/burst, shape locations (sphere, box,
  mesh surface, skeletal surface, spline), forces (gravity, drag, curl noise, wind, vortex, point
  attractors), collision (depth, SDF, CPU), colour/size/rotation over life, flipbook, sub-UV,
  lights, events (on death/collision spawn child), kill volumes.
- **Starter content**: weapon pack (muzzle flashes for 10 weapon classes, tracers, shell ejects),
  impact pack covering all `SurfaceType`s × 8 impact kinds, explosions (grenade, vehicle, RPG),
  smoke grenade, fire, blood, rain, snow, dust, leaves, water splashes, tyre smoke.
- **Editor**: VFX graph editor via graph-tools (studio), emitter preview
  viewport with timeline scrub and seed control, budget overlay, impact table editor
  (matrix of kinds × surfaces with missing-entry highlighting), decal placement tool.
- **Test scenes**: `bench_150_firefight` (bot-driven), `bench_explosion_hero`, `bench_tracers`,
  impact wall (every surface), weather volume.
- **Docs**: VFX artist guide, module reference (auto-generated from `ModuleDesc`), `AGENT.md`.

### Definition of done (v1, P2)

- [ ] Graph model and compiler; GPU sim runtime with sprite, mesh and ribbon renderers.
- [ ] `SpawnVfx` events, attachments, pooling; decals with pool.
- [ ] Significance manager with category budgets.
- [ ] Particle lighting from froxel lights; depth collision.
- [ ] Standard module library (≥ 30 modules for v1) and starter content for the P2 course.
- [ ] Agent surface and perf gates; hard limits met on the P2 level.

P3 adds: `ImpactTable`, weapon FX, cosmetic determinism, competitive smoke rules, SDF and CPU
collision, low-res translucency, OIT, ≥ 60 modules. P4 adds: weather particles (dust, spray).
v2 (P5) adds: hero explosions, fire and smoke (sparse-grid sim, VDB volumes, opacity shadow maps). v3 (P7): all target budgets at flagship scale, neural
flipbook compression, and harness-made effect sources imported through [asset-pipeline](../assets/asset-pipeline.md) (README D13: the engine runs no model).

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Graph compiler (attribute liveness, module fusion), page allocator, impact fallback chains, seed derivation | 100% of module types compile; zero leaked pages after 1M spawn/despawn cycles |
| Property | Random graphs from the module library compile and run without NaN/Inf attributes over 10 s | 1k random graphs per CI run, zero NaN/Inf |
| Determinism | Same `SpawnVfx` with same seed on two clients (different frame rates 60/144) for `Cosmetic` emitters | Per-particle position diff ≤ 1 mm after 5 s; image FLIP ≤ 0.02 |
| Golden (image) | Starter content at fixed seeds and times | FLIP mean ≤ 0.02 vs approved |
| Impact coverage | `ImpactTable::validate` for all `SurfaceType` × `ImpactKind` | Zero missing entries without explicit fallback |
| Fairness | Smoke grenade core opacity across all tiers and competitive profile | Opacity at core ≥ `opacity_floor` on every tier; bot LOS through smoke matches gameplay volume |
| Budget | `bench_spawn_storm` beyond budget | No frame over GPU hard limit; `Critical` effects never culled |
| Latency | Weapon fire → muzzle flash visible | Same frame as the fire event on the local client |
| Perf | Benchmarks in Performance budgets | Hard limits block merge; > 5% regression blocks unless approved |
| Soak | 1-hour 150-participant bot session | Particle heap and decal pool stable (no growth after warm-up); zero hitches from shader compiles |
| Fuzz | `.mvfx` and cooked VFX deserialisers, graph compiler with random node inputs | 1 CPU-hour nightly, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **Graph model** (`euc_vfx_graph`): emitters, stages, modules, parameters, RON format. Gate: round-trip tests.
2. **Compiler v1**: modules emit Slang snippets, fusion per stage, attribute layout. Gate: compile tests for each module.
3. **GPU runtime**: page heap, spawn upload, sim dispatch, compaction, indirect args. Gate: page leak test, perf.
4. **Sprite renderer + particle lighting**, then **mesh**, **ribbon**, **beam** renderers (separate tasks). Gate: goldens.
5. **Spawn system and attachments**, `Emitter` component, pooling. Gate: latency test.
6. **Significance manager and budgets**. Gate: spawn storm test.
7. **Decals and decal pool**. Gate: goldens, pool stability.
8. **Module library expansion** (batches of ~10 modules per task with goldens per module).
9. **ImpactTable** (asset, cook, lookup, validate) and **weapon FX**. Gate: coverage and latency tests.
10. **Cosmetic determinism** (seeding, sub-stepping). Gate: determinism test.
11. **Competitive smoke rules** with gameplay owner. Gate: fairness test; human review.
12. **Weather particles**, **SDF/CPU collision**, **low-res translucency + OIT**.
13. **Hero smoke sim and VDB volumes** (v2).

### Context to give agents

- This doc, renderer render-graph and translucency API, materials compiler API, physics
  `SceneQuery`/`PhysicsMaterial`, lighting froxel bindings, standard module list, starter goldens.

### Invariants to put in every prompt

1. VFX never affects simulation or gameplay state; servers do not link it.
2. All spawns go through `SpawnVfx`/`ImpactEvent`; no ad-hoc GPU dispatches from gameplay.
3. Cosmetic seeds derive only from replicated ids and ticks; no wall-clock or thread-order randomness.
4. Budgets are enforced by the significance manager; `Critical` effects are LODed, never culled.
5. Gameplay-relevant visuals (smoke) are never less opaque than the gameplay volume on any tier.
6. No per-frame CPU allocation; spawn uploads use frame allocators.
7. No shader compilation at runtime in shipping builds; all kernels are cooked.

### Known traps for agents

- Spawning one GPU dispatch per effect instance (kills performance at 500 instances); batch by emitter type.
- Reading particle data back to the CPU for gameplay (latency and stalls); forbidden.
- Using frame-rate-dependent integration in `Cosmetic` emitters.
- Missing impact table entries for new surface types; the validator gate catches it.
- Letting low settings reduce smoke opacity (fairness exploit).

### Human review required

- Competitive smoke/readability rules, budgets, determinism rules, and compiler changes that touch
  shared shader code.

## Agent surface

Namespace `vfx.`. Reads need `world.read`, `vfx.compile` and `vfx.validate_impacts` need
`asset.read`, `vfx.capture` and `vfx.golden_compare` need `capture`, and `vfx.spawn` and
`vfx.stop` need `world.write`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `vfx.spawn` | `{system: asset_ref, at, seed?, params?}` | `{instance_id}` | Spawns effect (session) |
| `vfx.stop` | `{instance_id, mode}` | `{ok}` | Stops effect |
| `vfx.list_active` | `{bounds?, category?}` | `[{instance_id, system, particles, lod, score}]` | None |
| `vfx.stats` | `{frames}` | `{particles, emitters, gpu_ms, cpu_ms, culled_by_category}` | None |
| `vfx.impact_lookup` | `{kind, surface, energy}` | `ImpactResult` json | None |
| `vfx.validate_impacts` | — | `{issues: [..]}` | None |
| `vfx.compile` | `{graph: .mvfx json}` | `{ok, errors: [..], kernel_stats}` | None (dry-run compile) |
| `vfx.capture` | `{system, seed, times_s: [..]}` | `{images}` | Renders isolated preview frames |
| `vfx.golden_compare` | `{system, seed}` | `{flip_mean, diff_image}` | None |

Invariants exposed (`vfx.invariants`): the seven invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P4 | Graph model/compiler, GPU runtime, sprite/mesh/ribbon/beam, spawns, decals, significance, depth collision; P3 `ImpactTable`, weapon FX, determinism, competitive rules, SDF/CPU collision, OIT, low-res translucency; P4 weather particles | P5 needs hero explosions, fire and smoke |
| v2 | P5–P6 | Hero explosions, fire and smoke: sparse-grid smoke sim, VDB volumes, opacity shadow maps | 150-participant sessions exceed CPU/GPU hard limits, or flagship needs city-scale fires/storms |
| v3 | P7 | Work-graph-driven spawning (when RHI supports it), GPU-side significance, neural flipbook compression, persistent large fires interacting with wind and weather, AI-assisted effect authoring | — |

## Risks and open questions

- **Compile hitches on first spawn.** Mitigation: all kernels cooked; PSO cache prewarm list per level from telemetry.
- **Overdraw from large smoke at 4K.** Mitigation: low-res translucency, OIT, overdraw budget per category.
- **Cosmetic desync** (players see different smoke shapes). Mitigation: seeded deterministic emitters for gameplay-adjacent effects; gameplay volume is authoritative anyway.
- **Agent-generated graphs blowing budgets.** Mitigation: compiler reports estimated cost; graphs over category budget fail cook.
- **Open question**: should hero fluid smoke run on async compute with a fixed budget or be pre-baked only? Lean: pre-baked VDB default, live sim only in cinematics and single-player hero moments.
- **Proposed**: none.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| VFX-D1 | GPU simulation by default, CPU only for tiny systems | Millions of particles at low CPU cost | CPU particles (cost scales with count) |
| VFX-D2 | Graphs compiled to fused kernels at cook time | No runtime compilation; fewer dispatches | Runtime interpretation on GPU (slow) |
| VFX-D3 | Batch dispatch per emitter type across instances | 500 impacts = one dispatch | Per-instance dispatch |
| VFX-D4 | `ImpactTable` returns sound cues instead of playing audio | Keeps VFX free of the mixer (`euc_audio_types` only); gameplay controls playback | VFX calling audio directly |
| VFX-D5 | Cosmetic determinism via seeds from replicated event ids | Same visuals on all clients with zero extra bandwidth | Replicating particle state (bandwidth); unseeded randomness |
| VFX-D6 | Gameplay owns smoke occlusion volumes; VFX renders a clamped cosmetic | Fairness across tiers; server LOS stays simple | Rendering-only smoke (exploitable) |
| VFX-D7 | In-house runtime from v1, `bevy_hanabi` as reference only | Tight integration with render graph, budgets, netcode | Wrapping a third-party runtime (coupling, missing features) |
