# Eucalyptus progress

| | |
|---|---|
| Snapshot | 2026-10-20, `main` after the phase-3 merges (this file and `HANDOFF.md` are the handoff snapshot; Pokered plays from the title to Brock) |
| Sources | Each module spec's **Implementation status** and **Evolution path** in `docs/game-engine/modules/`, the roadmap in `docs/game-engine/roadmap/`, `engine/README.md`, and the code in `engine/crates/` |
| Current work | Phase 3: networking foundations, navigation v1, telemetry v1 and the client-side phase-3 rows are merged. Next are replication, prediction and lag compensation, anti-cheat, online services, behaviour v1, and the rest of navigation v1. The Pokered demo is playable to Brock. |

## Where the project stands

- **The engine is the Eucalyptus Engine;** its crates use the `euc_` prefix (they were `mer_`, from the Meridian codename).
- **Phases 1 and 2 have no game any more.** *Two-Up* and *Sky Pool Drop* were removed in October 2026. Their phases still set module levels, and every module due by P2 is built to its P2 row except the debts listed in the module table; phase gates that needed those games (shipping them, their goldens and budgets) no longer apply.
- **The game in the repo is *Pokered*,** a reimplementation of the pret/pokered disassembly that reads a data pack each player makes from their own clone (never committed). It plays from the title screen through the story to Brock and the Boulder Badge, with data-driven map scripts and flags, trainer sight and approach, Pokémon Centers, Marts, PC storage, field items, options, naming, a trainer card, every move effect, evolution, the party, the Pokédex, chip music and sound, a voxel 3D view and a widescreen 2D view.
- **Building it added engine modules and features:** a tilemap module (`euc_tilemap`), a voxel module (`euc_voxel`), the renderer's pixel canvas with an over-the-world overlay mode, 2D and 2D-plus-3D game clients, grid movement, dialogue text boxes, a menu cursor, and a sound-chip synthesiser and sequencer in `euc_audio`.
- **Phase 3 is partly built:** the transport, math, input, kernel and diagnostics foundations, navigation v1 (partial), telemetry v1, the mission HUD, session-locked settings, the competitive audio cue bar and the competitive post-processing profile are merged. Replication, prediction and lag compensation, anti-cheat, online services, behaviour v1, character rendering v1 and parts of navigation v1 are not built; see the phase 3 status below.
- **The local CI passes on Windows** (format, clippy, every test, the layer and settings checks).

## Phase 3 status (handoff)

| Area | State | What is left |
|---|---|---|
| Transport (`euc_transport`) | **v1 done:** connect-token handshake, ChaCha20-Poly1305, unreliable, unreliable-sequenced and reliable-ordered channels, fragmentation to 256 KB, RTT/jitter/loss, delay-based congestion control, UDP and loopback IO, a network conditioner, kernel plugin, fuzz-style garbage-packet tests | Nothing above it: replication, prediction, anti-cheat and services are separate |
| Phase 3 foundations | **done:** math quantisers, bit packing, determinism helpers, fixed point and an unbiased SplitMix RNG; timestamped `InputFrame` with a bit-packed codec, redundant packs and recordings; kernel net phases, `TickTime` and latency priorities; diagnostics net metrics registry | Aim assist and server batch decode (input); rollback snapshots, `EntityGuid` and parallel waves (ECS); rewind buffers, `step_subset` and batched queries (physics) |
| Navigation | **v1 partial:** `euc_nav_build` offline bake, tiled navmesh runtime, `.mnav` save/load, sliced `PathRequests`, ORCA crowd and debug draw, with bake and runtime tests. The spec's implementation status is stale (the code is ahead of it) | Watershed/contour regions (polygons are merged rectangles now), detail mesh, BV-tree, tile stitching, off-mesh links, raycasts, dynamic obstacles, area costs/filters, lane graph, flight; no `nav.*` setting is live |
| Behaviour | **not started:** `euc_behavior` has only the crowd score | Brain runtime, behaviour trees, blackboard, perception, cover, squads, bots, arena demo. The `euc_behavior -> euc_nav` PEERS edge was removed and returns when brains request paths |
| Telemetry (`euc_telemetry`) | **v1 done:** event registry with schemas and a personal-data lint, consent, batching sink with ring and spool, plain-HTTP upload to a local ingest, crash reports and symbolication, crash-free sessions, signed remote config with rollout and kill switch | A real TLS transport, zstd batches, platform minidumps |
| Client phase-3 rows | **done:** mission HUD set, session-locked settings, cm/360 and DPI, roaming profile, `settings.applied`, competitive audio cue bar (HRTF, occlusion, distance bands, duck cap, latency marker), competitive post profile, flash limiter and colour-vision filters | Character rendering v1 (LOD chain, culling, skin/eye/teeth shading, blendshapes) was not built |
| Replication | **not started** | Registry, baselines and deltas, RPCs, relevancy, ownership (`docs/game-engine/modules/networking/replication.md`) |
| Prediction and lag compensation | **not started** | Prediction, reconcile, interpolation, hitscan rewind (`.../prediction-lag-compensation.md`) |
| Anti-cheat | **not started** | Server validation (`.../anti-cheat.md`) |
| Online services | **not started** | Servers, private sessions, accounts (`.../online-services.md`) |
| Studio multi-client Play | **not started** | Depends on replication; Play already passes data paths and launch arguments |
| Verification and packaging | **partial:** transport tests; no net soak; no server images | Net soak, bots, 150-player soak, server images |

The summary table below records the phase 1–2 audit. For the phase 3 areas above, use this section; it supersedes that table's status column for those rows.

## Master matrix: what each module gets, phase by phase

Each cell is the level due in that phase (**S** stub, **v1**, **v2**, **v3**, **↑** hardened at the same level, — not needed) and the specific features it brings, from the roadmap (§4), the phase plans and each spec's Evolution path. **Built** says where the module stands today; ✅ marks a phase whose row is met, 🔨 one being built now.

| Module | Built | P3 | P4 | P5 | P6 | P7 |
|---|---|---|---|---|---|---|
| **Core** | | | | | | |
| Runtime kernel | v1: job pool, tick clock, plugins, frame loop, Play protocol, game client (3D, 2D, 2D over 3D) | ✅ ↑ net receive/send phases, `TickTime`, latency priorities | v2: work-stealing deques, pipelined frames, late input sampling, server tick loop | ↑ | ↑ | v3: console topologies, job-graph caching, critical-path reports |
| Memory | v1 (partial): arena, pools, frame arena, tagged budgets | ↑ | v2: per-subsystem budgets, VM bump allocator, per-cell arenas | ↑ console page providers | ↑ | v3: predictive pressure, per-crate budgets in CI |
| Math | v1: vectors, quaternions, transforms, AABBs, `f64` world, PCG | ✅ ↑ quantisers, bit packing, determinism helpers, fixed point, unbiased RNG | v2: `f64` world, SoA kernels, correctly rounded trig | ↑ | ↑ | v3: cross-platform determinism matrix |
| ECS | v1: archetypes, sparse sets, schedules, events, snapshots | ↑ rollback snapshots, `EntityGuid`, parallel waves | v2: in-house deterministic scheduler, column snapshots | ↑ | ↑ | v3: relations, GPU-mirrored columns, shard handoff |
| Platform | v1: windows, keyboard, mouse, pads, raw input ring, display modes | ↑ raw input thread, raw mouse everywhere, adaptive triggers | ↑ | ↑ first console backend | ↑ | v3: every platform |
| Reflection | v1: RON, binary codec, cvars, schema, patches | ↑ replication attributes, `#[script_api]` | v2: migrations, in-house codecs, `LocKey` | ↑ | ↑ | v3: schema packages for mods |
| Diagnostics | v1: tracing, metrics, budgets, Tracy, crash report | ✅ ↑ net metrics registry | v2: overlay pages, capture artifacts in CI | ↑ | ↑ | v3: rolling capture ring |
| **Assets** | | | | | | |
| Asset pipeline | v1: glTF/FBX/PNG/EXR/WAV, mesh optimisation, BC7/BC5, DDC, cooks | ↑ BC6H, KTX2, meshlets, audio encoding | v2: shared DDC, cook farm, determinism sandbox | ↑ ASTC | ↑ | v3: cache service, predictive cook |
| IO and streaming | v1: async reads with priorities, `.mpak`, VFS, residency | ↑ package signing, compression | v2: mip/LOD streaming, GPU decompression, DirectStorage | ↑ | ↑ patch and DLC packages | v3: console paths, mod mount |
| Asset database | v1: ids, dependencies, search, provenance, validation | ↑ index cache, `.mreg`, agent surface | ↑ generated props and foliage | v2: provenance at scale | ↑ | v3: shared index, signed attestations |
| **World** | | | | | | |
| Tilemaps (new) | v1: tilesets, flags, animations, metatiles, layers, patterns | ↑ multi-layer maps with draw priority | ↑ Tiled/LDtk import, editor paint tool | v2: chunked streamed layers | — | — |
| World partition | — | — | v1: grid cells, streaming planner, HLOD, origin rebasing, data layers | v2: interiors, portals | ↑ server interest grid | v3: vertical slabs, shard cell sets |
| Terrain and foliage | — | — | v1: CDLOD, layers, VT, splines, foliage, impostors | ↑ | v2: mesh-shader terrain, virtual foliage, deformation | v3: voxel patches |
| Procedural generation | — | — | v1: graph runtime, terrain, biome, scatter, road nodes | v2: city layout, buildings, interiors | ↑ | v3: agent-authored graphs |
| Time and weather | S: wind field | (unchanged) | v1: clock, sun and moon, weather fronts, wetness, snapshot | ↑ seasons, shelter | ↑ networked, lightning | v3: altitude wind, local sources |
| **Rendering** | | | | | | |
| RHI | v1: `wgpu`, pipelines, passes, barriers, readback | ↑ low-latency present, staging ring, breadcrumbs | v2: native backends, bindless, async queues, mesh shaders | ↑ ray tracing | ↑ | v3: consoles, work graphs |
| Renderer | v1: render graph, GPU scene, deferred path, pixel canvas and overlay | ↑ visibility buffer, forward 3D, translucency | v2: async compute, virtual texturing | ↑ | ↑ | v3: GPU-generated passes |
| Geometry | v1: GPU frustum and HZB culling, LODs | ↑ meshlets, compute skinning | v2: cluster DAG, streamed pages, two-pass occlusion | ↑ | ↑ | v3: work-graph traversal |
| Materials and shaders | v1: material graph, instances, PSO cache and payload | ↑ PSO precompile, translucent pass, masked shadows | ↑ terrain domain, bindless, Slang | v2: layered BSDF, character shading | ↑ | v3: hit-lighting permutations |
| Character rendering | S: GPU skinning, G-buffer and shadow draws | v1 not started: LOD chain, culling, skin/eye/teeth shading, blendshapes | ↑ | v2: subsurface, hair, crowds | ↑ 150-participant LOD | v3: fur, wrinkle maps |
| Lighting and GI | v1: clustered lights, cascades, GTAO, SSGI, probes | ↑ contact shadows, SSR | ↑ VSM, SDF real-time GI, lightmaps | v2: RT GI, ReSTIR, night city | ↑ | v3: path-traced tier |
| Environment rendering | S: GPU sky and fog | ↑ | v1: Hillaire sky, clouds, froxel fog | v2: water, rain | ↑ | v3: spectral sky |
| Post and upscaling | v1: TAA, exposure, bloom, LUT grade, tonemappers | ✅ ↑ competitive profile, flash limiter, accessibility filters | v2: upscalers, DRS, HDR, DOF, motion blur | ↑ ML upscaler | ↑ | v3: frame interpolation |
| VFX | v1: GPU particles, budgets, seeded spawns | ↑ impacts, tracers, `ImpactTable`, CPU sim target | ↑ dust, spray, weather particles | v2: explosions, fire, smoke | ↑ | v3: work-graph spawning |
| Voxel (new) | v1: height-field meshes, oblique boxes, sprite figures, pixel material | ↑ shared vertices, LODs, atlas | — | — | — | — |
| **Simulation and audio** | | | | | | |
| Physics | v1: rapier, joints, layers, queries, `move_and_slide`, deterministic | ↑ rewind buffers, `step_subset`, batched queries | v2: large world, CCD, cooking | ↑ cloth, ragdolls | ↑ | v3: articulations, GPU debris |
| Vehicles | — | — | v1: ute, bike, emu mount, traffic | ↑ tier A list, boats | v2: networked | v3: the plane |
| Destruction | — | — | — | v1: fracture, support graphs, collapse | v2: networked | v3: persistent |
| Animation | v1: clips, graphs, foot IK, root motion | ↑ `AnimNetState`, aim offsets, montages | ↑ driving, mount | v2: motion matching, crowd LOD | ↑ | v3: learned projection |
| Audio engine | v1 ↑ 3D: events, banks, spatialisation, mixer; chip synth and sequencer | ✅ ↑ HRTF, occlusion, distance bands, duck cap, latency marker | ↑ vehicle loops, propagation | v2: music system, acoustics, dialogue banks | ↑ voice playback | v3: higher-order propagation |
| **Game AI** | | | | | | |
| Navigation | S: bake, A* with funnel | 🔨 v1 partial: tiles, sliced paths, ORCA crowds; regions and contours, detail mesh, links, dynamic obstacles still to do | ↑ lane graph | v2: crowds, dynamic tiles, flow fields | ↑ | v3: flight, water |
| Behaviour | S: crowd score | v1 not started: brain runtime, behaviour trees, blackboard, perception, cover, squads, bots | ↑ | v2: utility, GOAP, smart objects, intent layer | ↑ bot fill | v3: learned policies |
| Population | — | — | v1: haul-road traffic | v2: pedestrians, police, schedules | (unchanged) | v3: 2,000 pedestrians |
| **Gameplay** | | | | | | |
| Input | v1 ↑: actions, contexts, curves, haptics, replay | 🔨 ↑ `InputFrame` and bit-packed codec done; aim assist open | ↑ vehicle controls | ↑ accessibility, glyphs | v2: competitive tuning | v3: server batch decode |
| Gameplay framework | v1: pawns, movement modes, camera, saves, grid movement | ↑ weapons, damage, predicted hits | ↑ mount, race rules, replays | v2: inventory, interaction, world saves | ↑ sessions | v3: online persistence |
| Scripting | v1: visual scripts, host bindings, hot reload | ↑ | ↑ | v2: WASM sandbox | ↑ | v3: mods |
| UI runtime | v1: widget tree, layout, text, HUD pieces, menu cursor | ✅ ↑ mission HUD: minimap, crosshair, hit markers, kill feed, waypoints | ↑ map, race HUD | v2: localisation, RTL, accessibility | ↑ | v3: world UI at density |
| Player settings | v1: documents, presets, display, probe, menu | ✅ ↑ session locks, cm/360, roaming, `settings.applied` | ↑ distance, foliage, DRS rows | ↑ accessibility, console | ↑ voice | v3: per-user profiles |
| Narrative and cinematics | S: camera sequences, dialogue text boxes | ↑ the apron beat (choices in dialogue) | ↑ race definitions | v2: missions, dialogue graphs, sequencer | ↑ live boards | v3: persistent journals |
| **Networking** | | | | | | |
| Transport | — | ✅ v1: connection core, channels, reliability, conditioner, loopback, UDP | ↑ | ↑ | v2: in-house, batched IO, hole punching | v3: shard links |
| Replication | — | v1 (next): registry, baselines and deltas, RPCs, relevancy, ownership | ↑ cells | ↑ | v2: interest management at 150 | v3: server meshing |
| Prediction and lag compensation | — | v1 (next): prediction, reconcile, interpolation, hitscan rewind | ↑ vehicles | ↑ | v2: 128 Hz | v3: shard handoff |
| Anti-cheat | — | v1 (after): server validation | ↑ | ↑ | v2: detection, integrity | v3: mesh-wide cases |
| Online services | — | v1 (after): servers, private sessions, accounts | ↑ race drop-in | ↑ | v2: fleet scale, voice, parties | v3: persistence |
| **Editor** | | | | | | |
| Editor shell | v1: studio, docking, undo, Play with launch options, agents | ↑ multi-client Play (after networking) | ↑ | v2: retained UI | ↑ replays | v3: review at scale |
| World editor | v1: levels, gizmos, placement, prefabs | ↑ | v2: partition-aware, terrain tools | ↑ city tools | ↑ | v3: district dressing |
| Graph tools | v1: material, animation and script graphs | ↑ VFX graphs | ↑ procgen graphs | v2: behaviour graphs, merge UI | ↑ | v3: graph-to-code |
| Collaboration | v1: Git and LFS, changelists, locks | ↑ | ↑ one file per actor | v2: live multi-user | ↑ | v3: team scale |
| **AI tooling and build** | | | | | | |
| Agent orchestration | v1 (partial): task board, harness launch, content agents | ↑ plans, worktrees, approval gates | v2: harness plans by default, merge-queue bisect | ↑ | ↑ live-ops tasks | v3: 500 runs |
| Engine MCP | v1: tools, sessions, studio serving | ↑ networked multi-world sessions | v2: GPU sessions, warm pools | ↑ | ↑ | v3: session forks |
| Verification | v1 ↑: harness, gates, goldens, determinism checker | ↑ transport fuzz tests; bots and net soak open | v2: streaming gates | ↑ city bots | ↑ 150-player soak | v3: flagship soaks |
| Build system | v1 (partial): workspace, layer check, CI | ↑ affected-crate selection, sccache | v2: remote execution | ↑ | ↑ | v3: hermetic builds |
| Packaging and deployment | v1: signed archives, store depots, PSO warm-up | ↑ server images | ↑ patching | ↑ consoles | v2: live patches, DLC | v3: streaming host |
| Telemetry and live ops | S: local crash report | ✅ v1: events, consent, upload, symbolication, remote config | ↑ | ↑ | v2: experiments, heatmaps, alerts | v3: flagship scale |
## Summary table

