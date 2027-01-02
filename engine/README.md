# Eucalyptus engine

The engine workspace. Crates use the `euc_` prefix, for the Eucalyptus Engine. Games
extend the engine through plugins and components, and editors through panels. They do not fork
these crates.

The design lives in [`docs/game-engine/`](../docs/game-engine/README.md). Each module spec there
has an **Implementation status** that says what this tree has built and what is still to do.

## Build and check

From this directory, with Rust 1.99 (`rust-toolchain.toml` selects it). `cargo run -p xtask -- ci`
runs every check in order (format, clippy, tests, determinism, layers, server, settings, build plan,
the vet store, cargo-deny and cargo-vet). The main ones on their own:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test
cargo run -p xtask -- check-deps
```

The studio (the desktop editor) and the games built on the engine live in their own repositories.

Agents drive the engine through `eucalyptus-mcp`, the MCP server in `euc_engine_mcp`.
`cargo run -p euc_engine_mcp --bin eucalyptus-mcp -- tools --root ..` lists its tools; setup for
Claude Code and other harnesses is in [`docs/agents.md`](../docs/agents.md).

`xtask check-deps` enforces the layer rules: a crate depends only on lower layers or on a
same-layer peer listed in `layers.ron`, and every `euc_*` crate must have a layer there.

## Layout

```text
engine/
├── crates/<group>/<crate>/   one crate per module, grouped like docs/game-engine/modules/
├── content/                  engine sample content: a mesh, a font, an animation graph, a sample level
├── games/                    (absent until made) game plugin crates made with the games_create tool
└── xtask/                    workspace checks
```

## Crates

What each crate does today. L0 is the foundation; L6 is tooling that never ships in a game.

| Crate | Layer | Today |
|---|---|---|
| `euc_math` | L0 | Vectors, quaternions, transforms, AABBs, `f64` world positions, PCG streams seeded with SplitMix64 and an unbiased `range_u32`, a stateless hashing RNG, seeded value, Perlin and simplex noise with fBm and domain warp, Catmull-Rom and Bézier splines, quantisers (ranged floats, vectors, octahedral normals, smallest-three quaternions), a bit writer and reader, deterministic `sin`/`cos`/`atan2` and sums |
| `euc_memory` | L0 | Memory tags, a bump arena, generational pools, tag budgets, a counting allocator |
| `euc_platform` | L0 | Windows, keyboard and mouse, gamepads with rumble (SDL3; gilrs on macOS), a timestamped raw input ring, display modes, per-user save and config folders, atomic file writes and a load that sets broken saves aside, a timer, portable non-blocking UDP sockets, dynamic libraries |
| `euc_reflect` | L0 | RON, typed cvars, JSON Schema export, a `Value` tree with a hardened binary codec, field-level patches with diff and invert |
| `euc_kernel` | L0 | Priority job pool with scoped jobs and parallel-for, chunk and row helpers, fixed tick clock with `TickTime` and clock-sync nudges, plugins, frame loop with phase callbacks including the network phases (`NetReceive`, `PostTick`, `NetSend`) and their latency priorities |
| `euc_diagnostics` | L0 | Tracing with an in-memory log capture, metrics with a registry of `euc.<module>.*` names, histograms, budget monitors, checks, Tracy spans, crash notes |
| `euc_ecs` | L0 | Archetype ECS: entities, tables, sparse sets, schedules, events, snapshots |
| `euc_agent_surface` | L0 (exempt) | The agent tool surface: `AgentSurface`, a registry with permission and input checks, an audit log |
| `euc_asset_db` | L1 | UUID asset ids in `.meta` sidecars, dependencies, search, provenance with approval, validation rules that block unapproved generated content from release |
| `euc_io` | L1 | Virtual file system, async reads with five priorities and deadlines, `.mpak` v1 packages with block hashes, residency budgets |
| `euc_asset_pipeline` | L1 | glTF/GLB (meshes, materials, skins, animations), FBX in a worker process, PNG, EXR and WAV import; mesh optimisation, BC7/BC5, animation compression, a local derived-data cache, hot reload, release cooks (`eucalyptus-cook`) |
| `euc_rhi` | L2 | `wgpu` behind generational handles, adapter pick with software Vulkan fallback, async pipeline cache, render and compute passes with indirect draws, validated barriers, fences and readback, egui overlay, sprite pass |
| `euc_audio` | L2 | Sound events with variations, 3D panning and attenuation, voice limits and stealing, parameters that drive buses, an allocation-free mixer on a device thread (cpal) or headless; the competitive cue bar (a spherical-head HRTF for a voice budget, distance bands, duck rules with the 3 dB cap, direct-path occlusion from raycasts, a speed-of-sound delay, the event-to-device latency marker); a Game Boy-style chip synthesiser with a chip-tune song format and sequencer, rendered to looping PCM |
| `euc_voice_client` | L3 | A player's voice chat: the microphone, Opus, a jitter buffer that grows with the link's jitter, and each speaker's voice in the mix, with mute and volume (clients only) |
| `euc_input` | L2 | Actions (button, 1D, 2D), a context stack with priorities and consumption, gamepad dead zones and curves, haptics, rebinding, bit-identical recording and replay, timestamped `InputFrame`s with a delta-coded bit-packed codec, redundant packs and frame recordings |
| `euc_transport` | L2 | The MNP protocol over UDP: connect-token handshake with a stateless cookie, ChaCha20-Poly1305 packets, unreliable, sequenced and reliable channels with acks, resends and fragmentation to 256 KB, RTT, jitter, loss and bandwidth stats, delay-based congestion control, UDP and loopback IO, a seeded network conditioner, net metrics and a kernel plugin |
| `euc_voice` | L3 | Live voice over the game's own connection: rooms where one player has the floor for a time or everyone may speak, the server's relay (no codec, no recording), mutes, blocks and silencing, and the client's end |
| `euc_direct_join` | L3 | Joining a server through a store with no online services: the player's store ticket, checked by the server, which then makes the connect token itself, with passwords, bans and limits |
| `euc_server` | L5 | The dedicated server around a game: endpoint, replication, netcode, telemetry and tick loop; with `hosted`, a server that players run themselves (settings file, ban file, console, store) |
| `euc_physics` | L2 | Rigid bodies, colliders, joints and collision layers on rapier with deterministic fixed-tick stepping; raycasts, sweeps and overlaps; `move_and_slide` for characters |
| `euc_renderer` | L3 | Render graph (`.mgraph`), GPU scene with skinned palettes, deferred 3D path with a thin G-buffer, debug views, 2D camera and sprite batch, and the pixel canvas for 2D games (persistent textures, whole-pixel scaling, bitmap fonts), which can also draw as an overlay over a 3D world |
| `euc_materials` | L3 | Material graphs compiled to WGSL, material instances with parameter buffers, a standard PBR material for imported glTF materials, G-buffer drawing for opaque and masked surfaces, a PSO cache and the cooked PSO manifest, hot reload that keeps the last good pipeline, sprite WGSL |
| `euc_post` | L3 | GPU post: Halton jitter and TAA with history rejection, histogram auto exposure with manual and physical camera modes, bloom, a colour-grading LUT with optional `.cube` files, AgX, ACES fitted and PBR Neutral tonemappers, contrast-adaptive sharpening, colour-vision correction and simulation, a flash limiter, profile rules with the competitive profile; CPU references for each |
| `euc_vfx` | L3 | Versioned particle effect assets (`.mvfx`) checked on compile, GPU simulation at a fixed 60 Hz step with depth collision, sorted sprites drawn into the HDR scene, seeded spawns from game code, per-category budgets with significance culling, CPU 2D particles |
| `euc_geometry` | L3 | GPU culling (frustum and last frame's HZB), the HZB build, discrete LOD selection, indirect draw args, CPU mirrors for tools |
| `euc_char_render` | L3 | GPU linear-blend skinning with motion vectors, skinned characters drawn into the G-buffer and shadow views with standard materials, a skin profile mapped to the standard material, CPU skinning as the test oracle |
| `euc_lighting` | L3 | Point, spot, directional and sky lights in physical units; GPU clustered light lists, a deferred PBR resolve, stabilised sun cascades and spot and point shadows with PCF, GTAO, one-bounce screen-space GI with a temporal denoiser, and baked SH probe volumes |
| `euc_env_render` | L3 | A GPU sky and height fog pass that follows lighting's sun and feeds its sky ambient, CPU models of the sky and fog, wind read from the weather wind field |
| `euc_animation` | L3 | Skeletons from imported skins, sampled and compressed clips, RON blend trees and state machines with crossfades and notifies, two-bone foot IK, root motion, skinning palettes, deterministic on the fixed tick |
| `euc_vehicles` | L3 | The `VehicleDesc` schema (RON and cooked forms, validation, a checked-in schema export, neutral example descriptions), `VehicleInput`; each tick's wheel contacts, suspension, tyres, drivetrain, assists and air on one chassis body a vehicle, telemetry, a compact net state, fidelity by distance down to traffic on paths, and wheels on bodies that move |
| `euc_weather` | L3 | A wind field that rises with height, with seeded gusts |
| `euc_voxel` | L3 | Pixel art as voxel meshes: height fields meshed with merged tops and walls and UVs into the image, oblique boxes for top-down buildings, extruded sprite figures with per-frame geometry, and a nearest-sampled pixel material |
| `euc_tilemap` | L3 | 2D tilesets with per-tile flags and animations, metatile blocks, tile layers, repeating border patterns, visibility queries, a collision grid with blockers, raycasts and sight, circle, arc and hitscan queries over moving bodies, exploration masks with draw-in, and a streamed region grid for endless maps |
| `euc_procgen` | L3 | Procedural generation graphs: the `.procgraph.ron` asset with a content hash, the node trait and registry, parameters, the generation context with per-node random streams, the graph compiler (checks, evaluation order, halo propagation, node keys), the tiled evaluator on kernel jobs with an in-memory cache, and noise, mask, climate, biome and scatter nodes |
| `euc_procgen_nodes_offline` | L3 | Cook-only generation nodes for tools and the cook farm: thermal and hydraulic erosion (the CPU reference) and hydrology (lakes, flow, rivers) |
| `euc_nav` | L3 | An offline navmesh bake from 3D triangles, saved `.mnav` files, nearest point, funnel paths, random points |
| `euc_behavior` | L3 | A crowd score with response curves (no combat) |
| `euc_ui` | L4 | A retained widget tree with flex and grid layout (taffy), shaped text in a glyph atlas (swash), menu and HUD widgets, signals for data binding, controller focus navigation, a toolkit-free menu cursor, a screen stack, HUD prompts, meters, toasts, subtitles and a compass; the mission HUD set (crosshair, hit markers, damage direction, kill feed, objectives, a minimap, waypoints and nameplates projected from the world); a GPU render pass at the renderer's UI point, with a CPU rasteriser as its reference |
| `euc_settings` | L4 | Player settings: machine and profile documents, presets, display confirm and revert, a GPU-based preset suggestion, the settings menu model, session locks shown greyed with the reason, look in cm/360 and DPI, profile roaming, the settings.applied props, the one-time phase 1 import |
| `euc_gameplay_grid` | L4 | Grid movement with wandering for top-down tile games |
| `euc_gameplay_topdown` | L4 | Free top-down movement in metres: an eight-way walker with a speed scale, stamina, an arcade car, a dead-zone follow camera, a grid path follower, and NPC perception (sight cone, hearing, reaction, memory) |
| `euc_gameplay` | L4 | Pawns and controllers, movement modes (walk, sprint, crouch, slide, jump, vault, climb with stamina, ladder), a third-person camera rig, checkpoints and respawn, checked saves, a greybox traversal harness |
| `euc_script` | L4 | Visual-script graphs (`.mgraph`) compiled and type-checked to an IR, run on the fixed tick with budgets, host bindings, a wind node, hot reload; gameplay dylib reload |
| `euc_script_wasm` | L4 | The WASM sandbox: script modules built from the generated WIT, linked to granted functions only, run on the fixed tick under fuel and memory limits |
| `euc_narrative` | L4 | Camera sequences from RON with shots, cuts and checkpoints; a timed camera beat; dialogue in text boxes that type, scroll and wait |
| `euc_telemetry` | L5 | An event registry with typed schemas and a personal-data lint, consent levels, a batching sink with a disk spool, upload behind a transport trait, a local ingest server, crash reports read from diagnostics with a symbolication stub and the crash-free figure, signed remote config with a cache and kill switch |
| `euc_build` | L5 | The names of the checks the workspace runs |
| `euc_package` | L5 | Desktop archives with a signed manifest and a notices file, store depot layouts, install-time PSO warm-up bookkeeping (`cargo run -p xtask -- package`) |
| `euc_agents` | L6 | The task board people and agents share, how each agent harness connects, and opening a terminal with one at work (no model call) |
| `euc_engine_mcp` | L6 | The MCP server `eucalyptus-mcp`: engine, asset, session, ECS and task tools for any agent harness |
| `euc_knowledge` | L6 | The module catalogue reader, spec excerpts and a symbol index (part of the engine MCP module) |
| `euc_verify` | L6 | Golden bytes, a perf gate, replay comparison, a traversal cursor |

Not started: world partition, terrain, procedural generation, vehicles,
destruction, population, and networking above transport (replication, prediction and lag compensation, anti-cheat, online services).