| # | Module | Crate(s) | Due by P2 | Status | Done | Still to do (phase) |
|---|---|---|---|---|---|---|
| **Core** | | | | | | |
| 1 | Runtime kernel | `euc_kernel`, `euc_client` | v1 ↑ | 🟡 | Priority job pool with profiler hooks, scoped jobs and deterministic and shuffle modes, fixed tick clock, latency markers, an app state stack, plugins (server and test modes refuse plugins that need presentation), frame loop, the `kernel_*` agent tools on headless sessions, the Play (PIE) protocol, and a game client that opens any game's window, renderer, input, audio and content; the client honours `r.pipeline`, so 2D games get the pixel canvas and new 2D games start on it | **P1 debt:** frame pacing on the kernel loop, `kernel_top_jobs` and per-priority wait times. **P2:** pause and step in the game window. **P3:** network phase, `TickTime`, latency priorities. **P4 (v2):** work-stealing deques, pipelined frames, server tick loop. **P7:** v3 |
| 2 | Memory | `euc_memory` | v1 ↑ | 🟡 | Arena, pools, frame arena, tagged budgets, opt-in counting allocator, aligned blocks | **P1 debt:** mimalloc-class backend, virtual-memory frame arenas, pressure, guards, leak sampling. **P4 (v2):** per-subsystem budgets, per-cell arenas. **P5:** console page providers. **P7:** v3 |
| 3 | Math | `euc_math` | v1, ↑ 3D | 🟡 | 2D and 3D vectors, `Vec4`, `Vec3A`, matrices, quaternions, transforms, AABBs, `f64` world positions, PCG32 streams, seeded value, Perlin and simplex noise with fBm and domain warp, Catmull-Rom and Bézier splines with arc length and rotation-minimising frames | **P1 debt:** OpenSimplex2, Worley noise and batch noise, Hermite and B-spline curves, closest point on a spline. **P3:** strict determinism mode, fixed point, network quantisers, SIMD/SoA kernels. **P4 (v2):** `DAabb`, `f64` world. **P7:** v3 |
| 4 | ECS | `euc_ecs` | v1 ↑ | 🟡 | Archetype tables, sparse sets, entities, resources, change ticks, commands, events, seven schedules, snapshots, a system graph, a wave planner, typed queries, function systems, a 10,000-tick headless determinism test, parallel waves, lock-free entity reservation, reflected components, perf-gate benchmarks | **P1 debt:** iteration, spawn and snapshot speed (past their hard limits), Miri. **P3:** rollback snapshots (compression waits on the zstd licence), `EntityGuid`. **P4 (v2):** in-house deterministic scheduler. **P5+:** `Relation<R>` |
| 5 | Platform | `euc_platform` | v1, ↑ gamepads | ✅ | Windows, keyboard and mouse, gamepads with rumble (gilrs), a timestamped raw input ring, display modes, atomic file writes, known folders; winit and gilrs behind the `window` and `gamepads` features, so servers build without them | **P1 debt:** the Windows and out-of-process crash handlers, text input and IME, clipboard, file dialogs. **P3:** raw input thread, raw mouse on every OS, adaptive triggers. **P5:** first console backend. **P7:** all platforms |
| 6 | Reflection | `euc_reflect` | v1, ↑ editor hints | 🟡 | `#[derive(Reflect)]` (`euc_reflect_macros`) with `TypeInfo` and a `TypeRegistry`, `EditorHint` field hints, RON, hardened binary codec, typed cvars, JSON Schema, patches with diff and invert | **P1:** the studio's inspector reads `EditorHint` (SHELL-03). **P3:** replication attributes, `#[script_api]` and function reflection. **P4 (v2):** migrations, in-house codecs, `LocKey`. **P7:** v3 |
| 7 | Diagnostics | `euc_diagnostics` | v1, ↑ GPU profiling | 🟡 | Tracing, log ring and capture, metrics, histograms, budget monitors, checks, Tracy spans and `trace.json` from the kernel's profiler hooks, kernel latency gauges, `euc.mem.*` and `euc.math.*` gauges and cvars, the JSON `CrashReport` in a folder per session | **P1 debt:** `math.*`/`mem.*` agent commands, the phase game's overlay. **P2 debt:** GPU spans on the shared timeline. **P3:** net metrics registry. **P4 (v2):** overlay pages, capture artifacts in CI. **P7:** v3 |
| **Assets** | | | | | | |
| 8 | Asset pipeline | `euc_asset_pipeline` | v1 | ✅ | glTF/GLB, FBX (worker process), PNG, EXR, WAV import; meshoptimizer; BC7/BC5; animation compression; local DDC; hot reload; release cooks | **P2–P3 (v1):** BC6H, partitioned BC7, JPEG, KTX2, OBJ, FBX textures and morphs, meshlets, audio encoding, uploading compressed blocks to the GPU, agent surface. **P4 (v2):** shared DDC, cook farm, determinism sandbox. **P5:** ASTC. **When licences are decided:** USD, Alembic |
| 9 | IO and streaming | `euc_io` | v1 | ✅ | Async reads with five priorities and deadlines, `.mpak` v1 with block hashes, a VFS mount stack, residency budgets; games load cooked content through it | **P2–P3 (v1):** io_uring/IOCP adapters, compression (waits on the zstd licence), package signing, read coalescing. **P4 (v2):** mip and LOD streaming by distance, GPU decompression, DirectStorage, prefetch governor, device simulation, overlay. **P6:** patch and DLC packages. **P7:** v3 |
| 10 | Asset database | `euc_asset_db` | v1 | ✅ | UUID ids in `.meta` sidecars, dependencies, BM25 search, provenance with approval, source-list import, validation rules, budget profiles | **P2–P4 (v1):** on-disk index cache, `.mreg`, placeholder fallbacks, agent surface, generated `CREDITS.md`. **P4:** generated props and foliage. **P5 (v2):** provenance at scale. **P7:** shared index, signed attestations |
| **World** | | | | | | |
| 11 | World partition | — | — | ⚪ | Not started | **P4 (v1):** grid cells, streaming planner, sliced activation, spatial index, HLOD, origin rebasing, data layers, level instances. **P5 (v2):** interiors and portals. **P6:** server interest grid. **P7:** v3 |
| 12 | Terrain and foliage | — | — | ⚪ | Not started | **P4 (v1):** CDLOD terrain, 8-layer weights, VT, splines, foliage, impostors, collision and nav exports. **P6 (v2):** the Zone frame, mesh-shader terrain, virtualised foliage, deformation. **P7:** v3 |
| 13 | Procedural generation | — | — | ⚪ | Not started | **P4 (v1):** graph runtime, tiled evaluator, terrain, erosion, biome, scatter and road nodes. **P5 (v2):** city layout, buildings, interiors. **P7:** v3 |
| 14a | Tilemaps (new) | `euc_tilemap` | — (v1 for 2D games) | ✅ | Tilesets with per-tile flags and animations, metatile blocks, layers, border patterns, visibility queries; *Pokered* draws every map with it | **When a 2D game needs it (v2):** several layers with draw priority, object layers, Tiled/LDtk import, chunked streamed layers, a world-editor paint tool, agent surface |
| 14 | Time and weather | `euc_weather` | S wind field | ✅ | A wind field that rises with height, seeded gusts, a global gust boost | **P4 (v1):** clock, calendar, sun and moon, weather states and fronts, regions, wetness, snapshot, settings. **P5:** seasons, shelter. **P6:** networked and locked weather, lightning. **P7:** v3 |
| **Rendering** | | | | | | |
| 15 | RHI | `euc_rhi` | v1 ↑ | ✅ | `wgpu` behind handles, adapter pick with software fallback, async pipeline cache, passes, indirect draws, validated barriers, fences, readback, timed GPU probe pass | **P2 debt:** apply `rhi.present_mode`, on-disk pipeline cache (packaging's warm-up waits on it). **P3:** low-latency present, staging ring, breadcrumbs. **P4 (v2):** native Vulkan/D3D12/Metal, real barriers and aliasing, async queues, bindless, mesh shaders, adapter memory. **P5:** ray tracing. **P7:** consoles |
| 16 | Renderer | `euc_renderer` | v1 | ✅ | Render graph with culling, aliasing and barriers, views, GPU scene, mesh pool, deferred 3D path, debug views, 2D camera and sprites, and the pixel canvas for 2D games (persistent textures, whole-pixel scaling, bitmap fonts) | **P2–P3 (v1):** visibility buffer and material binning, forward 3D, translucency, more debug views, GPU timings overlay, `render.*` agent surface. **P4 (v2):** async compute, virtual texturing, compact instances. **P7:** v3 |
| 17 | Geometry | `euc_geometry` | v1 | ✅ | GPU frustum and HZB culling, discrete LODs, indirect draws, shadow-view culling | **P2–P3 (v1):** meshlets and the cluster builder, compute skinning, `geo.freeze_culling`, `geo.debug_view`, `geo.*` surface. **P4 (v2):** two-pass occlusion, cluster DAG, streamed pages, software raster, imposters. **P7:** v3 |
| 18 | Materials and shaders | `euc_materials` | v1 | ✅ | Material graph to WGSL, instances, standard PBR, G-buffer drawing, PSO cache and cooked PSO manifest, first-launch warm-up, hot reload | **P2–P3:** drawing translucent materials, masked shadows, occlusion channel and UV1, per-entity overrides, `mat.*` surface. **P3:** PSO precompile. **P4:** terrain domain, bindless parameters, Slang with native shader targets. **P5 (v2):** layered BSDF, character shading models. **P7:** v3 |
| 19 | Character rendering | `euc_char_render` | S | ✅ | GPU linear-blend skinning, G-buffer and shadow draws, per-view frustum checks, screen-door fade | **P3 (v1):** pre-integrated skin, eyes, teeth, blendshapes, `CharacterLodChain`, culling and LOD, `r.char.*`. **P5 (v2):** subsurface, hair, crowds, impostors. **P6:** 150-participant LOD. **P7:** v3 |
| 20 | Lighting and GI | `euc_lighting` | v1 | ✅ | Clustered lights in physical units, deferred PBR resolve, sun cascades, spot and point shadows, GTAO, one-bounce SSGI with denoiser, baked SH probes | **P2–P4 (v1):** contact shadows, SSR, path-traced reference, budgets measured on a real GPU, `light.*` surface. **P4:** virtual shadow maps, SDF real-time GI, lightmaps. **P5 (v2):** hardware RT GI and reflections, ReSTIR, night city, area and IES lights. **P7:** v3 |
| 21 | Environment rendering | `euc_env_render` | S | ✅ | GPU analytic sky and height fog tied to the sun, wind from the weather field | **P4 (v1):** Hillaire sky, aerial perspective, clouds, froxel fog and dust, moon and stars, sky capture, `r.env.*`. **P5 (v2):** the Drink's water (`WaterQuery`), rain. **P7:** v3 |
| 22 | Post and upscaling | `euc_post` | v1 | ✅ | TAA, histogram auto exposure, bloom, LUT colour grade, AgX/ACES/Neutral tonemappers | **P2–P3 (v1):** TAAU, lens effects, post volumes, accessibility filters, flash limiter. **P3:** competitive profile. **P4 (v2):** `Upscaler` plugins, DRS, HDR output, DOF, motion blur. **P5:** ML upscaler. **P7:** v3 |
| 23 | VFX | `euc_vfx` | v1 | ✅ | `.mvfx` effects, fixed 60 Hz GPU simulation, depth collision, sorted sprites, seeded spawns, budgets and significance culling | **P2–P4 (v1):** graph model and compiler, mesh, ribbon and beam renderers, decals, lit particles, flipbooks, entity attachment, `vfx.*` surface. **P3:** impacts, tracers, `ImpactTable`, CPU sim target. **P4:** dust, spray, weather particles. **P5 (v2):** explosions, fire, smoke. **P7:** v3 |
| **Simulation** | | | | | | |
| 24 | Physics | `euc_physics` | v1 | ✅ | rapier3d wrapper with fixed-tick determinism, bodies, colliders, joints, layers, events, scene queries, `move_and_slide`, snapshots | **P3:** rewind buffers, `step_subset`, binary snapshots, allocation-free batched queries, debug draw, agent surface. **P4 (v2):** large world (regions, origin moves), CCD, cooking, vehicle hooks. **P5:** cloth, ragdolls, destruction hooks. **P7:** v3 |
| 25 | Vehicles | — | — | ⚪ | Not started | **P4 (v1):** ute, dirt bike, billy cart, emu mount, haul-road traffic. **P5:** tier A list, tinnies. **P6 (v2):** networked in sessions. **P7:** the plane |
| 26 | Destruction | — | — | ⚪ | Not started | **P5 (v1):** cook-time fracture, support graphs, damage, collapse, debris. **P6 (v2):** networked, late join. **P7:** v3 |
| 27 | Animation | `euc_animation` | v1 | ✅ | Skeletons, clips, blend trees and state machines (RON), eased parameters, notifies, two-bone and foot IK, root motion, skinning palettes | **P2–P4 (v1):** graph hot reload, clip and graph cooks, `.mclip`, root-motion yaw, batched foot probes, debug views, agent surface. **P3:** `AnimNetState`, aim offsets, montages. **P4:** driving, mount and rider lean, retargeting. **P5 (v2):** motion matching, crowd LOD, facial. **P7:** v3 |
| **Audio** | | | | | | |
| 28 | Audio engine | `euc_audio` | v1, ↑ 3D | ✅ | Sound events and banks, 3D panning, attenuation, Doppler, voice stealing, parameters driving buses, allocation-free mixer (cpal or headless); server-safe ids and `GameplayLoudness` in `euc_audio_types` | **P2 debt:** streaming decode, bank import through the pipeline, raised device-thread priority, loom/Miri on the queue. **P3:** HRTF, occlusion, gunshot readability. **P4:** vehicle loops, propagation. **P5 (v2):** music system, acoustics, dialogue banks. **P6:** voice playback |
| **Game AI** | | | | | | |
| 29 | Navigation | `euc_nav` | S | ✅ | Offline navmesh bake, `.mnav` files, nearest point, A* with funnel paths, random points | **P3 (v1):** regions and contours, detail mesh, BV tree, tile stitching, links, raycasts, sliced queries, crowds and avoidance, bots. **P4:** lane graph. **P5 (v2):** crowds, dynamic tiles. **P7:** flight |
| 30 | Behaviour | `euc_behavior` | S | ✅ | A crowd score with response curves (no combat) | **P3 (v1):** brain runtime, behaviour trees, blackboard, perception, cover, squads, combat bots. **P5 (v2):** utility, GOAP, smart objects, intent layer. **P6:** bot fill. **P7:** v3 |
| 31 | Population | — | — | ⚪ | Not started | **P4 (v1):** haul-road traffic. **P5 (v2):** pedestrians, Redline, schedules. **P7:** v3 |
| **Gameplay** | | | | | | |
| 32 | Input | `euc_input` | v1, ↑ contexts and gamepad | ✅ | Actions, triggers, contexts with consumption, dead zones and curves, rebinding, haptics with priorities, bit-identical recording and replay | **P3:** timestamped bit-packed `InputFrame`, aim assist, gyro, cm/360 and DPI, late latch, latency markers, haptic assets, adaptive triggers. **P4:** vehicle controls. **P5:** accessibility, input glyphs. **P6 (v2):** competitive tuning |
| 33 | Gameplay framework | `euc_gameplay` | S, then v1 | ✅ | Pawns, controllers, the feel-spec movement modes (walk to ladder, with stamina), riding moving bodies, third-person camera, checkpoints, saves; grid movement and wandering for tile games | **P1:** the pot (game content, waits on a P1 game). **P3:** weapons, damage, attributes, prediction and reconciliation, teams. **P4:** mount, race rules, replays, photo mode. **P5 (v2):** inventory, interaction, world-state saves, swim, prone, ragdoll. **P6:** race sessions, Count Night |
| 34 | Scripting | `euc_script` | S, then v1 | ✅ | Visual-script graphs compiled to an IR, run on the fixed tick with budgets, host bindings, wind node, hot reload, gameplay dylib reload | **P1 debt:** under-2 s reload on the P1 game. **P2–P4 (v1):** `#[script_api]` and bindgen, Rust back end, plugin ABI, graph debugger, agent surface. **P5 (v2):** WASM sandbox. **P7:** mods |
| 35 | UI runtime | `euc_ui` | v1 | ✅ | Retained tree, style sheets, flex and grid (taffy), shaped text (swash), widgets, signals, controller focus, screen stack, HUD pieces, GPU pass, a toolkit-free menu cursor | **P2–P4 (v1):** `euc_ui_core` split, input glyphs, style inheritance, MSDF text, transitions, subtitle timing, golden captures. **P3:** mission HUD. **P4:** the fringe map. **P5 (v2):** localisation with RTL, text input and IME, accessibility. **P7:** v3 |
| 36 | Player settings | `euc_settings` | v1 | ✅ | Machine and profile documents, presets, display confirm and revert, GPU probe preset, settings menu and screen, P1 import | **P2:** calibrate probe bands on the reference GPU, first-launch card and brightness, rebind rows, `settings.applied`. **P3:** session locks, cm/360, roaming. **P4:** distance, foliage, DOF, DRS, HDR rows. **P5:** accessibility, console. **P6:** voice, telemetry |
| 37 | Narrative and cinematics | `euc_narrative` | S | ✅ | Camera sequences from RON with shots, cuts and checkpoints; the tier-three camera beat; text boxes that type, scroll, page and wait | **P3:** the apron beat. **P4:** race definitions. **P5 (v2):** animation, audio, subtitle and event tracks, missions, journal, dialogue, sequencer. **P6:** Swing Sheet, Count Night. **P7:** v3 |
| **Networking** | | | | | | |
| 38 | Transport | — | — | ⚪ | Not started | **P3 (v1):** sockets, tokens, channels, network conditioner, loopback, QUIC control plane, relay. **P6 (v2):** in-house, batched IO, hole punching. **P7:** shard links |
| 39 | Replication | — | — | ⚪ | Not started | **P3 (v1):** registry, baselines and deltas, RPCs, relevancy, ownership, replay log. **P4:** cells. **P6 (v2):** interest management at 150 players. **P7:** server meshing |
| 40 | Prediction and lag compensation | — | — | ⚪ | Not started | **P3 (v1):** prediction, reconcile, interpolation, hitscan rewind, rollback mode. **P4:** vehicles. **P6 (v2):** 128 Hz. **P7:** v3 |
| 41 | Anti-cheat | — | — | ⚪ | Not started | **P3 (v1):** server validation. **P6 (v2):** detection, integrity. **P7:** v3 |
| 42 | Online services | — | — | ⚪ | Not started | **P3 (v1):** servers, private sessions, accounts. **P4:** race drop-in. **P6 (v2):** fleet scale, voice, parties. **P7:** persistence |
| **Editor** | | | | | | |
| 43 | Editor shell | `euc_editor`, `euc_editor_core` | v1 | ✅ | The studio: task board, review, Goldens, docked World page, inspector, output log, cvars, undo with authors, Play (Standalone and Simulate), serving `editor_*` tools to agents | **P2:** Play in the viewport, pause and step in the game window, `editor_inspect`/layout/capture/problems tools, crash journal replay, entity edits as commands. **P3:** multi-client PIE. **P5 (v2):** retained UI, accessibility, localisation. **P6:** replays. **P7:** v3 |
| 44 | World editor | `euc_editor_world` | v1 | ✅ | Levels as one file per actor, GPU viewport, picking, f64 gizmos, snapping, placement and painting, outliner, prefabs, lighting preview, agent tools | **P2:** build the crane as a level (exit criterion), nested prefabs, a prefab document, the ruler. **P4 (v2):** world index, region loading, minimap, terrain, foliage, splines, procgen. **P5:** city tools. **P7:** v3 |
| 45 | Graph tools | `euc_editor_graph`, `euc_editor_graph_domains` | v1 | ✅ | One graph document for materials, animation and scripts; undoable commands; diff; auto-layout; previews; comment-preserving saves; agent tools | **P2–P4 (v1):** better layout, real clips in the animation preview, script stepping, `merge3`, debug values, golden corpus, usability study. **P3:** VFX graphs. **P4:** procgen graphs. **P5 (v2):** behaviour graphs, three-way merge UI, live debugging |
| 46 | Collaboration | `euc_collab`, `euc_collab_vcs` | v1 | ✅ | Git and LFS backend, changelists, hard locks, pre-submit checks, provenance trailers, the studio's Changes page | **P2–P4:** shelving, forge calls (pull requests, merge queue), review comments, `collab_*` agent tools, check override by role. **P4:** one file per actor, whole-cell locks. **P5 (v2):** live multi-user sessions, Perforce-class backend. **P7:** v3 |
| **AI tooling** | | | | | | |
| 47 | Agent orchestration | `euc_agents` | v1, ↑ content tasks | 🟡 | Task board, harness catalogue, Run and Launch in a terminal, done-approves-assets, content agents (placement, dressing, lighting) | **P1 debt:** plans and plan validator, git-worktree workspaces with write-set checks, approval gates from diffs, merge queue, post-merge rollback. **P4:** terrain, foliage, spline and procgen content agents; **(v2)** harness plans by default. **P6:** live-ops tasks. **P7:** v3 |
| 48 | Engine MCP | `euc_engine_mcp`, `euc_agent_surface`, `euc_knowledge` | v1, ↑ editor automation | 🟡 | `eucalyptus-mcp` on stdio with permissions and audit; engine, asset, session, ECS, tasks, settings, games and studio `editor_*` tools | **P1 debt:** `render.capture_frame`, `input.replay`, metrics tools, spec and symbol search tools, capability tokens, signed audit, HTTP transport, `Process` sessions, game plugins in sessions. **P3:** networked multi-world sessions. **P4 (v2):** GPU sessions, warm pools, tool profiles. **P7:** v3 |
| 49 | Verification | `euc_verify`, `euc_verify_harness` | v1, ↑ golden images | 🔴 | Test harness and `#[euc_test]`, gates as data, suite selection, golden store with FLIP compare, determinism checker and its `xtask ci` step, perf baselines, bot and screenshot gates (no game has any since *Sky Pool Drop* went) | **Now (P2):** goldens and gates for a game; run gates in CI (no nightly job exists); collect perf samples. **P1:** replay goldens for a P1 game. **P3:** bots, 16-client net soak, fuzz and mutation workers. **P4 (v2):** streaming gates. **P6:** 150-player soak. **P7:** v3 |
| **Build and ops** | | | | | | |
| 50 | Build system | `euc_build`, `xtask` | v1 | 🟡 | Cargo workspace, `xtask check-deps`/`check-settings`/`check-server`/`ci`, crate sides in Cargo metadata, determinism lints (`clippy.toml`), `cargo-deny`, GitHub workflow (fmt, clippy, tests) | **P1 debt:** RON layer map checked against `cargo metadata`, `CiPipeline`/`CiReport`, affected-crate selector, sccache, hot-build driver, cargo-vet. **P2:** cook, verify and package steps in CI. **P4 (v2):** distributed builds. **P7:** v3 |
| 51 | Packaging and deployment | `euc_package` | v1 | ✅ | Signed deterministic desktop archives, PC store depot layouts (SteamPipe and first-party), FastCDC chunks, notices, PSO warm-up; on-demand playtest archives (`playtest.yml`, by hand) | **P2:** first-launch hitch gate, signature check in warm-up, loading-screen progress, real code signing and a store upload (needs a person with certificates). **P3:** server images. **P4:** patching. **P5:** consoles. **P6 (v2):** live patches, DLC. **P7:** v3 |
| 52 | Telemetry and live ops | `euc_telemetry` | S | 🟡 | Reads diagnostics' `CrashReport`, with its build id and session | **P1 debt:** crash-free rate across playtests (a P1 and P2 exit criterion). **P3 (v1):** event registry, consent, upload, symbolication, remote config. **P6 (v2):** experiments, heatmaps, alerts. **P7:** v3 |

**Tally:** 30 ✅, 10 🟡, 1 🔴, 12 ⚪ (53 modules, counting the new Tilemaps).

---

## Phase status

### P1, *Two-Up*: engine skeleton and agent loop

| Exit criterion | State |
|---|---|
| Shipped on three desktop OSes | Not met. The game is not written |
| §6 targets met, P1 budgets green for 10 nightly runs | Not met. Nothing measured, no nightly run |
| Crash-free sessions ≥ 99.5% across playtests | Not met. Telemetry does not compute a rate |
| ECS, kernel, platform, RHI, input, audio, reflection at v1 per their Definitions of done | Partly met. Platform, RHI, input and audio are there, and ECS parallel waves, the kernel's deterministic mode and profiler trait, and the reflection derive are built. ECS speed (the perf-gate limits), the Windows crash handler and the kernel's frame pacing still have gaps |
| ≥ 80% of merged changes made by agents | Not reported |
| A ring-rule tweak goes from the studio's Run to a shipped patch | Not met. No game |
| Replays of all three rings in CI | Not met. No game |

The engine-side work P1 still owes is listed as **P1 debt** in the table.

### P2, *Sky Pool Drop*: content pipeline and editor v1

Rows met: 30 of 31 (from `phase-2-sky-pool.md`). The open row is verification (goldens).

| Milestone | State |
|---|---|
| M1 3D foundation | Not met as written. Troy climbs the greybox, but it is a RON scene, not a glTF import |
| M2 Vertical slice | Not met. §6 not measured, no blind feel test |
| M3 All four rounds | Done-when met. The bot lands every round; wind and the landing call are visual scripts |
| M4 Polish | Not met. Budgets not measured, no nightly runs |
| M5 Ship | Not met |

| Exit criterion | State |
|---|---|
| Released on a PC store | Not met. CI builds dev-signed playtest archives; nothing has been uploaded |
| §6 targets met, budgets green for 10 nightly runs | Not met |
| Crash-free ≥ 99.5% | Not met (no telemetry rate) |
| The crane built in the editor | Not met. It is `content/` RON |
| Content round trip for every asset type | Not demonstrated end to end |
| Physics and animation deterministic at fixed tick | **Met** (0, 1, 2 and 4 workers) |
| P1 and P2 replay suites in CI | Half. P2 replays run in `cargo test`; P1 has none |

*Sky Pool Drop* was removed in October 2026, so the tables above record where it stood then. Its goldens (task 201) and third-party asset batch (task 202) went with it.

### P3 to P7

No work yet. Networking, world partition, terrain and foliage, procedural generation, vehicles, destruction and population are untouched, which matches the roadmap.

---

## Module details

For each module: the crate, its roadmap levels (P1 → P7), what is built, and what is left, grouped by the phase it belongs to. "Debt" means the item belongs to a phase that has already started (P1 or P2) and is still open. Phases for to-do items come from each spec's Evolution path and the roadmap table; where a spec gives a window (for example v1 over P2–P3), items are placed in the earliest phase that needs them.

### Core

#### 1. Runtime kernel: `euc_kernel`, `euc_client` (L0)

Roadmap: P1 **v1** · P2 ↑ · P3 ↑ latency priorities · P4 v2 · P5 ↑ · P6 ↑ · P7 v3

**Done**
- Priority job pool with four FIFO lanes; `JobHandle::wait` helps while waiting; panics reach the waiter.
- `ProfilerHooks` trait on the job pool (jobs, waits, park and unpark, frame marks), free when none is installed.
- Borrow-safe `JobSystem::scope` and `join`: scoped jobs borrow local data, the waiter helps, panics resume after every job ends.
- Job modes (`JobSystem::with_mode`): `Deterministic` ends jobs in spawn order at any worker count, single-threaded or not; `Shuffle` runs them in a seeded random legal order.
- `AppDesc::from_settings` reads the kernel's worker, tick, catch-up, frame-time, nudge and job-mode rows.
- Latency markers: input sample, sim start and end, render submit and present per frame, marked by the client and the frame loop and published as `euc.kernel.latency.*` gauges.
- `AppStates<S>`: an app state stack over a game's own state enum, with entry and exit for one frame and run conditions.
- Fixed `TickClock` (default 120 Hz, at most 8 ticks a frame, dropped ticks counted), `FramePacer`, `for_each_chunk`.
- `App` plugins with dependency and duplicate checks; `FrameLoop` with phase callbacks.
- Play protocol (`euc_kernel::pie`): `PieArgs`, `PieLink`, `TickGate`, `PieGame`, `PieSimulation`; every game gets Play from the engine.
- Agent surface (`kernel_*` in `euc_engine_mcp`): each headless session's status, job stats, latency markers and plugins; pause, resume, step ticks or frames, tick rate and time scale (`session.manage`).
- Game client (`euc_client`): owns the window loop; opens settings, window, GPU, PSO warm-up, quality pick, renderer with standard features, input, UI, content and audio; Settings screen; screenshot runs; `content_source`; `EmptyScene`.

**To do**
- **P1 debt:** photon time and vendor low-latency hooks for the latency markers; `kernel_top_jobs`, per-priority wait times and `kernel_invariants`; `#[plugin]`, `job!`.
- **P2 debt:** the game window taking pause and step from the studio's Play; frame pacing with the kernel's frame loop under the client (the client's frame is the redraw, capped at 0.1 s); starter scenes for templates.
- **P3:** network and render phases, `TickTime`, `nudge_time_scale`, latency priorities.
- **P4 (v2):** work-stealing per-priority deques, borrow-safe `scope`, `spawn_after`, async jobs, pipelined frames, pacer with late input sampling, server tick loop, hybrid-core topology; more than one window or view.
- **P7 (v3):** console topologies, fiber waits, NUMA-aware stealing, job-graph caching, critical-path reports.

#### 2. Memory: `euc_memory` (L0)

Roadmap: P1 **v1** · P2 ↑ · P3 ↑ · P4 v2 budgets per subsystem · P5 ↑ · P6 ↑ · P7 v3

**Done**
- `Arena` with fixed capacity and correct over-alignment; `Pool`; `FrameArena`.
- Tagged budgets that work before `MemorySystem::init`.
- `CountingAllocator` (opt-in `GlobalAlloc`, not installed by the crate).
- `AlignedBlock`: tagged, zeroed, over-aligned blocks (64 B to page size) for ECS chunks.

**To do**
- **P1 debt:** a wrapped mimalloc-class global backend with large-allocation headers; `VirtualRange` frame arenas (virtual-memory commits); pressure, guards and leak sampling.
- **P4 (v2):** forked backend with per-tag segments, VM bump allocator, magazine pools, per-cell arenas for streaming, per-subsystem budgets.
- **P5:** console page providers; large pages on servers.
- **P6–P7 (v3):** predictive pressure from world partition, per-crate budgets in CI, unified CPU/GPU budget view.

#### 3. Math: `euc_math` (L0)

Roadmap: P1 **v1** · P2 ↑ 3D · P3 ↑ determinism, quantisation · P4 v2 `f64` world · P5 ↑ · P6 ↑ · P7 v3

**Done**
- 2D and 3D vectors, quaternions, transforms, AABBs, `f64` world positions, PCG32 `Rng` streams.
- `Vec4`, `Vec3A`, `Mat3` and `Mat4` with reverse-Z projections, `look_to_rh` and inverse; the renderer uses them (REND-01).
- `Noise`: seeded value, Perlin and simplex noise in 2D and 3D, fBm and domain warp, from a lattice hash (no tables), pinned by golden values (MATH-03).
- `Spline`: centripetal Catmull-Rom and cubic Bézier, a Gauss-Legendre arc-length table, `t_at_distance` and rotation-minimising frames, anchored at a `WorldPos` (MATH-04).
- `math.strict` applied at boot by the client; a debug check that the sim thread's FP environment (FTZ, DAZ, rounding) was not changed.

**To do**
- **P1 debt:** OpenSimplex2, Worley noise, `f64` noise inputs and the 8-wide batch API; Hermite and uniform B-spline curves, closed curves and closest point; the noise and spline benchmarks.
- **P2 debt (v1 contents, P1–P3 window):** SIMD and SoA kernels, agent surface.
- **P3:** strict (cross-platform deterministic) mode via `libm`, fixed point, network quantisers.
- **P4 (v2):** `DAabb`, `f64` world; forked core types, correctly-rounded trig, intrinsic SoA kernels, fixed-point rollback types.
- **P7 (v3):** determinism matrix across PC, consoles, ARM and WASM; wider SIMD.

#### 4. ECS: `euc_ecs` (L0)

Roadmap: P1 **v1** · P2 ↑ · P3 ↑ rollback snapshots · P4 v2 · P5 ↑ · P6 ↑ · P7 v3

**Done**
- Archetype tables (16 KB chunks, 64-byte aligned on memory's `AlignedBlock`, ECS-05), sparse sets, generational entities, resources, change ticks, deferred commands, double-buffered events, seven schedules, `ChildOf` cascade.
- RON snapshots and an uncompressed `MSNP` binary snapshot; system graph on the agent surface.
- Systems declare reads and writes; `add_system_before`/`after`; the parallel mode plans conflict-free waves; `map_parallel` on kernel jobs.
- Typed queries (ECS-02): `QueryState<D, F>` over `Entity`, `&T`, `&mut T`, `Option` and tuples, with `With`, `Without`, `Added` and `Changed`, cached archetype matches, sparse components, `get` and `for_each_chunk`, all without `unsafe`. Columns keep added and changed ticks; `entities_with` is deprecated.
- Function systems (ECS-03): `add_fn_system` takes functions whose `Query`, `Res`, `ResMut`, `Commands`, `EventReader`, `EventWriter` and `Local` parameters declare their access; the planner reads it, conflicting parameters are refused, and commands apply in system order at the sync point.
- Parallel waves (ECS-04): `ExecutorMode::Parallel` with `set_job_system` runs a wave's function systems at once on kernel jobs, without `unsafe`; both modes give the same snapshot.
- Entity reservation (ECS-06): `reserve_entity(&self)` and `Commands::spawn` reserve ids without a lock; they come alive at the sync point, and deterministic runs always get the same ids.
- Reflected components (ECS-07): `register_reflect`, `get_value` and `set_value` by name; snapshots and the MCP `ecs_set`/`ecs_query` carry them.
- Benchmarks (ECS-08): the budget table's `bench_*` rows as ignored perf-gate tests in `tests/bench.rs`, with the standard fixtures smoke-tested at 10,000 entities.
- A headless world on a kernel `App` runs 10,000 fixed ticks with structural changes, and one seed always gives the same snapshot hash (`tests/headless.rs`).

**To do**
- **P1 debt:** iteration, spawn and snapshot are past their hard limits in the perf-gate benchmarks (ECS-08); a parallel query iterator; benchmarks proven on the console-baseline machine; Miri (not published for toolchain 1.99.0).
- **P3:** rollback-grade snapshots, with compression once the zstd licence is chosen; `EntityGuid` and its index.
- **P4 (v2):** in-house chunked storage, deterministic scheduler, per-world budgets.
- **P5–P7 (v3):** `Relation<R>` (pairs, wildcard queries), GPU-mirrored columns, cross-shard handoff.

#### 5. Platform: `euc_platform` (L0)

Roadmap: P1 **v1** desktop · P2 ↑ gamepads · P3 ↑ raw high-poll input · P4 ↑ · P5 ↑ first console · P6 ↑ · P7 v3 all platforms

**Done**
- Window description, winit attributes, keyboard, mouse, timers, dynamic libraries.
- Gamepads through gilrs: hot-plug, buttons, sticks, triggers, dual-motor rumble.
- `RawInput` timestamped ring with device events, injection and `drain_until`.
- Display settings: monitors, modes, apply to a window.
- `known_dir`, `read_file`, `write_atomic`.
- In-process crash handler (PLAT-02): panics and Unix crash signals write a `CrashReport` without allocating in the signal handler; hang watchdog (PLAT-03).

**To do**
- **P1 debt:** Windows crash handler, crash hooks for the log tail, text input and IME, clipboard, file dialogs, power events.
- **P3:** raw input thread at high poll rates, raw mouse on every OS, adaptive triggers, out-of-process crash dumps.
- **P5:** first console backend (`euc_platform_<console>`), Steam Deck profile, native audio devices.
- **P7 (v3):** every shipping platform on in-house backends.
- Note: gamepads need `libudev` on Linux to build.

#### 6. Reflection: `euc_reflect` (L0)

Roadmap: P1 **v1** · P2 ↑ editor hints · P3 ↑ replication attributes · P4 v2 · P5 ↑ · P6 ↑ · P7 v3

**Done**
- `#[derive(Reflect)]` in `euc_reflect_macros` for structs, tuple and unit structs and enums, with `skip`, `default`, `rename`, opaque `attr(...)` and `hint(...)` attributes (REFL-02, REFL-03). `derive_reflect!` stays as a deprecated alias.
- `TypeInfo`, `FieldInfo`, `VariantInfo` and `Attr` describe a type without a value; `TypeRegistry` lists types in name order (REFL-01). `u8`, `u16`, `u32`, `Vec<T>` and `Option<T>` implement `Reflect`.
- `EditorHint` (range, step, unit, tooltip, hidden, read-only) on fields, and `TypeInfo::json_schema` with `minimum`, `maximum`, `description` and `readOnly` (REFL-03).
- RON, a hardened binary `Value` codec, typed cvars, JSON Schema export.
- `Value` with `I64`, `F64`, `Enum`; the `patch` module (diff, apply, invert, to and from JSON), used for editor undo.

**To do**
- **P1:** the studio's inspector reads `EditorHint` (SHELL-03; it reads settings schemas today).
- **P3:** replication attributes (`#[replicated]`/`#[net]` as opaque `Attr`s), `#[script_api]` and function reflection.
- **P4 (v2):** migrations, `LocKey`, in-house text codecs, registry re-seal on hot reload.
- **P5–P7 (v3):** schema packages for WASM mods, compile-fail tests for field-id reuse.

#### 7. Diagnostics: `euc_diagnostics` (L0)

Roadmap: P1 **v1** · P2 ↑ GPU profiling · P3 ↑ net metrics · P4 v2 · P5 ↑ · P6 ↑ · P7 v3

**Done**
- Tracing init, log ring that drops Debug first, `log_capture()` for the studio's output log.
- Counters, gauges, histograms, `profile_scope!`, `euc_check!`/`euc_invariant!`, budget monitors, debug lines.
- `CrashReport` (JSON: build id, session, kind, message, thread, frames, log tail, time) in `crashes/<session>/`, with `by_session`; an allocation-free crash tail.
- `TracyProfiler`, the kernel's `ProfilerHooks`: jobs, waits, parks and frames in Tracy and `trace.json`.
- `euc.kernel.latency.*` gauges from the kernel's latency markers (`publish_latency`).
- Memory's and math's adapters: `euc.mem.*` and `euc.math.*` gauges, and the `mem.leak_sample_rate` and `math.strict` cvars.

**To do**
- **P1 debt:** `math.*` and `mem.*` agent commands; measure the shipping tax; the phase game's overlay (waits on a game).
- **P2 debt:** GPU spans on the shared timeline (lighting and materials report pass timings through their own handles only).
- **P3:** net metrics registry for transport's `euc.net.*`.
- **P4 (v2):** overlay pages, capture sessions as CI artifacts, per-tag memory rows.
- **P5–P7 (v3):** rolling capture ring, breach diffs for agents.

### Assets

#### 8. Asset pipeline: `euc_asset_pipeline` (L1)

Roadmap: P1 S loose files · P2 **v1** · P3 ↑ · P4 v2 cook farm, DDC · P5 ↑ · P6 ↑ · P7 v3

**Done**
- glTF 2.0 and GLB into a scene IR (hierarchy, meshes, PBR materials, images, skins, animations); generated normals and MikkTSpace-style tangents.
- FBX through ufbx in a worker process; PNG, EXR, WAV decode with size limits.
- meshoptimizer, `MSH2` mesh cook, mips, BC7 (mode 6) and BC5, RGBA16F for HDR, quantised animation clips.
- Local DDC with hash checks and LRU eviction; parallel `Cooker` for `editor`, `pc-client`, `pc-server`; budget rules; release cook refuses unapproved content; hot reload; `eucalyptus-cook`.
- `Content` loads cooked `content.mpak` or loose `content/` with the same calls.

**To do**
- **P2–P3 (v1 window):** BC6H; partitioned BC7 modes; JPEG, KTX2, OBJ; FBX textures and morph targets; meshlets; audio encoding; agent surface; reports; `cook.max_memory_gb`, `cook.execution`, `cook.verify_sample_pct`; fuzz jobs; uploading cooked compressed blocks to the GPU instead of decoding to RGBA8 on the CPU.
- **P4 (v2):** shared DDC (REAPI), cook farm, double-cook determinism sandbox, GPU processors, RDO encoding, streaming glTF import; streaming mips and mesh levels by distance (with IO).
- **P5:** ASTC for consoles.
- **P6–P7 (v3):** in-house cache service, predictive pre-cook.
- **Unscheduled, waits on a licence decision:** OpenUSD, Alembic. Tangents match MikkTSpace's method but are not bit-identical.

#### 9. IO and streaming: `euc_io` (L1)

Roadmap: P1 S sync loads · P2 **v1** async · P3 ↑ packages · P4 v2 deadline streaming · P5 ↑ · P6 ↑ · P7 v3

**Done**
- `Io` with five priority classes, deadlines, aging, a critical reserve, cancellation, reprioritising, stats.
- `.mpak` v1: 4 KiB blocks, sorted TOC, xxh3 block hashes, blake3 Merkle root, hostile-header checks.
- `Vfs` mount stack (package, loose, memory, mod); `ResidencyManager` with per-category budgets, LRU eviction, pins, memory pressure.
- Every game's content loads through it at run time; a game's package plays from its `.mpak`.

**To do**
- **P2–P3 (v1):** io_uring, IOCP and dispatch adapters; CPU codecs (zstd, once its licence is chosen); package signing; read coalescing.
- **P4 (v2):** streaming texture mips and mesh levels by distance (today `Content` reads whole assets at load); GPU decompression (GDeflate); DirectStorage backend (optional, licence pending); prefetch bandwidth limits and governor; device simulation; the overlay.
- **P6:** patch and DLC packages.
- **P6–P7 (v3):** console paths, read-only mod mount, networked streaming.

#### 10. Asset database: `euc_asset_db` (L1)

Roadmap: P1 S · P2 **v1** generated-asset provenance · P3 ↑ · P4 ↑ generated props, foliage · P5 v2 provenance at scale · P6 ↑ · P7 v3

**Done**
- UUIDv7 ids in `.meta` sidecars, duplicate repair, orphans, sub-asset ids, move redirects.
- Hard, soft and build dependency edges with cycle checks.
- Structured provenance (human, agent, generated, third-party) with SPDX licences and single-person approval; source-list import and checks; `eucalyptus-cook provenance`.
- Queries, BM25 search, validation rules run on save, import, cook and ship; budget profiles by type and path.
- Marking a task done approves its asset batch under the person's name.

**To do**
- **P2–P4 (v1):** on-disk index cache (rebuilt from `.meta` on open today), `.mreg`, built-in placeholder fallbacks, semantic search, agent surface; generate `CREDITS.md` (hand-written today); budget the crane and pool by real geometry instead of scene-file size.
- **P4:** provenance for generated props and foliage.
- **P5 (v2):** asset-aware tokenizer, incremental SCC, branch-switch fast path, 5M-asset budgets.
- **P7 (v3):** shared team index service, signed provenance attestations, duplicate detection.

### World

#### 11. World partition: none yet (L3)

Roadmap: P1 — · P2 — · P3 — · P4 **v1** · P5 v2 interiors, data layers · P6 ↑ server interest grid · P7 v3

**Done:** not started.

**To do**
- **P4 (v1):** loose grid, planner with prediction, cell state machine, sliced activation, `rstar` index, meshopt HLOD, origin rebasing, data layers, level instances.
- **P5 (v2):** interiors and portals, in-house incremental index, scene-aware HLOD with night emissive masks.
- **P6:** batched server cell-membership query for 150 clients.
- **P7 (v3):** vertical slabs, manifest paging, per-shard cell sets.

#### 12. Terrain and foliage: none yet (L3)

Roadmap: P1–P3 — · P4 **v1** · P5 ↑ · P6 v2 Zone frame · P7 v3

**Done:** not started.

**To do**
- **P4 (v1):** CDLOD tiles, 8-layer weights, VT composition, splines with junctions, persistent and GPU ground-cover foliage, impostors, collision, nav and surface exports, editor data model.
- **P6 (v2):** mesh-shader terrain, GPU VT ranking, virtualised foliage, snow and mud deformation.
- **P7 (v3):** voxel/SDF patches, micro-displacement, seasonal foliage.

#### 13. Procedural generation: none yet (L3)

Roadmap: P1–P3 — · P4 **v1** terrain, roads · P5 v2 city, buildings · P6 ↑ · P7 v3

**Done:** not started.

**To do**
- **P4 (v1):** graph runtime, tiled evaluator, proc DDC, terrain, erosion, biome, scatter and road nodes, bake and overrides.
- **P5 (v2):** city layout, shape grammars, interiors (constraints and WFC), dressing, GPU erosion.
- **P7 (v3):** layout priors from approved districts, agent graph authoring, fast whole-world regeneration.

#### 14. Time and weather: `euc_weather` (L3)

Roadmap: P1 — · P2 S wind field · P3 (unchanged) · P4 **v1** · P5 ↑ · P6 ↑ networked · P7 v3

**Done**
- `WindField`: base wind, a 1/7 power-law height profile, deterministic gusts and turbulence; pure `sample` and `sample_batch`; `WindProfile` from RON; `set_gust_boost`.

**To do**
- **P4 (v1):** clock and calendar, sun and moon, regions, weather states and fronts, overrides, coarse wetness, 1 Hz snapshot, settings (there are no wind settings yet).
- **P5:** clipmap, `ShelterMask`, seasons, snow cover.
- **P6:** replication, `LightningStrike`, competitive weather lock.
- **P7 (v3):** 10,240 regions, altitude wind for clouds, local sources.

### Rendering

#### 15. RHI: `euc_rhi` (L2)

Roadmap: P1 **v1** `wgpu` · P2 ↑ · P3 ↑ low-latency present · P4 v2 native backends, bindless · P5 ↑ ray tracing · P6 ↑ · P7 v3 consoles

**Done**
- `wgpu` behind generational handles with deferred destruction; adapters with `DeviceCaps`; software Vulkan fallback.
- `PipelineCache` (content-hash keyed, background compile, broken shaders fail softly).
- Render and compute passes, direct, indexed, indirect and multi-draw, dispatches, copies, timestamps, markers; explicit barrier lists validated against tracked state.
- Queue serials, fences, sync and async readback; swapchain present-mode mapping; `rhi.max_frames_in_flight` live.
- `run_timed_pass` for the GPU probe; studio egui path behind a feature games do not link.

**To do**
- **P2 debt:** apply `rhi.present_mode` to the swapchain (read but unused); the on-disk pipeline cache `rhi.pso_cache_path` (packaging's warm-up only lasts one launch without it).
- **P3:** vendor low-latency present modes, the staging ring, GPU breadcrumbs.
- **P4 (v2):** native Vulkan, D3D12 and Metal; real split barriers and aliasing heaps; separate async compute and copy queues; bindless descriptor heap; mesh shaders; adapter memory reporting (always 0 through `wgpu`); device-lost recovery.
- **P5:** ray tracing pipelines and ray query.
- **P6–P7 (v3):** console backends, work graphs, sampler feedback.

#### 16. Renderer: `euc_renderer` (L3)

Roadmap: P1 S 2D passes · P2 **v1** render graph · P3 ↑ · P4 v2 GPU scene, virtual texturing · P5 ↑ · P6 ↑ · P7 v3

**Done**
- `RenderGraph` with insertion points, ordering, culling, versioning, hazard reports, transient aliasing, split barriers, heap limit, history pairs.
- Main, shadow, capture and editor views with reverse-Z; camera-relative origin.
- `GpuScene` with change-only uploads; `MeshPool` with LODs and tangents.
- `RenderFeature` with declared resource uses and automatic ordering; deferred 3D path with a thin G-buffer; debug views; 2D camera and sprite batch.
- Matrices are `euc_math::Mat4` (REND-01); `euc_renderer::math` keeps the reverse-Z projections, the view and instance matrices, `look_rotation` and the `Mat4Ext` GPU helpers.

**To do**
- **P2–P3 (v1):** visibility buffer with material classification and binning (`visbuffer`, the default `r.pipeline`, falls back to `deferred`); `forward3d`; translucency; wireframe, cluster id, mip level debug views and the GPU timings overlay; the `render.*` agent surface and the studio map; glow as a `euc_post` feature; tangents for skinned vertices.
- **P4 (v2):** async compute scheduling, compact static instances, scatter uploads, virtual texturing, aliasing heaps (with RHI v2).
- **P7 (v3):** GPU-generated passes, sampler-feedback VT.

#### 17. Geometry: `euc_geometry` (L3)

Roadmap: P1 — · P2 **v1** instancing, culling · P3 ↑ · P4 v2 virtualised geometry · P5 ↑ · P6 ↑ · P7 v3

**Done**
- `CullingFeature`: per-view GPU frustum and previous-frame HZB culling, discrete LOD by projected error, compacted indirect draws for static and skinned bins, HZB build, shadow-view culling.
- `CullStatsReader`; CPU mirrors of frustum, depth pyramid and LOD; `geo.error_threshold_px` live.

**To do**
- **P2–P3 (v1 contents, not counted by the P2 row):** meshlets and the cluster builder (`euc_geometry_build`, `ClusterMesh`); compute skinning (`geo.skinning_method`); `geo.freeze_culling`, `geo.debug_view` and the rest of the `geo.*` surface.
- **P4 (v2):** two-pass occlusion (an instance can pop in a frame late today), cluster DAG, streamed pages, software raster, mesh shading, imposters.
- **P6–P7 (v3):** work-graph traversal, micro-geometry.

#### 18. Materials and shaders: `euc_materials` (L3)

Roadmap: P1 S sprite shaders · P2 **v1** material graph · P3 ↑ PSO precompile · P4 ↑ terrain domain · P5 v2 layered BSDF · P6 ↑ · P7 v3

**Done**
- Material graph compiled to WGSL (PBR node library), errors by node and pin, source-mapped WGSL errors.
- `Material` and `MaterialInstance` from RON; per-instance parameter blocks; standard PBR material from glTF data.
- G-buffer drawing of opaque and masked instances, static and skinned; tangent and screen-derivative normal frames.
- Permutation budgets; PSO cache; cooked PSO manifest and `.mpso` blobs; GPU-less `PsoCook`; `euc-materials pso-payload`; first-launch warm-up.
- Hot reload keeping the last good pipeline; fallback material while compiling; `r.mat.debug_bins`.

**To do**
- **P2–P3 (v1):** a forward pass so translucent materials draw; masked shadows; a G-buffer occlusion channel and UV set 1; per-entity overrides in the GPU scene; removing materials at run time; the `mat.*` agent surface.
- **P3:** PSO precompile hardened for the deck.
- **P4:** terrain domain; bindless parameters; visibility-buffer classify and resolve; Slang codegen and `ShaderCompiler` with SPIR-V, DXIL and MetalLib (with RHI v2).
- **P5 (v2):** layered BSDF, character shading models; decal, volume, post, UI and particle domains.
- **P7 (v3):** hit-lighting permutations.

#### 19. Character rendering: `euc_char_render` (L3)

Roadmap: P1 — · P2 S Troy · P3 **v1** the deck's cast · P4 ↑ · P5 v2 skin, hair, crowds · P6 ↑ 150-participant LOD · P7 v3

**Done**
- GPU linear-blend skinning compute pass with motion vectors; G-buffer and shadow draws with the standard material.
- Pose-following bounding spheres, per-view frustum checks, draw counts.
- `Characters` handle taking animation palettes directly; screen-door fade; CPU skinning oracle.

**To do**
- **P3 (v1):** pre-integrated skin, eye and teeth shading; blendshapes; `CharacterLodChain`; occlusion culling and LOD of characters; skipping skinning no view sees; dual-quaternion skinning; ECS extraction; `r.char.*` settings and the `char.*` surface.
- **P5 (v2):** subsurface blur, hair strands, `CrowdRenderBatch` with animation textures, impostors, cloth rendering, 1,000 pedestrians.
- **P6:** 150-participant LOD policy.
- **P7 (v3):** 2,000 pedestrians, fur, wrinkle maps.

#### 20. Lighting and GI: `euc_lighting` (L3)

Roadmap: P1 — · P2 **v1** direct, shadows, screen-space GI · P3 ↑ · P4 ↑ real-time GI, VSM · P5 v2 RT GI, night city · P6 ↑ · P7 v3

**Done**
- Point, spot, directional and sky lights in physical units, read from the ECS.
- GPU clustered light assignment (matches the CPU oracle); GGX/Lambert deferred resolve.
- Stabilised sun cascades with PCF; spot and point shadow maps; GTAO; one-bounce SSGI with temporal and à-trous denoisers; L2 SH probe volumes with a file format and a baker.
- GPU pass timings; all 15 read settings live; GPU tests on lavapipe.

**To do**
- **P2–P4 (v1 window):** contact shadows; SSR; slope-scaled raster bias; half-resolution GTAO and SVGF; path-traced reference; probe relighting and placement tools; `euc_lighting_bake` split; the `light.*` agent surface and editor panels; budgets measured on real GPUs (only lavapipe timings exist).
- **P4:** virtual shadow maps with caching, SDF-traced real-time GI (surface and radiance caches), baked lightmaps (`r.shadow.method baked`); shadowed directional lights past the first.
- **P5 (v2):** hardware RT GI, shadows and reflections; ReSTIR DI; night-city light aggregation; area, IES and emissive-mesh lights.
- **P7 (v3):** path-traced tier with ReSTIR GI, ML denoiser.

#### 21. Environment rendering: `euc_env_render` (L3)

Roadmap: P1 — · P2 S sky · P3 ↑ · P4 **v1** atmosphere, clouds, dust · P5 v2 the Drink, rain · P6 ↑ · P7 v3

**Done**
- GPU analytic sky and height fog in one pass after lighting, following lighting's sun and feeding its sky ambient; sky brightness modes; CPU references matched by GPU tests.
- Wind from the weather field; `WindVolume` on the CPU.

**To do**
- **P4 (v1):** Hillaire sky LUTs, aerial perspective, moon and stars, sky SH and cubemap capture, cloud layers, froxel fog with dust, wind volume as a GPU texture, `r.env.*` settings (none are read yet).
- **P5 (v2):** water (`euc_env_water`, `WaterQuery`), rain, wetness and puddles, weather surface effects.
- **P7 (v3):** spectral sky, storm-scale clouds.

#### 22. Post and upscaling: `euc_post` (L3)

Roadmap: P1 S simple glow · P2 **v1** TAA, tonemap · P3 ↑ competitive mode · P4 v2 upscalers, dynamic resolution · P5 ↑ · P6 ↑ · P7 v3

**Done**
- Halton jitter contract; TAA with closest-depth reprojection, Catmull-Rom history, YCoCg variance clipping, disocclusion.
- Histogram auto exposure (metering modes, adaptation), manual and physical camera.
- Bloom chain; baked colour-grading LUT with AgX, ACES fitted and PBR Neutral, `.cube` LUTs; CPU references for each.

**To do**
- **P2–P3 (v1):** TAAU and `r.post.scale`; lens basics; sharpening; post volumes and per-camera overrides; accessibility filters and the flash limiter.
- **P3:** competitive profile rules; DRS and latency overlays.
- **P4 (v2):** `Upscaler` trait and plugins, DRS, HDR output, depth of field, motion blur, wider-gamut grading, GPU LUT bake.
- **P5:** in-house ML upscaler.
- **P7 (v3):** frame interpolation, perceptual DRS.

#### 23. VFX: `euc_vfx` (L3)

Roadmap: P1 S 2D particles · P2 **v1** · P3 ↑ impacts, tracers · P4 ↑ dust, spray · P5 v2 explosions, fire · P6 ↑ · P7 v3

**Done**
- Versioned `.mvfx` effects checked on compile; fixed 60 Hz GPU simulation with depth collision; bitonic-sorted soft sprites in the HDR scene.
- Seeded, frame-rate-independent spawns; paged particle heap sized from device limits; per-category budgets with significance culling; CPU 2D particles.

**To do**
- **P2–P4 (v1):** the graph model and compiler (`euc_vfx_graph`, fused kernels); user parameters; entity attachment and auto-stop; ECS events; lit particles; flipbook, ribbon, mesh and volume renderers; decals and `DecalPool`; VFX lights; frustum culling; interpolation between steps; LOD changes for running effects; `vfx.debug_view` and the `vfx.*` surface.
- **P3:** `ImpactTable`, weapon FX, CPU simulation target and determinism, off-screen collision through physics, low-res translucency, OIT.
- **P4:** weather particles, dust and spray.
- **P5 (v2):** explosions, fire, sparse-grid smoke, VDB volumes.
- **P7 (v3):** work-graph spawning.

### Simulation

#### 24. Physics: `euc_physics` (L2)

Roadmap: P1 S planar collisions · P2 **v1** · P3 ↑ rewind, batched queries, determinism · P4 v2 large world, CCD · P5 ↑ cloth, ragdolls · P6 ↑ · P7 v3

**Done**
- rapier3d 0.36 with enhanced determinism, fixed tick with substeps; dynamic, kinematic and static bodies; spheres to heightfields; sensors; material table; 64 layers.
- Breakable fixed, revolute, prismatic, spherical and distance joints; ordered `CollisionEvent`s.
- `SceneQuery` snapshot: raycasts, batched raycasts on jobs, sweeps, overlaps, closest point; `move_and_slide`; `body_move` for riding platforms.
- ECS sync plugin; `f64` world origin; bit-exact snapshot restore; replay hashes match across 0, 1, 2 and 4 workers.

**To do**
- **P3:** rewind buffers and `step_subset`; binary snapshot format and filter; allocation-free queries and Morton-ordered batch rays; debug draw; `physics.max_active_bodies`; agent surface.
- **P4 (v2):** region islands and seams; moving a live world's origin; collider cooking; D6 joints; swept CCD; vehicle hooks; the in-house backend (`physics.backend = engine` is not implemented; rapier is always used).
- **P5:** XPBD cloth and ragdolls, destruction hooks.
- **P7 (v3):** articulations, GPU cloth and debris, cross-shard handoff.

#### 25. Vehicles: none yet (L3)

Roadmap: P1–P3 — · P4 **v1** ute, bike, emu mount · P5 ↑ tier A list, tinnies · P6 v2 networked in a session · P7 v3 the plane

**Done:** not started.

**To do**
- **P4 (v1):** ute, dirt bike, billy cart, haul-road traffic, the emu mount; brush tyres, drivetrain, assists, aero, damage, LOD, net state (8-client soak), AI riders, tuning panel; 150 active vehicles.
- **P5:** the tier A list, tinnies, Redline pursuit inputs, 400 active vehicles.
- **P6 (v2):** networked at session scale with prediction, tyre wear, slipstream.
- **P7 (v3):** fixed-wing plane, 800 vehicles.

#### 26. Destruction: none yet (L3)

Roadmap: P1–P4 — · P5 **v1** · P6 v2 networked · P7 v3

**Done:** not started.

**To do**
- **P5 (v1):** cook-time fracture, support graphs, dormant and active runtime, damage, progressive collapse, debris pooling, persistence, events, editor tools.
- **P6 (v2):** `DestructionLog` with replay and late join, rewind-relevant chunks, vehicle deformation.
- **P7 (v3):** persistent destruction across shards.

#### 27. Animation: `euc_animation` (L3)

Roadmap: P1 — · P2 **v1** · P3 ↑ net sync, aim offsets · P4 ↑ driving · P5 v2 motion matching, crowd LOD · P6 ↑ · P7 v3

**Done**
- `Skeleton` from imported skins; `AnimClip` from imported or compressed clips; allocation-free sampling; `Pose` and camera-relative `SkinningPalette`.
- `AnimGraph` RON assets: parameters with easing, clips, 1D/2D blend spaces, lerp, additive and masked layers, state machines with crossfades.
- Speed-synced in-place clips, root-motion deltas, once-per-crossing notifies.
- `TwoBoneIk`; `FootIk` with sole clamp and narrow-support handling; `AnimationPlugin` on the fixed tick after physics; deterministic across worker counts.

**To do**
- **P2–P4 (v1):** clip and graph cook processors and graph hot reload; ACL variable bit rate, `.mclip`, notifies in the cooked clip; root-motion yaw in gameplay; batched foot probes; nested state machines resetting on re-entry; debug views, `euc.animation.*` spans, agent surface, `Reflect` on runtime types.
- **P3:** `AnimNetState` (carrying eased values), aim offsets, montages and slots, look-at and hand IK.
- **P4:** driving, mount, dismount and rider lean; sockets and retargeting; warp targets.
- **P5 (v2):** motion matching, crowd phase-only LOD, physical animation, FABRIK and full-body IK, facial weights and lipsync.
- **P7 (v3):** learned projection, 2,000 phase-only pedestrians.

### Audio

#### 28. Audio engine: `euc_audio` (L2)

Roadmap: P1 **v1** · P2 ↑ 3D · P3 ↑ gunshot readability · P4 ↑ vehicles, propagation · P5 v2 acoustics, adaptive music · P6 ↑ voice playback · P7 v3

**Done**
- Sound events from RON banks with random, sequence, layer and switch containers, variations, limits, cooldowns, captions.
- 3D: attenuation curves, air absorption, cones, Doppler, stereo, 5.1, 7.1.4 and headphone panning.
- Voice management with stealing and virtual voices; parameters driving events and buses; `post_at_tick`.
- Allocation-free mixer on a cpal device thread or headless; mono, night mode, focus mute, bus volumes.

**To do**
- **P2 debt (v1.x):** streaming decode and media decoding (callers hand in PCM today); bank import through the asset pipeline; `snd.debug_view`; raised device-thread priority; Miri or loom on the lock-free queue.
- **P3 (cue bar):** HRTF for 64 voices, direct-path occlusion, distance bands, duck cap, 30 ms marker.
- **P4:** vehicle loops from telemetry, early portal propagation.
- **P5 (v2):** music system, reverb zones, baked probes, Ambisonic beds, per-locale dialogue banks, native `AudioDevice`, `euc_audio_types`.
- **P6:** voice playback and microphone capture.
- **P7 (v3):** higher-order propagation.

### Game AI

#### 29. Navigation: `euc_nav` (L3)

Roadmap: P1 — · P2 S · P3 **v1** bots · P4 ↑ lane graph · P5 v2 crowds, dynamic tiles · P6 ↑ · P7 v3

**Done**
- `bake_tile` from 3D triangles (heightfield, slope, step, clearance, erosion, convex polygons, portals).
- `.mnav` save and load; `NavMesh` nearest polygon, A* with a 3D funnel, random points, reachability, area lookup.

**To do**
- **P3 (v1):** `euc_nav_build` split; watershed regions and contours; detail mesh; BV-tree; tile stitching; nav links and doors; raycasts; sliced and hierarchical queries through `PathRequests`; crowds and avoidance; agent surface; `nav.*` settings (none read yet).
- **P4:** lane graph for traffic.
- **P5 (v2):** in-house generator, dynamic obstacles and tile rebuild, area marking, sidewalks, HPA*, flow fields.
- **P7 (v3):** flight and water navigation.

#### 30. Behaviour: `euc_behavior` (L3)

Roadmap: P1 — · P2 S · P3 **v1** combat bots · P4 ↑ · P5 v2 perception, squads, LLM intent · P6 ↑ · P7 v3

**Done**
- `ResponseCurve` (linear, logistic, exponential, piecewise) and `CrowdScore::judge`. Combat is off.

**To do**
- **P3 (v1):** brain runtime with scheduler and LOD intervals, behaviour trees, HSM, blackboard, perception with batched rays, cover and EQS, squads and attack tokens, combat bots, debugger.
- **P5 (v2):** utility sets, GOAP, smart objects, threat maps, AI LOD, the on-device intent layer through `euc_inference` (needs a person's approval).
- **P6:** server bot fill for sessions of 48 or fewer at 128 Hz.
- **P7 (v3):** bot fill at 150 players, persistent NPC memory.

#### 31. Population: none yet (L3)

Roadmap: P1–P3 — · P4 **v1** haul-road traffic · P5 v2 pedestrians, Redline, schedules · P6 (unchanged) · P7 v3

**Done:** not started.

**To do**
- **P4 (v1):** traffic only: 150 vehicles, signals, parking, ≤ 1 ms.
- **P5 (v2):** pedestrians, schedules, police (Redline), wildlife; 1,000 pedestrians and 400 vehicles.
- **P7 (v3):** 2,000 pedestrians, 800 vehicles, 100k+ virtual agents.

### Gameplay

#### 32. Input: `euc_input` (L2)

Roadmap: P1 **v1** · P2 ↑ contexts, gamepad · P3 ↑ timestamped `InputFrame`, aim assist · P4 ↑ vehicle controls · P5 ↑ · P6 v2 competitive tuning · P7 v3

**Done**
- Button, 1D and 2D actions; triggers and modifiers; contexts with priorities and consumption, from code or RON.
- Dead zones and response curves from settings; rebinding with conflicts, presets and binding profiles.
- `HapticsPlayer` with prioritised effects, `HapticCue`, `LowWarning`; `DeviceManager`.
- Bit-identical recording and replay; `InputPlugin` in the kernel's input phase.

**To do**
- **P1 debt:** `InputFrame` with a prototype codec and the agent surface (P1 v1 contents).
- **P3:** bit-packed network frames, sub-tick timing, aim assist with server audit, gyro and flick stick, mouse cm/360 and DPI, late latch, latency markers, `HapticEffect` as an asset with per-motor envelopes, adaptive triggers.
- **P4:** vehicle and emu controls.
- **P5:** accessibility options, input glyphs.
- **P6 (v2):** competitive tuning, split-screen.
- **P7 (v3):** server batch decode, latency rig in CI.

#### 33. Gameplay framework: `euc_gameplay` (L4)

Roadmap: P1 S the pot · P2 **v1** climb and jump · P3 ↑ the spanner, predicted hits · P4 ↑ mount, race rules, replays, photo mode · P5 v2 inventory, saves, interaction · P6 ↑ race sessions, Count Night · P7 v3

**Done**
- `PlayerController`, `Pawn`, possession, `GameMode` with `FreeRoam`; `MoveIntent` from input, bots or replays.
- `CharacterMovement` capsule: walk, sprint, crouch, slide, jump and fall with coyote time and buffer, vault and mantle, climb with stamina (hang when empty), ladders; `External` mode.
- Riding kinematic bodies; data-driven `MovementParams` from `.move.ron` with cvars; root motion input.
- Third-person camera rig, checkpoints and respawn, checked saves, greybox traversal harness.

**To do**
- **P1:** the pot and a saved night's take for a P1 game (game content; waits on the game).
- **P2–P4 (v1):** the `.msav` section format (zstd and reflect binary) with `write_atomic` (saves are JSON today); riding a moving wall or ladder while climbing it; agent surface.
- **P3:** weapons and the hit pipeline, damage, attributes, abilities, prediction and reconciliation, teams and spectating.
- **P4:** the emu mount and enter and exit, vehicle seats, race rules, replay viewer, photo mode; cell deltas from world partition.
- **P5 (v2):** inventory, interaction, wanted heat, world-state saves, spawn system; prone, swim, dive, parachute, freefall, ragdoll and custom modes.
- **P6:** session join and leave, crew seats, race spectating, Count Night.
- **P7 (v3):** batched movement, online persistence.

#### 34. Scripting: `euc_script` (L4)

Roadmap: P1 S Rust hot reload · P2 **v1** visual scripting · P3 ↑ · P4 ↑ · P5 v2 WASM sandbox · P6 ↑ · P7 v3 mods

**Done**
- Versioned `.mgraph` visual scripts; `GraphCompiler` type checks and lowers to an IR; `ScriptHost` on the fixed tick with op budgets.
- Event, flow, variable, math and host get/set/call nodes; `world.wind`; hot reload keeping matching variables; fault policies.
- cdylib gameplay reload with an ECS RON snapshot.

**To do**
- **P1 debt:** the under-2 s reload on the P1 game (no game yet).
- **P2–P4 (v1):** `#[script_api]` macro and bindgen; the `emit_rust` back end; the `register`/`unregister` plugin ABI; graph debugger; type migration across a real game crate; reading `script.graph.interpret_in_pie`; agent surface.
- **P5 (v2):** WASM sandbox, WASM back end for graphs, mission scripting, mod loader, trial pipeline for agent code.
- **P7 (v3):** console AOT for mods, signed UGC.

#### 35. UI runtime: `euc_ui` (L4)

Roadmap: P1 S text, the pot · P2 **v1** menus, HUD · P3 ↑ mission HUD · P4 ↑ the fringe map · P5 v2 localisation, accessibility · P6 ↑ · P7 v3

**Done**
- Retained `UiTree`; style sheets with selectors, combinators and variables; flex and grid via taffy.
- swash text shaping into a glyph atlas with fallback, wrap, font lookup and text shadow; Ubuntu Light engine font.
- Widgets (text, button, toggle, slider, choice, list, panel, progress, image, `StickView`); reactive signals.
- Controller focus navigation, pointer input, screen stack, menu input bridge; string tables by `LocKey`.
- GPU draw at the renderer's UI point with a CPU reference rasteriser; HUD prompts, meters, toasts, subtitles, compass.

**To do**
- **P2–P4 (v1):** the `euc_ui_core` split; style inheritance; box shadows; `em` units; MSDF glyphs; templates; transitions; ECS and resource bindings; input glyph images; subtitle timing and line rules; captions; HDR paper white; per-layer draw lists; partial atlas uploads; golden captures; a measured GPU budget; debug overlay.
- **P3:** mission HUD (minimap, kill feed, hit markers, damage indicators, crosshair, waypoints, nameplates), session browser.
- **P4:** the board, the fringe map, race HUD.
- **P5 (v2):** ICU localisation for 10 languages, BiDi and RTL, text input and IME, accessibility and screen reader, pager and phone widgets; world-space UI.
- **P7 (v3):** world-space UI at city density.

#### 36. Player settings: `euc_settings` (L4)

Roadmap: P1 — · P2 **v1** display, presets, controls · P3 ↑ locks, look units, roam · P4 ↑ distance, foliage · P5 ↑ accessibility, HDR, console · P6 ↑ voice, telemetry · P7 v3

**Done**
- Machine and profile documents as versioned RON; safe-video fallback on a bad file; cvar application.
- Low to Ultra presets from row tiers; display stage, countdown, confirm and revert.
- GPU probe from adapter facts and the RHI's timed pass, cached by GPU name.
- Settings menu model and screen for any game; input application (dead zones, curves, invert, vibration, bindings); one-time P1 import.

**To do**
- **P2:** calibrate the timed-pass bands on the reference GPU (estimates today); first-launch card and brightness pattern; the controls page's rebind rows; the `settings.applied` event; agent surface. Adapter memory waits on RHI v2 (P4).
- **P3:** session locks, cm/360 and DPI, roaming.
- **P4:** view distance, foliage, motion blur, DOF, DRS, HDR rows.
- **P5:** accessibility, ray tracing, console presets.
- **P6:** voice and telemetry rows.
- **P7 (v3):** per-user profiles, suspend and restore, certification.

#### 37. Narrative and cinematics: `euc_narrative` (L4)

Roadmap: P1 — · P2 S the jump beat · P3 ↑ the apron beat · P4 ↑ race definitions · P5 **v2** missions, dialogue, sequencer · P6 ↑ weekly Swing Sheet, Count Night · P7 v3

**Done**
- Camera `Sequence` from versioned RON with shots, blends, cuts and checkpoints; `Sequencer` on the tick; `CinematicCamera`; `CameraBeat`.

**To do**
- **P3:** the apron beat that ends *Spanner*.
- **P4:** race and challenge definitions.
- **P5 (v2):** animation, audio, subtitle and event tracks; spline cameras and the streaming source; triggers; missions and the journal; dialogue; phone and pager messages; agent surface.
- **P6:** the weekly Swing Sheet board and the Count Night pager.
- **P7 (v3):** per-player journals, interruptible cinematics.

### Networking

All five networking modules are not started and are first needed in P3.

#### 38. Transport: none yet (L2)

Roadmap: P1–P2 — · P3 **v1** · P4 ↑ · P5 ↑ · P6 v2 · P7 v3

**To do**
- **P3 (v1):** sans-IO core (or a wrapped crate behind the engine API), portable sockets, tokens, channels, network conditioner, loopback, QUIC control plane, relay-only NAT.
- **P6 (v2):** in-house except crypto and QUIC, batched IO, PMTU, delay-based congestion control, hole punching.
- **P7 (v3):** shard-to-shard links, multi-path failover.

#### 39. Replication: none yet (L3)

Roadmap: P1–P2 — · P3 **v1** · P4 ↑ cells · P5 ↑ · P6 v2 interest management at 150p · P7 v3 server meshing

**To do**
- **P3 (v1):** registry and macros, baselines and deltas, events and RPCs, spatial relevancy, priorities, ownership, replay log, PIE support.
- **P4:** cells.
- **P6 (v2):** serialise-once cache, fair priorities, dormancy, anti-cheat visibility hook, join-in-progress at 150 players.
- **P7 (v3):** server meshing.

#### 40. Prediction and lag compensation: none yet (L3)

Roadmap: P1–P2 — · P3 **v1** · P4 ↑ vehicles · P5 ↑ · P6 v2 128 Hz · P7 v3

**To do**
- **P3 (v1):** 16 players at 60 Hz: prediction, reconcile, interpolation, hitscan rewind, sub-tick fire, rollback mode for small deterministic games.
- **P4:** vehicle interpolation.
- **P6 (v2):** 150 players at 60 Hz in 12 ms; 128 Hz for 48 or fewer; adaptive buffers; owned vehicles.
- **P7 (v3):** 128 Hz in dense pockets, prediction surviving shard handoff.

#### 41. Anti-cheat: none yet (L4)

Roadmap: P1–P2 — · P3 **v1** server validation · P4 ↑ · P5 ↑ · P6 v2 detection, integrity · P7 v3

**To do**
- **P3 (v1):** movement, fire rate, input, visibility and RPC limit checks; optional signed-build digest.
- **P6 (v2):** detection model, review cases, required manifests, enforcement.
- **P7 (v3):** the same inside the 6 ms tick across shards.

#### 42. Online services: none yet (L5)

Roadmap: P1–P2 — · P3 **v1** servers, private sessions · P4 ↑ race drop-in · P5 ↑ · P6 v2 fleet scale, voice, parties · P7 v3 persistence

**To do**
- **P3 (v1):** two regions, 16-player sessions, accounts with export and deletion, parties, beacons, dev entitlements.
- **P4:** race drop-in co-op.
- **P6 (v2):** fleet autoscale, 150-participant fill, cross-play, proximity voice, store hooks, sanctions.
- **P7 (v3):** persistence, UGC catalogue, cross-mesh sessions.

### Editor

#### 43. Editor shell: `euc_editor`, `euc_editor_core` (L6)

Roadmap: P1 S launcher, log, inspector, agent Run and Launch · P2 **v1** · P3 ↑ multi-client PIE · P4 ↑ · P5 v2 retained UI · P6 ↑ · P7 v3

**Done**
- The studio: sidebar, pages (Home, Tasks, Review, Changes, Agents, Engine, World, Story, Content, Graphs, Reports, Goldens, Builds, Live), `Ctrl K` search, themes, roles and protected areas.
- New game flow; Goldens page with FLIP heatmaps and person-only approval.
- Shell core: commands, per-document undo with authors, staged agent work, journal, selection, keymaps, layouts, panels.
- Docked World page (viewport, outliner, schema-driven inspector, content, output log, cvars, history).
- Play v1: Standalone and Simulate as a separate process over stdin and stdout, with pause, step, stop and status.
- Serving `editor_*` tools to agents through the file mailbox, with staged runs for a person to accept.

**To do**
- **P2:** `editor_inspect`, `editor_layout_get`/`set`, `editor_panel_capture`, `editor_problems`; journal replay after a crash; entity and asset-data edits as commands; Play drawn in the viewport (`editor.pie.windowed`); pause and step in the game's window (needs the client loop on the kernel's `TickGate`); camera start in the game; eject and possess; keep changes at Stop; separate Play saves; Play from a packaged studio; other workspaces and floating windows; keymap presets; onboarding; performance HUD.
- **P3:** listen and dedicated server PIE modes with network conditions.
- **P5 (v2):** retained UI on `euc_ui_core`, localisation, high contrast and screen reader, problem auto-fixes.
- **P6:** replays in Play.
- **P7 (v3):** review at scale, remote editor sessions.

#### 44. World editor: `euc_editor_world` (L6)

Roadmap: P1 — · P2 **v1** · P3 ↑ · P4 v2 partition-aware, terrain tools · P5 ↑ city tools · P6 ↑ · P7 v3

**Done**
- Levels as one file per actor under `cells/`; open, edit, save, revert, new.
- GPU viewport (lit, unlit, wireframe, colliders, shadows, lamps); fly, orbit, pan; ID-buffer picking with a physics-ray fallback.
- f64 move, rotate and scale gizmos with snapping, surface snap and typed values; placement, painting, arrays, drop, align, distribute.
- Outliner with folders, search filters, hide, lock, isolate, virtualised rows; prefabs with in-place edit and patch overrides; time-of-day lighting preview.
- Agent tools: find, place, transform, align, capture, measure, validate.

**To do**
- **P2:** building the crane as an editor level (P2 exit criterion; it is a RON scene today); a prefab document with its own undo; Apply across instances outside the open level; nested prefabs; the ruler in the studio; live view mode and night preview (wait on session settings).
- **P4 (v2):** world index, region loading, minimap, terrain, foliage and spline tools, procgen controls, vertex snap, bookmarks, several viewports, orthographic views.
- **P5:** city tools.
- **P6–P7 (v3):** budget heatmaps, district-scale agent dressing.

#### 45. Graph tools: `euc_editor_graph`, `euc_editor_graph_domains` (L6)

Roadmap: P1 — · P2 **v1** · P3 ↑ · P4 ↑ procgen graphs · P5 v2 · P6 ↑ · P7 v3

**Done**
- One `GraphDoc` for every domain; typed pins with cached compatibility; stable node ids; comments, reroutes, subgraphs; edits as undoable `graph.*` commands.
- Diff and apply by node id with property tests; copy and paste; layered and stress auto-layout with a golden.
- Material (renderer preview), animation (bone-line biped) and visual-script adapters.
- Comment-preserving saves; the Graphs page (canvas, minimap, palette ranked by use, problems, changes).
- `editor_cmd_graph_*` agent tools; Explain and Generate file tasks; proposals applied only by a person.

**To do**
- **P2–P4 (v1):** network-simplex layering and Brandes-Köpf coordinates; selection layout; a skinned test character and real clips in the animation preview; stepping through a running script; `graph.merge3`, `graph.preview.capture`, `graph.debug.values`; the generate benchmark (8 of 10 prompts), usability study, golden graph corpus, budget benchmarks.
- **P3:** VFX graph domain.
- **P4:** procgen graphs.
- **P5 (v2):** behaviour domain, three-way merge UI, live debugging, in-house canvas.
- **P7 (v3):** cross-domain paste, graph-to-code.

#### 46. Collaboration: `euc_collab`, `euc_collab_vcs` (L6)

Roadmap: P1 S Git · P2 **v1** VCS, locks · P3 ↑ · P4 ↑ one file per actor · P5 v2 real-time multi-user · P6 ↑ · P7 v3

**Done**
- `VcsProvider` trait, changelists in `.meridian/changelists/`, hard-lock policy, lock records, provenance trailers, pre-submit checks, per-file state.
- `GitBackend`: status, diff, log, stage, discard, commit with trailers, branches, sync, push; LFS tracking and locks (server or local fallback).
- Agent changelists need trailers and a person's approval; the Changes page; save guard for locked files.

**To do**
- **P2–P4:** shelving; forge calls (pull requests, merge queue, events); review comments; `collab_status`, `collab_lock` and other agent tools; override of failed checks by role; sparse checkout.
- **P4:** whole-cell locks (`collab.lock_whole_cells`) once world partition has cells.
- **P5 (v2):** live sessions (sequenced ops, presence, soft locks, claims); a Perforce-class backend if a person approves its licence.
- **P7 (v3):** flagship team scale.

### AI tooling

#### 47. Agent orchestration: `euc_agents` (L6)

Roadmap: P1 **v1** task board · P2 ↑ content tasks · P3 ↑ · P4 v2 · P5 ↑ · P6 ↑ live-ops tasks · P7 v3

**Done**
- `TaskStore` with one JSON file per task, kinds, states and authored history; agents cannot mark done.
- Done approves the task's asset batch under the person's name.
- Harness catalogue (Claude Code, Codex CLI, Gemini CLI, Cursor, VS Code); `open_terminal` builds the MCP server and starts a harness.
- Golden proposals tied to tasks; content agents for placement, dressing and lighting.

**To do**
- **P1 debt (v1 contents):** plans and the deterministic plan validator; git-worktree workspaces with write-set checks; approval gates computed from diffs; the merge queue; post-merge rollback; provenance trailers from the orchestrator; links from collaboration's changelist review.
- **P4:** content agents for terrain, foliage, splines and procgen; **v2:** harness plans and test-first by default, merge-queue bisect.
- **P6:** live-ops tasks from telemetry.
- **P7 (v3):** 500 concurrent runs, autonomous revert.

#### 48. Engine MCP: `euc_engine_mcp`, `euc_agent_surface`, `euc_knowledge` (L6, surface at L0)

Roadmap: P1 **v1** module catalogue, spec search · P2 ↑ editor automation · P3 ↑ multi-world · P4 v2 · P5 ↑ · P6 ↑ · P7 v3

**Done**
- `AgentSurface`, `ToolDesc`, schema-checked `Registry` with permissions, discovery and a rotating audit log.
- `eucalyptus-mcp` over stdio (MCP revisions 2024-11-05 to 2025-11-25): tools, prompts, batches.
- Namespaces: `engine_*`, `asset_*` (with PNG preview), `session_*`/`ecs_*` headless sessions, `tasks_*`, `settings_*`, `games_*`, and studio `editor_*` tools while a studio serves.
- New-game generation through `euc_knowledge::new_game`.

**To do**
- **P1 debt (v1 contents):** `render.capture_frame`, `input.replay` and metrics tools; spec, symbol and decision search tools; capability tokens; hash-chained, signed audit segments; streamable HTTP; `Process` sessions; game plugins in sessions; input injection; `run_until`; the kernel `AgentSync` phase; `euc://` resources; contract tests and the typed client; calling `new_game::refresh_readme`.
- **P2:** asset edits as commands (agents edit actors and graphs only today); PIE worlds served as sessions.
- **P3:** `Networked` sessions (one server and N clients).
- **P4 (v2):** `ProcessGpu` sessions, warm pools, tool profiles, state subscriptions.
- **P7 (v3):** session forks, federation.

#### 49. Verification: `euc_verify`, `euc_verify_harness` (L6)

Roadmap: P1 **v1** · P2 ↑ golden images · P3 ↑ bots, net soak · P4 v2 streaming gates · P5 ↑ · P6 ↑ 150-player soak · P7 v3

**Done**
- `#[euc_test]` harness, seeded fixture world, benchmarks.
- Gates as data (`verify/gates/*.ron`), changed-crate suite selection, runner with retries, hashed `GateReport`, `euc-verify`.
- Findings and repro bundles; `GoldenStore` with FLIP-like compare and heatmaps, person-only approval; determinism checker; perf baselines with Mann-Whitney verdicts; `xtask budgets-sync`.
- `xtask determinism` in `xtask ci`: the ECS headless world twice in lockstep for `verify.determinism_smoke_ticks` ticks, then a non-deterministic fixture that must be caught; `gate.determinism` proposed for the qa-lead.
- No game has gates now: *Sky Pool Drop*'s bot and screenshot gates went with it in October 2026.

**To do**
- **Now (P2, the one unmet row):** goldens and screenshot gates for a game; a CI step for the gates (no workflow runs `euc-verify` or a nightly schedule); filling the 249 empty baselines with samples; flake quarantine; finding retention; goldens per extra GPU class.
- **P1:** replay goldens for a P1 game (waits on the game).
- **P3:** `euc_verify_bots` (scripted and explorer bots, detectors), the net soak driver, 16-client soak, hit-registration scenarios, fuzz and mutation workers, hidden variants.
- **P4 (v2):** streaming gates (300 km/h drive, hitches, memory slope), visual-bug classifier.
- **P5–P6:** city traversal bots, 150-client soak.
- **P7 (v3):** flagship soaks.

### Build and ops

#### 50. Build system: `euc_build`, `xtask` (L5)

Roadmap: P1 **v1** · P2 ↑ · P3 ↑ · P4 v2 distributed builds · P5 ↑ · P6 ↑ · P7 v3

**Done**
- Cargo workspace; `xtask check-deps` (layers and peers hard-coded), `check-settings`, `ci`, `package`, `repro`, `budgets-sync`.
- `deny.toml`; `.github/workflows/engine.yml` (fmt, clippy, tests, layer check, cargo-deny), run by hand only, since the account has no Actions minutes (`xtask ci` is the check before a merge); `playtest.yml` for archives.
- `euc_build` names the required checks (18 lines).

**To do**
- **P1 debt:** the RON layer map checked against `cargo metadata`; profiles; `CiPipeline` and `CiReport`; affected-crate selector; sccache; codegen and hot-build drivers; advisories and `cargo-vet`; forge hook; agent surface.
- **P2:** cook and verify steps in CI; `CiStep::Package`.
- **P4 (v2):** remote execution, shared remote cache, warm snapshots.
- **P7 (v3):** hermetic REAPI, release matrix.

#### 51. Packaging and deployment: `euc_package` (L5)

Roadmap: P1 S desktop zip · P2 **v1** PC store · P3 ↑ server images · P4 ↑ patching · P5 ↑ consoles · P6 v2 live patches, DLC · P7 v3

**Done**
- Canonical RON `manifest.mpman` with blake3 hashes and FastCDC chunks; ed25519 signatures; dev keys refused for shipping.
- `Packager::pack` per OS (including a macOS `.app`); deterministic zips; fail-closed verify, extract and install checks.
- Code signing hooks (`signtool`, `codesign` with notarisation) when configured; licence notices from `cargo metadata`.
- `ChunkStore`, `PatchPlan`; `StoreUploader` with Sideload, SteamPipe and FirstPartyDepot; first-launch PSO warm-up.
- `playtest.yml` builds dev-signed playtest archives with cooked content, run by hand.

**To do**
- **P2:** the first-launch hitch gate on the reference GPU; a warm-up that lasts past the first launch (needs RHI's on-disk cache); signature check during warm-up; loading-screen progress; round trip through io's `.mpak` Merkle roots; real code signing, notarisation and a store upload (needs a person with certificates and accounts); Epic adapter.
- **P3:** server images.
- **P4:** delta applicator and patching.
- **P5:** console targets, certification reports, mod packer.
- **P6 (v2):** live patch at a cell boundary with a mount swap, DLC entitlements.
- **P7 (v3):** streaming-host image, multi-store patch automation.

#### 52. Telemetry and live ops: `euc_telemetry` (L5)

Roadmap: P1 S reads local crash reports · P2 ↑ · P3 **v1** uploads · P4 ↑ · P5 ↑ · P6 v2 live ops · P7 v3

**Done**
- Reads diagnostics' `CrashReport` (`find_reports`), with the build id and session from the report, and maps it to a `CrashUpload`; its own report type and text parser are gone.

**To do**
- **P1 debt:** a crash-free figure across closed playtests that return their reports (needed for the P1 and P2 exit criteria).
- **P3 (v1):** event registry and sink, consent, upload and ingest, symbolication, remote config, perf and session events.
- **P6 (v2):** experiments, heatmaps, alerts, regression tasks.
- **P7 (v3):** the same at flagship scale.

---

## Cross-cutting items waiting on a decision

- **Licences not chosen:** zstd (blocks compressed snapshots, `.mpak` compression, `.msav`), OpenUSD (blocks USD import), DirectStorage SDK (optional Windows IO backend).
- **Reference hardware:** budgets in every spec are unmeasured; GPU numbers so far come from lavapipe (a software rasteriser).
- **Miri:** not published for toolchain 1.99.0, so ECS and the audio queue have not run under it.
