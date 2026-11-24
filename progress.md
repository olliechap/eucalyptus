# Eucalyptus progress

| | |
|---|---|
| Snapshot | 2026-10-20, `main` after the phase-3 merges; rows are updated as build-plan work packages land. On 2026-10-22 the studio (the editor modules) and the games moved to their own repositories |
| Sources | Each module spec's **Implementation status** and **Evolution path** in `docs/game-engine/modules/`, the build plan in `docs/game-engine/build/`, the roadmap in `docs/game-engine/archive/roadmap/`, `engine/README.md`, and the code in `engine/crates/` |
| Current work | The build plan's milestones (`docs/game-engine/build/README.md`): M0 guardrails are in review, M1 (finish v1) is under way. `cargo run -p xtask -- plan` prints the live counts |

## Where the project stands

- **The engine is the Eucalyptus Engine;** its crates use the `euc_` prefix (they were `mer_`, from the Meridian codename).
- **Phases 1 and 2 have no game any more.** The P1 and P2 games were removed in October 2026. Their phases still set module levels, and every module due by P2 is built to its P2 row except the debts listed in the module table; phase gates that needed those games (shipping them, their goldens and budgets) no longer apply.
- **No game lives in this repository.** Games live in their own repositories. The phase games are generic: each phase's plan says what its game must exercise, and the game is chosen when the phase is built.
- **The studio lives in its own repository** (`eucalyptus-studio`): the editor shell, world editor, graph tools and collaboration modules (rows 43 to 46 below) went with it. The engine keeps what the studio builds on: the agent surface, the task board, the engine MCP server and its studio link, the Play protocol (`euc_kernel::pie`) and the settings files.
- **A 2D game built on the engine added modules and features:** a tilemap module (`euc_tilemap`), a voxel module (`euc_voxel`), the renderer's pixel canvas with an over-the-world overlay mode, 2D and 2D-plus-3D game clients, grid movement, dialogue text boxes, a menu cursor, and a sound-chip synthesiser and sequencer (now `euc_audio_chip`).
- **Phase 3 is partly built:** the transport, math, input, kernel and diagnostics foundations, navigation v1 (partial), telemetry v1, the mission HUD, session-locked settings, the competitive audio cue bar and the competitive post-processing profile are merged. Replication, prediction and lag compensation, anti-cheat, online services, behaviour v1, character rendering v1 and parts of navigation v1 are not built; see the phase 3 status below. Phase 3 is built in two halves: P3a, the single-player slice, then P3b, the same slice online.
- **Phase 4 has started:** world partition v1 is built and streaming is gated end to end on a generated world; terrain, procedural generation, time and weather, and the first P4 rendering features are in. See "P4 to P7" below.
- **The local CI passes** (`cargo run -p xtask -- ci`: format, clippy, every test, determinism, the layer, server, settings and plan checks).

## Phase 3 status (P3a and P3b)

| Area | State | What is left |
|---|---|---|
| Transport (`euc_transport`) | **v1 done:** connect-token handshake, ChaCha20-Poly1305, unreliable, unreliable-sequenced and reliable-ordered channels, fragmentation to 256 KB, RTT/jitter/loss, delay-based congestion control, UDP and loopback IO, a network conditioner, kernel plugin, fuzz-style garbage-packet tests; reserved local-seat ids for a server's own players, never a connection (BEH-10, done); bitwise deltas from two encodings, derived for qualifying types, with no wire change (TRAN-22, done); the replay append's 0.1 ms mean met at main on two 2.10 GHz cloud hosts (0.055 to 0.076 ms), judged by margin under a measurement ruling, with the encoder's further cut filed as TRAN-28 at P4 (TRAN-23, done); a late ack of a packet declared lost settles its units and gives a sample, so the round trip is followed past the first loss limit, and a round trip above 800 ms ends the connection with `Timeout` (TRAN-21, done); each server IO thread's inbox sized from the connections it serves, so 150 clients at 1,000 fps fill none (8.1 MB on one thread at the defaults), with the flood budgets unchanged (TRAN-19, done); the kernel's receive-buffer drops counted per socket and per IO thread, granted buffers compared with the request, and the `net_socket_info` tool (TRAN-27, done) | Nothing above it: replication, prediction, anti-cheat and services are separate |
| Phase 3 foundations | **done:** math quantisers, bit packing, determinism helpers, fixed point and an unbiased SplitMix RNG; timestamped `InputFrame` with a bit-packed codec, redundant packs and recordings; kernel net phases, `TickTime` and latency priorities; diagnostics net metrics registry | Aim assist and server batch decode (input); rollback snapshots, `EntityGuid` and parallel waves (ECS); rewind buffers, `step_subset` and batched queries (physics) |
| Navigation | **v1 partial:** `euc_nav_build` offline bake, tiled navmesh runtime, `.mnav` save/load, sliced `PathRequests`, ORCA crowd and debug draw, with bake and runtime tests. The spec's implementation status is stale (the code is ahead of it) | Watershed/contour regions (polygons are merged rectangles now), detail mesh, BV-tree, tile stitching, raycasts, dynamic obstacles, area costs/filters, lane graph traffic (NAV-17; the lane graph, NAV-06, and its streaming, NAV-16, are in review), flight; 19 of 28 `nav.*` settings live, with `nav_*` engine tools (NAV-03, done) |
| Behaviour | **started:** brain scheduler, typed blackboards, behaviour trees, state machines, the brain asset, perception, bot actions through gameplay, cover and position queries, squads with attack tokens, combat bots by difficulty, brain traces, the `ai_*` tools are in review; server bot fill (bots on the server's own seats, played through the one server step; 12 bots and 4 clients for 60 s clean, BEH-10) is done | Cover and flank orders from squads, threat maps, studio debugger panel, arena demo. Brains do not request paths yet |
| Telemetry (`euc_telemetry`) | **v1 done:** event registry with schemas and a personal-data lint, consent, batching sink with ring and spool, plain-HTTP upload to a local ingest, HTTPS upload through `euc_tls` (TELE-03, done), crash reports and symbolication, crash-free sessions, signed remote config with rollout and kill switch; zstd batches with a JSON fallback (TELE-09, done); consent and region checks at ingest (TELE-10, done); network and session events (TELE-04, done) | platform minidumps; each game's region policy document; TELE-14 |
| Client phase-3 rows | **done:** mission HUD set, session-locked settings, cm/360 and DPI, roaming profile, `settings.applied`, competitive audio cue bar (HRTF, occlusion, distance bands, duck cap, latency marker), competitive post profile, flash limiter and colour-vision filters | Character rendering v1 (LOD chain, culling, skin/eye/teeth shading, blendshapes) was not built |
| Replication | **started:** the API skeleton, `#[derive(Replicated)]` and `#[rpc]` (REPL-01, done); the registry and schema hashes (REPL-02, done); full-state replication, the oracle, with a versioned handshake, per-client views and conditions (REPL-03, done); baselines and deltas on wire version 2: a change-driven gather into a shared state history, per-client acked baselines, deltas resent only on loss, nacks for a missing baseline, and the full-state oracle kept as `SendMode::FullState` (REPL-04, done); ownership on wire version 3: `set_owner` at a stamped tick, clients told ahead with `Ownership` and the `Spawn` owned bit, owned entities resent until acked, the owner slot both ways and full-state requests (REPL-08, done); netcode sinks: decoded values routed by ownership at their tick to `ReplicationSink`s, with presence kept in the world and a handover at each switch (REPL-22, done); dense per-client records and a sort-free send path (REPL-07 later replaced the counting pass with a sort of each message's plan, since priority order is not index order; its cost is REPL-35's), `bench_repl_16x60` from 2.6 ms to 0.7 ms (REPL-21, done); owned entities in every snapshot to their owner (REPL-24, done); RPCs on wire version 4: validators required at registration for client-to-server RPCs, rate limits on both ends, protocol errors that disconnect, same-tick inboxes, multicast, and the function form of `#[rpc]` (REPL-05, done); interest management: a spatial default that withholds unplaced entities, a 128 m column grid, class radii with hysteresis and a despawn grace, global, owned and forced entities, the `RelevancyPolicy` chain with drops that act at once, `NetTeam` and `TeamOnly`, dormancy state, and a send-fault hook (REPL-06, done) ; priorities and the bandwidth budget: a per-client byte budget from the settings and transport, owned and due entities first, then the top by age × weight, a per-client backlog judged from its head, budget stats (REPL-07, done); tooling: bandwidth by class and component, `ReplicationServer::explain_relevancy`, the `repl_*` agent surface in `euc_engine_mcp`, and a per-component bandwidth golden whose outliers name the component (REPL-11, done); `NetRelevancyParent`: a carried entity relevant exactly when its root is, under every policy, with pending and missing parents (REPL-26, review); the replay log: the server records the stream of a viewer that owns nothing and sees everything to a versioned `.mreplay` file on a writer thread, and a reader plays and seeks it through the client's apply path, with a deny-by-default privacy check on names and a full-information rule on who may be sent it (REPL-09, done); convergence under loss: never covered without a send while a newer state may be in flight, and a leave and re-enter that overtakes its `Despawn` keeps its state (REPL-32, done); a snapshot counts only once its entity's `Spawn` is delivered, and `events` stalled 10 s ends the connection (REPL-33, done); join in progress on wire version 5: the catch-up set in `SpawnBatch`es on `blob` under 3/4 of the joiner's budget, owned entities first, spawned on ack, a 16th client joining 2,000 entities in 1.07 s with the other 15 unchanged (REPL-10, done); the replay playback role, `NetRole::ReplayPlayback`, with seek and pause and no transport (REPL-27, review); the replay privacy check by field name, nested types and multicast RPC fields included, failing closed (REPL-29, review); per-entity bandwidth, the top 20 in tools builds (REPL-37, review); `cargo fuzz` targets for the replay reader and the RPC and `SpawnBatch` decoders, seeds checked by the tests (REPL-28, REPL-34, review); client history in per-tick arenas, a steady client receive at 0 allocations, `NetReplicated<T>` and `NetRemoved` change events by `notify::<T>()`, and a `Spawn` older than a pruned buffered state asking for full state (REPL-23, review) | Templates (REPL-19), a re-entered entity acked ahead of its `Spawn` after a second (REPL-33); REPL-07 review, P3 CPU gate missed (0.59 to 0.64 / 0.4 ms) → REPL-12; far-prop staleness ≤ 500 ms p99 missed (58 ticks, `min_hz` 1, saturated), 1 s hard met (`docs/game-engine/modules/networking/replication.md`) |
| Prediction and lag compensation | **started:** `euc_netcode` with clock sync: `ClockSync` steers the predicted lead by time dilation inside `kernel.max_time_scale_nudge` (now 0.05 by delegated review) and owns the predicted tick, and `ServerTimingReport` has a bit-packed codec (NETC-01, done); the input pipeline: the `input` channel with its schemas, the client's history and adaptive redundancy, a newest-first message, and the server's per-client jitter buffer with synthesis and an adaptive target (NETC-02, done); prediction and reconciliation: shared prediction systems on client and server, a history ring over `max_rewind_ms`, rollback and re-simulation with `step_subset`, ownership on the predicted timeline (NETC-03, review); a state from before the current history (after a snap, a resync or the first predicted tick) skipped instead of snapped, so one snap no longer ends reconciliation for the session, with a `prediction` row in the soaks (NETC-28, review); corrections drawn through a decaying visual offset and one-shot effects only on the first prediction (NETC-04, review); `#[derive(PredictedComponent)]` with per-field tolerances checked against the codec step (`euc_netcode_macros`, NETC-12, review); a predicted component on the event stream refused at compile time, by the derive and at registration (NETC-31, review); the kernel plugins running clock sync, input, prediction and the server's jitter buffers in the frame, with corrections drawn through physics' `VisualOffset` (NETC-13, review); presentation at the drawn pose (NETC-15, review); predicted spawns and despawns (NETC-14, review); matched spawns adopted in place without a rollback (NETC-16, review); interpolation of remote pawns and projectiles with an adaptive delay on the render clock and a starvation counter, drawn through `VisualOffset` (NETC-05, done); lag compensation: each input frame's view time and hit claims on the wire (message v3), the `LagCompensator`'s view-time band and rewound views, the server's hitscan and aim solve in the shooter's rewound view, the client's trace at drawn poses, and `HitVerdict`s with per-connection counts (NETC-06, review); projectiles swept in the shooter's view, the favour cap at `server_rewind_ms`, the cover rule refusing hits on targets long in fixed cover, and spawn expiry keyed off the server tick heard (NETC-07, review); interpolated components nothing predicts (doors, NPCs, animation state) through their own sink, `#[derive(Interpolated)]`, and drawn traces only of hit-relevant bodies (NETC-17, done); the view time at the trigger press: the game stamps each press with the render tick on screen, a fire press's frame takes that view, and remote entities are posed at it for the tick's prediction (NETC-18, review); the `netcode_*` agent surface behind `tools` (clock, buffers, prediction, a server's resolved hits, latency injection, captures) and `.mnetcap` captures of a client's last `netcode.capture_seconds` (10) of predicted and server states, inputs, reconcile reports and clock samples, recorded allocation-free and holding no token, key or address (NETC-08, review); `netcode_hitreg_scenario`, which runs the hit-registration scenarios headless on scenes of their own, bounded by a tick cap and a wall-clock budget, behind the P7 gate for 128 Hz past 48 players (NETC-19, review); `LocalSeats`, the server's own seats whose frames the game puts in `ServerInputs`, and a client-set `BOT` flag cleared and counted (BEH-10, done); an arrival trace and a client send record for the soaks, which grade each shot's path from the server's own records (NETC-25 PR 1, review); late claims, verdict only: a late frame's hit claims matched to the shot the server fired on its synthesised run and judged against the values stored at that tick, with damage unchanged, every late claim counted for anti-cheat as on time, and the soaks' unfired row judged by the late-claim bar (NETC-25 PR 2, review); a frame that runs several ticks sends every one of them in one message, with all their claims, and the UDP child and PIE run a catch-up as one frame (NETC-43, review); a client never claims a shot number twice after a too-old snap, by a ledger rule, and shots first fired in re-simulation get no claim and their own soak row (NETC-44, review); the shooter's hit confirm rides the owner slot's timing report (version 2), repeated until acked, hitscan only, and the soaks judge verdict latency from its arrival (NETC-32, review); interpolation follow-ups: live delay and cap settings, pawn and vehicle classes, a code-only delay multiplier refused for hit-relevant types, a 150 ms blend-out, run-ons swept against statics within a frame budget, buffers seeded from server states on hand-back, and afterimages that draw a despawned projectile to its impact at render time with one cue (NETC-46, review) | Hitscan rewind (`.../prediction-lag-compensation.md`) |
| Anti-cheat | **started:** `euc_anticheat` with violation events, review cases and their state machine, settings and counters (ACHT-01, done); the validator scheduler and the input and RPC validators (ACHT-04, done); the movement, fire-bucket and unmatched-claim validators over netcode's server record, `Review` only (ACHT-02, done); the visibility policy, which withholds pawns and projectiles a client could neither see nor hear with margins from its latency, failing open (ACHT-03, review); the line-of-sight sampler, which re-traces sampled confirmed hitscan hits in the rewound view the verdict used and reports a blocked one at `Review` (ACHT-05, done); server seats judged by every validator with their findings in a seat tally, never a case, and a client-set `BOT` flag as `Info` (BEH-10, done) | Server validation (`.../anti-cheat.md`) |
| Online services | **started:** the client SDK `euc_online` with the proto wire contract, `OnlineClient` calls that are polled with no async runtime, and an in-process fake of the services (ONLN-01, done); region ping beacons and the client pinger (ONLN-06, done); the gRPC-Web transport on `euc_tls`, driven from `Background` jobs with no thread or runtime (ONLN-11, done); the accounts service `euc_online_svc` with dev sign-in (tools only), profile bytes, export and deletion (ONLN-02, done); parties, invites, presence and block lists (ONLN-03, done); private sessions and join tokens checked by a dedicated server's `JoinGate`, with per-account and per-server mint limits (ONLN-04, done); capped ping beacons and the region list (ONLN-15, done); per-account read limits and the gRPC server's connection limits, the operator's as live settings (ONLN-16, done); fleet allocation on a local Agones cluster in two regions from the packed server image, pinned by digest, with the session's join key in the allocation and every end path releasing the server (ONLN-05, done); the services' own TLS (`euc_tls`'s `tokio` feature, `online-accounts --tls-cert/--tls-key`, certificate reload, a per-source cap and a TLS handshake deadline) and their own sign-in to the Kubernetes API with a projected service-account token, checked at start, run in a local kind cluster from the non-tools image behind a NetworkPolicy (ONLN-18, done) | Services, accounts, parties, matchmaking, fleet (`.../online-services.md`) |
| Verification and packaging | **partial:** transport tests; a networked bot fill soak of 12 bots and 4 clients (BEH-10, done), the deterministic 16-client net soak (VER-05, review), whose 10 minute run at 1% loss leaves only phantom shots unheard with late claims (NETC-25 PR 2; phantoms are NETC-39's) and movement findings on honest players (ACHT-12), and the same soak over real UDP processes (`gate.net_soak_udp`, MCP-23, review; the P3b → P4 gate needs both gates green); both soaks judge a `prediction` row per client from its first predicted tick (NETC-28, review); the server image layout is built (PKG-03, done) but not yet used by a soak | Net soak, bots, 150-player soak, server images |

The summary table below records the phase 1–2 audit. For the phase 3 areas above, use this section; it supersedes that table's status column for those rows.

## Master matrix: what each module gets, phase by phase

Each cell is the level due in that phase (**S** stub, **v1**, **v2**, **v3**, **↑** hardened at the same level, — not needed) and the specific features it brings, from the roadmap (§4), the phase plans and each spec's Evolution path. **Built** says where the module stands today; ✅ marks a phase whose row is met, 🔨 one being built now. The P3 column covers P3a and P3b: the networking rows and the net-sync parts of other rows are P3b, the rest is P3a (the [P3 plan](docs/game-engine/archive/roadmap/phase-3-action-slice.md#3-engine-modules-and-maturity) marks each row).

| Module | Built | P3 | P4 | P5 | P6 | P7 |
|---|---|---|---|---|---|---|
| **Core** | | | | | | |
| Runtime kernel | v1: job pool, tick clock, plugins, frame loop, Play protocol, game client (3D, 2D, 2D over 3D) | ✅ ↑ net receive/send phases, `TickTime`, latency priorities | v2: work-stealing deques, pipelined frames, late input sampling, server tick loop | ↑ | ↑ | v3: console topologies, job-graph caching, critical-path reports |
| Memory | v1 (partial): arena, pools, frame arena, tagged budgets | ↑ | v2: per-subsystem budgets, VM bump allocator, per-cell arenas | ↑ console page providers | ↑ | v3: predictive pressure, per-crate budgets in CI |
| Math | v1: vectors, quaternions, transforms, AABBs, `f64` world, PCG | ✅ ↑ quantisers, bit packing, determinism helpers, fixed point, unbiased RNG | v2: `f64` world, SoA kernels, correctly rounded trig | ↑ | ↑ | v3: cross-platform determinism matrix |
| ECS | v1: archetypes, sparse sets, schedules, events, snapshots, `EntityGuid` (ECS-09, done) | ↑ rollback snapshots, `EntityGuid`, parallel waves | v2: in-house deterministic scheduler, column snapshots | ↑ | ↑ | v3: relations, GPU-mirrored columns, shard handoff |
| Platform | v1: windows, keyboard, mouse, pads, raw input ring, display modes | 🔨 ↑ raw input thread (evdev, Raw Input) and SDL3 pads with motion in review; a SIGINT and SIGTERM stop flag (MCP-23); macOS raw mouse, adaptive triggers | ↑ | ↑ first console backend | ↑ | v3: every platform |
| Reflection | v1: RON, binary codec, cvars, schema, patches | ↑ replication attributes, `#[script_api]` | v2: migrations, in-house codecs, `LocKey` | ↑ | ↑ | v3: schema packages for mods |
| Diagnostics | v1: tracing, metrics, budgets, Tracy, crash report | ✅ ↑ net metrics registry | v2: overlay pages, capture artifacts in CI | ↑ | ↑ | v3: rolling capture ring |
| **Assets** | | | | | | |
| Asset pipeline | v1: glTF/FBX/PNG/EXR/WAV, mesh optimisation, BC7/BC5, DDC, cooks | ↑ BC6H, meshlets, audio encoding | v2: shared DDC, cook farm, determinism sandbox | ↑ ASTC | ↑ | v3: cache service, predictive cook |
| IO and streaming | v1: async reads with priorities, `.mpak`, VFS, residency | ↑ compression | v2: mip/LOD streaming, GPU decompression, DirectStorage | ↑ | ↑ patch and DLC packages | v3: console paths, mod mount |
| Asset database | v1: ids, dependencies, search, provenance, validation | ↑ `.mreg`, agent surface | ↑ generated props and foliage | v2: provenance at scale | ↑ | v3: shared index, signed attestations |
| **World** | | | | | | |
| Tilemaps (new) | v1: tilesets, flags, animations, metatiles, layers, patterns | ✅ ↑ multi-layer maps with draw priority (TILE-01, done) | ↑ Tiled/LDtk import, editor paint tool | v2: chunked streamed layers | — | — |
| World partition | — | — | v1: grid cells, streaming planner, HLOD, origin rebasing, data layers | v2: interiors, portals | ↑ server interest grid | v3: vertical slabs, shard cell sets |
| Terrain and foliage | — | — | v1: CDLOD, layers, VT, splines, foliage, impostors | ↑ | v2: mesh-shader terrain, virtual foliage, deformation | v3: voxel patches |
| Procedural generation | — | — | v1: graph runtime, terrain, biome, scatter, road nodes | v2: city layout, buildings, interiors | ↑ | v3: agent-authored graphs |
| Time and weather | S: wind field | (unchanged) | v1: clock, sun and moon, weather fronts, wetness, snapshot | ↑ seasons, shelter | ↑ networked, lightning | v3: altitude wind, local sources |
| **Rendering** | | | | | | |
| RHI | v1: `wgpu`, pipelines, passes, barriers, readback | ↑ low-latency present, staging ring, breadcrumbs | v2: native backends, bindless, async queues, mesh shaders | ↑ ray tracing | ↑ | v3: consoles, work graphs |
| Renderer | v1: render graph, GPU scene, deferred path, pixel canvas and overlay | ↑ visibility buffer, forward 3D, translucency | v2: async compute, virtual texturing | ↑ | ↑ | v3: GPU-generated passes |
| Geometry | v1: GPU frustum and HZB culling, LODs | ↑ meshlets | v2: cluster DAG, streamed pages, two-pass occlusion | ↑ | ↑ | v3: work-graph traversal |
| Materials and shaders | v1: material graph, instances, PSO cache and payload | ↑ PSO precompile, translucent pass, masked shadows | ↑ terrain domain, bindless, Slang | v2: layered BSDF, character shading | ↑ | v3: hit-lighting permutations |
| Character rendering | S: GPU skinning, G-buffer and shadow draws | 🔨 v1: dual-quaternion skinning per mesh, `char_*` tools, the LOD chain, unseen skinning skip, blendshapes, pre-integrated skin and eye and teeth shading in review; per-LOD meshes, occlusion culling | ↑ | v2: subsurface, hair, crowds | ↑ 150-participant LOD | v3: fur, wrinkle maps |
| Lighting and GI | v1: clustered lights, cascades, GTAO, SSGI, probes | ↑ contact shadows, SSR | ↑ VSM, SDF real-time GI, lightmaps | v2: RT GI, ReSTIR, night city | ↑ | v3: path-traced tier |
| Environment rendering | S: GPU sky and fog | ↑ | 🔨 v1: Hillaire sky, aerial perspective, moon and stars done (ENV-03); clouds (ENV-06), froxel fog | v2: water, rain | ↑ | v3: spectral sky |
| Post and upscaling | v1: TAA, exposure, bloom, LUT grade, tonemappers | ✅ ↑ competitive profile, flash limiter, accessibility filters | v2: upscalers, DRS, HDR, DOF, motion blur | ↑ ML upscaler | ↑ | v3: frame interpolation |
| VFX | v1: GPU particles, budgets, seeded spawns | ↑ impacts, tracers, `ImpactTable`, CPU sim target | 🔨 ↑ weather particles done (VFX-12); dust, spray, physics collision | v2: explosions, fire, smoke | ↑ | v3: work-graph spawning |
| Voxel (new) | v1: height-field meshes, oblique boxes, sprite figures, pixel material | ↑ shared vertices, atlas, animated tiles, figure depth and distance LODs (VOX-01 to VOX-04, done) | — | — | — | — |
| Isometric pixel rendering (new) | — | v1 (P3c) in `euc_iso`: projection and picking, CPU primitives with depth, ramps, dither, shadows, edges, ambient occlusion, bone figures, chunk baking and exploration masks (ISO-01 to ISO-06, done); GPU path matching the CPU: primitives, sprites, the canvas pass, shading and baking (ISO-07a to ISO-07e, review); on the CPU, anchors with a fall-through layer, swaying baked scenery and decals, a ground pass, cut-away and x-ray, pose blending with a bone mask (ISO-08 to ISO-11, done; ISO-12, done); on the CPU, darkness and point lights, side paint and shadow receivers, baked shadows, parallel compose, ramp grain and a ground layer (ISO-14, ISO-15 and ISO-17 to ISO-19, done; ISO-16, done); faster compose, repaint and shade over the job pool, and shading baked with the chunks (ISO-21, done; ISO-20 and ISO-22, done) | ISO-08 to ISO-11 and ISO-14 to ISO-19 on the GPU (ISO-13) | — | — | — |
| **Simulation and audio** | | | | | | |
| Physics | v1: rapier, joints, layers, queries, `move_and_slide`, deterministic | ↑ rewind buffers, `step_subset`, batched queries | v2: large world, CCD, cooking | ↑ cloth, ragdolls | ↑ | v3: articulations, GPU debris |
| Vehicles | — | — | v1: car, motorbike, mount, traffic | ↑ launch list, boats | v2: networked | v3: aircraft |
| Destruction | — | — | — | v1: fracture, support graphs, collapse | v2: networked | v3: persistent |
| Animation | v1: clips, graphs, foot IK, root motion | ↑ `AnimNetState`, aim offsets, montages | ↑ driving, mount | v2: motion matching, crowd LOD | ↑ | v3: learned projection |
| Audio engine | v1 ↑ 3D: events, banks, spatialisation, mixer; chip synth and sequencer | ✅ ↑ HRTF, occlusion, distance bands, duck cap, latency marker | ↑ vehicle loops, propagation | v2: music system, acoustics, dialogue banks | ↑ voice playback | v3: higher-order propagation |
| **Game AI** | | | | | | |
| Navigation | S: bake, A* with funnel | 🔨 v1 partial: tiles, sliced paths, ORCA crowds; regions and contours, detail mesh, links, dynamic obstacles still to do | ↑ lane graph | v2: crowds, dynamic tiles, flow fields | ↑ | v3: flight, water |
| Behaviour | S: crowd score | v1 not started: brain runtime, behaviour trees, blackboard, perception, cover, squads, bots | ↑ | v2: utility, GOAP, smart objects, intent layer | ↑ bot fill | v3: learned policies |
| Population | — | — | v1: road traffic | v2: pedestrians, police, schedules | (unchanged) | v3: 2,000 pedestrians |
| **Gameplay** | | | | | | |
| Input | v1 ↑: actions, contexts, curves, haptics, replay | 🔨 ↑ `InputFrame` and bit-packed codec done; aim assist pipeline and audit in review | ↑ vehicle controls | ↑ accessibility, glyphs | v2: competitive tuning | v3: server batch decode |
| Gameplay framework | v1: pawns, movement modes, camera, saves, grid movement | ↑ weapons, damage, predicted hits | ↑ mount, race rules, replays | v2: inventory, interaction, world saves | ↑ sessions | v3: online persistence |
| Scripting | v1: visual scripts, host bindings, hot reload | ↑ | ↑ | v2: WASM sandbox | ↑ | v3: mods |
| UI runtime | v1: widget tree, layout, text, HUD pieces, menu cursor | ✅ ↑ mission HUD: minimap, crosshair, hit markers, kill feed, waypoints | ↑ map, race HUD | v2: localisation, RTL, accessibility | ↑ | v3: world UI at density |
| Player settings | v1: documents, presets, display, probe, menu | ✅ ↑ session locks, cm/360, roaming, `settings.applied` | ↑ distance, foliage, DRS rows | ↑ accessibility, console | ↑ voice | v3: per-user profiles |
| Narrative and cinematics | S: camera sequences, dialogue text boxes | ↑ the closing beat (choices in dialogue) | ↑ race definitions | v2: missions, dialogue graphs, sequencer | ↑ live boards | v3: persistent journals |
| **Networking** | | | | | | |
| Transport | v1: connection core, channels, reliability, conditioner, UDP and loopback, `NetCodec` derive | ✅ v1: connection core, channels, reliability, conditioner, loopback, UDP | ↑ | ↑ | v2: in-house, batched IO, hole punching | v3: shard links |
| Replication | — | v1 (next): registry, baselines and deltas, RPCs, relevancy, ownership | ↑ cells | ↑ | v2: interest management at 150 | v3: server meshing |
| Prediction and lag compensation | — | v1 (next): prediction, reconcile, interpolation, hitscan rewind | ↑ vehicles | ↑ | v2: 128 Hz | v3: shard handoff |
| Anti-cheat | — | v1 (after): server validation | ↑ | ↑ | v2: detection, integrity | v3: mesh-wide cases |
| Online services | — | v1 (after): servers, private sessions, accounts | ↑ race drop-in | ↑ | v2: fleet scale, voice, parties | v3: persistence |
| **Editor** | The studio's modules (editor shell, world editor, graph tools, collaboration) moved to the studio's repository in October 2026 | | | | | |
| **AI tooling and build** | | | | | | |
| Agent orchestration | v1 (partial): task board, harness launch, content agents | ↑ worktrees, approval gates | v2: harness plans by default, merge-queue bisect | ↑ | ↑ live-ops tasks | v3: 500 runs |
| Engine MCP | v1: tools, sessions, studio serving | ↑ networked multi-world sessions | v2: GPU sessions, warm pools | ↑ | ↑ | v3: session forks |
| Verification | v1 ↑: harness, gates, goldens, determinism checker | ↑ transport fuzz tests; bots; ↑ deterministic 16-client net soak (VER-05, review), the real-UDP run open | v2: streaming gates | ↑ city bots | ↑ 150-player soak | v3: flagship soaks |
| Build system | v1 (partial): workspace, layer check, CI | ↑ sccache | v2: remote execution | ↑ | ↑ | v3: hermetic builds |
| Packaging and deployment | v1: signed archives, store depots, PSO warm-up | ↑ server images | ↑ patching | ↑ consoles | v2: live patches, DLC | v3: streaming host |
| Telemetry and live ops | S: local crash report | ✅ v1: events, consent, upload, symbolication, remote config | ↑ | ↑ | v2: experiments, heatmaps, alerts | v3: flagship scale |
## Summary table

| # | Module | Crate(s) | Due by P2 | Status | Done | Still to do (phase) |
|---|---|---|---|---|---|---|
| **Core** | | | | | | |
| 1 | Runtime kernel | `euc_kernel`, `euc_client` | v1 ↑ | 🟡 | Priority job pool with profiler hooks, scoped jobs and deterministic and shuffle modes, fixed tick clock, latency markers, an app state stack, plugins (server and test modes refuse plugins that need presentation), frame loop, the `kernel_*` agent tools on headless sessions (in `euc_kernel` behind `tools`, KERN-14), the Play (PIE) protocol, and a game client that opens any game's window, renderer, input, audio and content; the client honours `r.pipeline`, so 2D games get the pixel canvas and new 2D games start on it; a 2D game turns off the client's `world` feature and links no 3D world stack, physics or mesh importers (KERN-16, done; KERN-18, done), nor post or TLS (KERN-19, done); `--shot` runs with no window, a 2D game's canvas survives a lost device, and the overlay shows the GPU frame time (KERN-17, done); shots at given frames, several a run, and `--replay`/`--record` of input sessions (KERN-20, done); a server tick loop on an injected clock with exact deadlines, bounded catch-up and per-tick busy time against `kernel.server_tick_budget_ms` (KERN-10, done), time-scale requests from phase callbacks (`PhaseContext::request_time_scale_nudge`, applied after the phase; NETC-13, review), `parallel_for` and `parallel_chunks_mut` over scoped jobs (KERN-21, done), `parallel_rows` over several per-pixel buffers in step (KERN-22, done); in a browser (wasm32) the client runs on the page's canvas and event loop (PLAT-24, review) | **P1 debt:** the kernel's `FrameLoop` under the client, `kernel_top_jobs` and per-priority wait times; games stepping by `Client::play_ticks` and drawing a free camera on `Client::play_ejected`; with `gameplay-vfx`, smoke drawn at its gameplay volume (GAME-44, done). **P3:** network phase, `TickTime`, latency priorities. **P4 (v2):** work-stealing deques, pipelined frames. **P7:** v3 |
| 2 | Memory | `euc_memory` | v1 ↑ | 🟡 | Arena, pools, frame arena, tagged budgets, tagged global allocator on mimalloc, aligned blocks, virtual-memory frame arenas, pressure with hysteresis and reports (Hard at the budget or on a refusal, ordered delivery, MEM-09 done), a Miri ci step on a pinned nightly (MEM-10, done), a commit fallback to the bytes needed (MEM-11, review), realloc that keeps its leak sample safely (MEM-12, done), leak sampling with marks and diffs, `mem_*` tools, an arena per streamed world cell released in one call with a report by cell, pressure scoped to a tag or the platform limit, evaluated once a frame, with refusals that decay (MEM-06, review) | **P1 debt:** reading the pressure settings, allocation guards, naming leak sites. **P4 (v2):** per-subsystem budget profiles (MEM-13); world partition stages each cell's data in its arena through `ArenaSlice` handles (WPART-22, review), payload kinds next (WPART-30). **P5:** console page providers. **P7:** v3 |
| 3 | Math | `euc_math` | v1, ↑ 3D | 🟡 | 2D and 3D vectors, `Vec4`, `Vec3A`, matrices, quaternions, transforms, AABBs, `f64` world positions, PCG32 streams, seeded value, Perlin and simplex noise with fBm and domain warp, Catmull-Rom and Bézier splines with arc length and rotation-minimising frames, `SightVolume` sight-blocking spheres and boxes with a bit-identical `optical_depth` (VFX-11, done), the usual `Vec2` operations and the shared vector operators (MATH-09, done), Bridson Poisson-disc sampling with a mask filter (MATH-10, done), strict-mode `exp`, `ln` and `pow` from IEEE basic operations and `error_bounds()`, the tested bound of every approximation (MATH-05, done), `DAabb` world bounds, cell-relative `QuantizedWorldPos` at 54 and 78 bits and the 100 km precision soak (MATH-06, done), `Plane`, `Sphere`, `Frustum` with plane masks and 8-wide `Aabbx8` batch kernels for frustum culling, sphere overlap, union and transform of bounds, bit-identical to their scalar references (MATH-12, done) | **P1 debt:** OpenSimplex2, Worley noise and batch noise, Hermite and B-spline curves, closest point on a spline. **P3:** strict determinism mode, fixed point, network quantisers, SIMD/SoA kernels. **P4 (v2):** ray queries, `Obb`, intrinsic SoA kernels. **P7:** v3 |
| 4 | ECS | `euc_ecs` | v1 ↑ | 🟡 | Archetype tables, sparse sets, entities, resources, change ticks, commands, events, seven schedules, snapshots, a system graph, a wave planner, typed queries, function systems, a 10,000-tick headless determinism test, parallel waves, lock-free entity reservation, reflected components, perf-gate benchmarks, `ecs_*` agent tools in the crate (ECS-15, done), `EntityGuid` with a per-world index (ECS-09, done), change iteration by `ComponentId` (`changed_since`, `component_id`) with one tick rule past 2^32 and registration that refuses clashing names (ECS-11, done), `ChildOf` on the hook table with re-parenting fixed, cycles refused and the hierarchy carried by snapshots (ECS-16, done), guid minting and derivation (`GuidMinter`, `EntityGuid::derive` v1, ECS-18, done), world snapshots that carry entity references and the free list's order (ECS-21, done), removal records by component id in one bounded ring per world (ECS-19, done), one canonical name per reflected component, its type path, whatever the init order (ECS-22, done), rollback column snapshots that restore a scoped set's values and nothing else (ECS-10, review), with one entity's captured values moved to another (`ColumnSnapshot::rebind`, NETC-16, review), `add_system_between` for a system with an anchor on each side (NETC-13, review) | **P1 debt:** iteration, spawn and snapshot speed (past their hard limits), Miri. **P4:** whole-world rollback (ECS-23). **P4 (v2):** in-house deterministic scheduler. **P5+:** `Relation<R>` |
| 5 | Platform | `euc_platform` | v1, ↑ gamepads | ✅ | Windows, keyboard and mouse, text input and IME events, gamepads with rumble, a timestamped raw input ring, a raw input thread for the mouse (evdev, Raw Input) in review, SDL3 gamepads on their own thread with gyro and accelerometer samples, trigger rumble and handheld detection in review (gilrs as the fallback), batched UDP with socket options in review, the kernel's per-socket drop count and granted buffer sizes (TRAN-27, done), display modes, atomic file writes, known folders; winit, SDL3 and gilrs behind the `window`, `gamepads` and `gamepads-gilrs` features, so servers build without them; `load_or_quarantine` sets aside a save that does not parse (PLAT-14, done); on Linux a crash report names the executable's build id and load bias, gathered at install (TELE-06, done); a browser build (wasm32) with a clock that works there and settings and saves in the page's local storage (PLAT-24, review) | **P1 debt:** the Windows and out-of-process crash handlers, clipboard, file dialogs. **P3:** the raw input thread's Windows check, the pad checks on real pads and gilrs's removal (PLAT-11), macOS raw mouse, raw keyboard. **P4:** adaptive triggers (PLAT-12), SDL pads on macOS (PLAT-13). **P5:** first console backend. **P7:** all platforms |
| 6 | Reflection | `euc_reflect` | v1, ↑ editor hints | 🟡 | `#[derive(Reflect)]` (`euc_reflect_macros`) with `TypeInfo` and a `TypeRegistry`, `EditorHint` field hints, RON, hardened binary codec, typed cvars, JSON Schema, patches with diff and invert, `#[net]`/`#[replicated]` stored as opaque attrs (REFL-04, done), and netcode's `#[predicted]`/`#[predict]` (NETC-12, review), `TypeInfo::path` with `#[reflect(path)]` pins, `#[non_exhaustive]` type descriptions and a `TypeRegistry` keyed by path (ECS-22, done), `SessionValues` for `Session` settings, checked and layered last, never saved (REFL-10, done); type versions and migrations with a versioned binary form (REFL-05, done) | **P1:** the studio's inspector reads `EditorHint` (SHELL-03). **P3:** `#[script_api]` and function reflection. **P4 (v2):** migrations, in-house codecs, `LocKey`. **P7:** v3 |
| 7 | Diagnostics | `euc_diagnostics` | v1, ↑ GPU profiling | 🟡 | Tracing, log ring and capture, metrics, histograms, a metric registry with interned keys and per-thread shards, budget monitors, checks, Tracy spans and `trace.json` from the kernel's profiler hooks, GPU spans on the same timeline, kernel latency gauges, `euc.mem.*` and `euc.math.*` gauges and cvars, the JSON `CrashReport` in a folder per session, with attachments, `euc.frame.gpu_us` while passes are timed (KERN-17, done); crash reports name their modules, and `symbols` holds the symbol table format, lookup and frame rebasing shared by the packer and ingest (TELE-06, done) | **P1 debt:** `math.*`/`mem.*` agent commands. **P3a:** overlay pages (frame, memory, jobs, net) drawn by the game client, toggled by `diag.overlay_key` (DIAG-06, done). **P2 debt:** render features moving to `Device::timed_pass` so their passes show as GPU spans. **P3:** net metrics registry. **P4 (v2):** overlay pages, capture artifacts in CI. **P7:** v3 |
| **Assets** | | | | | | |
| 8 | Asset pipeline | `euc_asset_pipeline`, `euc_asset_format`, `euc_ddc` | v1 | ✅ | glTF/GLB, FBX (worker process), OBJ, PNG, JPEG, EXR, KTX2, WAV import; the mesh importers, meshoptimizer and the collider cook behind a default `mesh` feature (KERN-18, done); BC7/BC5; animation compression; local DDC; hot reload; release cooks; cooked blocks to the GPU as they are, meshlets in cooked meshes, FBX textures and morph targets, sounds cooked to Opus or PCM16 `EAM1` media (APIPE-08, done), mesh colliders cooked to `.mphys` sub-assets (APIPE-15, done), data images cooked with exact texels (APIPE-16, done), pixel-art colour images cooked with exact sRGB texels, per `.meta` or by `cook.color_images: "exact"` (APIPE-19, done), Aseprite sprite sheets (`.sheet.json`) cooked with clips and events (APIPE-17, done), as the packed atlas with a frame table in `MSPR` v2 and a sheet-only cache key (APIPE-20, done), the cooked texture and sprite sheet records and the wire codec in the L0 `euc_asset_format`, re-exported here (APIPE-21, done), cooked texture decode bounded by the cook's 16384 × 16384 pixel limit with checked sizes (APIPE-31, done), Opus behind a default feature with `snd.cook_opus` (AUD-12, done), the cache in the L0 `euc_ddc` with a folder-share shared cache behind it, the `CookStep` harness for other modules' bake steps and the double-cook job (APIPE-09, done); `simplify_mesh`, the simplifier wrapper the world cook's HLOD proxies use (WPART-08, done) | **P2–P3 (v1):** BC6H, partitioned BC7, audio import beyond WAV. **P4 (v2):** object-store shared DDC (APIPE-22), cook farm, determinism sandbox. **P5:** ASTC. **When licences are decided:** USD, Alembic |
| 9 | IO and streaming | `euc_io` | v1 | ✅ | Async reads with five priorities and deadlines, `.mpak` v2 with zstd block compression (`euc_compress`, IO-05) decoded on kernel jobs (IO-12) and block hashes, a VFS mount stack, residency budgets, signed packages; games load cooked content through it | **P2–P3 (v1):** io_uring/IOCP adapters, dictionary training, LZ4. **P4 (v2):** mip and LOD streaming by distance, GPU decompression, DirectStorage, IO traces, overlay. **P6:** patch and DLC packages. **P7:** v3 |
| 10 | Asset database | `euc_asset_db` | v1 | ✅ | UUID ids in `.meta` sidecars, dependencies, BM25 search, provenance with approval, source-list import, validation rules, budget profiles, placeholder fallbacks, on-disk index cache, `.mreg` runtime registry | **P2–P4 (v1):** placeholders by asset id, agent surface. **P4:** generated props and foliage. **P5 (v2):** provenance at scale. **P7:** shared index, signed attestations |
| **World** | | | | | | |
| 11 | World partition | `euc_world`, `euc_world_cook`, `euc_world_render` | S cell grid | 🟡 | The cell grid: `GridDesc`, `CellId`, cell bounds, loose assignment of objects to cells, the cook's cell sort (WPART-01, done); the world manifest: a checked in-place reader and a deterministic writer (WPART-02, done); the cell state machine with cancellation, timeouts and retry over an IO trait, a scripted IO and the `euc_io` bridge (WPART-03, done); streaming sources and the planner: per-level radii, priorities, byte and cell budgets, keep margin (WPART-04, done); the spatial index: `SpatialIndex`, an in-house incremental loose quadtree of entity bounds, and `SpatialQuery` for the cell at a point, cells under a box or along a ray, and entities in a sphere, box or view volume or nearest a point, in entity order (WPART-12, done); activation: entity payloads spawned a slice at a time through reflection, payload kinds for other modules, cell events, and `WorldPartition` running it all once a tick (WPART-06, done); look-ahead: moving, turning and scripted sources sampled ahead, cells due when the source gets there (WPART-05, done); HLOD proxies: the cook merges the content below every cell at level 1 and above into one cooked mesh within a triangle budget, with a descriptor, listed in the manifest (WPART-08, done), each proxy a cached cook step so an edit rebuilds only the proxies above it (WPART-19, done), with objects that have an impostor asset placed as impostors from level 2 up (WPART-20, done); origin rebasing: `OriginPolicy` keeps the local origin within 2 km of the primary source on a 1 km grid and publishes `OriginShift` at the tick boundary, servers never rebase, and the renderer takes the origin through `Renderer::set_origin` (WPART-07, done); data layers: records, three states, conditions, a replicated-layer message, a priority override order, and switches on active cells as a diff of that layer alone (WPART-10, done); level instances: a level cooked once and placed many times, nested to depth 4, with derived guids, placers for the transform and patch overrides, and the cook's writers and expansion check (WPART-11, done); the HLOD runtime: proxies resident near sources, one shown per region not live, an 8-tick fade, and content held until its proxy is on screen (WPART-09, done); persistence hooks: a per-cell delta of removed entities, component patches and added entities, captured as a cell unloads and applied as it loads, with a versioned encoding and an intake for a save's global tombstones (WPART-13, done); settings read into the configs (ten keys live), the origin moved by the partition, streaming stats with pop-ins, holes and deadlines, `euc.world.*` metrics and budget monitors, a transition timeline, debug views, and `WorldPartitionPlugin` on the kernel's tick (WPART-14, done); pinned regions and the `world_*` agent surface over headless sessions: a generated world, driven sources, pins, layers, cells, stats, timeline and a run that reports pop-ins (WPART-21, done); payloads parsed once per activation, a tested due-tick mapping, a panic-free HLOD level walk and the look-ahead spread through `det::sin` (WPART-23, 24, 25, 29, review); cell entity payloads cooked through the cache keyed by component layout, with the layouts recorded in `MCEL` v2 and checked at activation (WPART-26, review); `eucalyptus-cook world hlod`, with why each proxy was rebuilt (WPART-28, review); the HLOD proxy render feature in the client crate `euc_world_render`: proxy meshes in the G-buffer and their impostors through geometry, faded together at the opacity interpolated between ticks, with eight golden screenshots (WPART-27, review); far HLOD cells cast in lighting's shadow maps, proxy meshes and their impostors at the proxy's opacity, `world.hlod_shadows` live (WPART-31, review); an arena per live cell under `MemTag::World` holding its staged layouts and level instances, released in one call, with memory by cell in the stats and the `world_*` tools (WPART-22, review) | **P4 (v1):** the save side of cell deltas (GAME-45), the index's ECS feed and unloaded cells. **P5 (v2):** interiors and portals. **P6:** server interest grid. **P7:** v3 |
| 12 | Terrain and foliage | `euc_terrain`, `euc_terrain_cook`, `euc_terrain_render` | S tiles, sampling, streaming, roads, drawing and nav export | 🟡 | Cooked heightfield tiles with the `MTRT` payload writer and reader, `Terrain::sample` and `sample_batch` over resident tiles, and the tile cook from float source tiles with bit-identical shared edges (TERR-01, done); roads at cook time: spline curves, height conform and paint on source tiles, junctions, road and junction meshes per cell, and the `MTRD` lane and junction data per cell (TERR-07, done), its decoder refusing non-finite floats (TERR-17, review); drawing: a GPU tile pool and CDLOD patches with crack-free blending between levels, into the G-buffer and shadow depth (TERR-04, done), re-mirrored when the `Terrain` is replaced (TERR-16, review); streaming: the `terrain`, `terrain_hlod` and `foliage` cell payload kinds, far heightfields that sampling falls back to, and foliage instances as data (TERR-02, done); layers: a world's layer table and each tile's eight weighted layers blended per pixel (TERR-05, done), drawn by a Terrain-domain material with colour, normal and surface maps for each layer (MAT-10, done); lit golden views of the CDLOD hills, painted and textured layers (TERR-15, review); nav and surface exports: a tile as a grid of heights and per-quad areas for the navmesh builder, a layer's surface type and `surface_at` (TERR-11, done); persistent foliage cooked: types, scatter rules and placements into each cell's `MTFL` list, seamless and deterministic, with the `forest_dense` test world (TERR-08, review); persistent foliage drawn: one geometry instance batch per cell and type, each instance handing over to its impostor at `foliage.impostor_distance_m`, and the `forest_dense` gate counted on any adapter with its bench for reference hardware (TERR-18, review); GPU ground cover: grass scattered around the camera by a compute pass in integers, equal bit for bit to its CPU twin, and drawn as tufts that sway with the wind (TERR-09, review); ground cover kept off or grown along roads by spline distance, held in competitive modes, and a determinism gate with a fixed checksum (TERR-19, review); ground cover shaded by a Foliage-domain material and casting shadows by its types' shadow modes (TERR-21, review); ground cover drawn as meshes, compacted by type, each mesh type with its own material (TERR-22, review); editing: a terrain document of authored sources, splines and foliage taking strokes (sculpt, smooth, flatten, paint, holes), spline and foliage edits with undo and redo, the `MTED` edit log and cooking only the stale region again, debug views as numbers and lines, and the `terrain_*` agent surface (TERR-12, review); source tiles on disk, a document opened from and saved to them (TERR-20, review); the cook through the derived-data cache: each cell's tile, far tile and foliage list a step keyed by what it reads, from the document or the files on disk, so an edit cooks again only what it reaches and a clean checkout cooks from a shared cache (TERR-23, review); thermal and hydraulic erosion as a brush op and a region edit, undoable and logged, with its agent tools (TERR-25, review); the level and weights debug views drawn offscreen and returned as a PNG by `terrain_capture_debug_view` (TERR-24, review); undo that keeps only the changed rectangle and the editor's brush and re-cook benchmarks (TERR-26, review); a scatter rule preview and `terrain_foliage_preview` (TERR-27, review); ground cover bent and flattened by an interaction field of characters' and vehicles' stamps around the camera, and trees, bushes and rocks removed by a position-keyed event kept through world partition's cell deltas (TERR-10, review) | **P4 (v1):** colliders with per-quad physics materials, far terrain drawn, the plugin, layers and their maps as assets, VT, junction templates, the ground-cover runs on a second vendor and reference hardware, brush kernels within the 8 ms stroke row. **P6 (v2):** the world frame, mesh-shader terrain, virtualised foliage, deformation. **P7:** v3 |
| 13 | Procedural generation | `euc_procgen` | — (v1 at P4) | 🟡 | The graph asset (`.procgraph.ron`, structure checks, content hash, `Reflect`), the node trait and registry, parameters, the generation context with per-node random streams, the sample lattice (PROC-01, done); the graph compiler: type, cycle, parameter and mode checks, evaluation order, halo propagation, node keys (PROC-02, done); the tiled evaluator on kernel jobs with an in-memory cache, `Field`, tiled-equals-whole and any-worker-count gates (PROC-03, done); the proc DDC: offline node results in the derived-data cache, a warm run reads only the requested outputs (PROC-04, review); noise, remap, blend, terrace, slope, curvature and distance nodes, and the tiling gate as a function (PROC-05, done); thermal and hydraulic erosion, the CPU reference, offline only (PROC-06, done); lakes, flow accumulation and rivers over a whole domain, climate masks and Whittaker biome classification (PROC-07, done); Poisson scatter with density, exclusion and avoidance, filters, merges and placements with stable ids (PROC-08, done), with clusters and placements aligned to the ground (PROC-18, review) and no `powi` (PROC-19, review); spline sets, designer anchors, highway routing by A* with grade and radius limits, spline masks (PROC-09, review) | **P4 (v1):** generated splines into terrain roads, bake and overrides. **P5 (v2):** city layout, buildings, interiors. **P7:** v3 |
| 14a | Tilemaps (new) | `euc_tilemap` | — (v1 for 2D games) | ✅ | Tilesets with per-tile flags and animations, metatile blocks, layers, border patterns, visibility queries, layered maps with below and above passes and parallax, a collision grid with chunks, blockers, circle moves, raycasts, sight and path costs (TILE-06, done), a bucket index so queries test only nearby blockers (TILE-07, done), exploration masks for fog of war with sight-limited reveals, changed-chunk tracking and snapshots (TILE-08, done), queries over moving bodies (circle, arc with or without sight, hitscan; TILE-09, done; TILE-10, done), draw-in and ragged edges for masks, chunk take and insert, and a streamed region grid for endless maps (TILE-11, TILE-12, done) | **When a 2D game needs it (v2):** object layers, Tiled/LDtk import, chunked streamed layers, a world-editor paint tool, agent surface |
| 14 | Time and weather | `euc_weather` | S wind field | ✅ | A wind field that rises with height, seeded gusts, a global gust boost; the world clock, calendar and kernel plugin (WTHR-01, done); sun, moon and stars against a golden table (WTHR-02, done); weather regions with Markov chains over a climate profile (WTHR-03, done); fronts and a ranked override stack (WTHR-04, done); wind driven by the weather, still pure (WTHR-05, done); coarse surface wetness, puddles, snow and mud per region (WTHR-07, done); `env_*` agent tools with fast-forward (WTHR-08, done); the budget benches but the snapshot's (WTHR-12, review); wind sampling within its hard limit, bit-identical (WTHR-13, review) | **P4 (v1):** the snapshot and its replication (WTHR-06). **P5:** seasons, shelter. **P6:** networked and locked weather, lightning. **P7:** v3 |
| **Rendering** | | | | | | |
| 15 | RHI | `euc_rhi` | v1 ↑ | ✅ | `wgpu` behind handles, adapter pick with software fallback, async pipeline cache with an on-disk `.mpso` cache and a crash-loop guard, five blend presets (alpha, premultiplied, additive, multiply, max), passes, indirect draws, validated barriers, fences, readback, timed GPU probe pass, per-pass GPU timings with frame numbers, mip-chain and BC uploads, `rhi.present_mode` applied to the swapchain, staging ring for every upload (mapped chunks, write-through on the web), a readback ring with futures for every copy to the CPU (RHI-22, review), a 425-test conformance suite on the public API, a fuzzed `.mpso` loader, the vendor-neutral low-latency provider with GPU-done markers, device-lost reports from per-submit breadcrumbs with client recovery, a pipeline compile thread joined when its last cache handle drops (MAT-15, done); WebGL2 in a browser build (PLAT-24, review) | **P4 (v2):** upload scheduler, in-stream readback (RHI-26), native Vulkan/D3D12/Metal, real barriers and aliasing, async queues, bindless, mesh shaders, adapter memory. **P5:** ray tracing, vendor low-latency providers. **P7:** consoles |
| 16 | Renderer | `euc_renderer` | v1 | ✅ | Render graph with culling, aliasing and barriers, views, GPU scene, mesh pool, deferred 3D path, debug views, 2D camera and sprites, the pixel canvas for 2D games (persistent textures, whole-pixel scaling, bitmap fonts, a canvas-sized target with a nearest scale pass, quad transforms about a pivot, cursor mapping, sprite sheets with facings and opaque bounds, built from cooked sheets (APIPE-17, done; packed atlases, APIPE-20, done) or any packed frame table with named clips (REND-24, done), a built-in debug font (REND-22, done), alpha, additive and multiply quads, ink layers, a grade before the HUD (REND-19, done), lighting from an ambient, 2D lights and emissive masks (REND-20, done), palette-animated indexed textures (REND-21, done)), extraction into an owned render world, mirrored instances drawn in their own winding bins, translucency (sorted forward pass; one queue per view that orders every feature's translucent items back to front in one pass, glass its first source, REND-14, review), and the forward-lighting contract (per-view graph inputs at group 2; the lighting volume part, LGT-16, review), mip level, wireframe and GPU timings debug views with non-blocking pass timings, the `render_*` agent tools, and the shading-model contract (the model word in the thin G-buffer, the registered-model table, the shading model debug view), the `visbuffer` pipeline (id raster, GPU material binning over 8 × 8 tiles, the default material's resolve; REND-06, done), two-sided default materials in their own bins (REND-16, done), the canvas keeps CPU copies of its textures and restores them on a new device (KERN-17, done), cooked records read through `euc_asset_format` with the asset pipeline only under `tools` (APIPE-21, done), `CanvasLayout` and `Client::cursor_canvas` for the cursor's canvas pixel (REND-25, done), a built-in 4×6 font with outlined, shadowed and boxed text (REND-26, done), streaming canvas textures written in place with no device-loss copy (REND-27, done), moving instances drawn between their last two ticks through `euc_physics::drawn_transform` (REND-17, done), with no motion vectors across a snap (REND-28, review), compact 32-byte static instances placed in their streaming cell and expanded on the GPU, with an origin move costing one entry per cell (REND-10, done), world partition's `static_meshes` payloads streamed into them and its origin handed to the renderer by `euc_world_render::WorldStatics` (REND-31, review), every shader reading GPU scene instances through `SCENE_WGSL` accessors (REND-32, review), compact static instances stored as their 32-byte record alone and decoded in place, with seven storage buffers in the scene group (REND-34, review), the precision row measured 100 km out (a 1 mm checker within FLIP 0.005 with the origin at the camera, under 0.015 px of jitter over 600 frames with origin moves) and `bench_rebase` timing an origin move on the CPU (REND-33, review); the participating-media contract (`media.target`, `media.grid`, `MediaWrites`, `MEDIA_WGSL`) through which writers add medium to the environment's fog (ENV-18, review) | **P2–P3 (v1):** forward 3D, cluster ID view. **P4 (v2):** async compute, virtual texturing. **P7:** v3 |
| 17 | Geometry | `euc_geometry`, `euc_geometry_format`, `euc_geometry_build` | v1 | ✅ | GPU frustum and HZB culling, discrete LODs, indirect draws, shadow-view culling, frozen culling, LOD and occlusion debug views, compute skinning (linear and dual quaternion), meshlet culling into the visibility buffer, two-pass instance occlusion, every culled instance and meshlet into the `visbuffer` id raster at its LOD (in review), the cluster builder and the `ClusterMesh` format (GEOM-06, done), the impostor baker and the `Impostor` format (GEOM-05, done), instanced draws per mesh and LOD built on the GPU, per-instance cull data and instance batches (GEOM-15, done), the cluster cook step with the fallback mesh and the rendered quality gate (GEOM-14, done), the quality gate within 0.01 at all three distances with the test mesh's normals (GEOM-21, review), meshlet culling past one dispatch, bounded visibility-buffer records, per-instance cull data on the meshlet path and the impostor bake through the memory gate (GEOM-17 to 20, review), impostor rendering: registered impostors and fadeable groups of placements drawn into the G-buffer with the three-frame blend and depth parallax, `geo.imposters` live (GEOM-16, review), impostor shadows: the same frames and coverage drawn into shadow views with a bias in shadow texels, `geo.imposter_shadows` live (GEOM-22, review), impostor groups with a draw distance range that hands over with an instance's, and scoped group keys (TERR-18, review), impostor placements culled on the GPU: large groups in a pool written when they change, culled per view into indirect draws with the CPU path's image (GEOM-23, review), GPU scene instances switched to their impostor per instance by the cull past their impostor distance, shadows from the main view's distance (GEOM-24, review), the mesh and its impostor cross-faded by complementary screen doors over `geo.imposter_fade_m` in main views (GEOM-25, review), and in shadow views and the `visbuffer` id raster (GEOM-26, review), a lavapipe crash in shadow views over the foliage block worked around in the instance cull (GEOM-27, review), the switch and the impostor shadow pipeline handed to lighting's CPU-culled shadow maps (LGT-19, review), the `MapCasters` hook through which placement groups and other features cast into those maps (WPART-31, review) | **P2–P3 (v1):** the cluster builder, the other debug views, `geo.*` surface. **P4 (v2):** two-pass occlusion for clusters, cluster DAG, streamed pages, software raster, per-cell instance ranges. **P7:** v3 |
| 18 | Materials and shaders | `euc_materials` | v1 | ✅ | Material graph to WGSL, instances, standard PBR, G-buffer drawing with material occlusion, masked shadows, run-time removal, per-entity overrides, PSO cache and cooked PSO manifest, first-launch warm-up and the prewarm gate, hot reload, `mat_*` agent tools, visibility-buffer resolve shaders, decal and particle domains, translucent domain, lit particle stages and the flipbook material, the shading-model registry (thin encoding; decals keep other models' slots), the terrain domain (MAT-10, done), the post-process domain drawn by post before the grade (MAT-17, review), the UI domain drawn by the UI renderer behind `euc_ui`'s `materials` feature (MAT-18, review), the volume domain for a caller's compute stage, with no caller yet (MAT-16, review), the foliage domain (blades and cards from a caller's stage, into the G-buffer and shadows, built for ground cover, TERR-21, review), particle materials lit from the renderer's lighting volume through a stage's volume entries (VFX-27, review) | **P2–P3:** the session `mat.*` commands, masked materials in the visibility buffer. **P3:** PSO precompile. **P4:** a volume caller (ENV-05), bindless parameters, Slang with native shader targets. **P5 (v2):** layered BSDF and extended model data (with REND-15). **P7:** v3 |
| 19 | Character rendering | `euc_char_render` | S | ✅ | G-buffer and shadow draws from geometry's compute skinning, per-view frustum checks, screen-door fade, ECS characters through the render world, dual-quaternion skinning per mesh, `char_*` agent tools, `CharacterLodChain` picking each character's LOD by tier and screen-size distance with the hero cap, no skinning for characters no view sees, blendshapes in the skinning pass, pre-integrated skin (shading model 1, with the CHAR-02 review follow-ups, in review), and eye and teeth shading models 2 and 3 with iris parallax and the CHAR-03 review follow-ups (CHAR-03, done; CHAR-15, done), extraction of the drawn pose (`WorldTransform` plus physics' `VisualOffset`, NETC-13, review), normal maps through the skinned tangent frame (CHAR-16, review) | **P3 (v1):** per-LOD meshes, occlusion culling, the rest of `r.char.*`. **P5 (v2):** subsurface, hair, crowds, impostors. **P6:** 150-participant LOD. **P7:** v3 |
| 20 | Lighting and GI | `euc_lighting` | v1 | ✅ | Clustered lights in physical units, deferred PBR resolve, sun cascades, spot and point shadows, GTAO, one-bounce SSGI with denoiser, baked SH probes, slope-scaled shadow bias, contact shadows, SSR with probe fallback, rectangle and disc area lights (LTC; discs stay finite and track an f64 twin near their own plane, LGT-18, done), emissive-mesh lights, a path-traced reference, `light_*` agent tools, the forward light for translucent passes, forward lighting for translucent surfaces (local lights, sun cascades, probes), a resolve that dispatches on the G-buffer's shading-model word, a sun occlusion map for cloud shadows (ENV-06, review), a lighting volume for forward passes read in O(1) a point (LGT-16, review), casters switched to their impostors in its shadow maps by geometry's switch and fade (LGT-19, review), other features' casters in its maps (impostor groups, HLOD proxies; WPART-31, review) | **P2–P4 (v1):** budget samples from the reference GPU, `light.*` surface. **P4:** virtual shadow maps, SDF real-time GI, lightmaps. **P5 (v2):** hardware RT GI and reflections, ReSTIR, night city, tube and IES lights. **P7:** v3 |
| 21 | Environment rendering | `euc_env_render`, `euc_env_water`, `euc_env_render_cook` | S | ✅ | GPU analytic sky and height fog tied to the sun, wind from the weather field on the CPU and as a GPU texture, built each frame from the world's weather-following wind (ENV-12, review) and evaluated on the GPU (ENV-13, review), the fog distance, competitive cap and fog debug views; the Hillaire atmosphere (LUTs, sky, aerial perspective, sun and moon discs, stars) from time and weather (ENV-03, done); sky light capture: the atmosphere's sky as L2 SH on the GPU, read back without waiting, as lighting's sky light (ENV-04, review), and as the SH and a prefiltered sky cubemap lighting reads for ambient and reflections (ENV-14, review); volumetric fog and dust: a froxel volume of height fog, weather fog or dust drifting on the wind and local fog volumes, lit by lighting's forward contract (sun through the cascades, froxel lights, probes or sky), integrated and laid over the scene and sky (ENV-05, review), with fog volumes whose medium is a Volume material (ENV-15, review), sampled at jittered points and blended with last frame's reprojected volume (ENV-17, review), and taken by glass, translucent materials and particles in front of them through the renderer's forward fog (ENV-19, review), with particle smoke added to the froxel medium through the renderer's media target (ENV-18, review); clouds and cloud shadows: one or two layers covered by the weather and drifting on the wind, raymarched and laid over the sky, their shadow map read by lighting and the fog (ENV-06, review), one texel in 16 marched a frame and the rest reprojected through the camera and the wind (ENV-16, review), seen by the sky capture and cubemap through a table of the cloudy sky marched a sixteenth a frame (ENV-22, review), and drawn in the competitive tier as that table's cached cloud layer over the sky, refreshed a sixty-fourth a frame with a held shadow map (`r.env.cloud_mode = flat`, ENV-23, review), held by six goldens with a density debug view (ENV-25, review), and their noise cooked once as a `CloudNoiseSet` by `euc_env_render_cook` through the cook cache and uploaded in place of the GPU bake (ENV-21, review), with their shadow on glass, translucent materials and lit particles through the renderer's forward lighting (ENV-26, review); water surface queries in the shared `euc_env_water`: lakes, pools, rivers (also from terrain's river splines) and a Gerstner ocean drawn from a wind-sea spectrum under the weather's wind, answering `WaterQuery` (height, normal, flow, depth, batch, fast reject) deterministically, over the terrain as the bed (ENV-02, review), summed in `f32` lanes a block of points at a time, about 3.5 times faster, still over the hard limits on the 2.1 GHz container (ENV-20, review) | **P4 (v1):** light pollution, the rest of `r.env.*`. **P5 (v2):** drawing water and the CPU FFT cascade (ENV-07, ENV-08), rain. **P7:** v3 |
| 22 | Post and upscaling | `euc_post` | v1 | ✅ | TAA, histogram auto exposure, bloom, LUT colour grade, AgX/ACES/Neutral tonemappers, sharpening before the grade, TAAU from `r.post.scale`, the thin-feature lock at native resolution, competitive and reduced-motion profiles, `post_*` stack, timings and capture tools, depth of field, motion blur, chromatic aberration, vignette, flare ghosts, lens dirt and grain, each off by default (POST-07, review), scRGB and HDR10 output with highlights expanded to the display's peak, the grade baked on the GPU, log LUTs and a Rec. 2020 working space (POST-08, review), post volumes and per-camera overrides blended into a stack a view (POST-09, review), a flash limiter that limits rises per unit of time (never more than 10% a frame) and passes at most three flashes a second at any frame rate (POST-16, review), post-process materials drawn before the grade, named by a view's stack and blended by its volumes (MAT-17, review), dynamic resolution on the renderer's whole-frame GPU time (POST-05, review) that allocates nothing when the scale steps: render-size targets at the largest scale, drawn in a rectangle, with every render-size history read through last frame's rectangle (POST-18, review), the `Upscaler` trait with TAAU built in and an FSR 1 plugin (POST-06, review) | **P2–P3 (v1):** accessibility filters, a person's review of the flash limiter. **P3:** competitive profile. **P5:** temporal FSR and vendor upscaler plugins (POST-19, POST-20). **P5:** ML upscaler. **P7:** v3 |
| 23 | VFX | `euc_vfx`, `euc_vfx_graph`, `euc_vfx_canvas` | v1 | ✅ | `.mvfx` effects, the graph model (stages, typed module nodes, user parameters) with version 1 converting into it, fixed 60 Hz GPU simulation, depth collision, sorted sprites, seeded spawns, budgets and significance culling, interpolation between steps, offscreen culling, entity attachment with ECS events and `Emitter`s, debug views and `vfx_*` agent tools, sprites through the particle material domain with per-view draw runs, per-vertex lit particles, flipbooks with frame blending (VFX-07, done), significance and LOD changes for running effects (VFX-10, done), a graph compiler that fuses each effect into one WGSL kernel (VFX-04, done), pooled impact decals over materials' decal table (VFX-08, done), ribbon, beam and mesh particles (VFX-06, done), the impact table: (kind, surface) lookups with fallbacks, a cook that refuses any uncovered physics surface or impact kind, and an `ImpactEvent` drain that spawns the effect and decal and hands back the sound cue (VFX-09, done), user parameters set per spawn, per `Emitter` and on running effects with the impact energy scale reaching effects (VFX-18, done), occluding smoke drawn at exactly the competitive floor × its gameplay volume's opacity on every tier, its particles painting only colour (VFX-11, done); CPU particles for the 2D canvas in `euc_vfx_canvas`, kinds as serde data, simulated in metres, seeded per spawn and drawn as pixel-snapped quads with the canvas blends (VFX-19, done); weather particles: wind, a camera box that wraps, a spawn scale and a rain, snow and dust controller (VFX-12, done); particles in the renderer's translucency queue, sorted per emitter with glass (VFX-26, review); lit particles that read lighting's volume, with local shadows and the sky's SH, per vertex or isotropic (VFX-27, review); rain, snow and dust colliding off screen with a height field cast from physics' scene queries (VFX-20, review); `FogMedium` emitters whose particles add smoke to the volumetric fog through the renderer's media target (ENV-18, review) | **P2–P4 (v1):** module output links and per-effect layouts, meshes from the geometry module, the `Decal` component, local-space emitters, the rest of the `vfx.*` surface. **P3:** CPU sim target. **P4:** weather occlusion and splashes, spray; collision against lighting's global distance field once it exists. **P5 (v2):** explosions, fire, smoke. **P7:** v3 |
| **Simulation** | | | | | | |
| 24 | Physics | `euc_physics`, `euc_physics_format`, `euc_physics_cook` | v1 | ✅ | rapier3d wrapper with fixed-tick determinism, bodies, colliders, joints, layers, events, scene queries, `move_and_slide`, snapshots, body limit, debug draw, stats, ray and snapshot agent tools, batched projectile sweeps, per-triangle materials, ragdoll builder, collider cooking crates and the `.mphys` format (PHYS-04, done), cooked shapes on colliders with shared backend shapes (PHYS-16, done), binary body-state snapshots with filters (PHYS-07, done), snapshots into reused buffers with no per-body allocation or lookup (PHYS-17, done), a rewind buffer of hit-relevant poses and removed cover with owned rewound views (PHYS-08, done), rewound views that pose a hitbox only when a query reaches it, meeting the 16-client lag-compensation row (PHYS-19, done), `step_subset` for prediction with kinematic proxies whose state is written back; a proxy that was asleep wakes on the next step (PHYS-18, done), `StepMode::External` for a client whose netcode steps the world, and the render-only `VisualOffset` with `drawn_transform` (NETC-13, review), query filters that leave out rewound movers or keep one body (`QueryFilter::skip_rewound`, `only`; NETC-07, review), `QueryFilter` marked `#[non_exhaustive]` (NETC-18, review), rewound views that see statics attached, teleported or removed inside the window as they stood at the view time, hit-relevant or not (PHYS-20, review); a character move reports its pushes out of other characters and out of movers apart (`MoveResult::character_push`, `mover_push`, ACHT-11, done); pressed into a wall by another character it reports what it kept of the push, wall by wall, never the wall's push back or its pop out of its skin (ACHT-12, review), zeroed only in a steep corner, never for a walkable surface or normal noise on one face (PHYS-25 PR A); two capsules' contacts and sweeps measured from their segments, so a push out of a level pawn points away from it and clears the overlap (PHYS-22, done); a character capsule's contacts with boxes, hulls and every other shape but a capsule taken from its core segment with its radius as a margin, every cuboid clipped to the part near the query and every hull queried in an `f64` frame, so a box of any size is within 2.2e-7 m; hulls over 10 m refused at cook and registration (PHYS-24, done); meshes, height fields and compounds queried part by part in a query-centred `f64` frame, exact anywhere on them and at their shared edges down to 3e-3 m of core gap, triangles over 1 km refused, colliders past 1 km from the origin warned about (PHYS-29, done); a capsule pressed into a wall by a character ends outside it: static contacts resolve last (PHYS-21, done); a character move ends outside the skin of everything it passed: every swept query is a certified envelope of precise part-queries, with a final check at the assigned pose and no shape cast in the controller, which removes the soaks' wall-pop movement findings (PHYS-25 PR B, review; its crowd and far-origin cost exceptions go to PHYS-39); the `physics.pose_colliders` marker and `PhysicsWorld::hold_first_step` (NETC-20, review); tick interpolation of the drawn pose: `PreviousTransform`, `TickAlpha`, `TickInterpolationPlugin` (REND-17, done); `sync_in_entity`, `hold_body` and `rebind_entity` (client worlds only, by opt-in), which netcode uses to make a predicted spawn's body in its spawn tick and to give it to the server's entity; a held body is in no query or rewind slot until its first step (NETC-22, review); an opt-in precise mode of the core contact query, in `f64`, with a certified lower bound on the gap and a certified bound on |n − n*| (a chord) between the normal and the gap's gradient, for every convex part class (PHYS-32, done); the precise query allocation-free once warm, with support lines and free face-plane lines along a move, and its double-double path only where the certificate is loose (PHYS-34, done); a single box's, hull's or round form's contact exact at its edges and corners down to 3e-3 m of core gap, where it now hands over (PHYS-30, done) | **P3:** the 150-player rewound batch row (`bench_rewind_rays`), allocation-free batched queries, the rest of the agent surface. **P4 (v2):** edges and vertices below 3e-3 m and segments inside a solid (PHYS-31), an audit of callers that use a query normal as a gradient (PHYS-33), dense floors' query cost (PHYS-35), the mover's cost in crowds and at far origin (PHYS-39), large world (regions, origin moves), CCD, cooking, vehicle hooks, `step_subset`'s cost (PHYS-10). **P5:** cloth, ragdoll drives, destruction hooks. **P7:** v3 |
| 25 | Vehicles | `euc_vehicles` | — | 🟡 | The API skeleton: the `VehicleDesc` schema with RON and cooked forms, validation that names the wrong field, a checked-in schema export and four neutral example descriptions; `VehicleInput`, `Fidelity`, the `TyreModel` trait (VEH-01, done). Nothing simulates yet | **P4 (v1):** car, motorbike, gravity cart, ridden mount, road traffic. **P5:** launch list, boats. **P6 (v2):** networked in sessions. **P7:** aircraft |
| 26 | Destruction | — | — | ⚪ | Not started | **P5 (v1):** cook-time fracture, support graphs, damage, collapse, debris. **P6 (v2):** networked, late join. **P7:** v3 |
| 27 | Animation | `euc_animation` | v1 | ✅ | Skeletons, clips, blend trees and state machines (RON), eased parameters, notifies, two-bone and foot IK, root motion with yaw, batched foot probes, skinning palettes, reflected graph state, `euc.animation.*` spans, skeleton and IK goal debug lines, `anim_*` tools, LOD update rates with interpolation, sockets, cook-time retargeting by humanoid slot, montages on slot nodes with sections, aim offsets, look-at and off-hand IK on a socket, `.mclip` clip cook with notifies and morph weights, graph cook and hot reload (ANIM-06, review), `AnimNetState` with net binding, restore with a fade and replayed ticks, replicated as `NetAnim` with owner correction and remote following (ANIM-08, done) | **P3:** components driving aim and hand IK from gameplay. **P4:** driving, mount and rider lean, IK retargeting, predicted root motion (ANIM-20). **P5 (v2):** motion matching, crowd LOD, facial. **P7:** v3 |
| **Audio** | | | | | | |
| 28 | Audio engine | `euc_audio`, `euc_audio_chip`, `euc_audio_codec`, `euc_audio_world` | v1, ↑ 3D | ✅ | Sound events and banks, 3D panning, attenuation, Doppler, voice stealing, parameters driving buses, allocation-free mixer (cpal or headless); server-safe ids and `GameplayLoudness` in `euc_audio_types`; mix capture and agent tools; ADPCM and streamed media on kernel jobs; Opus media through `euc_audio_codec` (libopus 1.6.1), streamed bit-identical to resident (APIPE-08, done); listener, emitters and occlusion rays from the ECS and physics in `euc_audio_world` (AUD-05, done); the cue bar's sector and duck gates pass headless (AUD-06, done); Opus behind a default `opus` feature, so a game can build without libopus and CMake (AUD-12, done); chip sound effects rendered frame by frame, 2D play with pan and pitch, and an overhead listener for placed 2D sounds (AUD-13, done) | **P2 debt:** streaming from disk, bank import through the pipeline, raised device-thread priority, loom/Miri on the queue. **P3:** HRTF, occlusion, gunshot readability. **P4:** vehicle loops, propagation. **P5 (v2):** music system, acoustics, dialogue banks. **P6:** voice playback |
| **Game AI** | | | | | | |
| 29 | Navigation | `euc_nav`, `euc_nav_build`, `euc_nav_world` | S | ✅ | Offline navmesh bake, `.mnav` files, nearest point, A* with funnel paths, random points; mantle, ladder and gated door links with costs from the agent profile (in review); grid A* over a cost callback with smoothing, for 2D games (NAV-14, done); nav tiles streamed with world partition cells and stitched across them, with data-layer overrides (NAV-07, done); lane graphs from per-cell chunks cooked from road lane runs, routes on time with lane changes and signal slots, a pure-pursuit follower (NAV-06, in review); lane chunks streamed with their cells, with closure layers (NAV-16, in review); streamed tiles free their links and detail checks are linear in a tile's bytes (NAV-15, review) | **P3 (v1):** regions and contours, detail mesh, BV tree, tile stitching, links, raycasts, sliced queries, crowds and avoidance, bots. **P4:** lane graph. **P5 (v2):** crowds, dynamic tiles. **P7:** flight |
| 30 | Behaviour | `euc_behavior` | S | ✅ | A crowd score with response curves; the brain scheduler, typed blackboards, behaviour trees, state machines and the brain asset; perception with batched rays, bot actions through the player path, cover points and sliced position queries, squads, attack tokens, combat bots by difficulty, traces and agent tools (in review); smoke in sight checks (GAME-32) and server bot fill on the server's own seats (BEH-10), done | **P3 (v1):** perception, cover, squads, combat bots. **P5 (v2):** utility, GOAP, smart objects, intent layer. **P6:** bot fill. **P7:** v3 |
| 31 | Population | `euc_population` | — | 🟡 | Profiles, district rules and a district map (16 m raster per leaf cell plus polygon overrides), spawn-tile capacity, and an allocation-free density field of target pedestrians and vehicles per 32 m tile around sources (POP-01, review); cooked district and capacity cell payloads streamed with world partition, with data-layer overrides (POP-10, review); a virtual agent store with a coarse 1 Hz / 0.1 Hz simulation on a timing wheel, routes on the lane graph, deterministic at any worker count (POP-03, review); tiers with a 20 % band and 2 s dwell, promotion out of view and demotion that keeps identity, place and activity, `PopulationPlugin` (POP-04, review); the `pop_*` agent surface: a generated city in a session, density per tile and heatmaps of targets, counts and error, the store and tiers (POP-05, review) | **P4 (v1):** road traffic. **P5 (v2):** pedestrians, law response, schedules. **P7:** v3 |
| **Gameplay** | | | | | | |
| 32 | Input | `euc_input` | v1, ↑ contexts and gamepad | ✅ | Actions, triggers, contexts with consumption, dead zones and curves, rebinding, haptics with priorities, bit-identical recording and replay, late-latched mouse look, cm/360 sensitivity with aim ratio and zoom monitor matching, input glyphs by last device, haptic assets with trigger effects and two-motor fallbacks, gyro aiming with calibration and flick stick (off by default, in review), motion from platform's SDL backend with per-pad handheld detection and `.mrec` version 3 (in review), the input schema checked in the transport handshake as the layout's `euc.input` schema (INPUT-09, done); a key-repeat trigger (INPUT-15, done) | **P3:** timestamped bit-packed `InputFrame`, aim assist, the pad motion check on real pads (PLAT-11 makes the gyro settings live), gamepad and gyro late latch. **P4:** adaptive triggers in a platform backend (PLAT-12). **P4:** vehicle controls. **P5:** accessibility. **P6 (v2):** competitive tuning |
| 33 | Gameplay framework | `euc_gameplay`, `euc_gameplay_grid`, `euc_gameplay_topdown`, `euc_gameplay_weapons`, `euc_gameplay_net` | S, then v1 | ✅ | Pawns, controllers, the feel-spec movement modes (walk to ladder, with stamina), riding moving bodies, third-person camera, checkpoints, saves, movement scenarios and their agent tools, hierarchical gameplay tags and attributes with order-independent aggregation; grid movement and wandering for tile games in `euc_gameplay_grid`; free top-down movement (walker, arcade car, follow camera, grid path follower) in `euc_gameplay_topdown` (GAME-33, done), through any collision world that implements `TopDownWorld` (GAME-34, done), paths to the nearest enterable cell round a blocked goal (GAME-35, done), stamina with a scaled walk for sprinting (GAME-36, done) and perception (sight cone, hearing, reaction, fading memory; GAME-37, done) for top-down NPCs; replication's spatial relevancy fed from the networked pawns, with no setup of a game's own (GAME-41, review); anti-cheat validation data from the game's own weapon library and each pawn's params (GAME-14, done); gameplay loudness: footsteps by gait, landings and shots by weapon noise as `GameplayLoudness`, through one `emit_loudness` entry point (GAME-42, done); sight-blocking smoke volumes from replicated spawn data, which bots' perception and server line of sight respect at the opacity VFX draws (GAME-32, done); saves keyed by `EntityGuid`, with play-spawned persistent entities minted guids and the minter state saved (GAME-31, done); save tombstones, so authored entities destroyed with `destroy` stay gone after a reload (GAME-43, done); a streamed world's cell deltas in save files through a `CellStore`, over world partition behind the `world` feature, schema 4 (GAME-45, review); `frame_from_intent` and bots on server seats through `gameplay_net.bot_frames` (BEH-10, done); a pawn's step reports how far it was pushed out of an overlap (`CharacterMovement::pushed_out`, ACHT-11, done); movement before `physics.pose_colliders` and hit zones posed after it (NETC-20, review) | **P1:** a score and a saved result (game content, waits on a P1 game). **P3:** weapons, abilities, prediction and reconciliation, teams (effects, damage, interaction, controller actions, bot controllers, the weapons crate with hitscan, recoil, projectiles and melee, the networked pawn, predicted fire, predicted projectiles, replicated movement params and interpolated remote pawns and projectiles are in review). **P4:** mount, race rules, replays, photo mode. **P5 (v2):** inventory, interaction, world-state saves, swim, prone, ragdoll. **P6:** race sessions, co-op activities |
| 34 | Scripting | `euc_script` | S, then v1 | ✅ | Visual-script graphs compiled to an IR, run on the fixed tick with budgets, host bindings, wind node, hot reload, gameplay dylib reload, compile and reload agent tools, `GamePlugin` ABI with full-swap reload and field migrations, graph debugger protocol | **P1 debt:** under-2 s reload on the P1 game. **P2–P4 (v1):** `#[script_api]` and bindgen, Rust back end, debugger in the studio. **P5 (v2):** WASM sandbox. **P7:** mods |
| 35 | UI runtime | `euc_ui`, `euc_ui_core` | v1 | ✅ | Retained tree, style sheets, flex and grid (taffy), shaped text (swash), bitmap fonts, widgets, signals, controller focus, screen stack, HUD pieces, GPU pass with a buffer per layer, a toolkit-free menu cursor, a text field with IME, style transitions and HDR paper white, style inheritance, `em` units and box shadows (UI-05, done), `.mui` templates with ECS and resource bindings (UI-07, done), a session browser and lobby model and screen fed by the game client (UI-09, done), material quads drawn by Ui-domain materials behind the `materials` feature (MAT-18, review), distance-field (MTSDF) glyphs made in the engine from swash outlines for text at `ui.msdf.min_px` and up or `text-rendering: geometricPrecision` (UI-10, review) | **P2–P4 (v1):** input glyphs, field glyph generation on a job, keyframe animations, subtitle timing, more goldens. **P3:** mission HUD. **P4:** the world map. **P5 (v2):** localisation with RTL, accessibility. **P7:** v3 |
| 36 | Player settings | `euc_settings` | v1 | ✅ | Machine and profile documents, presets, display confirm and revert, GPU probe preset, settings menu and screen, rebind rows, player tools, P1 import, look rows through input, the first-launch card with its brightness pattern, frame cap rows and mode locks from settings rules; the open-world graphics rows with their presets, HDR rows only on an HDR display (SET-06, review); first-launch values and options that are never offered (TELE-14, done); the profile roaming through the account's profile bytes from the game client, merged on conflict, machine rows never roaming (SET-05, done) | **P2:** outer probe bands on more GPUs (the reference GPU is calibrated, SET-02), the renderer applying brightness, `settings.applied`. **P3:** session locks, cm/360, roaming. **P4:** distance, foliage, DOF, DRS, HDR rows. **P5:** accessibility, console. **P6:** voice, telemetry |
| 37 | Narrative and cinematics | `euc_narrative` | S | ✅ | Camera sequences from RON with shots, cuts and checkpoints; a camera beat; text boxes that type, scroll, page, wait and ask a question; spoken conversations with choices, subtitles, voice ids and barks with cooldowns (NARR-04, done); missions with objectives, a cooked quest graph and a journal (NARR-02, done) that saves with the game and restores at checkpoints (NARR-03, done); sequence tracks and spline cameras (NARR-05, done); a mission runner bot and `narrative_*` tools (NARR-06, done); missions in the game with fail rules and retry (GAME-11, done); the journal replicated to clients with late-join catch-up (NARR-07, review) | **P3:** the closing beat. **P4:** race definitions. **P5 (v2):** game-defined tracks, dynamic dialogue. **P6:** weekly live content. **P7:** v3 |
| **Networking** | | | | | | |
| 38 | Transport | `euc_transport`, `euc_transport_macros`, `euc_transport_attrs`, `euc_tls` | — | 🟡 | Sans-IO MNP v1: connect tokens, ChaCha20-Poly1305, 16 channels with reliability and fragmentation, congestion control, conditioner, UDP and loopback IO; `#[derive(NetCodec)]` with `net.*` quantisation keys and a runtime plan check (TRAN-01, done); path MTU discovery from 1,200 to 1,452 bytes with fallback (TRAN-03, done); a 2 s packet log per connection, the `MNPL` dump, a dissector and the `net_*` agent tools (TRAN-06, done); insecure dev tokens only as a `tools`-only endpoint parameter, never from settings (TRAN-04, done); every MNP first byte in `0x80`–`0xBF` with foreign datagrams dropped before parsing, and an engine wire revision in all associated data (TRAN-10, done); batched server IO on network IO threads (a reuse-port group on Linux and Android), with server socket buffers and DSCP from settings (TRAN-02, done); packets sealed with ring's ChaCha20-Poly1305 through `euc_tls`, the wire unchanged, with `bench_seal_send` and `bench_recv_open` and a P3 row proposal waiting on a reference-VM run (TRAN-11, review); no allocation on the send and receive hot path after warm-up, through free lists of datagrams, bodies and payloads (TRAN-12, review); the used-token cache refuses with `ServerFull` when full of unexpired ids and never evicts one (TRAN-13, done); the handshake limiter keys IPv6 by /64 (TRAN-14, done); each connected peer's datagram stamped with its own receive time on the batched backend and the conditioner, for RTT, jitter, the ack delay and `received_at`, with the handshake on the poll's time (TRAN-15, done); the real-UDP demo keeps every input under load by waiting for the server's IO threads before each poll (TRAN-16, done); a connected flooder shed before decryption by a per-connection receive budget after the id, address, replay and ahead checks, with a per-source budget on the IO threads, so a flood adds 0.138 ms to a 150-player tick on batched UDP (TRAN-17, done); connected peers first on the IO threads, with unconfirmed sources held to a quarter of the inbox and a budget per IP, so a port-rotating or distributed flood delivers nearly every honest input (0 to 16 of 4,000 lost across runs; TRAN-18, done); `Connection::delivered_below` and `is_delivered`, delivery on an ordered channel read from its queue, not the ring (REPL-33, done); late acks of packets declared lost settle their units, give a sample and are counted as spurious losses, and a round trip above 800 ms ends the connection (TRAN-21, done); kernel receive-buffer drops (`SO_MEMINFO`) per socket and per IO thread in `SocketInfo`, granted buffer sizes in the bind warning, and `net_socket_info` (TRAN-27, done) | **P3 (v1):** relay. **P4:** QUIC control plane (TRAN-05). **P6 (v2):** in-house, batched IO, hole punching. **P7:** shard links |
| 39 | Replication | `euc_replication`, `euc_replication_macros`, `euc_replication_attrs` | — | 🟡 | API skeleton: `#[derive(Replicated)]` and `#[rpc]` checked at compile time against the `replicated` key table, network ids, authority and ownership components, a plugin that does nothing yet (REPL-01, done); the registry: components sorted by `Replicated::NAME`, `schema_hash` and `class_table_hash`, `export_schema` pinned by a golden, erased codec functions; a nested type's codec is not hashed yet (REPL-02, done); the full-state oracle: a versioned `Hello` with both hashes, `NetEntity` ids below 2^21, per-client views diffed every tick into `Spawn`, `Despawn` and `EventState` on `events` and condition-filtered snapshot chunks, a client that validates before it applies, `ReplicatedState` compared every tick on loopback, and the plugin running the cores (REPL-03, done); baselines and deltas on wire version 2 (REPL-04, done); ownership at a stamped tick, the client told ahead, owned resend, the owner slot and full-state requests on wire version 3 (REPL-08, done); netcode sinks by ownership (REPL-22, done); dense per-client records and the send path (REPL-21, done); owned entities in every snapshot (REPL-24, done); change-driven reliable sends, with spawns and per-entity checks shared across clients (REPL-20, done); RPCs and validators: registry section under schema encoding 2, wire kind 8, client and server rate limits, protocol errors that disconnect, `RpcInbox` and `RpcRejections`, 20,000-input robustness runs (REPL-05, done); per-client RPC rejection totals for anti-cheat (ACHT-04, done); interest management: `RelevancyMode::Spatial` by default, `NetOrigin` and server-set views, a 128 m column grid, hysteresis and grace, global, owned and forced entities, policies judged on entry, `NetTeam` for `TeamOnly`, dormancy state, the oracle filtered by relevance (REPL-06, done); the visibility policy hook: typed per-client policy state, `add_relevancy_policy` for plugins, a late policy judging every candidate at its first send (REPL-14, done); hiding with the parent: `NetRelevancyParent` roots resolved on change, children following their root's membership and weight, owned and forced paths kept (REPL-26, review); a candidate's source entity and origin for policies outside the crate (ACHT-03, review); priorities and the bandwidth budget, the P3 CPU gate missed at 0.59 to 0.64 ms and carried to REPL-12 (REPL-07, done); the replay log: keyframes every 10 s and per-tick deltas in the live wire format, format version 1, 0.08 ms a tick at 150-player scale, playback equal to a live spectator at every tick (REPL-09, done); join in progress: `SpawnBatch` on `blob` under the joiner's budget, spawned on ack (REPL-10, done); a recording is finished when its server is dropped, within 2 s (REPL-30, done); the replay playback role (REPL-27, review); privacy by field (REPL-29, review); per-entity bandwidth (REPL-37, review); fuzz targets for every decoder a peer's bytes reach (REPL-28, REPL-34, review); client arenas, the 0-allocation client gate and change events (REPL-23, review) | **P3 (v1):** sending and applying, baselines and deltas, RPCs, relevancy, ownership, replay log. **P4:** cells. **P6 (v2):** interest management at 150 players. **P7:** server meshing |
| 40 | Prediction and lag compensation | `euc_netcode`, `euc_netcode_macros` | — | 🟡 | Clock sync (NETC-01, done); the input pipeline (NETC-02, done); prediction and reconciliation with shared client and server systems, a history ring and `step_subset` re-simulation (NETC-03, review); states from before the current history skipped, not snapped (NETC-28, review); visual smoothing and first-time events (NETC-04, review); the `#[predicted]` derive (NETC-12, review); `NetcodeClientPlugin` and `NetcodeServerPlugin` in the frame, an `InputSource` per predicted tick, the server's systems around the physics step, and an allocation-free decay drawn through `VisualOffset` (NETC-13, review); the camera rig, audio listener and emitters, cosmetic effects and lights at the drawn pose, a child drawn with its smoothed ancestor (NETC-15, review); predicted spawns matched to the server's entity by key and deferred predicted despawns (NETC-14, review); `SpawnKey::pack` and `unpack`, and `ServerStateTick` on compared predicted entities (GAME-38, review); a matched spawn whose state equals its copy's history adopted in place with that history, with no rollback (NETC-16, review); interpolation of remote entities on the render clock (NETC-05, done); the view time and hit claims on the input wire, the `LagCompensator`, the server's hitscan in the rewound view and hit verdicts (NETC-06, review); projectile lag compensation and the cover rule (NETC-07, review); interpolation of types nothing predicts, `Drawn<T>` and `#[derive(Interpolated)]` (NETC-17, done); `PressViews` and the view time at the trigger press, with NETC-07's review items (NETC-18, review); the `netcode_*` agent surface and `.mnetcap` captures (NETC-08, review); hit-registration scenarios as an agent tool (NETC-19, review); each client's input-buffer counters in `ServerInputs` for anti-cheat (ACHT-04, done); the server's bounds on predicted movement and fire, `ValidationLimits` and per-pawn `NetValidation` (GAME-14, done); the server's record of its own simulation, `ServerMotion` and the shared `FireBucket`, with `HitRejectReason::FireRate`; a respawned owned pawn's mirrors written so its respawn sticks (ACHT-02, done); `jump_apex_m` on the envelopes, `ServerMotion::eye_height_m` and `view_side_m`, and `FireBucket::last_tick` and `note_shot` for the visibility policy (ACHT-03, review); `HitTrace` on `HitResolved`, the server's trace of a confirmed hitscan hit at the rewound view time `LagCompensator::rewound_time` gives, for anti-cheat's line-of-sight sampler (ACHT-05, done); the server record's running push total (`ServerMotion::pushed`, ACHT-11, done); the server's pawn and weapon step before `physics.sync_in`, so a pawn's body, hit zones and rewind slot hold its step's pose, with what the step spawns held out of its first physics step (NETC-20, review); one first-step rule for a body the step adds on the server and on the client that predicts it, and the copy's body and history handed to the server's entity, so a predicted grenade is adopted in place with no rollback (NETC-22, review); a rollback restores the predicted bodies still here when one is gone, counted in `bodies_gone` (NETC-24, review); the shot test whose outcome changed with the build was a stale artefact from a target directory shared by two checkouts, reproduced on purpose; `xtask ci` now refuses a target directory another checkout used (NETC-27, done); hit confirms reach the shooter on the owner slot, timing schema version 2 (NETC-32, review); interpolation follow-ups: live settings, classes, the multiplier and its hit-relevance guard, the blend-out, the static sweep, seeding and afterimages (NETC-46, review) | **P3 (v1):** interpolation, hitscan rewind, rollback mode. **P4:** vehicles, server teleports a client accepts without a correction (NETC-41), predicting against remote pawns at their present pose (NETC-42). **P6 (v2):** 128 Hz. **P7:** v3 |
| 41 | Anti-cheat | `euc_anticheat`, `euc_anticheat_integrity` | — | 🟡 | Violation events and review cases: `ViolationEvent`, a `CaseBook` that opens, updates and closes cases by a state machine with one live case per match and subject, where only the code-listed `Movement` (speed) and `FireRate` checks restrict without a person and model scores never do, `EnforcementRequest`s for online services that say whether a person or a rule asked, versioned RON case files, the settings and `anticheat.*` counters (ACHT-01, done). Build integrity: the build manifest, attestation and heartbeat bytes, and a server `IntegrityMonitor` over a set of accepted manifests that records the session stamp itself; the client crate's `DevNull` and `SignedBuild` (ACHT-06, done); on the wire through the `anticheat` channel, with `AntiCheatServerPlugin` running the validators and the monitor in the server loop, a coarse `Notice` before an integrity kick, the client's `IntegrityClientPlugin` hashing on a background job, transport's per-connection flood and malformed counts as `Info`-only evidence, and 20 settings live (ACHT-10, review). The validator scheduler `AntiCheatServer` with a central event rate limit, the input validator (stick length, stick view speed, synthesised share, netcode's flood, ahead and forged counters, with warm-ups and view resets) and the RPC counter over replication's per-client totals (ACHT-04, done); validators read netcode's movement envelopes and fire limits, filled by gameplay's net layer (GAME-14, done); the movement check bounds speed gained above the envelope per axis and skips outside moves the server stamps, the fire bucket reports a server shot that overdrew its weapon's rate, and the unmatched-claim check watches each client's claims that match no server shot, all `Review` at most (ACHT-02, done); the visibility policy `VisibilityPolicy` on replication's hook, with margins derived from each connection's lag-compensation ceiling and the pawns' envelopes, hearing through `GameplayLoudness` with a 4 m close-presence floor, a hold, a staggered re-judge and a ray cap that fail open, `bench_visibility_16` at 0.011 to 0.014 ms median per client per tick (ACHT-03, review); the line-of-sight sampler over netcode's `HitTrace` (the rewound view time, origin, hit point and bullet layers of a confirmed hitscan hit), every hit up to 40 shots a second, one in `los_sample_n` above, disagreements always, capped by `anticheat.los_max_per_tick`, 0.02 ms median for 16 checks a tick (ACHT-05, done); a pawn pushed by another pawn is judged on its own motion, capped, while a pop out of level geometry stays judged, and the motion record reads feet from the pawn's mirror (ACHT-11, done); a pawn pressed into a wall by another is credited only what it kept of the push, wall by wall, never a wall's pop out of its skin, so the 16-client net soak's 10 minutes give no movement finding on seeds 1 to 3 (ACHT-12, review); the final check covered steep corners only (PHYS-25 PR A) and covers every part a move passed in PHYS-25 PR B (review) | **P3 (v1):** server validation. **P6 (v2):** detection, integrity. **P7:** v3 |
| 42 | Online services | `euc_online`, `euc_online_svc` | — | 🟡 | The client SDK: protos for accounts, parties, matchmaking, voice and the ledger with generated wire types (`xtask proto`, a field-number lock), the spec's types converting to and from them, `OnlineClient` over an `OnlineTransport` with polled calls and deadlines and no async runtime, and `FakeOnline` in process; queue, accept and a connect token a loopback server accepts (ONLN-01, done); region ping beacons and a pinger that picks the region within the ping limit (ONLN-06, done); gRPC-Web calls over HTTP/1.1 and `euc_tls` with a front that never blocks and a fuzzed reply reader (ONLN-11, done); the accounts service `euc_online_svc` with dev sign-in (tools only), profile bytes, export and deletion, and one contract suite run against the fake and the service (ONLN-02, done); parties, invites, presence and block lists (ONLN-03, done); the residency region at login (ONLN-13, done); private sessions with the party as the access list, join tokens under per-session keys in the connect token's `user_data` that a dedicated server's `JoinGate` checks, and mint limits held within half of a server's used-token cache (ONLN-04, done); capped ping beacons, the region list and the first live `online.*` settings (ONLN-15, done); per-account read limits on every social, session and region read, and the gRPC server's connection limits, call timeout, two-phase age and idle close as live settings (ONLN-16, done); fleet allocation: `Fleet` with a static and a tools-only Agones backend through `kubectl proxy`, the session's join key in the allocation's annotations, a server-side `FleetAgent` whose poll never blocks, per-server mint buckets, a per-account allocation bucket, every end path releasing the server, and a pinned local kind cluster with two regions' fleets and beacons (ONLN-05, done); the services' own TLS (`euc_tls`'s `tokio` feature, `online-accounts --tls-cert/--tls-key`, certificate reload, a per-source cap and a TLS handshake deadline) and their own sign-in to the Kubernetes API with a projected service-account token, checked at start, run in a local kind cluster from the non-tools image behind a NetworkPolicy (ONLN-18, done) | **P3 (v1):** servers, private sessions, accounts. **P4:** race drop-in. **P6 (v2):** fleet scale, voice, parties. **P7:** persistence |
| **Editor** | | | | | | |
| 43–46 | Editor shell, world editor, graph tools, collaboration | — | — | — | Moved to the studio's repository (`eucalyptus-studio`) in October 2026 | — |
| **AI tooling** | | | | | | |
| 47 | Agent orchestration | `euc_agents` | v1, ↑ content tasks | 🟡 | Task board, harness catalogue, Run and Launch in a terminal, done-approves-assets, content agents (placement, dressing, lighting), plan files and the plan validator, git-worktree task workspaces with the write-set check, approval gates computed from a task's diff (AGENT-05, done), plan review view model and accept-to-file (AGENT-07, done), review links for assets and golden proposals (AGENT-06, done), listed by `tasks_get` (AGENT-14, done), provisional dependencies in `xtask plan` (AGENT-15, done), a task's game is one folder name (AGENT-19, done) | **P1 debt:** merge queue, post-merge rollback. **P4:** the lockfile follows its manifest in write sets (AGENT-16); terrain, foliage, spline and procgen content agents; **(v2)** harness plans by default. **P6:** live-ops tasks. **P7:** v3 |
| 48 | Engine MCP | `euc_engine_mcp`, `euc_agent_surface`, `euc_knowledge`, `euc_engine_mcp_client` | v1, ↑ editor automation | 🟡 | `eucalyptus-mcp` on stdio and streamable HTTP with permissions, capability tokens, a signed audit chain, the `#[agent_tool]` macro, tool contract tests, the catalogue export, the typed client, and process sessions with warm pools and call-log replay; engine, asset, session, ECS, kernel, physics, light, materials, post, vfx, tasks (with a task's review links), settings, games (new games as their own repositories on one engine commit, MCP-17, done; starter templates read from their own repositories at a pinned commit, the first `2d_top_down`, MCP-18, review; `xtask starter-check` and the bump procedure, MCP-21, done), resource and studio `editor_*` tools, an `euc://` store for results over the inline limit, `session_observe`, the bots' per-player view of a sandbox pawn, and `Session` settings per session (`session_open`'s `settings`, `session_set`, `session_get`; process sessions get them too, MCP-22, done), and networked sessions: `netsim_*`, a server and up to 32 clients on a simulated network in one process, with per-client links, net stats for both ends and call-log replay to the same hash on every side (MCP-10, review); networked sessions over real UDP, a server and each client as its own `eucalyptus-session` child on 127.0.0.1 with a per-session key on stdin, free-running on the wall clock (`transport: "udp"`, MCP-23, review), started through the process runtime in `euc_verify_scenes` that the net soak shares; `xtask soak net --transport udp` runs the 16-client soak over them with a host probe, convergence, a flooder and `gate.net_soak_udp` (MCP-23 PR 2b); HTTP requests read and answered on reader threads, at most 64 connections and 16 from one address, with calls kept on the serving thread (MCP-29, review) | **P1 debt:** `render.capture_frame`, `input.replay`, metrics tools, spec and symbol search tools. **P4 (v2):** networked session snapshots (MCP-24), GPU sessions, tool profiles, settings tools and `.mcp.json` for games in their own repositories (MCP-19, MCP-20). **P7:** v3 |
| 49 | Verification | `euc_verify`, `euc_verify_harness`, `euc_verify_bots`, `euc_verify_scenes` | v1, ↑ golden images | 🔴 | Test harness and `#[euc_test]`, gates as data, suite selection, golden store with FLIP compare, determinism checker and its `xtask ci` step, perf baselines, bot and screenshot gates (no game has any since the P2 game went), playtest bots and detectors on a fixture world and on headless sessions, hit-registration scenarios offline (VER-04, done); streaming gates on a generated streamed world: drive, fly, teleport and lap cases against world partition's limits (VER-06, done); the deterministic 16-client net soak and its nightly gate (VER-05, review; since NETC-25 PR 2 its unfired row passes with late claims, and the gate stays red until ACHT-12); the same soak over real UDP processes, `net-soak --transport udp` and its nightly gate `gate.net_soak_udp`, Linux only (MCP-23, review; its unfired row is known red for NETC-43, a stall's backlog against the flood cap, after one valid 10-minute run of three failed at NETC-25 PR 2's fix head; that row's other owners are NETC-44, claims for shots on re-simulated ticks, and NETC-45, the snaps in the same run; its movement row is known red for PHYS-25); a `prediction` row from each client's first predicted tick and a loopback spike scenario (NETC-28, review); budget targets read by unit, with `k`/`M` counts scaled (VER-12, done); GPU tests fail instead of skipping when `xtask ci` finds a Vulkan driver (`EUC_REQUIRE_GPU=1`), and name their adapter (VER-21, review); the determinism step also compares the serial run with a seeded shuffled wave order (VER-24, review); the explorer and session-restore follow-ups (VER-25, review); every bench holds a process-wide guard and `record` refuses without it (VER-26, review) | **Now (P2):** goldens and gates for a game; run gates in CI (no nightly job exists); collect perf samples. **P1:** replay goldens for a P1 game. **P3:** fuzz and mutation workers. **P4 (v2):** streaming gates. **P6:** 150-player soak. **P7:** v3 |
| **Build and ops** | | | | | | |
| 50 | Build system | `euc_build`, `xtask` | v1 | 🟡 | Cargo workspace, `xtask check-deps`/`check-settings`/`check-server`/`ci`, crate sides in Cargo metadata, including `service`, determinism lints (`clippy.toml`), edition 2024, `cargo-deny` (licences, sources, bans and advisories in `xtask ci`), GitHub workflow (fmt, clippy, tests), the CI pipeline as data with `CiReport` and affected tests, the side check and affected tests reading every dependency form Cargo does (BUILD-21, done), build profiles and `xtask build` with sccache, `xtask hot-build` and `check-hot-reload` for plugin crates, the codegen driver's steps, `rust-version` in every crate and `docs/games.md` for games in their own repositories (BUILD-15, done), the committed `engine/Cargo.lock` with `xtask check-lockfile` as the first CI step (BUILD-17, done), shipping builds refusing a dev-only feature anywhere in the resolved feature graph (BUILD-16, done); ci fails when a step's tool is missing, or cargo-deny is older than 0.20, unless `--allow-missing` skips it and the last line names it (BUILD-19, done); `xtask check-test-hooks` in `xtask ci`, failing on `test-hooks`, `test-faults` or `euc_platform`'s `test-net` in a session host's normal feature tree on any target, or `tools` below `net-soak` (MCP-23, review); the determinism lints also deny elapsed reads and OS randomness, the real-time crates deny default-hasher maps, and the side check fails a shared or server crate that does not deny both lints (BUILD-22, review) | **P1 debt:** the build-time baseline, the codegen tools (schema, cvars, bindgen) the driver runs, cargo-vet. **P2:** cook, verify and package steps in CI. **P4 (v2):** distributed builds. **P7:** v3 |
| 51 | Packaging and deployment | `euc_package` | v1 | ✅ | Signed deterministic desktop archives, PC store depot layouts (SteamPipe and first-party), FastCDC chunks, notices, PSO warm-up that lasts past the first launch (blocking walk, then a background boot walk from the on-disk pipeline cache) (the on-demand playtest workflow moved out with the games); the dedicated server's deterministic OCI image layout from a `server-ship` binary, non-root with the binary as its entrypoint, proved free of client and tool crates and editor and tools features, from scratch for a static binary or annotated with a base (PKG-03, done); a pack publishes its Linux binary's symbols to the symbol store and only then strips it, a shipping pack is refused without `--symbols` or `--no-symbols`, and one bounds-checked ELF reader serves the packer and the server image (TELE-06, done) | **P2:** first-launch hitch gate, signature check in warm-up, loading-screen progress. **P3:** assembling a dynamic server onto a base image, layer compression, registry push. **P4:** patching. **P5:** consoles, real code signing and a store upload (needs a person with certificates, PKG-05). **P6 (v2):** live patches, DLC. **P7:** v3 |
| 52 | Telemetry and live ops | `euc_telemetry` | S | 🟡 | Reads diagnostics' `CrashReport`, with its build id and session; HTTPS upload over `euc_tls` with certificate checks (TELE-03, done); zstd-compressed batches through `euc_compress`, JSON still accepted (TELE-09, done); ingest drops events beyond the declared consent, keeps each region apart and expires by region policy (TELE-10, done); any consent change, the kill switch included, purges the ring, held events and spool at once (TELE-15, done); before the player chooses (`unasked`, written only by a first launch), a minimal crash goes only where the signed config lists the region and its signed policy turns the switch on (TELE-14, done); events and buckets keyed on `TelemetryAccount`, the account service's per-account telemetry pseudonym, never the online account id (TELE-13, done); network and session events with closed value lists, a client reporter at `telemetry.perf_hz` and one server aggregate a second, no address or id in any of them (TELE-04, done); a Linux crash reads as function names: uploads carry module ids and rebased frames, never a load address, and ingest symbolicates from a store keyed by each binary's GNU build-id (TELE-06, done) | **P1 debt:** crash-free rate across playtests (a P1 and P2 exit criterion). **P3 (v1):** event registry, consent, upload, symbolication, remote config. **P6 (v2):** experiments, heatmaps, alerts. **P7:** v3 |

**Tally:** 27 ✅, 12 🟡, 1 🔴, 9 ⚪ (49 modules in this repository, counting the new Tilemaps; the 4 editor modules moved to the studio's repository).

---

## Phase status

### P1, a small 2D game: engine skeleton and agent loop

| Exit criterion | State |
|---|---|
| Shipped on three desktop OSes | Not met. The game is not written |
| §6 targets met, P1 budgets green for 10 nightly runs | Not met. Nothing measured, no nightly run |
| Crash-free sessions ≥ 99.5% across playtests | Not met. Telemetry does not compute a rate |
| ECS, kernel, platform, RHI, input, audio, reflection at v1 per their Definitions of done | Partly met. Platform, RHI, input and audio are there, and ECS parallel waves, the kernel's deterministic mode and profiler trait, and the reflection derive are built. ECS speed (the perf-gate limits), the Windows crash handler and the kernel's frame pacing still have gaps |
| ≥ 80% of merged changes made by agents | Not reported |
| A rule tweak goes from the studio's Run to a shipped patch | Not met. No game |
| Replays of every mode in CI | Not met. No game |

The engine-side work P1 still owes is listed as **P1 debt** in the table.

### P2, a 3D traversal game: content pipeline and editor v1

Rows met: 30 of 31 (from `phase-2-traversal.md`). The open row is verification (goldens).

| Milestone | State |
|---|---|
| M1 3D foundation | Not met as written. The character climbed the greybox, but it is a RON scene, not a glTF import |
| M2 Vertical slice | Not met. §6 not measured, no blind feel test |
| M3 Every round | Done-when met. The bot lands every round; wind and the landing call are visual scripts |
| M4 Polish | Not met. Budgets not measured, no nightly runs |
| M5 Ship | Not met |

| Exit criterion | State |
|---|---|
| Released on a PC store | Not met. CI builds dev-signed playtest archives; nothing has been uploaded |
| §6 targets met, budgets green for 10 nightly runs | Not met |
| Crash-free ≥ 99.5% | Not met (no telemetry rate) |
| The course built in the editor | Not met. It was `content/` RON |
| Content round trip for every asset type | Not demonstrated end to end |
| Physics and animation deterministic at fixed tick | **Met** (0, 1, 2 and 4 workers) |
| P1 and P2 replay suites in CI | Half. P2 replays run in `cargo test`; P1 has none |

The P2 game was removed in October 2026, so the tables above record where it stood then. Its goldens (task 201) and third-party asset batch (task 202) went with it.

### P4 to P7

P4 has started alongside P3b: 56 of its 212 work packages are at `review` (none is `done` until a person marks it) and 156 are `todo`; P5 to P7 have no work yet. Each module's row and section below says what is built. In short:

- **World partition (v1 built, all at `review`):** the cell grid, the manifest, the cell state machine, the planner with look-ahead, activation and payload kinds, origin rebasing, HLOD cook and runtime, data layers, level instances, the spatial index, persistence hooks, settings, metrics and debug views, and the `world_*` agent tools (WPART-01 to 14, 19 to 21). The HLOD proxy render feature is in review (WPART-27, `euc_world_render`), and far HLOD cells cast in lighting's shadow maps (WPART-31, review). Not built: the save system's side of cell deltas (GAME-45), payload kinds staging in cell arenas and eviction on pressure (WPART-30; the arenas themselves are WPART-22, review), and the P5 to P7 packages.
- **Streaming end to end:** terrain's nav and surface exports (TERR-11), nav tiles streamed as a world partition payload in the new crate `euc_nav_world` (NAV-07), per-cell memory arenas and scoped pressure (MEM-06), and streaming gates (VER-06): `drive_300`, `fly_500`, `teleport_random` and a lap circuit pass world partition's target limits on a generated 8 km city. Open: a nav cook processor and an incremental `NavMesh` refresh, a caller of `MemorySystem::end_frame` (MEM-13), the gates in `verify/gates/engine.ron`, and the P4 game's own world.
- **Terrain, procgen, weather:** terrain tiles, sampling, streaming, roads and drawing (TERR-01 to 05, 07, 11) and the persistent foliage cook (TERR-08, review); procedural generation PROC-01 to 03 and 05 to 08; time and weather WTHR-01 to 05, 07 and 08.
- **Rendering:** the terrain material domain (MAT-10; volume, post and UI domains are MAT-16 to 18), the impostor baker (GEOM-05), instancing at volume (GEOM-15), the cluster DAG builder (GEOM-06), the cluster cook step with its fallback mesh and quality gate (GEOM-14), compact static instances and origin moves (REND-10), the Hillaire atmosphere and sky (ENV-03), weather particles (VFX-12; collision is VFX-20), depth of field, HDR output and post volumes (POST-07 to 09). All GPU tests ran on lavapipe only; every golden and real-GPU run is a person check.
- **Elsewhere:** shared DDC and the double-cook harness (APIPE-09), `f64` world v2 (MATH-06), SoA batch kernels (MATH-12), reflection migrations (REFL-05), and the vehicle API skeleton (VEH-01).
- **Measured and worth acting on:** world partition's update costs about 2.7 ms a tick in a release build on a 4-core container during the full-length streaming gates (VER-06); profile it before the P4 world. A teleport must pin its destination out to the leaf load radius (`WorldPartition::pin_region`) or the arrival pops in.

Still to start at P4 includes physics regions (PHYS-06, the gate for vehicles), the Vulkan backend (RHI-10), population and traffic, and the network-flavoured packages shared with P3b. `cargo run -p xtask -- plan --ready --allow-review` lists what can start.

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
- `AppDesc::from_settings` reads the kernel's worker, tick, catch-up, frame-time, nudge, server tick budget and job-mode rows.
- Latency markers: input sample, sim start and end, render submit and present per frame, marked by the client and the frame loop and published as `euc.kernel.latency.*` gauges.
- `AppStates<S>`: an app state stack over a game's own state enum, with entry and exit for one frame and run conditions.
- `AppStates::entries` and `exits` list every state entered and exited in a frame, in order, so two changes in one frame lose no teardown (KERN-26, done).
- Fixed `TickClock` (default 120 Hz, at most 8 ticks a frame, dropped ticks counted), `FramePacer`, `for_each_chunk`.
- `App` plugins with dependency and duplicate checks; `FrameLoop` with phase callbacks; an `AgentSync` phase after `NetSend` for agents' world calls (MCP-05, done) and a `LateLatch` phase and marker before `Extract` (INPUT-02, done).
- Play protocol (`euc_kernel::pie`): `PieArgs`, `PieLink`, `TickGate`, `PieGame`, `PieSimulation`; every game gets Play from the engine. Windows take pause, step, eject and possess (`Client::play_ticks`, `Client::play_ejected`).
- Agent surface (`kernel_*`, in `euc_kernel` behind `tools` since KERN-14, registered by `euc_engine_mcp`): each headless session's status, job stats, latency markers and plugins; pause, resume, step ticks or frames, tick rate and time scale (`session.manage`).
- Server tick loop (`App::run_server`, KERN-10, done): sleeps to exact deadlines on an injected `LoopClock` (`SystemLoopClock`, `ManualLoopClock`), drops deadlines past `kernel.max_catchup_ticks` on the original grid, reports each tick's busy time, lateness and drops, and summarises a run with a whole-run busy histogram; nothing allocates per tick.
- Game client (`euc_client`): owns the window loop; opens settings, window, GPU, PSO warm-up, quality pick, renderer with standard features, input, UI, content and audio; Settings screen; screenshot runs; `content_source`; `EmptyScene`; with `gameplay-vfx`, smoke drawn at its gameplay volume (GAME-44, done).
- profiler zones are not `Send` (KERN-25, review).

**To do**
- **P1 debt:** photon time and vendor low-latency hooks for the latency markers; `kernel_top_jobs`, per-priority wait times and `kernel_invariants`; `#[plugin]`, `job!`.
- **P2 debt:** the kernel's `FrameLoop` under the client (the client's frame is still the redraw); `kernel.pacing` read from settings; the new-game templates stepping by `Client::play_ticks`; starter scenes for templates.
- **P3:** network and render phases, `TickTime`, `nudge_time_scale`, latency priorities.
- **P4 (v2):** work-stealing per-priority deques, borrow-safe `scope`, `spawn_after`, async jobs, pipelined frames, pacer with late input sampling, hybrid-core topology; thread CPU time per server tick, the server jitter soak and `euc.kernel.server.*` metrics (KERN-10 Still open); more than one window or view.
- **P7 (v3):** console topologies, fiber waits, NUMA-aware stealing, job-graph caching, critical-path reports.

#### 2. Memory: `euc_memory` (L0)

Roadmap: P1 **v1** · P2 ↑ · P3 ↑ · P4 v2 budgets per subsystem · P5 ↑ · P6 ↑ · P7 v3

**Done**
- `Arena` with fixed capacity and correct over-alignment; `Pool`; `FrameArena`.
- Tagged budgets that work before `MemorySystem::init`.
- `EucAllocator`: a tagged global allocator over mimalloc that a binary installs; `with_tag` sets the thread's tag, large blocks carry their tag in a header so any thread frees them against it, and counts flush from thread counters. `CountingAllocator` stays as a plain counting option.
- `AlignedBlock`: tagged, zeroed, over-aligned blocks (64 B to page size) for ECS chunks.
- `VirtualRange` and `FrameArena::virtual_backed`: address space reserved once and committed as a frame grows, charged to its tag.
- Pressure levels up to `Critical` with hysteresis and subscribers, a report of every tag, and debug pool guards.
- Leak sampling (tools builds only, behind `leak-sampling`): one in N allocations and every large one with its call site, marks and live-set diffs by site, and diagnostics' `mem_*` surface behind its `tools` feature, which `euc_engine_mcp` registers (MEM-05, done).
- Cell arenas (MEM-06, review): `CellArena`, a bump allocator per streamed world cell over reserved address space, committed as it fills and charged to its tag, and `CellArenas`, a subsystem's set, which frees a cell in one call and reports used, committed and reserved bytes by cell.
- Scoped pressure (MEM-06, review): a level per budgeted tag and one for the platform limit, each with its own hysteresis; `MemorySystem::end_frame` evaluates once a frame, lets a refusal decay after 60 frames, and calls frame subscribers of one scope on the thread that ends the frame. `MemTag::World` and `MemTag::Streaming`.
- debug arenas write a canary after each allocation and count overruns at reset (MEM-14, review).
- the virtual memory and virtual frame-arena tests run under Miri (MEM-15, review).
- the leak sampler's alloc, realloc and free paths run under Miri (MEM-16, review).
- the Miri step's skip-or-fail rule is a tested function (MEM-17, review).

**To do**
- **P1 debt:** reading the pressure settings at boot, `no_alloc_scope!` guards, naming leak sites.
- **P4 (v2):** forked backend with per-tag segments (so small blocks also free against the tag that made them), VM bump allocator, magazine pools, per-subsystem budget profiles read from settings with the rest of the fixed tags, and the frame owner calling `end_frame` (MEM-13); world partition keeping staged cell data in cell arenas (WPART-22).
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
- `SightVolume`: a sight-blocking sphere or oriented box with a core optical depth, and `optical_depth` along a segment using only + − × ÷ and sqrt, shared by gameplay line of sight, bots and VFX's occluding smoke (VFX-11, done).
- `DAabb` world bounds (with WPART-01); `QuantizedWorldPos`: a world position as 54 or 78 bits inside a `CellFrame` (a cell's corner and size), half a step of error at most, never leaving its cell, with bit-stream helpers and rows in `error_bounds()`; the precision soak flies a 100 km world and holds 0.1 mm per axis in the local `f32` frame (measured 0.061 mm) (MATH-06, done).
- `Plane`, `Sphere`, `Containment` and `Frustum` (from a reverse-Z view-projection matrix, with plane masks for hierarchical culling), `Aabb::transformed`, the 8-wide SoA types `Vec3x8` and `Aabbx8`, and batch kernels for frustum culling, sphere overlap, union and transform of bounds and packing world `DAabb`s into a local frame; safe Rust the compiler vectorises, each kernel bit-identical to its scalar reference; `bench_frustum_batch` (MATH-12, done).

**To do**
- **P1 debt:** OpenSimplex2, Worley noise, `f64` noise inputs and the 8-wide batch API; Hermite and uniform B-spline curves, closed curves and closest point; the noise and spline benchmarks.
- **P2 debt (v1 contents, P1–P3 window):** agent surface.
- **P3:** strict (cross-platform deterministic) mode via `libm`, fixed point, network quantisers.
- **P4 (v2):** ray queries and `Obb`; forked core types, correctly-rounded trig, intrinsic SoA kernels, fixed-point rollback types.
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
- `EntityGuid` (ECS-09, done): immutable persistent identity, a per-world index kept by a crate-private hook table, and a built-in snapshot column.
- a snapshot restore decodes every row before it changes the world (ECS-31, review).
- the chunk tests run under Miri, required when the chunk storage changes (ECS-29, review).

**To do**
- **P1 debt:** iteration, spawn and snapshot are past their hard limits in the perf-gate benchmarks (ECS-08); a parallel query iterator; benchmarks proven on the console-baseline machine; Miri (not published for toolchain 1.99.0).
- **P3:** rollback-grade snapshots, with compression through `euc_compress`.
- **P4 (v2):** in-house chunked storage, deterministic scheduler, per-world budgets.
- **P5–P7 (v3):** `Relation<R>` (pairs, wildcard queries), GPU-mirrored columns, cross-shard handoff.

#### 5. Platform: `euc_platform` (L0)

Roadmap: P1 **v1** desktop · P2 ↑ gamepads · P3 ↑ raw high-poll input · P4 ↑ · P5 ↑ first console · P6 ↑ · P7 v3 all platforms

**Done**
- Window description, winit attributes, keyboard, mouse, timers, dynamic libraries.
- Gamepads: hot-plug, buttons, sticks, triggers, dual-motor rumble; gilrs first, now only on macOS (PLAT-11, review).
- `RawInput` timestamped ring with device events, injection and `drain_until`.
- Display settings: monitors, modes, apply to a window.
- `known_dir`, `read_file`, `write_atomic`.
- In-process crash handler (PLAT-02): panics and Unix crash signals write a `CrashReport` without allocating in the signal handler; hang watchdog (PLAT-03).
- Text input and IME (PLAT-04, done): typed characters and IME preedit and commit events in the raw input ring, IME strings in a side ring, `set_text_input` for the candidate box.
- Raw input thread (PLAT-05, review): the mouse on its own thread through a lock-free ring, Linux evdev with kernel event times, Windows Raw Input (built, not yet run on Windows), winit fallback with the reason reported; `plat.mouse_raw` live.
- Batched UDP (PLAT-06, done): `submit_datagrams` and `poll_datagrams` (`sendmmsg`/`recvmmsg` on Linux, single calls elsewhere); dual stack, buffer sizes and DSCP in `UdpOptions`.
- For transport's IO threads (TRAN-02, done): `wait_readable` (`poll(2)`, `WSAPoll`), `UdpOptions::reuse_port` (Linux and Android) and `buffer_sizes`.
- Kernel drop counts (TRAN-27, done): `os_dropped` widens `SO_MEMINFO`'s drop count to 64 bits (Linux and Android, None elsewhere), `granted_buffer_sizes` halves Linux's doubled report, and `force_recv_buffer` exists only behind the dev-only `test-net` feature.
- SDL3 gamepads (PLAT-10, review): SDL's joystick, HIDAPI and sensor subsystems on their own thread, `euc-pad-input`, through a lock-free ring; gyro and accelerometer samples as `PadMotion` with device times mapped onto `now_ns`, pad motion dropped before any press on overflow, trigger rumble, Steam Deck handheld detection, one SDL owner per process, gilrs as the fallback. Linux built and tested headless; Windows reviewed by reading; macOS is PLAT-13.
- gilrs off Linux and Windows (PLAT-11, review): a macOS-only dependency until PLAT-13, no fallback elsewhere, the five gyro rows live. The manual pad check did not run; Ollie decided on 2026-11-13 to assume it is fine.
- `load_or_quarantine` sets aside a save over 16 MiB unread (PLAT-23, review).

**To do**
- **P1 debt:** Windows crash handler, crash hooks for the log tail, clipboard, file dialogs, power events.
- **P3:** the Windows 1 kHz check of the raw input thread and the pad checks on real pads (Windows and Linux, the Steam Deck), macOS IOHID raw mouse, raw keyboard, out-of-process crash dumps, GSO/GRO datagram backends.
- **P4:** adaptive trigger effects (PLAT-12), SDL gamepads on macOS (PLAT-13).
- **P5:** first console backend (`euc_platform_<console>`), Steam Deck profile, native audio devices.
- **P7 (v3):** every shipping platform on in-house backends.
- Note: SDL3 needs cmake, and `libudev` on Linux to find and hot-plug pads.

#### 6. Reflection: `euc_reflect` (L0)

Roadmap: P1 **v1** · P2 ↑ editor hints · P3 ↑ replication attributes · P4 v2 · P5 ↑ · P6 ↑ · P7 v3

**Done**
- `#[derive(Reflect)]` in `euc_reflect_macros` for structs, tuple and unit structs and enums, with `skip`, `default`, `rename`, opaque `attr(...)` and `hint(...)` attributes (REFL-02, REFL-03). `derive_reflect!` stays as a deprecated alias.
- `TypeInfo`, `FieldInfo`, `VariantInfo` and `Attr` describe a type without a value; `TypeRegistry` lists types in name order (REFL-01). `u8`, `u16`, `u32`, `Vec<T>` and `Option<T>` implement `Reflect`.
- `EditorHint` (range, step, unit, tooltip, hidden, read-only) on fields, and `TypeInfo::json_schema` with `minimum`, `maximum`, `description` and `readOnly` (REFL-03).
- The settings files reader and writer in `settings::files` behind the `project-files` feature, re-exported by `euc_knowledge` (REFL-09, done).
- RON, a hardened binary `Value` codec, typed cvars, JSON Schema export.
- `FieldInfo::doc` from field doc comments, for agent tool schemas (MCP-01, done).
- Versions and migrations (REFL-05, done): `#[reflect(version = N)]`, `Migration` steps in a `MigrationSet`, `MissingMigration` and `FutureVersion` errors, a registry check for version bumps without a step, and `encode_versioned`/`decode_versioned`, which migrate the root type and the versioned types nested in its fields. A nested type is found by the field's own type (`FieldInfo::field_type`), not by its written name, through structs and tuple structs; an unregistered or ambiguous nested type, a generic field, and a listed type the load finds no value to migrate (unless a step that ran declares the drop) are errors. Values inside containers and enum variants are not reached yet (REFL-14). Nothing persistent calls it yet.
- Replication attributes (REFL-04, done): `#[net(..)]` on fields and `#[replicated(..)]` on types stored as `net.<k>` and `replicated`/`replicated.<k>` attrs with canonical text values; placement and syntax errors at compile time.
- `Value` with `I64`, `F64`, `Enum`; the `patch` module (diff, apply, invert, to and from JSON), used for editor undo.
- `#[derive(Reflect)]` refuses duplicate reflected field and variant names (REFL-12, review).

**To do**
- **P1:** the studio's inspector reads `EditorHint` (SHELL-03; it reads settings schemas today).
- **P3:** `#[script_api]` and function reflection.
- **P4 (v2):** `LocKey`, in-house text codecs, registry re-seal on hot reload; saves, scenes and snapshots adopting the versioned form.
- **P5–P7 (v3):** schema packages for WASM mods, compile-fail tests for field-id reuse.

#### 7. Diagnostics: `euc_diagnostics` (L0)

Roadmap: P1 **v1** · P2 ↑ GPU profiling · P3 ↑ net metrics · P4 v2 · P5 ↑ · P6 ↑ · P7 v3

**Done**
- Tracing init, log ring that drops Debug first, `log_capture()` for the studio's output log.
- Counters, gauges, histograms, `profile_scope!`, `euc_check!`/`euc_invariant!`, budget monitors, debug lines.
- `CrashReport` (JSON: build id, session, kind, message, thread, frames, log tail, time, optional attachments) in `crashes/<session>/`, with `by_session`; an allocation-free crash tail; `CrashKind::DeviceLost` and the RHI's `rhi.gpu_crash` attachment (RHI-08, done).
- `TracyProfiler`, the kernel's `ProfilerHooks`: jobs, waits, parks and frames in Tracy and `trace.json`.
- `euc.kernel.latency.*` gauges from the kernel's latency markers (`publish_latency`).
- GPU spans on the CPU timeline: `record_gpu_spans` adds the RHI's timed passes as Tracy GPU zones and `trace.json` spans with frame numbers (DIAG-05, review).
- Memory's and math's adapters: `euc.mem.*` and `euc.math.*` gauges, the `mem.leak_sample_rate` and `math.strict` cvars, and the JSON the `mem_*` tools return (MEM-05).

**To do**
- **P1 debt:** `math.*` agent commands; naming leak sites; measure the shipping tax; the phase game's overlay (waits on a game).
- **P2 debt:** render features still time passes through their own pools, so they reach the GPU timeline only once they use `Device::timed_pass`; no client installs the profiler yet.
- **P3:** net metrics registry for transport's `euc.net.*`.
- **P4 (v2):** overlay pages, capture sessions as CI artifacts, per-tag memory rows.
- **P5–P7 (v3):** rolling capture ring, breach diffs for agents.

### Assets

#### 8. Asset pipeline: `euc_asset_pipeline` (L1)

Roadmap: P1 S loose files · P2 **v1** · P3 ↑ · P4 v2 cook farm, DDC · P5 ↑ · P6 ↑ · P7 v3

**Done**
- glTF 2.0 and GLB into a scene IR (hierarchy, meshes, PBR materials, images, skins, animations); generated normals and MikkTSpace-style tangents.
- FBX through ufbx in a worker process; PNG, EXR, WAV decode with size limits.
- JPEG, KTX2 (RGBA8, RGBA16F, BC5, BC7 levels kept as they are) and OBJ with `.mtl` materials (APIPE-02, done).
- Mutation robustness runs for every importer with a 64 MiB single-allocation cap; fixed a glTF accessor panic and an oversized EXR allocation (APIPE-03, done).
- meshoptimizer, `MSH2` mesh cook, mips, BC7 (mode 6) and BC5, RGBA16F for HDR, quantised animation clips.
- Local DDC with hash checks and LRU eviction; parallel `Cooker` for `editor`, `pc-client`, `pc-server`; budget rules; release cook refuses unapproved content; hot reload; `eucalyptus-cook`.
- `Content` loads cooked `content.mpak` or loose `content/` with the same calls.
- `euc_asset_format` (L0): `MTEX`, `MSPR` and the wire codec moved out of the pipeline, re-exported at their old paths; the renderer links the pipeline only under `tools` (APIPE-21, done).
- `CookedTexture::decode` refuses a texture over the cook's 16384 × 16384 pixel limit, and level sizes are checked arithmetic (APIPE-31, done).
- `Content::cooked_texture` and the renderer's `upload_cooked_texture`: BC7, BC5 and RGBA16F reach the GPU as cooked, CPU decode only without BC support (APIPE-01, done).
- `euc_ddc` (L0): the cache, a shared cache behind it in a folder every machine can reach (`ddc.shared_url`; only machines with `ddc.shared_write` write), `CookStep`/`CookCtx`/`StepRunner` so other modules' bake steps are keyed, cached and double-cooked, and `Cooker::double_cook` with `eucalyptus-cook double-cook` (APIPE-09, done).
- Cook memory cap (`cook.max_memory_gb`), double-cook sampling (`cook.verify_sample_pct`), `cook.execution` read (no farm yet); `asset_cook`, `asset_cache_stats`, `asset_validate` agent tools (APIPE-04, done).
- Meshlets in cooked meshes: at most 64 vertices and 124 triangles per submesh cluster, bounding spheres and normal cones, an optional `MSH2` v2 section; v1 files still load (APIPE-07, done).
- The `asset_*` agent surface lives here behind the `tools` feature; `euc_engine_mcp` registers it and lends it the renderer's CPU mesh preview (APIPE-13, done).
- FBX blend shapes become morph targets cooked as snorm16 offsets in `MSH2` v3, and FBX material textures become assets, embedded or beside the file (APIPE-05, done).
- HDR sources cook to BC6H unsigned (mode 11) in block cooks, an eighth of RGBA16F; the GPU's decode matches the CPU's, and RGBA16F is the fallback without BC support (APIPE-06, done).
- Sounds cook to `EAM1` media through `euc_audio_codec`: Opus (libopus 1.6.1, 48 kHz, scalar resampler) for music, dialogue, ambiences and anything past `snd.opus_min_ms`, PCM16 otherwise, per-asset `codec`, `category`, `kbps` and `loop_start`; audio steps keyed `PerHost` with a host math fingerprint; `Content::sounds_media` hands Opus to the audio engine to stream (APIPE-08, done).
- Mesh colliders: a scene's `collision` setting (`hull`, `decompose`, `trimesh`) cooks each mesh to a `.mphys` sub-asset through `euc_physics_cook` with the `physics.cook_*` budgets; hull and decompose keyed `PerHost`, `host_math_collider` in the report and manifest, the collider cooker in the build id; `Content::collider` (APIPE-15, done).
- A cooked clip that would expand past 64 Mi values, or whose header the cook could not write, is refused before it allocates (APIPE-29, review).
- An OBJ import reads at most 1 GiB of `.mtl` files in all (APIPE-32, review).
- `asset_validate` reports the database's problems (APIPE-28, review).
- unknown texture usages are refused; keys pinned; 2D top-down sets `cook.color_images: "exact"` (APIPE-35, review).

**To do**
- **P2–P3 (v1 window):** partitioned BC7 and BC6H modes; glTF morph targets; audio import beyond WAV (symphonia) and loudness normalisation; reports; fuzz jobs; a two-channel normal unpack in the standard material for BC5 normal maps.
- **P4 (v2):** object-store shared DDC (APIPE-22), cook farm, the determinism sandbox, GPU processors, RDO encoding, streaming glTF import; streaming mips and mesh levels by distance (with IO).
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
- A `ReadBackend` seam and a simulated device on a logical clock with the `io.simulate_device` presets (IO-01).
- ed25519 package signing over the header, tables and Merkle root; `Vfs::mount_package_verified` refuses unsigned, changed or wrongly keyed packages; packaging signs staged `.mpak`s with its key (IO-03, done).
- Read coalescing within `io.coalesce_gap_kb` and a prefetch share cap of `io.prefetch_bandwidth_pct` under contention (IO-02).
- Read-only `io_*` engine tools (stats, residency, recent misses, mounts, overlay page) and the `IoOverlay` page model (IO-04, done).
- The `io_*` agent surface lives here behind the `tools` feature; `euc_engine_mcp` registers it (IO-11, done).
- `.mpak` v2: blocks compress with zstd through `euc_compress` (libzstd 1.5.7, BSD-3-Clause), stored raw unless that saves a 4 KiB unit, with per-type dictionaries, hashes over the stored bytes, and decoding on kernel jobs when a job system is supplied; v1 packages still mount. The cook writes at `io.zstd_level` (IO-05).
- A decode stage for game reads: IO threads read and check hashes, kernel jobs decode at the spec's priorities (the client's `kernel.workers` pool), and `io.max_in_flight_mb` admits a read when its stored and decoded sizes fit (IO-12).

**To do**
- **P2–P3 (v1):** io_uring, IOCP and dispatch adapters; zstd dictionary training in the cook and LZ4; `Content` mounting with a trusted key.
- **P4 (v2):** one job pool per process (KERN-15); streaming texture mips and mesh levels by distance (today `Content` reads whole assets at load); GPU decompression (GDeflate); DirectStorage backend (optional, licence pending); IO trace record and replay; drawing the overlay page.
- **P6:** patch and DLC packages.
- **P6–P7 (v3):** console paths, read-only mod mount, networked streaming.

#### 10. Asset database: `euc_asset_db` (L1)

Roadmap: P1 S · P2 **v1** generated-asset provenance · P3 ↑ · P4 ↑ generated props, foliage · P5 v2 provenance at scale · P6 ↑ · P7 v3

**Done**
- UUIDv7 ids in `.meta` sidecars, duplicate repair, orphans, sub-asset ids, move redirects.
- Hard, soft and build dependency edges with cycle checks.
- Structured provenance (human, agent, generated, third-party) with SPDX licences and single-person approval; source-list import and checks; `eucalyptus-cook provenance`.
- `eucalyptus-cook provenance credits` generates a game's `CREDITS.md` from the database.
- Queries, BM25 search, validation rules run on save, import, cook and ship; budget profiles by type and path.
- Marking a task done approves its asset batch under the person's name.
- Placeholder texture, scene and sound for missing or broken content in development, with a warning; packaged cooks refuse missing references (ADB-03, done).
- An on-disk index cache, so an open rereads only changed `.meta` files (ADB-01, done); a read-only open for queries writes nothing (AGENT-14, done), and the `asset.read` tools use it (APIPE-27, done).
- Agent tools for records, queries, search, dependencies, dependents and provenance, and `asset_record_write`, which records an agent provenance entry for bytes an agent wrote and never approves (ADB-02, done).
- The runtime registry `.mreg`: cooks write `content.mreg` beside the package (id, type, flags, package, id redirects; checked on open), and a packaged game's `Content` resolves and reads assets by id through it (ADB-05, done).

**To do**
- **P2–P4 (v1):** placeholders looked up by asset id, semantic search, the agent surface's moves, merges, redirects and licence report; budget scenes by real geometry instead of scene-file size.
- **P4:** provenance for generated props and foliage.
- **P5 (v2):** asset-aware tokenizer, incremental SCC, branch-switch fast path, 5M-asset budgets.
- **P7 (v3):** shared team index service, signed provenance attestations, duplicate detection.

### World

#### 11. World partition: `euc_world`, `euc_world_cook`, `euc_world_render` (L3)

Roadmap: P1 — · P2 — · P3 — · P4 **v1** · P5 v2 interiors, data layers · P6 ↑ server interest grid · P7 v3

**Done:** the cell grid (WPART-01, done): `GridDesc`, `CellId` in a `u64` with parent, children, bounds, loose bounds and the manifest's Morton key, the cells a box touches, loose assignment of an object to exactly one cell, and the cook's `assign_objects`. The world manifest (WPART-02, done): `WorldManifest` checks a file once and reads it in place, `ManifestBuilder` writes the same bytes on every cook, and a fuzz target covers the reader. The cell state machine (WPART-03, done): `CellStreamer` over the `CellIo` and `CellActivator` traits, with `ScriptedIo` for tests and `IoBridge` over `euc_io`. Streaming sources and the planner (WPART-04, done): `StreamingSource`, `StreamingPlanner` with per-level radii, source priorities, the in-flight and resident budgets and a keep margin; no look-ahead yet. Activation (WPART-06, done): the `MCEL` entity payload and its writer, `Activation` spawning and despawning within a per-tick entity budget, `CellPayloadKind` for terrain, nav and the rest, `CellActivated` and `CellDeactivated`, and `WorldPartition`. Look-ahead (WPART-05, done): the planner samples a moving source's path at constant acceleration (4 s, 8 s in the air, exact for scripted sources) and gives cells ahead a due tick; a 300 km/h drive on a slow disk has no pop-in after the launch. HLOD proxies (WPART-08, done): `build_hlod` builds each cell's proxy from its four children (their objects and their proxies), cut to a triangle budget with the pipeline's `simplify_mesh`, as a cooked mesh and an `HlodDesc` listed in the manifest as `hlod` and `hlod_desc` payloads; no runtime yet (WPART-09). The incremental rebuild (WPART-19, done): `HlodCooker` runs each proxy as a `euc_ddc` cook step keyed by its objects' mesh hashes and its children's proxies, so an unchanged world is all cache hits with no mesh read and an edit to one building rebuilds the seven proxies above it. Impostors by reference (WPART-20, done): from level 2 up a proxy's descriptor places each object that names an impostor asset and its mesh leaves the object out; the cook bakes none (geometry's baker is built, GEOM-05, but the HLOD cook does not call it yet). Origin rebasing (WPART-07, done): `OriginPolicy` with a 3D 1 km grid and a 2 km rebase distance, the `LocalOrigin` resource, `update_origin` sending `OriginShift`, and `Renderer::set_origin`; no client system drives it yet. Data layers (WPART-10, done): `DataLayerTable` holds each layer's record and state, evaluates conditions (hour range, seasons, flags) against a context the caller fills, and treats a replicated layer as the server's, with `LayerStateMsg` for replication to carry. `CellStreamer::set_layer_state` gives a layer one of three states; a cell that is already active follows as a diff, reading and activating, or deactivating and dropping, only that layer's payloads, so a night layer toggles without the cell's base content being despawned or read again. Layers that hold the same object override it by priority then id, and what is live depends only on which layers are on. Level instances (WPART-11, done): a cooked level (`MLVL`) holds a sub-level's entities with local guids and the instances nested in it; a cell's instance list (`MLIN`) places levels with a transform and patch overrides, and every cell that needs a level lists the one shared asset. Activation expands the list to depth 4 and spawns each instance's entities with `EntityGuid::derive(instance guid, local guid)`, applied again at each level of nesting, placing components through registered `InstancePlacer`s. `euc_world_cook` writes both formats and checks the expanded guids. The HLOD runtime (WPART-09, done): `HlodRuntime` loads the proxies near the sources, shows one per region whose content is not live, fades them over 8 ticks and keeps a released cell active until its proxy is fully in; `fly_500` on a generated city over a slow disk has no hole. Persistence hooks (WPART-13, done): with `enable_persistence`, a cell that unloads leaves a `CellDelta` (entities removed, components changed as `euc_reflect` patches against what activation wrote, entities adopted by the cell) and a cell that loads is spawned with it applied; capture is a diff taken as each entity is despawned, so an untouched cell leaves nothing; data-layer overrides are not saved as changes; `release_entity` and `adopt_entity` move an entity out of or into a cell; `CellDeltas` is plain data for a save system (`capture_deltas`, `load_deltas`), encoded with reflection's versioned types, and takes GAME-43's global tombstones as unplaced until a cell claims them. Nothing writes a delta to a save file yet (GAME-45). Budgets, metrics and debug views (WPART-14, done): `PartitionSettings` from a game's settings, `WorldPartition::update` moving the origin, planning and streaming in one call, `StreamingStats` (cells per state, pop-ins, holes, deadlines) published as `euc.world.*` metrics with two budget monitors, a 4,096-entry timeline, `debug_cells` and `debug_lookahead`, and `WorldPartitionPlugin`. The agent surface (WPART-21, done): `pin_region`, and thirteen `world_*` tools in `euc_world_cook` that give a headless session a generated world, drive sources through it, pin regions, switch layers, read cells, stats and the timeline, and run until streaming settles with a report of pop-ins and holes.

The HLOD proxy render feature (WPART-27, review): the client crate `euc_world_render` mirrors `HlodRuntime::shown()` once a tick, decodes each proxy mesh once and draws it into the G-buffer with the standard model, places the descriptor's impostors through geometry's `Impostors`, and fades both together at the opacity interpolated between ticks; `world.hlod_draw` (live) turns it off. Eight golden screenshots of a generated city streamed to rest, on lavapipe.

**To do**
- **P4 (v1):** cell deltas in save files (GAME-45), the index's ECS feed; review of the HLOD proxy render feature (WPART-27).
- **P5 (v2):** interiors and portals, in-house incremental index, scene-aware HLOD with night emissive masks.
- **P6:** batched server cell-membership query for 150 clients.
- **P7 (v3):** vertical slabs, manifest paging, per-shard cell sets.

#### 12. Terrain and foliage: below v1 (L3)

Roadmap: P1–P3 — · P4 **v1** · P5 ↑ · P6 v2 world frame · P7 v3

**Done:** cooked tiles and sampling (TERR-01, done), cell payload kinds and far heightfields (TERR-02, done), CDLOD drawing (TERR-04, done), layers drawn (TERR-05, done) through materials' terrain domain with maps for each layer (MAT-10, done), roads at cook time (TERR-07, done), and the nav and surface exports (TERR-11, done): `Terrain::nav_grid` gives a tile as heights and per-quad areas (road, sidewalk, grass, water, steep, holes) that `euc_nav_build`'s `HeightGrid` bakes from with no crate edge, and `Terrain::surface_at` gives a layer's surface type. The module's row in the table above has the detail.

**To do**
- **P4 (v1):** colliders with per-quad physics materials, far terrain drawn, VT composition, junction templates, the ground-cover runs on a second vendor and reference hardware, the plugin, benches and rule preview (TERR-26, TERR-27). The editor data model, debug views and agent surface (TERR-12), source tiles on disk (TERR-20), the cook through the derived-data cache (TERR-23), erosion (TERR-25) and debug views captured as images (TERR-24) are in review. Persistent foliage cooked and drawn with impostors (TERR-08, TERR-18), GPU ground cover (TERR-09), its material and shadows (TERR-21), its meshes (TERR-22) and the interaction field and foliage removal (TERR-10) are in review. **P4m:** foliage removal as a replicated server event.
- **P6 (v2):** mesh-shader terrain, GPU VT ranking, virtualised foliage, snow and mud deformation.
- **P7 (v3):** voxel/SDF patches, micro-displacement, seasonal foliage.

#### 13. Procedural generation: below v1 (L3)

Roadmap: P1–P3 — · P4 **v1** terrain, roads · P5 v2 city, buildings · P6 ↑ · P7 v3

**Done:** `euc_procgen` has the graph asset (`ProcGraph`: nodes, edges, exposed parameters, editor layout; `.procgraph.ron` with structure checks on load; a content hash that ignores layout and listing order; `Reflect`), the node contract (`ProcNode`, `NodeDesc`, `NodeRegistry`), parameters (`Params`), `GenContext` with a random stream per (seed, node, tile) and a position-keyed stream per node, and the sample lattice (`GridRect`, `TileKey`). `euc_procgen_nodes_offline` exists, empty (PROC-01, done). The compiler checks a graph against the registry (types, cycles, parameters, runtime mode), orders it sources first, resolves parameters, propagates halos and gives each node a cache key; `diagnose` lists every error in a defined order that does not depend on how the file lists nodes, edges or parameters, and `compile` returns the first (PROC-02, done). The tiled evaluator cuts each node's rectangle along the tile grid (`procgen.tile_size_m`, live), runs the pieces as kernel jobs with inputs stitched across tile edges plus the halo, runs global nodes once, and memoises in an in-memory cache; output is the same bits for any tile size, worker count and job order (PROC-03, done). Offline runs keep node results in the asset pipeline's derived-data cache, keyed by node version, parameters, upstream keys, seed and tile; a warm run looks pieces up from the requested outputs upstream and reads only those (PROC-04, review). The node library has noise (fBm, ridged, billow, domain warp), constants, remaps, blends, terraces and slope, curvature and distance masks, each checked by `gate::check_tiling` (PROC-05, done). `euc_procgen_nodes_offline` has thermal erosion and hydraulic erosion (the virtual pipe model with flux-carried sediment), bit-exact fixed-iteration stencils with exact halos that conserve soil (PROC-06, done). `terrain.hydrology@1` is a global node that fills lakes by priority flood, accumulates catchment area and cuts rivers; `climate.temperature@1`, `climate.moisture@1`, `biome.classify@1` and `biome.weight@1` classify land into biomes (PROC-07, done). Scatter: `scatter.poisson@1` (points no closer than a spacing, thinned by masks and other scatters, on a world-space lattice so any tiling and resolution give the same points), `scatter.filter@1`, `scatter.exclude@1`, `scatter.merge@1` and `scatter.place@1`, with `PointSet`, `PlacementSet` and stable element ids (PROC-08, done). Highways: `road.highway@1` joins designer anchors (`points.anchors@1`) by a spanning tree of least-cost routes over the height field, kept off an avoid mask, no steeper than a grade and no tighter than a radius, as `SplineSet` splines that any tile reads whole; `mask.splines@1` draws them into masks (PROC-09, review).

**To do**
- **P4 (v1):** generated splines into terrain roads (PROC-20), bake and overrides.
- **P5 (v2):** city layout, shape grammars, interiors (constraints and WFC), dressing, GPU erosion.
- **P7 (v3):** layout priors from approved districts, agent graph authoring, fast whole-world regeneration.

#### 14. Time and weather: `euc_weather` (L3)

Roadmap: P1 — · P2 S wind field · P3 (unchanged) · P4 **v1** · P5 ↑ · P6 ↑ networked · P7 v3

**Done**
- `WindField`: base wind, a 1/7 power-law height profile, deterministic gusts and turbulence; pure `sample` and `sample_batch`; `WindProfile` from RON; `set_gust_boost`.
- `WorldClock`, `SeasonCalendar` and `WeatherPlugin` (WTHR-01, done): game time that advances only on the fixed tick by the nominal tick length, a derived 365-day calendar with seasons for either hemisphere, `env.time_scale` live.
- `celestial` (WTHR-02, done): sun and moon directions, moon phase and sidereal angle for a latitude, longitude and axial tilt, in deterministic maths; within 0.005° (sun) and 0.19° (moon) of the golden table; `env.latitude_deg`, `env.longitude_deg`, `env.axial_tilt_deg` live.
- `WeatherGrid` (WTHR-03, done): up to 10,240 regions, each a Markov chain over eight weather kinds from a `ClimateProfile`, with dwell times and ramped changes; event-driven and counter-seeded, so the same seed and clock give the same weather at any update cadence; bilinear `sample`; `env.cell_m`, `env.transition_min_s`, `env.transition_max_s` live.
- Fronts and overrides (WTHR-04, done): up to 32 moving fronts that blend the regions under them toward their weather and despawn when they leave the grid; an override stack where the highest rank wins (cinematic > mission > match > sim) and `hold` stops the chain underneath.
- Weather-driven wind (WTHR-05, done): the prevailing wind comes from the climate's wind rose, each region's weather scales its speed and gusts, and `sample` stays a pure function (bit-identical across two fields for 10k queries).
- Coarse wetness (WTHR-07, done): per-region wetness, puddles, snow depth and mud that accumulate under the grid's weather and dry under sun, wind and warmth, integrated in game time; exposure is 1 until the shelter mask.
- `env_*` agent surface (WTHR-08, done): set a session up with weather, read and set the clock, weather, fronts, overrides, wind and wetness, and fast-forward to a game time with the same result as stepping the ticks.
- Wind sampling within its hard limit (WTHR-13, review): `follow` caches the epoch draws and the noise shares its hash products, bit-identical; on the cloud container a following query takes about 108 ns (was 163) and a batch of 1,024 about 0.11 ms (was 0.16, hard limit 0.12), still over the 80 ns and 0.05 ms targets.

**To do**
- **P4 (v1):** the 1 Hz snapshot and its replication (WTHR-06).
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
- Queue serials, fences, sync and async readback; swapchain present-mode mapping, applied from `rhi.present_mode` at open and on change; `rhi.max_frames_in_flight` live.
- `run_timed_pass` for the GPU probe; no UI code: the studio's `egui` window path lives in the studio over documented `wgpu_*` interop calls (RHI-04, done).
- Per-pass GPU timings: `Device::timed_pass`, resolved at `end_frame` and returned by `take_resolved_passes` on the CPU clock with frame numbers (RHI-02, done).
- `create_texture_with_levels`: a texture with every mip from cooked bytes, BC included, sizes checked before any copy (RHI-03, done).
- On-disk pipeline cache at `rhi.pso_cache_path`: pipeline keys plus `wgpu`'s Vulkan driver blob, versioned, checksummed and written atomically; a damaged file is dropped, another driver drops only the blob (RHI-05, done); a crash marker skips the blob once after a launch that died holding it (RHI-19, done); a `cargo fuzz` target on the loader in `engine/fuzz` (RHI-20, done).
- Staging ring for every upload: mapped chunks on native, write-through on the web, retired by submission serial, in-stream copies between passes, capped by `rhi.staging_ring_mb` and reported (RHI-06, review).
- Low-latency fallback: `FallbackLatency`, the kernel's `FramePacingHook`, holds each frame before input sampling until at most one frame is on the GPU and that frame is about to finish, from `rhi.low_latency` (live), and reports GPU-done markers (RHI-07, done).
- Device loss: per-submit pass breadcrumbs, `Device::lost_info` and a `DeviceLost` crash report with the `rhi.gpu_crash` attachment, `RhiError::DeviceLost` instead of panics after a loss, and the client recreating the device and renderer (RHI-08, done).
- Conformance suite: 425 tests in `tests/cts/` (417 at RHI-09) on the public API only, the native backends' target; it fixed bad buffer copies losing the submit, timestamp resolves from unaligned slots, same-buffer copies, `Readback`-memory reads and `R16Uint` `to_u32` (RHI-09, done).
- A stale destroy of any destroyable handle kind logs one `InvalidHandle` in every build (RHI-24, done).
- Readback ring: every copy to the CPU takes a slice of pooled 256 KiB `MAP_READ` chunks, retired when complete, released and unmapped; `Readback` and `TimestampReadback` are futures; the pass timer's copy rides in its resolve submit; a loss fails pending reads with `DeviceLost` (RHI-22, review). Provisional on RHI-06; person check on a real GPU backend before done.
- Readback ranges are checked for overflow, and in-place reads guard their buffer against writes and second reads (RHI-27, review).
- Staging fills run before their copies are recorded, and staging sizes are checked (RHI-28, review).
- CTS readback waits are bounded (RHI-29, review).
- The pipeline cache's crash marker survives a lost device and clears on frame 1's fence (RHI-31, review).

**To do**
- **P4 (v2):** the upload scheduler (RHI-21), staging and readback telemetry with trim on pressure (RHI-23) and in-stream readback from encoders (RHI-26); native Vulkan, D3D12 and Metal; real split barriers and aliasing heaps; separate async compute and copy queues; bindless descriptor heap; mesh shaders; adapter memory reporting (always 0 through `wgpu`); GPU-written breadcrumbs and vendor crash dumps.
- **P5:** ray tracing pipelines and ray query; vendor low-latency providers (RHI-14, waiting on the SDK licence decision).
- **P6–P7 (v3):** console backends, work graphs, sampler feedback.

#### 16. Renderer: `euc_renderer` (L3)

Roadmap: P1 S 2D passes · P2 **v1** render graph · P3 ↑ · P4 v2 GPU scene, virtual texturing · P5 ↑ · P6 ↑ · P7 v3

**Done**
- `RenderGraph` with insertion points, ordering, culling, versioning, hazard reports, transient aliasing, split barriers, heap limit, history pairs.
- Main, shadow, capture and editor views with reverse-Z; camera-relative origin.
- `GpuScene` with change-only uploads; `MeshPool` with LODs and tangents.
- `RenderFeature` with declared resource uses and automatic ordering; deferred 3D path with a thin G-buffer; debug views; 2D camera and sprite batch.
- `Renderer::set_origin`: the GPU scene's origin can be owned by world partition's origin policy in place of the renderer's own 2,048 m rule (WPART-07, done).
- Compact static instances and origin moves (REND-10, done): `GpuScene::add_static_cell` and `spawn_static` keep a static instance as a 32-byte `StaticInstance` in its cell's `CellFrame` (4 µm steps in a 128 m cell) and a compute pass expands it into the columns shaders read; `rebase` rewrites one entry per cell, and the frames after an origin move equal those of a renderer that never moved. `origin_revision` and `last_rebase` for features; `r.scene.compact_static`.
- Static meshes from world partition (REND-31, review): `euc_world_render::WorldStatics` registers the `static_meshes` payload kind (`MSTM`, in `euc_world`), gives each active cell and data layer a static cell with its meshes spawned compact, and sets the renderer's origin to the partition's each tick. Nothing cooks the payload yet.
- Shaders read instances through accessors (REND-32, review): every shader reads a GPU scene instance through `SCENE_WGSL`'s accessor functions, not its per-instance bindings, ready for REND-34 to read compact records in place. Every material module's hash changed: cooked PSO payloads are cooked again.
- Compact static instances read in place (REND-34, review): a static instance holds 32 bytes on the GPU (192 before), a full one 176; the expansion pass is gone and the scene group binds seven storage buffers, not nine. Every material module's hash changed again: cooked PSO payloads are cooked again.
- The precision row and `bench_rebase` (REND-33, review): a 1 mm checker 100 km out matches the one at the origin within FLIP 0.0046 with the origin at the camera, and the FLIP curve against the camera's distance from the origin is pinned (0.061 at 2 km). Over 600 frames with three origin moves nothing on screen at 1440p jitters more than 0.014 px. An origin move costs 2.49 MB and 4.4 ms of CPU on the container for 4,096 cells and 16,384 full instances, nothing per compact instance. A person decides the FLIP row for the default 2 km rebase distance.
- Matrices are `euc_math::Mat4` (REND-01); `euc_renderer::math` keeps the reverse-Z projections, the view and instance matrices, `look_rotation` and the `Mat4Ext` GPU helpers.
- Extraction into an owned `RenderWorld`: only `extract` sees the ECS `World`; `prepare` and `build` read the render world (REND-03).
- Render scale: a view's render size and output size, asked of features through `RenderFeature::render_scale`; scene work runs at the render size, the output, canvas and UI at the output size (POST-03, done).
- Whole-frame GPU time: two timestamps around each frame's submission while a feature asks (`RenderFeature::wants_gpu_frame_time`) or `Renderer::set_frame_timing`, handed to features as `PrepareContext::gpu_frame` a few frames later without blocking (POST-05, review).
- `upload_cooked_texture`: cooked BC7, BC5 and RGBA16F mips go to the GPU as they are (APIPE-01).
- Parallel pass recording on kernel jobs, submitted in graph order; `r.graph.parallel_record` (REND-02).
- Skinned vertices carry a tangent that skins with the normal, through vertex and compute skinning, so skinned normal maps use the mesh frame; old data without tangents still loads (REND-05, done).
- The visibility-buffer contract: ids, cluster records, bins and tiles, fetch and barycentric WGSL with a CPU twin, the shared test scene (MAT-03, done).
- The `visbuffer` pipeline: id raster, GPU 8 × 8 tile binning, the default material's resolve (REND-06, done); a feature that creates `vis.ids` produces them and the renderer classifies them (GEOM-13, done).
- Two-sided default materials: bins 4 to 7 cull nothing, on deferred, GPU culling and default translucency (REND-16, done).
- Translucency: a sorted forward pass at `Translucency` (CPU cull and back-to-front sort per view, merged runs, two-sided back faces first, premultiplied blending), `MATERIAL_FLAG_TRANSLUCENT` keeping translucent instances out of the G-buffer and shadows, `TranslucentDraw` registration with default pipelines as the fallback, and `ForwardLight` (sun and sky) for forward passes. Glass draws before particles (REND-07, done).
- The translucency queue (REND-14, review): per view, features submit items (`TranslucentItem`: a `Before`, `Sorted` or `After` layer, a depth from `SortView`, a tie, a batch) with a setup that declares their reads and records spans; `renderer.translucency` orders them, merges adjacent same-batch items of one source and records them in one pass. Glass is its first source and draws bit-identically; particles are its second, one item per emitter, told their spans through `submit_ordered` (VFX-26, review). Late items are dropped and counted (`FrameReport::translucent_late`).
- The forward-lighting contract (per-view graph inputs at group 2): six `forward.*` names, `ForwardViewLight` and `ForwardLocalLight`, translucent bindings 2..=9 with fallbacks when nothing is published, and a CPU twin of the forward shade (LGT-14, done).
- Render interpolation of ticked transforms (REND-17, done): the blend is in `euc_physics::drawn_transform`, which every extractor reads; `TickAlpha` is the frame's factor and `FrameContext::tick_alpha` stays unbuilt.
- Snaps and motion vectors (REND-28, review): a snapped character is teleported in the GPU scene on the first frame that draws it, joints included, from `euc_physics::drawn_snaps`, so TAA and motion blur do not smear it.

**To do**
- **P2–P3 (v1):** `forward3d`; wireframe, cluster id, mip level debug views and the GPU timings overlay; the `render.*` agent surface and the studio map; glow as a `euc_post` feature.
- **P4 (v2):** async compute scheduling, compact static instances, scatter uploads, virtual texturing, aliasing heaps (with RHI v2).
- **P7 (v3):** GPU-generated passes, sampler-feedback VT.

#### 17. Geometry: `euc_geometry` (L3)

Roadmap: P1 — · P2 **v1** instancing, culling · P3 ↑ · P4 v2 virtualised geometry · P5 ↑ · P6 ↑ · P7 v3

**Done**
- `CullingFeature`: per-view GPU frustum and previous-frame HZB culling, discrete LOD by projected error, compacted indirect draws for static and skinned bins, HZB build, shadow-view culling.
- `CullStatsReader`; CPU mirrors of frustum, depth pyramid and LOD; `geo.error_threshold_px` live.
- `geo.freeze_culling` and the `lod` and `occlusion` values of `geo.debug_view` (`GeometryDebugFeature`), read by key (GEOM-01, done).
- Compute skinning: one `geo.skin` dispatch skins every registered skinned instance from the mesh pool into `geo.skinned`, linear or dual quaternion (`geo.skinning_method`, live), with pose-following bounds; matches the renderer's vertex skinning within 1e-4; `bench_crowd_skinning` (GEOM-04, done).
- Meshlet culling: `Meshlets` and `CullingFeature::with_meshlets` cull each static meshlet instance's meshlets per main view (frustum, normal cone, previous-frame HZB) and rasterise survivors into `vis.ids` with indirect draws and `vis.clusters` records; CPU twin `meshlet_test`, `MeshletReader` (GEOM-02, done).
- Two-pass instance occlusion (`geo.two_pass_occlusion`, live): what last frame's HZB hid is re-tested against this frame's depth and drawn into the G-buffer the same frame from late draw lists, at most once per instance; `CullStats::late` (GEOM-03, done).
- The visibility buffer under `visbuffer`: both instance-cull passes and the meshlet cull write each kept instance's records at its LOD into one record space, drawn into `vis.ids` once per instance at `MaterialClassify` and classified by the renderer; per-instance CPU work only when the slots change, `bench_geometry_cpu`; `VisReader` (GEOM-13, done).
- The cluster builder: `euc_geometry_build` turns a mesh into a `ClusterMesh` (`euc_geometry_format`, `MCLM` v1) of clusters at every level of detail by grouping, locked-boundary simplification and error propagation; any cut by the selection rule is watertight, seams and material sections included. Nothing draws or streams one yet (GEOM-06, done).
- The impostor baker: `euc_geometry_build::impostor` draws a mesh and its materials from a grid of directions with a CPU rasteriser into an `Impostor` (`euc_geometry_format::impostor`, `MIMP` v1: albedo, normal and surface atlases over a sphere or hemisphere of views), the same bytes on every machine; the asset pipeline's `impostor_cook` runs it as a cached cook step keyed on content hashes, with BC7 and BC5 atlases; `geo.build.imposter_views` and `geo.build.imposter_atlas_px` live. Nothing draws one yet (GEOM-05, done).
- Impostor rendering: `Impostors` and `ImpostorFeature` draw registered impostors' placements, in keyed groups with a screen-door fade, into each main view's G-buffer as camera-facing quads blending three frames with depth parallax; `geo.imposters` live (GEOM-16, review).
- Impostor shadows: shadow views draw each placement's depth with the same frames, parallax, coverage and fade, biased in shadow texels; `geo.imposter_shadows` live (GEOM-22, review).
- Impostor placements culled on the GPU: groups of 256 placements or more live in a pool written only when they change, culled per view (frustum, range, last frame's HZB) in a compute pass into one indirect draw per impostor, drawing the CPU path's image byte for byte; `gpu_stats` (GEOM-23, review).
- Impostors for placed instances: `InstanceCullData::imposter_distance` and `Impostors::set_geometry_impostor`; the instance cull hands an instance past its distance to the impostor path, which draws it from the slot's transform; shadow views switch at the main view's distance; persistent foliage uses it in place of CPU groups (GEOM-24, review).
- Mesh and impostor cross-fade: a band of `geo.imposter_fade_m` past the impostor distance where both draw, split pixel for pixel by one screen door through a fade share in the draw entry's spare bits (GEOM-25, review). Every material module's hash changed.
- The cross-fade in shadow views, whose fading meshes draw from two bins of their own with a fragment stage that leaves the impostor's texels while every other caster keeps the depth-only pipelines, and under `visbuffer`, whose records carry the share for the id raster to drop the impostor's pixels, the meshlet cull's included; no storage buffer added, no material module changed (GEOM-26, review).
- Lighting's shadow maps switch by the same rule: `Impostors::caster_switch` (which slots switch, from how far, the band) and `ImpostorCasterKit` (the depth-only impostor pipeline over GPU scene slots); the impostor shadow bias in a perspective view's texels (LGT-19, review).
- A lavapipe crash worked around: llvmpipe ran the instance cull's main-view branch with no lane active and read the view uniform through a null descriptor; the cull reads it before any lane returns, and the foliage block's shadow-view test runs (GEOM-27, review).
- Follow-ups (GEOM-17 to 20, review): the meshlet cull finds its work from one entry per instance and dispatches rows of workgroups, so it fits any count, with entries bounded by the binding; the visibility buffer's records are bounded by the binding and what is cut is counted (`VisFrame::dropped`); the meshlet cull applies the distance range and hands instances past LOD 0 to the instance cull, so the LOD bias applies; the impostor step reserves its estimated peak through the cook's memory gate.

**To do**
- **P2–P3 (v1 contents, not counted by the P2 row):** meshlets for skinned meshes and coarser LODs; skipping unseen skinned instances and cluster bounds refit; the other `geo.debug_view` values and the rest of the `geo.*` surface.
- **P4 (v2):** two-pass occlusion for meshlets and clusters, the cluster cook step and its rendered quality gate (GEOM-14), streamed pages, software raster, mesh shading, instancing at volume (GEOM-15).
- **P6–P7 (v3):** work-graph traversal, micro-geometry.

#### 18. Materials and shaders: `euc_materials` (L3)

Roadmap: P1 S sprite shaders · P2 **v1** material graph · P3 ↑ PSO precompile · P4 ↑ terrain domain · P5 v2 layered BSDF · P6 ↑ · P7 v3

**Done**
- Material graph compiled to WGSL (PBR node library), errors by node and pin, source-mapped WGSL errors.
- `Material` and `MaterialInstance` from RON; per-instance parameter blocks; standard PBR material from glTF data.
- G-buffer drawing of opaque and masked instances, static and skinned; tangent and screen-derivative normal frames.
- Cut-out shadows from masked materials in lighting's shadow maps (MAT-01, done).
- Permutation budgets; PSO cache; cooked PSO manifest and `.mpso` blobs; GPU-less `PsoCook`; `euc-materials pso-payload`; first-launch warm-up.
- Hot reload keeping the last good pipeline; fallback material while compiling; `r.mat.debug_bins`.
- A device-free `MaterialLibrary` and the `mat_*` agent tools: list, read, set parameters, create instances, compile with errors by node and pin, permutation report (MAT-05, done).
- The `mat_*` agent surface lives here behind the `tools` feature; `euc_engine_mcp` registers it (MAT-14, done).
- Lit particle stages and the flipbook material: a stage's `lit_entry` and the lit group 2, a lit fallback, `frame_size`, `standard.particle_flipbook` (VFX-07, done).
- Material occlusion in the G-buffer's albedo alpha, from glTF occlusion maps on UV set 0 or 1; meshes carry a second UV set; lighting multiplies it with GTAO (MAT-02, done).
- Run-time removal of materials and instances, and per-entity tint and emissive overrides in the GPU scene (MAT-04, done).
- Visibility-buffer resolve: each Surface material compiles a resolve variant from the same graph walk, with analytic derivatives (MAT-03, done).
- Decal domain (deferred box decals writing selected G-buffer channels) and particle domain (caller vertex stages, lit or unlit, soft) (MAT-07, done).
- Terrain domain: a Terrain material shades one layer of the ground; the terrain feature's stage blends a point's layers by weight, contrast and height into the G-buffer; `standard.terrain`, layer map nodes, a fallback while compiling, its own permutation budget (MAT-10, done).
- Translucent domain: forward pipelines in four draw bins, back faces first for two-sided materials, lighting and blend options in the header rather than permutations, registered with the renderer's translucency pass, counted in the Surface budget (REND-07, done).
- A failed decal upload retries every unwritten slot; the dirty list is one bit per slot (MAT-19, review).
- Masked shadow casters grouped by material in one pass per frame, not a search per caster per group (MAT-21, review).

**To do**
- **P2–P3 (v1):** the session `mat.*` commands (pipelines, prewarm, uber frames); masked materials in the visibility buffer.
- **P3:** PSO precompile hardened for the P3 mission.
- **P4:** volume, post and UI domains (MAT-16 to MAT-18); bindless parameters; Slang codegen and `ShaderCompiler` with SPIR-V, DXIL and MetalLib (with RHI v2).
- **P5 (v2):** layered BSDF, character shading models; a terrain material for each layer.
- **P7 (v3):** hit-lighting permutations.

#### 19. Character rendering: `euc_char_render` (L3)

Roadmap: P1 — · P2 S player character · P3 **v1** the mission's cast · P4 ↑ · P5 v2 skin, hair, crowds · P6 ↑ 150-participant LOD · P7 v3

**Done**
- G-buffer and shadow draws with the standard material from geometry's compute skinning (linear or dual quaternion, with motion vectors); character rendering has no skinning pass of its own (GEOM-04, done).
- Pose-following bounding spheres, per-view frustum checks, draw counts.
- `Characters` handle taking animation palettes directly; screen-door fade; CPU skinning oracle.
- ECS characters (`SkinnedCharacter`, `CharacterPose`) through the render world, drawn like the handle's; `r.char.debug_view` (CHAR-01).
- Blendshapes: morph targets per mesh and weights per character (`Characters::set_mesh_morphs`, `set_morph_weights`, `CharacterMorphWeights`), applied in geometry's skinning pass before the joints, free for meshes without them (CHAR-04, done).
- Eye and teeth shading models (2 and 3): the iris with parallax through the cornea made in the character draw, refracted light on the iris and a wet highlight in lighting, and wrapped translucent teeth (CHAR-03, done); one tear-film Fresnel for the highlight and the iris, and a parallax test against the refracted ray (CHAR-15, done).
- Review follow-ups for pre-integrated skin: skin table layers made off the render thread and rewritten only when their family changes, the family conflict report, a fixed profile palette, lighting keeping its last good resolve when a model's WGSL fails, and registered shading models reaching validation, the `mat_*` tools and the PSO cook (CHAR-14, done).
- Skin table jobs run one at a time a family, and NaN paths are refused (CHAR-17, review).
- Normal maps in the character draw through the skinned tangent frame, with a CPU twin and a lit normal-mapped golden (CHAR-16, review).

**To do**
- **P3 (v1):** sparse blendshape deltas shared per mesh; `CharacterLodChain`; occlusion culling and LOD of characters; skipping skinning no view sees; dual-quaternion skinning chosen per mesh; the remaining `r.char.*` settings and the `char.*` surface.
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
- Slope-scaled raster bias on shadow casters; `light_list`, `light_get_settings` and `light_pass_timings` agent tools (LGT-01, done).
- A city-block benchmark scene and `bench_city_day`, which records total lighting GPU time for the perf gate on a real GPU and records nothing on a software rasteriser or without timestamps (LGT-02, review).
- The `light_*` agent surface lives here behind the `tools` feature and reaches sessions through the agent surface's session access; `euc_engine_mcp` registers it (LGT-13, done).
- A path-traced reference behind the `reference` feature: a CPU BVH, a compute tracer and its CPU oracle with emissive surfaces, sky and sun, passing the white and closed furnace tests and converging as samples grow (LGT-03, done).
- Contact shadows for the sun and shadow-mapped lamps, traced in the resolve; screen-space reflections with a denoiser and a fallback to the probes or the sky; both toggled by settings and fixed with capped steps in competitive modes. The reference gains GGX materials and point lights, and goldens compare both effects with it by FLIP (LGT-04, done).
- Rectangle and disc area lights shaded by LTC with a table fitted to the engine's own BRDF, and emissive-mesh lights: an instance's glowing triangles become area lights posed by the GPU scene, which GI and probe bakes do not count twice. Both toggle by settings; the reference gains area lights, and goldens compare them with it by FLIP (LGT-05, done).
- A disc light gives 0 in its own plane and tracks an f64 twin to about 1e-6 near it, by a stable root solver on the GPU and CPU (LGT-18, done).
- The forward light for translucent passes: the directional lights and sky published to the renderer's `ForwardLight` every frame, and translucent instances cast no shadows (REND-07, done).
- Forward lighting for translucent surfaces (local lights, sun cascades, probes): lighting fills the renderer's forward-lighting contract per view, and a translucent pane at full opacity matches the opaque resolve (LGT-14, done).

- A lighting volume for forward passes: per view, L1 of the light in each cell of the subdivided light grid and the sun's visibility, published as `forward.lighting_volume` and read by `fwd_volume_irradiance` at group 2 bindings 13..=15; culled in a view nothing reads it in (LGT-16, review).
- Impostors in the shadow maps: past their impostor distance from the view's camera, casters cast their impostor in the cascades and the spot and point maps, cross-fading over `geo.imposter_fade_m` (masked casters switch hard), by geometry's `CasterSwitch` and drawn with its impostor pipeline; unchanged maps without impostors (LGT-19, review).
- A sun occlusion map: `LightingHandle::set_sun_occlusion` takes a top-down map of the share of the first directional light that gets through occluders the cascades do not hold, and the resolve multiplies that light by it; the environment's cloud shadows reach surfaces this way (ENV-06, review).
- The sky as L2 SH and a prefiltered sky cubemap: `LightingHandle::set_sky_sh` replaces the two hemispheres wherever the sky is read, and `set_sky_cubemap` is the sky in reflections (at the surface's roughness) where no probe covers; the environment's sky capture sets both (ENV-14, review).

**To do**
- **P2–P4 (v1 window):** half-resolution GTAO and SVGF; spot lights and ground-truth images in the path-traced reference; probe relighting and placement tools; `euc_lighting_bake` split; the rest of the `light.*` agent surface and editor panels; the other budget benchmarks, and samples from the reference GPU (needs a person with it).
- **P4:** virtual shadow maps with caching, SDF-traced real-time GI (surface and radiance caches), baked lightmaps (`r.shadow.method baked`); shadowed directional lights past the first.
- **P5 (v2):** hardware RT GI, shadows and reflections; ReSTIR DI; night-city light aggregation; tube and IES lights; shadowed emissive meshes.
- **P7 (v3):** path-traced tier with ReSTIR GI, ML denoiser.

#### 21. Environment rendering: `euc_env_render`, `euc_env_water`, `euc_env_render_cook` (L3)

Roadmap: P1 — · P2 S sky · P3 ↑ · P4 **v1** atmosphere, clouds, dust · P5 v2 water, rain · P6 ↑ · P7 v3

**Done**
- GPU analytic sky and height fog in one pass after lighting, following lighting's sun and feeding its sky ambient; sky brightness modes; CPU references matched by GPU tests.
- Wind from the weather field; `WindVolume` on the CPU and `WindTexture` on the GPU.
- `r.env.fog_far_m` and `r.env.competitive_max_extinction` live; the fog views of `r.env.debug_view`.
- Volumetric fog and dust, opt-in with `EnvironmentHandle::set_fog_media`: a froxel volume per view (16-pixel tiles, `r.env.fog_slices` slices on the square of the depth to `r.env.fog_far_m`) of a height layer, the weather's fog or a sandstorm's dust drifting on the wind (`FogMedia::from_weather`) and `FogVolume` boxes and spheres; lit by the forward-lighting contract (the sun through lighting's cascades, the local lights in its froxel lists, the probes or the sky), integrated front to back and laid over the scene and the sky. Weather fog no longer thickens the atmosphere's haze. A CPU twin for every pass; the sealed-room leak test passes (ENV-05, review). Temporal fog: jittered froxel samples blended at 90% with last frame's reprojected volume, rejected out of the grid, on a camera cut or on a sharp change (`r.env.fog_temporal`, ENV-17, review).
- The physically based atmosphere, opt-in with `EnvironmentHandle::set_atmosphere`: Hillaire's transmittance, multi-scattering and sky-view LUTs and a 32³ aerial-perspective volume from four compute passes, the sun disc (limb darkened, reddened by the air), the moon disc with its phase, the lit ground, and a star field turned by the pole and sidereal angle; `SkyInputs::from_weather` reads `CelestialState` and `WeatherState` (refraction, haze, cloud cover, snow), and `ground_light` gives lighting the matching sun or moon. A CPU reference for every pass; goldens at twelve sun elevations and one night. `r.env.sky_view_steps`, `r.env.aerial_perspective` and `r.env.aerial_far_km` live; the `atmosphere_luts` debug view (ENV-03, done).

- Clouds and cloud shadows, opt-in with `EnvironmentHandle::set_clouds`: a cumulus or stratus layer and a cirrus layer over the atmosphere, covered by the world's weather grid (or a game's map) and drifting on the world's wind, raymarched at a fraction of the view with the atmosphere's light and the sky's, upsampled with depth-aware weights behind the air; a cloud shadow map marched along the light that lighting's resolve (as a `SunOcclusion`) and the volumetric fog's sun read; stars dimmed by the clouds drawn. A CPU twin for every pass; `r.env.cloud_steps`, `r.env.cloud_light_steps`, `r.env.cloud_res_div` and `r.env.cloud_shadow_res` live (ENV-06, review). Temporal clouds: one texel of each 4 × 4 block marched a frame and the rest reprojected from a history pair through the camera's motion and the wind, rejected outside last frame's image, on a cut or where the surface behind moved; the clouds drift downwind (`r.env.cloud_temporal`, ENV-16, review). Clouds in the sky light: with sky capture on, a 256 × 128 table of the cloudy sky marched from the main view a sixteenth a frame while anything moves, read by the sky capture and the cubemap, so an overcast lights and reflects grey; the clouds keep the clear sky for their own ambient (ENV-22, review). The flat cloud layer: `r.env.cloud_mode = flat` marches no view's clouds and lays the cached layer over sky pixels, refreshed a sixty-fourth a frame, with the shadow map held and refreshed in place (ENV-23, review). Cloud goldens (morning, noon, evening, overcast, a front, a moonlit night) and the `cloud_density` debug view (ENV-25, review). The cooked cloud noise: the new tool-side crate `euc_env_render_cook` makes the shape, detail and coverage noise as a `CloudNoiseSet` (`MCNS` format) in one cached cook step, the same bytes on any worker count; `EnvironmentHandle::set_cloud_noise` uploads it in place of the GPU bake, which stays the fallback, and the GPU then samples the twin's texels (ENV-21, review).

- The sky cubemap and the sky's SH for lighting: with sky capture on, `env.sky_cubemap` draws the captured sky (no discs) into a 128² cube a face a frame while it changes, every mip prefiltered for GGX roughness, and lighting takes the cube for reflections and the SH for ambient (ENV-14, review).

- Fog volumes whose medium is a Volume-domain material: the fog's inject stage (a materials `VolumeStage`) adds each material volume's medium over the froxels it can cover, and the light pass lights the sum once (ENV-15, review).
- Fog on translucent surfaces and particles: the integrated volume is published under the renderer's forward-fog names, and glass, Translucent and Particle materials take the fog between the eye and their own depth through `fwd_fog_apply`, the lookup the opaque composite uses too (ENV-19, review). Every translucent and particle material module's hash changes.
- Smoke in the fog (ENV-18, review): with `r.env.fog_smoke` each view publishes the renderer's media target on its froxel grid, cleared at `PreDepth`; VFX's `FogMedium` emitters add their particles at `MaterialResolve`, and `env.fog_light` lights the smoke with the fog. Off, the fog is ENV-17's to the bit.

- Water surface queries: `euc_env_water` (shared, so a dedicated server links it) holds lakes, pools, rivers (also from terrain's river splines) and the ocean as Gerstner waves drawn from a Pierson-Moskowitz or JONSWAP spectrum under the weather's prevailing wind; `WaterWorld` answers `WaterQuery` (surface height, normal, flow and depth at a point, a batch, a fast reject) bit for bit across runs, worker counts and strict mode, over terrain as the bed (`WaterOverBed`), with `Underwater` for listeners. (ENV-02, review). The ocean is summed in `f32` lanes after an `f64` phase anchor, one point across the waves or a block of 16 across the points with the same bits, within a stated bound of ENV-02's `f64` sum: about 280 ns a sample and 12 µs a 64-point batch on the 2.1 GHz container, down from 0.94 µs and 40 µs, still over the 150 ns and 4 µs hard limits there; the reference runner is a Person check (ENV-20, review).

**To do**
- **P4 (v1):** light pollution, a real star catalogue import, `env_wind()` in shaders, the rest of the `r.env.*` settings.
- **P5 (v2):** drawing water and the CPU wave grid that brings `WaterQuery` to its budget (ENV-07, ENV-08), flying through clouds (ENV-24), rain, wetness and puddles, weather surface effects.
- **P7 (v3):** spectral sky, storm-scale clouds.

#### 22. Post and upscaling: `euc_post` (L3)

Roadmap: P1 S simple glow · P2 **v1** TAA, tonemap · P3 ↑ competitive mode · P4 v2 upscalers, dynamic resolution · P5 ↑ · P6 ↑ · P7 v3

**Done**
- Halton jitter contract; TAA with closest-depth reprojection, Catmull-Rom history, YCoCg variance clipping, disocclusion.
- Histogram auto exposure (metering modes, adaptation), manual and physical camera.
- Bloom chain; baked colour-grading LUT with AgX, ACES fitted and PBR Neutral, `.cube` LUTs; CPU references for each.
- Sharpening before the grade, one LUT read a pixel; `post_get_stack`, `post_pass_timings` and `post_capture` in the engine MCP server (POST-01, done).
- The `post_*` agent surface lives here behind the `tools` feature; `euc_engine_mcp` registers it (POST-13, done).
- An accessibility review packet with the flash limiter's and colour-vision filters' numbers, test clips and questions, for a person's review (POST-02, review).
- TAAU from `r.post.scale` (33% to 100%) to the output, with jitter phases that grow as the scale drops, a thin-feature lock, a bilinear fallback without TAA, and a 67% floor in the competitive profile (POST-03, done).
- Depth of field from a thin lens (half-resolution ring gather, three qualities), motion blur along the motion vectors (tile and neighbour maxima, a shutter angle, camera and object shares), and the lens effects (chromatic aberration, vignette, flare ghosts, lens dirt, film grain); all off by default, and the competitive and reduced-motion profiles turn off what they forbid (POST-07, review).
- HDR output: scRGB on a float target and HDR10 (Rec. 2020, PQ) on a 10-bit one, the SDR picture at paper white with its highlights expanded to the peak; the grading LUT baked by one GPU compute pass when the grade changes; authored LUTs in log space before the tonemapper; contrast and saturation in a Rec. 2020 working space with a hue-holding fit back to Rec. 709 (POST-08, review).
- Post volumes (spheres and boxes with a priority and a blend distance) and per-camera overrides, blended into each view's own stack with its own parameters and grading LUT; the profile's rules apply last (POST-09, review).
- Dynamic resolution: a controller that judges each GPU time against the scale its frame was drawn at, drops at once and rises gently in 1/32 steps with hysteresis, takes heavy-frame hints and camera cuts, and is deterministic; the renderer stamps each frame's start and end for it (`RenderFeature::wants_gpu_frame_time`); `r.post.drs_*` live (POST-05, review).
- The `Upscaler` trait: one set of inputs for every upscaler, post's TAAU built in as `taau`, plugins selected by `r.post.upscaler` with a fallback to TAAU, the scale kept in the active upscaler's range and sharpening handed to an upscaler that sharpens; FSR 1 (EASU and RCAS) ported from AMD's MIT source as the first plugin, after post's TAA at the render size (POST-06, review).

**To do**
- **P2–P3 (v1):** TAA thin features and disocclusion at native resolution (POST-14); accessibility filters and the flash limiter.
- **P3:** competitive profile rules; DRS and latency overlays.
- Dynamic resolution without reallocation: render-size targets allocated at the largest scale DRS may pick and drawn in a rectangle of them, fog, cluster and cloud grids over the allocation, and every render-size history (lighting, the HZB, fog, clouds, TAA before a spatial upscaler) read through last frame's rectangle; a sweep through every step allocates nothing (POST-18, review).
- **P4 (v2):** a wide-gamut display transform, the UI on an HDR10 target.
- **P5:** in-house ML upscaler, temporal FSR (POST-19) and vendor upscaler plugins after a licence decision (POST-20).
- **P7 (v3):** frame interpolation, perceptual DRS.

#### 23. VFX: `euc_vfx`, `euc_vfx_graph` (L3)

Roadmap: P1 S 2D particles · P2 **v1** · P3 ↑ impacts, tracers · P4 ↑ dust, spray · P5 v2 explosions, fire · P6 ↑ · P7 v3

**Done**
- Versioned `.mvfx` effects checked on compile; fixed 60 Hz GPU simulation with depth collision; bitonic-sorted soft sprites in the HDR scene.
- Seeded, frame-rate-independent spawns; paged particle heap sized from device limits; per-category budgets with significance culling; CPU 2D particles.
- `vfx.debug_view` (overdraw, emitter bounds, budget panel) and the `vfx_*` agent tools: list effects, spawn and stop in a session, budgets, debug-view captures (VFX-02, done).
- Sprites interpolated toward the next step; effects outside every view are not drawn and sleep after a one-second grace time (VFX-01, done).
- `euc_vfx_graph` (shared, GPU-free): `.mvfx` version 2 graphs of emitters with Spawn, Init, Update and Render stages, the version 1 modules as typed nodes in a registry, and user parameters; version 1 files convert, graphs round-trip through RON and lower deterministically to the shared kernel's module lists (VFX-03, done).
- The `vfx_*` agent surface lives here behind the `tools` feature and reaches sessions through the agent surface's session access; `euc_engine_mcp` registers it (VFX-16, done).
- Effects follow entities' `WorldTransform` (bones as socket-follower entities): `SpawnVfx` ECS events drained in every schedule run, the `Emitter` component, owner and target despawn stops, pooled instance slots, and GPU readbacks that never hold the handle's lock (VFX-05, done).
- Sprites through the particle material domain with per-view draw runs, per-vertex lit particles, flipbooks with frame blending (VFX-07, done).
- The graph compiler: modules emit WGSL through `emit_gpu`, fused per effect into one kernel with inputs as constants; the runtime dispatches each effect on its own kernel and matches the shared kernel on lavapipe (VFX-04, done).
- `DecalPool`: impact marks from a `DecalSet` placed by point, normal and seed into materials' decal table, at most `vfx.decal_pool`; the oldest fade when the pool is nearly full and go at once when it is full (VFX-08, done).
- `Ribbon`, `Beam` and `Mesh` render modules: trails joining each emitter instance's particles oldest to newest, tracers stretched along velocity, and convex box or prism solids that collapse their back faces; each a particle stage with a lit entry and the sprite's four storage buffers, registered when an effect that uses it loads (VFX-06, done).
- `ImpactTable`: a RON table of (impact kind, surface) cues (effect, decal set, sound, energy curve) with kind and surface fallbacks, cooked against the physics materials' surfaces and the kinds gameplay sends and refused on any gap, falling back on the kind before the surface; `ImpactPlugin` drains `ImpactEvent`s in the hit's frame, spawning the effect along the normal and a scaled decal and sending the sound cue on as `ImpactSound`. Only neutral example entries ship (VFX-09, done).
- Spawn parameters: user parameters set per `SpawnVfx`, per `Emitter` and on running effects, read by the fused kernel from a per-instance user block; the impact energy scale reaches effects as `energy_scale` (VFX-18, done).
- Occluding smoke: `VfxImportance::Occluding` effects carry their gameplay `SightVolume` (`Occluder`), ignore tier, LOD, sleep, culling and category budgets, and paint a target of their own; a composite writes exactly `vfx.competitive_smoke_floor` × (1 − exp(−τ)) over the scene along every sight line, which `vfx.competitive_smoke_floor` (now live) scales (VFX-11, done).
- `euc_vfx_canvas`: CPU particles for the 2D canvas, outside the 3D stack. Kinds as serde and reflect data, bursts and steady emitters in metres, seeded per spawn so a dropped spawn never shifts another, stepped on the game's tick and pushed as pixel-snapped quads at a pixels-per-metre scale with the canvas blends (VFX-19, done).
- Weather particles: the `Wind` module (particles pulled toward the frame's wind, one velocity or the environment's wind volume) and the `WrapVolume` module (a box that travels with the effect), a spawn scale on running effects, and `WeatherVfx`, which runs rain, snow and dust effects around the camera from a `WeatherDrive`; three neutral example effects (VFX-12, done).
- Impact tables over 65,534 entries are refused; a zero-scale hit leaves no mark (VFX-24, review).
- Occluders are validated with GAME-47's rule, occluding paint is capped, the composite loop is bounded at 64, and dropped views free their smoke buffers (VFX-22, review).
- Particles in the renderer's translucency queue: one item per visible emitter, sorted with glass; each of VFX's spans is one run, the smoke composite and debug overlay are `After` items (VFX-26, review).
- Lit particle materials may read lighting's volume (`Volume`, `VolumeIsotropic`): four reads a vertex whatever the lights, local shadows, probes and the sky's SH; the volume pass runs only while a volume run is live (VFX-27, review).
- `CollideScene`: particles collide with a 64 m height field about the camera, cast from physics' `SceneQuery` within `vfx.cpu_collision_queries` rays a frame, on screen and off it (VFX-20, review).

**To do**
- **P2–P4 (v1):** links between module outputs and per-effect attribute layouts in the graph compiler; local-space emitters; volume renderers and meshes from the geometry module; the `Decal` component, mesh decals and persistent marks; VFX lights; HZB culling; LOD changes for running effects; a page-use view and the rest of the `vfx.*` surface.
- **P3:** CPU simulation target and determinism, off-screen collision through physics, low-res translucency, OIT.
- **P4:** weather occlusion and splashes, spray, collision against lighting's global distance field once it exists (VFX-20 built the CPU scene's half).
- **P5 (v2):** explosions, fire, sparse-grid smoke, VDB volumes.
- **P7 (v3):** work-graph spawning.

### Simulation

#### 24. Physics: `euc_physics` (L2), `euc_physics_format` and `euc_physics_cook` (L0)

Roadmap: P1 S planar collisions · P2 **v1** · P3 ↑ rewind, batched queries, determinism · P4 v2 large world, CCD · P5 ↑ cloth, ragdolls · P6 ↑ · P7 v3

**Done**
- rapier3d 0.36 with enhanced determinism, fixed tick with substeps; dynamic, kinematic and static bodies; spheres to heightfields; sensors; material table; 64 layers.
- Breakable fixed, revolute, prismatic, spherical and distance joints; ordered `CollisionEvent`s.
- `SceneQuery` snapshot: raycasts, batched raycasts on jobs, sweeps, overlaps, closest point; `move_and_slide`; `body_move` for riding platforms.
- ECS sync plugin; `f64` world origin; bit-exact snapshot restore; replay hashes match across 0, 1, 2 and 4 workers.
- `physics.max_active_bodies` enforced; collider, contact and query-ray debug draw; `physics_stats`, `physics_raycast`, `physics_snapshot`, `physics_spawn_test_body` agent tools; `physics.backend` defaults to `rapier` (PHYS-01, done).
- The `physics_*` agent surface lives here behind the `tools` feature and reaches sessions through the agent surface's session access; `euc_engine_mcp` registers it (PHYS-15, done).
- Batched projectile sweeps through the query snapshot with no tunnelling, results in input order, Morton-ordered inside (PHYS-03, done).
- Per-triangle materials on triangle meshes, reported by ray, sweep and triangle queries (PHYS-02, done).
- Ragdolls: capsule-per-bone bodies with limited ball joints (`JointKind::SphericalLimited`), spawned from a pose with its velocities; animation's `RagdollRig` builds them from a skeleton profile and reads them back into a pose; a pile of 20 settles in 5.6 s (PHYS-05, done).
- Collider cooking crates (PHYS-04, done): `euc_physics_format` (L0) owns the `.mphys` format and `euc_physics_cook` (L0) cooks hulls, V-HACD decompositions with a merge to the hull budget and a vertex limit, triangle meshes and height fields, with budgets.
- Body-state snapshots with filters and the versioned binary `MPSN` format, hostile bytes refused without panics; a filtered restore leaves other bodies alone, bit-exact for kinematic bodies and bodies out of contact, and over the rollback budget on a cloud VM (PHYS-07, done).
- Snapshot and restore into reused buffers: `snapshot_filtered_into`, `to_bytes_into`, `read_bytes`, `bodies_into`; states taken by walking the body arena, bytes read in one pass, `MPSN` unchanged; a 2,000-body rollback (take one tick, restore another) in about 0.14 ms on a cloud VM, over the 0.1 ms row and under the 0.2 ms hard limit (PHYS-17, done).
- Loading cooked colliders (PHYS-16, done): `ShapeRef::Cooked(CookedShapeRef)` loads hulls without recomputing them, compounds, triangle meshes with cooked materials and height fields with holes; one backend shape per content hash in a world.
- Statics in the rewind window (PHYS-20, review): every static removed or teleported is kept as cover at its old pose, hit-relevant or not, and a static attached or teleported inside the window is left out of views before it came, so a rewound view sees the statics that stood at its time.
- Tick interpolation of the drawn pose (REND-17, done): `PreviousTransform` (sparse, in no state hash) and `TickAlpha`; root moving bodies tracked by default; `drawn_transform` blends below alpha 1 and is unchanged at 1; `shift` and `snap` for moves outside a tick; `TickInterpolationPlugin` for windowed clients, installed by nothing until GAME-29. `PreviousTransform::snaps` and `drawn_snaps` count snaps for drawers with motion history (REND-28, review).
- the ragdoll drive angle uses `det::atan2` (PHYS-40, review).
- the collider cook refuses `max_hull_vertices` below 8 (PHYS-38, review).

**To do**
- **P3:** rewind buffers and `step_subset`; allocation-free queries and Morton-ordered batch rays; island and BVH debug draw; the rest of the agent surface.
- **P4 (v2):** region islands and seams; moving a live world's origin; cooked BVHs and height-field quadtrees; D6 joints; swept CCD; vehicle hooks; the in-house backend (`physics.backend = engine` is not implemented; rapier is always used).
- **P5:** XPBD cloth, ragdoll drive targets and blending out, destruction hooks.
- **P7 (v3):** articulations, GPU cloth and debris, cross-shard handoff.

#### 25. Vehicles: `euc_vehicles` (L3)

Roadmap: P1–P3 — · P4 **v1** car, motorbike, mount · P5 ↑ launch list, boats · P6 v2 networked in a session · P7 v3 aircraft

**Done:** the API skeleton (VEH-01, done): the `VehicleDesc` schema and its parts, loading from RON and from the cooked `euc_reflect` binary, validation that refuses a description that could not be simulated and names the field, the schema export checked in as `schema/vehicles.schema.json`, four neutral example descriptions, and the `VehicleInput` component, `Fidelity`, the `TyreModel` trait and `VehicleError`. Nothing simulates yet and the crate has no physics dependency.

**To do**
- **P4 (v1):** car, motorbike, gravity cart, road traffic, a ridden mount; brush tyres, drivetrain, assists, aero, damage, LOD, net state (8-client soak), AI riders, tuning panel; 150 active vehicles.
- **P5:** the launch vehicle list, boats, law-response pursuit inputs, 400 active vehicles.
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
- Root-motion yaw turns the pawn; foot probes go out as one batch per tick; `reset_on_enter` restarts nested machines.
- `AnimGraphInstance::state_view` is reflected graph state; `euc.animation.evaluate`, `foot_probes` and `ik` profiler zones; skeleton and foot IK goal debug lines; `anim_*` tools to spawn a fixture character, set parameters, read state, dump a pose and get debug lines (ANIM-02, done).
- LOD update rates: far characters evaluate every 2nd or 4th tick by distance to the viewer or a pin and blend between turns; no viewer (a server) means full rate; `PhaseOnly` crowd phases (ANIM-07, done).
- Sockets and the humanoid retarget map from a `SkeletonRig` (RON); socket model and world transforms; `Retarget` by slot with a hip-height proportion scale; `AnimClip::retarget` bakes a clip for another biped at cook time (ANIM-05, done).
- Montages on slot nodes: one-shot clips over the graph with blend in and out, sections that chain, loop and jump, notifies once per crossing, `ActionFinished` at the end, root motion by weight, restorable `MontageState` (ANIM-03, done).
- The `anim_*` agent surface lives here behind the `tools` feature and reaches sessions through the agent surface's session access; `euc_engine_mcp` registers it (ANIM-15, done).
- `AnimNetState`: `bind_net` refuses graphs the net state cannot carry; networked instances stay on the wire's grid, so `restore` is exact; a restore crossfades from the instance as it was; `evaluate_replay` fires no notifies; `follow` drives a remote from its drawn state with local crossfades; the graph hash is over canonical RON; `NetAnimPlugin` replicates it as `NetAnim` dated by the entity's state tick, corrects the owner's prediction and drives remote characters, and networked pawns have no root motion (ANIM-08, done).
- Morph-target weight channels of imported clips are kept per mesh node and sampled with `AnimClip::sample_morph_weights`, for blendshapes (CHAR-04, done); cooked clips do not carry them yet.

**To do**
- **P2–P4 (v1):** clip and graph cook processors and graph hot reload; ACL variable bit rate, `.mclip`, notifies in the cooked clip.
- **P3:** aim offsets, look-at and hand IK, the `anim_play_montage` tool.
- **P4:** driving, mount, dismount and rider lean; IK retargeting for proportions more than 15% apart; warp targets.
- **P5 (v2):** motion matching, crowd phase-only LOD, physical animation, FABRIK and full-body IK, facial weights and lipsync.
- **P7 (v3):** learned projection, 2,000 phase-only pedestrians.

### Audio

#### 28. Audio engine: `euc_audio`, `euc_audio_chip` (L2), `euc_audio_codec` (L0), `euc_audio_world` (L3)

Roadmap: P1 **v1** · P2 ↑ 3D · P3 ↑ gunshot readability · P4 ↑ vehicles, propagation · P5 v2 acoustics, adaptive music · P6 ↑ voice playback · P7 v3

**Done**
- Sound events from RON banks with random, sequence, layer and switch containers, variations, limits, cooldowns, captions.
- 3D: attenuation curves, air absorption, cones, Doppler, stereo, 5.1, 7.1.4 and headphone panning.
- Voice management with stealing and virtual voices; parameters driving events and buses; `post_at_tick`.
- Allocation-free mixer on a cpal device thread or headless; mono, night mode, focus mute, bus volumes.
- WAV capture of the mix off the real-time thread; `audio_*` agent tools over a headless engine (AUD-04, done).
- The `audio_*` agent surface lives here behind the `tools` feature; `euc_engine_mcp` registers it (AUD-11, done).
- IMA ADPCM decoded in the mixer, and streamed media through a `StreamDecoder` seam: per-voice rings refilled on kernel jobs, at least 200 ms ahead in a ten-minute soak with stalls (AUD-01, done).
- Opus media (codec 2) in the new L0 crate `euc_audio_codec` with `EAM1`, PCM16 and ADPCM (moved, same bytes): libopus 1.6.1 scalar, 20 ms packets with a seek index and a prepared loop entry, hostile media refused before libopus; streamed Opus is bit-identical to resident through three loops; `bench_stream_decode_opus` 0.081 ms per 20 ms stereo (APIPE-08, done).
- The chip synth and song sequencer in their own crate, `euc_audio_chip`, loading songs as mixer media (AUD-03, done).
- `euc_audio_world`: the listener and emitters follow their ECS entities, and occlusion rays go through physics' `SceneQuery` with an audio-owned surface transmission table, batched on kernel jobs outside the mixer; tested on a fake world and the door fixture (AUD-05, done).
- The cue bar in the slice: a headless bot names 8/8 enemy shot sectors on headphones under its own fire, its own weapon ducks enemy cues by 3 dB in the competitive mix, and threat cues keep their HRTF whatever the voice budget (AUD-06, done).
- Whole decodes are capped at about two minutes of 48 kHz stereo (largest allocation under 64 MiB), and Opus output grows as it decodes (AUD-17, review).
- Media rates are 8 to 192 kHz, and stream rings count against the audio memory budget (AUD-15, review).

**To do**
- **P2 debt (v1.x):** streaming from disk; an Opus fuzz target; libopus allocation accounting; bank import through the asset pipeline; `snd.debug_view`; raised device-thread priority; Miri or loom on the lock-free queue.
- **P3 (cue bar):** HRTF for 64 voices, direct-path occlusion, distance bands, duck cap, 30 ms marker.
- **P4:** vehicle loops from telemetry, early portal propagation.
- **P5 (v2):** music system, reverb zones, baked probes, Ambisonic beds, per-locale dialogue banks, native `AudioDevice`, `euc_audio_types`.
- **P6:** voice playback and microphone capture.
- **P7 (v3):** higher-order propagation.

### Game AI

#### 29. Navigation: `euc_nav`, `euc_nav_build`, `euc_nav_world` (L3)

Roadmap: P1 — · P2 S · P3 **v1** bots · P4 ↑ lane graph · P5 v2 crowds, dynamic tiles · P6 ↑ · P7 v3

**Done**
- `bake_tile` from 3D triangles (heightfield, slope, step, clearance, erosion, convex polygons, portals).
- `.mnav` save and load; `NavMesh` nearest polygon, A* with a 3D funnel, random points, reachability, area lookup.
- Bakes from any `NavGeometrySource`, with `PhysicsSource` over physics colliders (NAV-02, done).
- `HeightGrid`: a geometry source over a grid of heights with an area per quad, which terrain's nav export fills (TERR-11, done).
- Streamed tiles: `euc_nav_world`'s `"nav"` cell payload kind puts a cell's cooked tiles into the world's `StreamedNavMesh` as the cell activates and takes them out as it goes, stitched across cell edges, with data layers overriding tiles by priority; cells bake from their own corner (`bake_block`) and swap in with one refresh (`NavMesh::swap_tiles`) (NAV-07, done).
- A streamed mesh holds only its loaded tiles' links: a removed tile's baked links leave with it and link ids are never reused (`NavMesh::link_count`); tiles whose polygons share detail triangles are refused, so loading a tile costs time linear in its bytes (NAV-15, review).
- Build, query and crowd settings are live; crowd LOD by viewer distance; `nav_bake`, `nav_find_path`, `nav_dump_tiles` and `nav_validate` engine tools (NAV-03, done).
- Auto mantle links, ladder links from ladders and tagged colliders, gated doors, link costs and pace from the agent profile, traversal events in order (NAV-04, done).
- Moving obstacles and runtime area marks in the tile cache, budgeted rebuilds on jobs swapped in whole batches, corridors mended in place (NAV-05, done).
- Bounded path cost queries with node and cost limits and an exact expansion count, for behaviour's position queries (NAV-12, done).
- The `nav_*` agent surface lives in `euc_nav_build`, beside the bake it runs, behind the `tools` feature and reaches sessions through the agent surface's session access; `euc_engine_mcp` registers it (NAV-13, done).
- Streamed lanes (in review): `euc_nav_world`'s `"lane"` cell payload kind puts a cell's `.mlane` chunk into the world's `StreamedLaneGraph` as the cell activates, joined by lane key to the cells beside it, and a data layer's chunk (a road closure) replaces the cell's by priority; `cook_lane_cell` cooks one cell from its road data and its neighbours' (NAV-16, review).
- Lane graphs (in review): `LaneGraph` from per-cell `.mlane` chunks joined by lane key across cell edges and through junctions, A* routes on time with lane changes, signal slots and congestion, and a pure-pursuit follower with advised speeds; `cook_lane_chunks` cooks plain lane runs and junctions in terrain's road-data shape, with no terrain edge; lane golden and a scripted follower with zero lane departures (NAV-06, review).

**To do**
- **P3 (v1):** `euc_nav_build` split; watershed regions and contours; detail mesh; BV-tree; tile stitching; raycasts; sliced and hierarchical queries through `PathRequests`; crowds and avoidance; agent surface; `nav.*` settings (none read yet).
- **P4:** P4 traffic on the lane graph with zero lane departures (NAV-17).
- **P5 (v2):** in-house generator, full tile rebuild from geometry changes, sidewalks, HPA*, flow fields.
- **P7 (v3):** flight and water navigation.

#### 30. Behaviour: `euc_behavior` (L3)

Roadmap: P1 — · P2 S · P3 **v1** combat bots · P4 ↑ · P5 v2 perception, squads, LLM intent · P6 ↑ · P7 v3

**Done**
- `ResponseCurve` (linear, logistic, exponential, piecewise) and `CrowdScore::judge`. Combat is off.
- Brain scheduler with LOD intervals, phase offsets, a decide budget and wake-ups (BEH-01, done).
- Typed blackboards with cooked layouts and change bits (BEH-02, done).
- Behaviour trees: RON cooked to a flat array and a versioned binary form, a resuming interpreter, observer aborts and a task registry (BEH-03, done).
- Hierarchical state machines and the versioned brain asset; the `ai.decide` system (BEH-08, done).
- Perception: sight with budgeted batched rays, hearing from loudness events and stimuli, awareness and memory, information hiding (BEH-05, done). The perceive bench is over its budget on the CI machine.
- Bots and NPC brains drive pawns through the player's controller input; the arena test has a bot walk to a point and shoot a target (BEH-04, done).
- Cover points cooked from the navmesh and sliced position queries with the cover, flank and retreat library (BEH-06, done).
- Squads with attack tokens, combat trees, recoil compensation, and difficulty tiers that change only reaction and aim error; a ten-minute bot soak (BEH-07, done).
- Brain traces, inspection, debug draw and the `ai_*` engine tools (BEH-09, done).
- Server bot fill: bots on the dedicated server's own seats, their controller intent written as the seat's input frame so the one server step moves, fires and records them; findings on them tallied, never cases; 12 bots and 4 clients run 60 s clean (BEH-10, done).
- Position queries' path cost runs navigation's bounded query and spends its expansions from the evaluation budget (BEH-18, done).
- The `ai_*` agent surface lives here behind the `tools` feature and reaches sessions through the agent surface's session access; `euc_engine_mcp` registers it (BEH-19, done).
- A brain's transition log keeps its 16 latest changes (BEH-22, review).

**To do**
- **P3 (v1):** a faster perceive, the studio's debugger panel, brains that request paths.
- **P5 (v2):** utility sets, GOAP, smart objects, threat maps, AI LOD, the on-device intent layer through `euc_inference` (needs a person's approval).
- **P6:** server bot fill for sessions of 48 or fewer at 128 Hz.
- **P7 (v3):** bot fill at 150 players, persistent NPC memory.

#### 31. Population: `euc_population` (L3)

Roadmap: P1–P3 — · P4 **v1** road traffic · P5 v2 pedestrians, law response, schedules · P6 (unchanged) · P7 v3

**Done**
- Profiles (weighted archetypes by role, densities over the day, weekday and weather modifiers, RON), district rules with driver parameters, a district map over world partition's leaf cells with polygon overrides, spawn-tile capacity, and the density field: target pedestrians and vehicles per 32 m tile around sources, deterministic and allocation-free once warm (POP-01, review).
- Streamed districts and capacity: `"district"` (`.mdist`, a cell's raster and polygons clipped to it) and `"spawn_capacity"` (`.mpopcap`, per spawn tile, measured by navigation's `LaneChunk::tile_capacity`) payload kinds fill the `DistrictMap` and `CapacityMap` as cells activate and empty them as cells go, with data layers replacing a cell's payload by priority (POP-10, review).
- Virtual agents: a `VirtualAgentStore` of every member without an entity (stable `AgentId`, seed, tier, activity and motion; by id and by leaf cell) and a `VirtualSim` that steps agents within 1.5 km of a source at 1 Hz along coarse routes (`LaneRouter` on navigation's lane graph, cached per tile pair) and the rest at 0.1 Hz, on a timing wheel, the same at any worker count (POP-03, review).
- Tiers: virtual agents become entities (`PopulationMember`, the game's `MemberHooks`) out of every view near a source and go back when it leaves, keeping id, position, activity and trip; a 20 % band and a 2 s dwell, agents in view held one tier higher, spawn and despawn caps; `PopulationPlugin` reads nine `pop.*` settings (POP-04, review).
- Agent surface: `pop_*` tools over headless sessions (`PopSurface`, feature `tools`, registered by `euc_engine_mcp`): `pop_setup` generates a city of district rings and wandering virtual agents (or paints a game's tables), `pop_stats`, `pop_density` (one spawn tile's target, actual and error), `pop_heatmap` (eleven layers over up to 128 × 128 tiles, with an optional grey PNG), `pop_agent`, `pop_agents`, `pop_set_sources`, `pop_spawn`, `pop_set_clock` (POP-05, review).

**To do**
- **P4 (v1):** traffic only: 150 vehicles, signals, parking, ≤ 1 ms.
- **P5 (v2):** pedestrians, schedules, police, wildlife; 1,000 pedestrians and 400 vehicles.
- **P7 (v3):** 2,000 pedestrians, 800 vehicles, 100k+ virtual agents.

### Gameplay

#### 32. Input: `euc_input` (L2)

Roadmap: P1 **v1** · P2 ↑ contexts, gamepad · P3 ↑ timestamped `InputFrame`, aim assist · P4 ↑ vehicle controls · P5 ↑ · P6 v2 competitive tuning · P7 v3

**Done**
- Button, 1D and 2D actions; triggers and modifiers; contexts with priorities and consumption, from code or RON.
- Dead zones and response curves from settings; rebinding with conflicts, presets and binding profiles.
- `HapticsPlayer` with prioritised effects, `HapticCue`, `LowWarning`; `DeviceManager`.
- Bit-identical recording and replay; `InputPlugin` in the kernel's input phase.
- The input schema hash in the transport handshake: `INPUT_SCHEMA_NAME` (`euc.input`) names it in the channel layout, and a client whose schema differs is refused with `LayoutMismatch` before it connects (INPUT-09, done).
- `InputFrameAssembler`: one `InputFrame` per player per tick from the action map, edges past three spilling into the next frame, `InputFrameComponent`, and gameplay's `intent_from_frame` (INPUT-01, done).
- Late-latched mouse look: `LookLatch` moves the camera at the kernel's `LateLatch` phase from motion still in the ring, and the next tick's frame carries the same view; `LatencyPoint::LateLatch` (INPUT-02, done).
- `input` agent tools: actions, contexts, schema, action values, injection as `SYNTHESIZED` frames through `InjectedFrames`, frame recordings and diffs, and the `InputOverlay` debug page (INPUT-03, done).
- Mouse look in cm/360 with a DPI setting over raw counts, with no acceleration (INPUT-04, done).
- HUD glyphs that follow the player's last device, with glyph art as licensed data (INPUT-08, done).
- Haptic assets with a track per motor, adaptive trigger effects and a two-motor fallback, sent per pad by its capabilities (INPUT-07, done).
- The `input_*` agent surface lives here behind the `tools` feature and reaches sessions through the agent surface's session access; `euc_engine_mcp` registers it (INPUT-14, done).
- Pad motion from platform's SDL backend (PLAT-10, review): gyro automatic follows each pad's handheld flag, and raw `.mrec` is version 3 with device flags (older versions still read).
- An input recording keeps at most 216,000 frames and says when it was capped (INPUT-18, review).
- input schemas refuse empty, NUL and duplicate names (INPUT-16, review).

**To do**
- **P1 debt:** the agent surface's rebind, replay, saved `.mrec` and latency tools, and the overlay drawn over a viewport.
- **P3:** bit-packed network frames, sub-tick timing, aim assist with server audit, gyro and flick stick, late latch for gamepad and gyro, per-event latency stats, the gyro settings live after the pad check (PLAT-11).
- **P4:** adaptive triggers in a platform backend (PLAT-12).
- **P4:** vehicle and mount controls.
- **P5:** accessibility options, input glyphs.
- **P6 (v2):** competitive tuning, split-screen.
- **P7 (v3):** server batch decode, latency rig in CI.

#### 33. Gameplay framework: `euc_gameplay` (L4)

Roadmap: P1 S score, save · P2 **v1** climb and jump · P3 ↑ weapons, predicted hits · P4 ↑ mount, race rules, replays, photo mode · P5 v2 inventory, saves, interaction · P6 ↑ race sessions, co-op activities · P7 v3

**Done**
- `PlayerController`, `Pawn`, possession, `GameMode` with `FreeRoam`; `MoveIntent` from input, bots or replays.
- `CharacterMovement` capsule: walk, sprint, crouch, slide, jump and fall with coyote time and buffer, vault and mantle, climb with stamina (hang when empty), ladders; `External` mode.
- Riding kinematic bodies; data-driven `MovementParams` from `.move.ron` with cvars; root motion input.
- Third-person camera rig, checkpoints and respawn, checked saves, greybox traversal harness.
- Cameras in `euc_gameplay_camera`, a peer of `euc_gameplay` that re-exports it; converging over-the-shoulder aim (`AimRig`, `AimStance`, `solve_aim`) so third-person shots land on the reticle, with weapons and bots on the aim solve and the camera cosmetic (GAME-12, done).
- The root camera paths (`euc_gameplay::CameraRig` and five more) are deprecated aliases; `euc_gameplay::camera` and `euc_gameplay_camera` are the paths (GAME-22, done).
- Per-frame camera presentation: `present_cameras` runs the rigs each frame with input's late-latched look, opted into with `CameraPresentation::Frame`; simulation never sees it (GAME-24, done).
- The follow target between ticks: where the world draws between ticks, the camera frames the pawn at its drawn position and blends its crouch drop, aim and shoulder side from a record kept before prediction steps the pawn; a teleport, respawn or new target cuts; `reticle` solves the cosmetic reticle on the latched look (GAME-28, done).
- Engine-driven frame presentation: `FramePresentationPlugin` presents the cameras every rendered frame with the latched look and no game code, installs tick interpolation when absent, and sets `Frame`; worlds without it (servers, bots, scenarios, agent sessions, determinism runs) stay on `Tick`; a warning fires once when `Frame` is set and nothing presents for a second (GAME-29, done).
- One pawn eye (`PawnEye`, `eye_of`) for the first-person camera, every weapon delivery and bots' aim, standing and crouched; `AimOrigin` deprecated (GAME-26, done).
- Interaction focus and bots' sight from the pawn's eye, so a crouched pawn focuses and a crouched bot sees from its crouched eye (GAME-27, done).
- Camera shake: seeded shakes on the rig, a function of presentation time so 60 and 240 Hz presents agree, started from game events through `ShakeTriggers`, scaled by `gameplay.camera.shake_scale` and off under reduced motion; never reaches movement or input (GAME-30, done).
- Carried weapons hidden with their carrier: `NetRelevancyParent` set at `make_networked_weapon` and kept on `Weapon::owner` by `publish_interest` (REPL-26, review).
- Networked pawn in `euc_gameplay_net`: wire mirrors of pawn and aim state, stored on their codec grid until REPL-25, and one registration that runs movement's step on the server and in each client's prediction while a pawn has an owner (gameplay steps it otherwise); no rollbacks over a 600-tick course on a clean link (GAME-13, review).
- Predicted fire in `euc_gameplay_net`: networked weapons whose fire, reloads, recoil and slot swaps are predicted with one pure weapon step, and prediction keys, decided by the server's weapon state, that confirm or cancel a client's cosmetic fire effects; no rollbacks over a 600-tick loadout script on a clean link (GAME-38, review).
- Predicted projectiles in `euc_gameplay_net`: a projectile weapon's projectiles (one per pellet) spawn under the shot's prediction keys through netcode's `spawn()` on both sides, fly in one batched sweep after the physics step, and are replaced by the server's or expire; melee swings are networked with their start and length predicted and their hits the server's (GAME-39, review).
- A networked pawn's movement params replicated in `euc_gameplay_net`: sent to every client only when the server changes them, and predicted so a change costs one correction (GAME-40, review).
- Interest management from the networked pawns in `euc_gameplay_net`: the server writes every replicated entity's `NetOrigin` and each client's view and team from its pawn, so spatial relevancy needs no setup of a game's own (GAME-41, review).
- Anti-cheat validation data in `euc_gameplay_net`: netcode's `ValidationLimits` filled from the weapon library and default params, and each pawn's `NetValidation` from its own params, with a decrease held for the stop time (GAME-14, done). The server's motion record (`ServerMotion` after the step and respawns, with a discontinuity stamp for respawns, external modes, damage impulses, moving ground and `mark_discontinuity`), the fire bucket spent per server shot with overdrawn shots refused and their claims rejected for the fire rate, and an 8-bot networked anti-cheat soak (ACHT-02, done).
- Gameplay loudness (GAME-42, done): `emit_loudness` and `gameplay.loudness` make footsteps by gait and landings from `MovementParams` radii, at most one a pawn a tick and none on a respawn or warp; weapons' `noise` (`Gunshot`, `Suppressed`, `Silent`, 120 m by default) makes each shot a noise. Anti-cheat's hearing reads them: a 4 m floor, a moving pawn heard continuously within its gait radius (`ServerMotion::noise_radius_m`), a shot heard only within its radius, a 0.5 s memory for discrete noises, the gather after the loudness systems.
- Grid movement and wandering for tile games, in its own crate `euc_gameplay_grid` (GAME-01, done).
- `.scenario.ron` movement scenarios with expectations; `gameplay_validate_assets` and `gameplay_run_scenario` agent tools (GAME-03, done).
- The `gameplay_*` agent surface lives here behind the `tools` feature; `euc_engine_mcp` registers it (GAME-25, done).
- Hierarchical gameplay tags (`TagRegistry` from `tags.ron`, stable ids, redirects; `TagSet` bitsets that match children) and attributes (`AttributeSet` from `.attributes.ron`, add, multiply and override modifiers aggregated in a fixed sorted order) (GAME-02, done).
- Controller actions (fire, aim, reload, use, melee) in the one `ControllerInput`, and `PawnCommand` for bots and NPC brains through the same path (GAME-04, done).
- Gameplay effects: instant, duration, infinite and periodic `.effect.ron` assets with tag rules and stacking policies, run on the fixed tick by `CombatPlugin` (GAME-05, done).
- The damage pipeline: queued requests in a fixed order through resistances, armour and hit zones to health, with damaged, downed and killed events, the damage log and hit zones from colliders (GAME-06, done).
- Missions in the game: `MissionMode`, fail rules on killed players or a lost escort, and retry from the checkpoint save or the start by the mission's policy, in `euc_narrative::mission` (GAME-11, done).
- Interaction: focus by view and reach, use on press or hold through the pawn's input, toggles, and pickups into `Carried` that conserve items (GAME-10, done).
- `euc_gameplay_weapons`: weapon assets, fire modes at the asset's rate, hitscan through the query snapshot into the damage pipeline, ammo and reload, fire events (GAME-07, done); seeded recoil patterns and spread that client and server agree on (GAME-08, done); projectiles under gravity and drag on batched sweeps, and melee swings whose hit window follows animation notifies (GAME-09, done).
- `gameplay_*` reads only gameplay assets of at most 1 MiB and skips linked folders (GAME-50, review).
- a mission retry checks the checkpoint save before loading it (GAME-49, review).
- smoke spawns share `SightVolume::is_valid`; blocking depth through `det::ln` (GAME-47, review).
- A streamed world's cell deltas in save files: a `CellStore` on `Saves`, `save_world::PartitionCells` over world partition behind the `world` feature; cell content's tombstones and pawns saved in its cell; schema 4 (GAME-45, review).

**To do**
- **P1:** a score and a saved result for a P1 game (game content; waits on the game).
- **P2–P4 (v1):** the `.msav` section format (zstd and reflect binary) with `write_atomic` (saves are JSON today); riding a moving wall or ladder while climbing it; the session-world `gameplay.*` commands (spawn, possess, traces, saves).
- **P3:** weapons and the hit pipeline, damage, effects and abilities, attribute replication, prediction and reconciliation, teams and spectating.
- **P4:** a ridden mount and enter and exit, vehicle seats, race rules, replay viewer, photo mode; loading a save into a running streamed world.
- **P5 (v2):** inventory, interaction, wanted heat, world-state saves, spawn system; prone, swim, dive, parachute, freefall, ragdoll and custom modes.
- **P6:** session join and leave, activity seats, race spectating, co-op activities.
- **P7 (v3):** batched movement, online persistence.

#### 34. Scripting: `euc_script` (L4)

Roadmap: P1 S Rust hot reload · P2 **v1** visual scripting · P3 ↑ · P4 ↑ · P5 v2 WASM sandbox · P6 ↑ · P7 v3 mods

**Done**
- Versioned `.mgraph` visual scripts; `GraphCompiler` type checks and lowers to an IR; `ScriptHost` on the fixed tick with op budgets.
- Event, flow, variable, math and host get/set/call nodes; `world.wind`; hot reload keeping matching variables; fault policies.
- cdylib gameplay reload with an ECS RON snapshot.
- `GamePlugin` ABI with `export_plugin!`, a build fingerprint check, and the full-swap reload that keeps the old plugin on failure (SCRIPT-01, done).
- Plugin ABI 2: the entry point's type is checked by name, the plugin owns its library and drops first, names are borrowed, and the fingerprint hashes the building workspace's lock (SCRIPT-13, done).
- Reflected components migrate on a swap: renamed, defaulted and declared-removed fields, `script.migration_policy` for the rest, lossy migrations reported (SCRIPT-02, done).
- Diagnostics by site (graph, variable, node, pin); `script.graph.interpret_in_pie` read; `script_compile`, `script_errors`, `script_reload` agent tools (SCRIPT-03, done).
- The `script_*` agent surface lives here behind the `tools` feature; `euc_engine_mcp` registers it (SCRIPT-12, done).
- Graph debugger: breakpoints on nodes, pause and step on the tick boundary, pin values and variables, over the serde `DebugRequest`/`DebugResponse` protocol; a debugged run ends in the same state (SCRIPT-04, done).

**To do**
- **P1 debt:** the under-2 s reload on the P1 game (no game yet).
- **P2–P4 (v1):** `#[script_api]` macro and bindgen; the `emit_rust` back end; the `HotReload` watcher and builder; an agent tool and the studio's graph view over the debugger protocol; type migration across a real game crate's library build.
- **P5 (v2):** WASM sandbox, WASM back end for graphs, mission scripting, mod loader, trial pipeline for agent code.
- **P7 (v3):** console AOT for mods, signed UGC.

#### 35. UI runtime: `euc_ui`, `euc_ui_core` (L4)

Roadmap: P1 S text, buttons · P2 **v1** menus, HUD · P3 ↑ mission HUD · P4 ↑ world map · P5 v2 localisation, accessibility · P6 ↑ · P7 v3

**Done**
- Retained `UiTree`; style sheets with selectors, combinators and variables; flex and grid via taffy.
- swash text shaping into a glyph atlas with fallback, wrap, font lookup and text shadow; Ubuntu Light engine font.
- Widgets (text, button, toggle, slider, choice, list, panel, progress, image, `StickView`); reactive signals.
- Controller focus navigation, pointer input, screen stack, menu input bridge; string tables by `LocKey`.
- GPU draw at the renderer's UI point with a CPU reference rasteriser; HUD prompts, meters, toasts, subtitles, compass.
- Sample menu and HUD with GPU goldens on the software driver; `UiDriver` and the `ui_*` agent tools, which press keys through the menu input bridge.
- The `ui_*` agent surface lives here behind the `tools` feature; `euc_engine_mcp` registers it (UI-14, done).
- Bitmap fonts from a glyph grid, picked by `font-family` and drawn at whole-pixel scale (UI-01, in review).
- `euc_ui_core` split out: tree, signals, layout, styling and text with no renderer dependency, re-exported by `euc_ui` (UI-03, done).
- `TextField` with caret, selection, IME composition and a tree clipboard, fed by `TextInput` from platform text events (UI-02, in review).
- A rotating, round minimap whose markers stay on their map texels; nameplates in a world layer drawn after the 3D scene with a one-tap depth test, decluttered by their measured size and capped by `ui.nameplates.max`, with a new minimap golden (UI-06, done).
- Style transitions (opacity, transform, colours) with easing and delay, `transform` (translate and scale), `ui.reduced_motion`; a draw list and GPU instance buffer per screen layer; only the changed box of an atlas page uploads; paper white from the renderer on float (HDR) targets, with an HDR golden (UI-08, done).
- `.mui` templates (`UiTemplate`, RON, a `.mui` asset format) with widget types, ids, classes, properties and bindings, typed at load against reflected components and resources and built through a `WidgetFactory`; a binding table whose extract reads a component field only when its change tick moved and writes it into a signal (UI-07, done).
- A session browser and lobby: a model (rows, filter, sort, selection, party, ready check) and a menu screen with a golden; `euc_ui` makes no online call and `euc_client` converts online services' sessions and parties for it (UI-09, done).
- AltGr characters type into text fields (UI-15, review).
- the session browser's party row has a text cue and the leader keeps its label (UI-16, review).
- Distance-field glyphs: an MTSDF per glyph made once at a 48 px em from its swash outline (edge colouring, pseudo-distances, the outline of the fill where contours overlap, clash correction; no new crate), RGBA8 atlas pages beside the coverage pages, `DrawCmd::FieldGlyph` read bilinearly with the same `f32` order on the canvas and the GPU; text at `ui.msdf.min_px` (live) and up, or with `text-rendering: geometricPrecision`, stays sharp under `transform` scale and any UI scale; field text shadows read the true distance under a Gaussian edge (UI-10, review).

**To do**
- **P2–P4 (v1):** field glyph generation on a job (about 0.4 ms a glyph now, against a 60 µs budget); template components, slots, `ForEach` and `If`; keyframe animations and rotation; input glyph images; subtitle timing and line rules; captions; HDR10 (PQ) output; more goldens; a measured GPU budget; debug overlay.
- **P3:** mission HUD (minimap, kill feed, hit markers, damage indicators, crosshair, waypoints, nameplates).
- **P4:** race boards, the world map, race HUD.
- **P5 (v2):** ICU localisation for 10 languages, BiDi and RTL, IME for complex scripts, accessibility and screen reader, pager and phone widgets; world-space UI.
- **P7 (v3):** world-space UI at city density.

#### 36. Player settings: `euc_settings` (L4)

Roadmap: P1 — · P2 **v1** display, presets, controls · P3 ↑ locks, look units, roam · P4 ↑ distance, foliage · P5 ↑ accessibility, HDR, console · P6 ↑ voice, telemetry · P7 v3

**Done**
- Machine and profile documents as versioned RON; safe-video fallback on a bad file; cvar application.
- Low to Ultra presets from row tiers; display stage, countdown, confirm and revert.
- GPU probe from adapter facts and the RHI's timed pass, cached by GPU name.
- Settings menu model and screen for any game; input application (dead zones, curves, invert, vibration, bindings); one-time P1 import.
- Controls page rebind rows (listen, conflict swap, bindings lock) and the `settings_*` player tools over a headless store (SET-01, done).
- The `settings_*` agent surface lives here behind the `tools` feature; `euc_engine_mcp` registers it (SET-10, done).
- First-launch values and options that are never offered (TELE-14, done): `telemetry.consent`'s `unasked` is written only on a true first launch, shown only while in force, and refused on every write, import and game-file path.
- `settings_locks` is refused over a running game's store (SET-12, review).
- Open-world graphics rows (SET-06, review): view distance, volumetrics and shadow distance as machine rows with preset tiers, geometry and terrain rows on the Graphics page, HDR rows only when the display reports HDR, `settings.applied` HDR off for SDR.

**To do**
- **P2:** check the Ultra timed-pass band on a desktop card faster than the reference (the reference GPU and an integrated Iris Xe calibrated the rest, SET-02, done); first-launch card and brightness pattern; the `settings.applied` event; rebinding and whole-profile tools. Adapter memory waits on RHI v2 (P4).
- **P3:** session locks, cm/360 and DPI, roaming.
- **P4:** the platform reporting HDR per monitor (the game says so for now); wheel rows.
- **P5:** accessibility, ray tracing, console presets.
- **P6:** voice and telemetry rows.
- **P7 (v3):** per-user profiles, suspend and restore, certification.

#### 37. Narrative and cinematics: `euc_narrative` (L4)

Roadmap: P1 — · P2 S a camera beat · P3 ↑ the closing beat · P4 ↑ race definitions · P5 **v2** missions, dialogue, sequencer · P6 ↑ weekly live content · P7 v3

**Done**
- Camera `Sequence` from versioned RON with shots, blends, cuts and checkpoints; `Sequencer` on the tick; `CinematicCamera`; `CameraBeat`.
- Text boxes that type, scroll, page and wait, and end in a choice the player answers (NARR-01, done).
- Spoken conversations from `DialogueGraph` RON (lines, choices with timeouts, events) played by `DialogueRunner`: `SubtitleLine`s for the UI, voice `SoundEventId`s for the audio bridge after the subtitle lead, barks drawn by weight with cooldowns that lose to conversations (NARR-04, done).
- Missions: `QuestSource` RON cooked to a `QuestGraph` with a cycle check and a hashed `.mqst` file; `MissionJournal` evaluates only dirty nodes (objectives, triggers, gates, branches, checkpoints, ends) and emits closed-enum effects in node-id order, checked against a naive model on random graphs (NARR-02, done).
- Journal saves: checkpoint snapshots and `restore`, a versioned save blob keyed by authored ids that loads into a patched mission (falling back to a checkpoint or the start), a restore golden, and `JournalSaves`, gameplay's `SaveParticipant`, which resolves each save's mission graph (NARR-03, done).
- Sequences with animation, sound, music, subtitle and gameplay-effect tracks and spline camera rails; skipping to a checkpoint lands on the state playing through reaches (NARR-05, done).
- A mission runner whose bot plays a mission headless, and the `narrative_*` agent surface: validate missions, run one, read its journal, skip to a checkpoint, and a debug-only flag tool (NARR-06, done).
- The journal over the network: the server's objective state, checkpoint and mission state on one replicated entity, a read-only `ReplicatedJournal` on clients, and late joiners caught up (NARR-07, review).

**To do**
- **P3:** the beat that closes the P3 mission.
- **P4:** race and challenge definitions.
- **P5 (v2):** game-defined tracks and the streaming source; triggers; dialogue; phone and pager messages; agent surface.
- **P6:** weekly live content and activity messages.
- **P7 (v3):** per-player journals, interruptible cinematics.

### Networking

All five networking modules are not started and are first needed in P3.

#### 38. Transport: none yet (L2)

Roadmap: P1–P2 — · P3 **v1** · P4 ↑ · P5 ↑ · P6 v2 · P7 v3

**Built**
- Path MTU discovery: per-connection probing from `net.mtu_floor` to `net.mtu_max`, fallback to the floor on lost larger packets (TRAN-03, done).
- Packet log: a 2 s ring per connection behind `net.packet_log` (no keys or token contents), kept for closed connections, the binary `MNPL` dump, a text dissector checked by a golden, and the `net_*` agent tools for connections, stats, channel layout, conditioner profiles and packet logs (TRAN-06, done).
- Insecure dev tokens: a `tools`-only server endpoint parameter (`CryptoConfig::insecure_dev`), never read from settings; `net.allow_insecure` is a `Session` setting with `restart`, not live until session values exist (REFL-10, MCP-22), and is in telemetry's `LOCKED_CVARS` (TRAN-04, done).
- MNP first byte in `0x80`–`0xBF`, classified before bans, rate limits and parsing, with `EndpointCounters::foreign_datagrams`; an engine `WIRE_REVISION` (1) in every associated data (TRAN-10, done).
- Batched server IO: `ServerUdpIo` with `net.io_threads` IO threads (a `SO_REUSEPORT` group behind an exclusive probe bind on Linux and Android, one thread elsewhere), 1,024 slots per thread with one copy on receive, sends batched on the tick thread; `net.socket_buffer_kb` and `net.dscp` live for server sockets, clients on OS defaults; `net.io_backend = batched`, the server default; `Endpoint::socket_info` and the `io_dropped` and `io_threads_alive` metrics (TRAN-02, done). `bench_load_16x60` is over its limit on a cloud VM; the reference-VM run is a person's.
- Packet AEAD on ring's ChaCha20-Poly1305 through `euc_tls`'s `aead` feature, RFC 8439 bytes held to RustCrypto's by `cross_implementation_aead_agrees`; tokens and cookies stay on RustCrypto XChaCha20-Poly1305. `bench_seal_send` (1.33 µs) and `bench_recv_open` (1.20 µs) on a 4-vCPU container; the no-syscall load tick is 0.081 ms, so reviews/tran11-row-proposal.md proposes a P3 row for a person after a reference-VM run (TRAN-11, review). Zero allocations on the hot path is TRAN-12.
- No allocation on the send and receive hot path after warm-up: 5 reused datagram buffers per endpoint, a body free list per connection (32 spare), a payload free list per endpoint (1,024 spare) that `poll` refills from the events it is given, the sent ring's lists recycled and the message-state ring made at full size; `tests/hot_path_alloc.rs` counts zero allocations over 600 ticks on 16 clients and the server (TRAN-12, review).
- The used-token cache fails closed: `UsedTokens` (a `BTreeMap` by id and a `BTreeSet` by expiry, at most 65,536 ids, about 6.3 MiB) never evicts an unexpired id, and a full cache answers a valid challenge response with `Denied(ServerFull)`, counted as `token_cache_full` (TRAN-13, done).
- The handshake limiter keys an IPv6 source by its /64 and an IPv4-mapped address as its IPv4 address, behind a family byte in the keyed hash; rate, burst and buckets unchanged (TRAN-14, done).
- Kernel receive-buffer drops: `SocketInfo::os_dropped` and `Endpoint::os_dropped_per_thread` from `SO_MEMINFO`, sampled once a second by each IO thread and kept for reaped sockets, None where the platform has no count; granted send and receive buffers in `SocketInfo` and the bind warning; the `net_socket_info` tool (TRAN-27, done).
- The handshake seeds the round trip; after a resend the seed is an interval and caps the RTO until data (TRAN-24, review). Clock sync does not use the seed until a data sample (`TransportStats::rtt_handshake_only`).
- The unit RTO and loss limit allow for the peer's clamped ack delay (TRAN-26, review).
- Route steps are told from queuing; cuts are a round trip apart; late acks take back black-hole losses (TRAN-25, review).
- A duplicated datagram is a replay, not a malformed packet (TRAN-20, review).

**To do**
- **P3 (v1):** sans-IO core (or a wrapped crate behind the engine API), portable sockets, tokens, channels, network conditioner, loopback, relay-only NAT.
- **P4:** QUIC control plane, built with its first consumer (TRAN-05).
- **P6 (v2):** in-house except crypto and QUIC, batched IO, delay-based congestion control, hole punching.
- **P7 (v3):** shard-to-shard links, multi-path failover.

#### 39. Replication: `euc_replication`, `euc_replication_macros`, `euc_replication_attrs` (L3)

Roadmap: P1–P2 — · P3 **v1** · P4 ↑ cells · P5 ↑ · P6 v2 interest management at 150p · P7 v3 server meshing

**Built**
- API skeleton and macros: `#[derive(Replicated)]` writes `Replicated::DESC` from one required `#[replicated(..)]` (`stream`, `condition`, `priority`, `max_hz`, `profile`), checked at compile time with `euc_replication_attrs`, the table the runtime parse uses; `#[rpc(..)]` on structs and enums; `NetEntity`, `NetReplicate`, `NetId`, `Authority` and `Owner` (immutable components); `ReplicationPlugin` needs transport's and registers nothing yet; `ReplicationConfig` reads the 14 `repl.*` settings, none live (REPL-01, done).
- Registry (REPL-02, done): `ReplicationRegistryBuilder` checks each `Replicated` type against its reflected attributes (an exhaustive `DESC` comparison) and its derived codec plan, then `finish(&mut World)` sorts components by `Replicated::NAME` (`module_path!()` and the type) and classes by name, binds `ComponentId`s and returns an immutable `ReplicationRegistry`. `schema_hash` and `class_table_hash` are blake3 over a versioned, domain-separated encoding; `check_remote` refuses either mismatch; `export_schema` is pinned by a golden. Field and variant names are not hashed, and a nested type's own codec is a documented gap. `NetClassDesc::new` and its `with_*` setters build a class, and `register_class` validates it. Nothing is wired into the plugin yet (REPL-03).
- Ownership (REPL-08, done): `ReplicationCommandsExt::set_owner` changes `Owner` at a stamped tick, before that tick's simulation; `Spawn` carries an owned bit and `Ownership` (kind 7, wire version 3) tells the old and new owner ahead; the client's proxy carries `Owner` from the effective tick and fires `NetOwnership`; owned entities resend until acked (8 per client per tick); `set_owner_slot` and `take_owner_slot` carry netcode's 64-byte report; `request_full_state` asks for full state.
- Netcode sinks (REPL-22, done): `ReplicationSink` takes chosen components' decoded values (`SinkValue`, a typed downcast with `changed()` and `owned()`) by ownership at their tick, every applied state, on both streams; replication keeps the components present in the world; a switch reroutes with the newest value; removals carry `SinkRemoval`.
- Dense records and the send path (REPL-21, done): each client's records are 16-byte hot records found through an open-addressed index, the server's tables are arrays by index, the snapshot plan is put in wire order without a sort and bodies are copied word-wise (REPL-07 later replaced the counting pass with a sort of each message's plan, since priority order is not index order; its cost is REPL-35's); `bench_repl_16x60` 0.7 ms from 2.6 ms, client records 25.6 MB at the P6 shape; every payload sent is pinned by a digest from `main`.
- Owned entities in every snapshot (REPL-24, done): each entity a client owns goes to it every tick, as an empty delta when unchanged, up to 8 a tick in round-robin order, so prediction gets a server state every tick; no wire change.
- The replay privacy check reads fields, nested types and RPC parameters, and names each personal field (REPL-29, review).
- The replay playback role plays a file in an app, one recorded tick a kernel tick, with seek and pause (REPL-27, review).
- Replication tools report the top 20 entities by bytes and the last relevancy policy verdict per client and entity (REPL-37, review).

**To do**
- **P3 (v1):** sending and applying, baselines and deltas, events and RPCs, spatial relevancy, priorities, ownership, replay log, PIE support.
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

#### 41. Anti-cheat: `euc_anticheat`, `euc_anticheat_integrity` (L4)

Roadmap: P1–P2 — · P3 **v1** server validation · P4 ↑ · P5 ↑ · P6 v2 detection, integrity · P7 v3

**Built**
- Violation events (`ViolationEvent`, kinds, severities, a small detail with no addresses), review cases with their state machine in a `CaseBook` (live cases by match and subject, a bounded event list, the highest model score, a replay tick span), person decisions recorded with who made them, `EnforcementRequest`s with their origin, versioned RON case files, `AntiCheatSettings` and `anticheat.*` gauges (ACHT-01, done).
- Build integrity (ACHT-06, done): `BuildDigest`, a versioned `BuildManifest` named by package paths with a manifest id that never hashes the RON text, a 98-byte `Attestation` and a 5-byte `Heartbeat` read version first, and the server's clock-free `IntegrityMonitor` (attestation within twice the heartbeat interval, heartbeats, a set of accepted manifests per client platform, a server-recorded `dev` or `signed` stamp, `Dev` accepted only by `tools` builds, events never `Restrict`); the client crate `euc_anticheat_integrity` with `IntegrityProvider`, `DevNull` and `SignedBuild`. No vendor SDK.
- Input and RPC validators (ACHT-04, done): `ServerValidator`, `InspectCtx` (connected, left, view resets) and `AntiCheatServer` with a central rate limit per subject, kind and code that counts what it holds back; `InputValidator` (stick pairs over the unit disc, gamepad stick view speed against the mode's cap with mouse views only counted, the synthesised share, and netcode's flood, ahead and forged-flag counters, with warm-ups after connect and resync); `RpcRejectionCounter` over replication's per-client totals; eleven `anticheat.*` settings rows, not live. Tests include a ten-minute bursty-link soak with zero `Review` and a no-allocation steady tick.
- Movement and fire-rate validators (ACHT-02, done): `MovementValidator` bounds each axis's speed gained above the pawn's envelope (both modes' at a mode change, plus step and snap allowances on the ground) and lets carried momentum only fall, skipping outside moves netcode's `ServerMotion` stamps; `FireRateValidator` reports a server shot that overdrew its weapon's shared `FireBucket`; `UnmatchedClaimValidator` reports a client whose claims too often match no server shot. All `Review` at most, never `Restrict`, while the pawn or shot is the server's own, with `anticheat.*` counters for the game team. The record is pinned around the step and the respawns, and an owned networked pawn's respawn now sticks (its mirrors follow it).
- Visibility policy (ACHT-03, review): `VisibilityPolicy` and `install_visibility` keep a pawn or projectile a client could see (five rays from the eye, its sides and the top of its reach), hear (a hearing floor, `GameplayLoudness` radii, shots) or saw within the hold, and drop the rest; the margins come from the connection's lag-compensation ceiling and the pawns' envelopes, the view follows a third-person camera, and no view, frame, physics or ray budget fails open. Over real replication on `good_wifi` and `cross_continent`, a hidden target is held 133 to 300 ms on the client, and relevant on the server 233 to 400 ms, before it first comes into the predicted eye's sight; a projectile behind a wall never reaches the client.

- Integrity on the wire and the server loop (ACHT-10, review): the `anticheat` channel (`Attest`, `Heartbeat`, `Policy`, `Notice`), `AntiCheatServerPlugin` owning the `AntiCheatServer` and the `IntegrityMonitor` (validators at `Tick`, events filed through one rate limit and case book, a coarse `Notice` and then `Kicked`), the client's `IntegrityClientPlugin` (hash on a background job, the server's heartbeat interval), a `tools`-only rule that a paused PIE session is not kicked, transport's flood and malformed counts as `Info`-only evidence, and 20 `anticheat.*` settings live. Seats are never judged for integrity. Accepted manifests are supplied by hand until PKG-13.
- Line-of-sight sampler (ACHT-05, done): `LosSampler` re-traces sampled confirmed hitscan hits from netcode's `HitTrace` in `RewindBuffer::view_at` at the view the verdict used, with the weapon's bullet layers and the shooter and target left out, and reports a blocked line at `Review` only; defence in depth behind NETC-07's cover rule, not an aimbot detector; projectiles are not checked.

**To do**
- **P3 (v1):** line-of-sight checks for penetrating weapons and swing claims; packaging writing `integrity.ron` and the server image carrying the accepted manifests (PKG-13).
- **P6 (v2):** detection model, review cases, required manifests, enforcement.
- **P7 (v3):** the same inside the 6 ms tick across shards.

#### 42. Online services: `euc_online`, `euc_online_svc` (L5)

Roadmap: P1–P2 — · P3 **v1** servers, private sessions · P4 ↑ race drop-in · P5 ↑ · P6 v2 fleet scale, voice, parties · P7 v3 persistence

**Built**
- The client SDK and the wire contract: `proto/online/*.proto` with Rust generated by `cargo run -p xtask -- proto` (protox and prost-build, no protoc) and checked in, a field lock that refuses a released field number removed without `reserved`, the spec's types converting to and from the wire, `OnlineClient` calls that return a handle polled to a deadline over an `OnlineTransport`, no async runtime (`xtask check-server` refuses one in any shared, server or client crate), and `FakeOnline`, the services in process (ONLN-01, done).
- Region ping beacons over transport's `DatagramIo`: a 16-byte ping and pong whose first byte is clear of MNP, QUIC and STUN, a stateless `BeaconResponder` that answers only valid pings from ports of 1024 or above at the same size, and a clockless `RegionPinger` that takes 5 samples per region into a `PingVector` of medians in microseconds and picks the region within the ping limit (ONLN-06, done).
- The gRPC-Web transport (ONLN-11, done): a front `GrpcWebTransport` that never blocks, a `GrpcWebDriver` that does only non-blocking socket IO and a `GrpcWebConnector` that does the only blocking steps (lookup, connect, TLS handshake), each run by the owner as a `Background` kernel job; plain HTTP only to loopback; a refreshing address cache; and under them `http1`, an incremental HTTP/1.1 reader with `Content-Length`, chunked and close-delimited bodies and every length capped, and `grpc_web`, the unary request encoder and a reply reader that checks each frame's declared length on its prefix; the outcome does not depend on how the bytes are split, and the fuzz target `grpc_web_reply` checks that.
- The accounts service (ONLN-02, done): `euc_online_svc` on tonic with gRPC-Web, an in-memory store with hashed auth tokens and authentication that fails closed before a body is decoded, profile bytes with a revision (a stale one is `Aborted`), export and deletion with audit lines, a telemetry id per account, and dev sign-in only in `tools` builds on loopback; the SDK's matching calls, and one contract suite run against `FakeOnline` and the real service through `GrpcWebTransport`.
- Parties, invites, presence and block lists (ONLN-03, done): `Parties` and the new `Social` service over one shared rules module, where a block stops invites, joins and presence both ways and the blocked player cannot tell a block from an unknown account; the social record in the export and the deletion cascade.
- The telemetry residency region at login (ONLN-13, done): `LoginResponse` and `AccountExport` carry the account's residency region, fixed when the account is made and removed by deletion; `OnlineClient::residency_region` returns it unchanged, and the game passes it to telemetry's `set_account`.
- Private sessions and join tokens (ONLN-04, done): `Sessions` with the party as the access list and one "no such session" answer; a 64-byte join token in the connect token's `user_data`, tagged with keyed BLAKE3 under a per-session key derived from a master join key that never leaves the services; `JoinGate`, which admits a dedicated server's connections only with a valid token, drops a refused connection's messages and keeps one connection per account; one mint function with per-account and per-server buckets, the per-server rate checked at startup against half of transport's used-token cache; key files by the dev key rules, and dev keys only with `tools` on loopback.
- Key files read once and bounded: a file swapped in after the check is refused (ONLN-22, done).
- The beacon's reply caps, the region list and live settings (ONLN-15, done): a beacon caps replies per source (an IPv4 address or an IPv6 /64) and in total with transport's keyed limiter, now `euc_transport::SourceLimiter`; the `online-beacon` process; `Regions.ListRegions` hands clients each region's beacon and a session runs in the region its leader picks; the services and the beacon read the game's saved `online.*` values by key, which turns eight settings live; `Client::region_choice` gives the client's pick.
- The services' own TLS (ONLN-18, PR 1 of 2, doing): `euc_tls`'s `tokio` feature (`AsyncTlsServer`, `AsyncTlsClient`, no rustls type in the API, only `euc_online_svc` turns it on), `online-accounts --tls-cert/--tls-key` with gRPC and gRPC-Web over TLS and a loopback-only plain bind, a Secret-volume key reader and a 60 s content-compared reload that keeps the old pair on any failure, and an exact per-source connection cap, a pending-handshake cap and a handshake deadline before tonic sees a connection.
- a connection replaced in its own poll never reaches the game (ONLN-23, review).
- the join key load refuses FIFOs and, on Windows, swapped-in links (ONLN-25, review).
- Every authenticated call is charged to a per-account read, write or export bucket (ONLN-17, review).

**To do**
- **P3 (v1):** two regions, 16-player sessions, accounts with export and deletion, parties, beacon deployment, dev entitlements.
- **P4:** race drop-in co-op.
- **P6 (v2):** fleet autoscale, 150-participant fill, cross-play, proximity voice, store hooks, sanctions.
- **P7 (v3):** persistence, UGC catalogue, cross-mesh sessions.

### Editor

The editor modules (43 to 46: editor shell, world editor, graph tools, collaboration) moved to the studio's repository with the studio in October 2026. Their specs, build specs and status are kept there.

### AI tooling

#### 47. Agent orchestration: `euc_agents` (L6)

Roadmap: P1 **v1** task board · P2 ↑ content tasks · P3 ↑ · P4 v2 · P5 ↑ · P6 ↑ live-ops tasks · P7 v3

**Done**
- `TaskStore` with one JSON file per task, kinds, states and authored history; agents cannot mark done.
- Done approves the task's asset batch under the person's name.
- Harness catalogue (Claude Code, Codex CLI, Gemini CLI, Cursor, VS Code); `open_terminal` builds the MCP server and starts a harness.
- Golden proposals tied to tasks; content agents for placement, dressing and lighting.
- `Task:` (a board task or a work package id), `Harness:` and `Gates:` commit trailers, checked over a range by `xtask provenance verify`.
- `xtask plan --file <ID>` files a board task for a ready work package with its handoff prompt.
- Plan files in `.eucalyptus/tasks/plans/` and the deterministic plan validator: cycles, write-set overlap, gates, budgets, protected areas, never-written paths, leaf and crate limits, layer rules (AGENT-01, done).
- `Workspace`: a git worktree per task at `.eucalyptus/worktrees/<task>` on `agents/<task>`, sharing `engine/target`; the write-set check refuses committed, staged, edited or new paths outside the set, and symlinks, `..`, `.git` and Windows-unsafe names; `open_terminal_in` starts a harness there (AGENT-02, done).
- The approval gate engine: protected areas, public API (read with `syn`), `unsafe`, dependencies, licences, budgets, specs and security, computed from the diff and written on a task when it moves to review (AGENT-05, done).
- Plan review: the graph the studio draws of a plan with the validator's problems on its leaves, a person's edits, and accepting a plan, which files its leaves as board tasks in order (AGENT-07, done).
- Review links: `TaskLinks` lists a task's assets and golden proposals with their review state, golden proposals through a `LinkSource` that `euc_verify` implements (AGENT-06, done).
- `tasks_get` returns a task's review links, from its assets (read without writing) and verification's golden store (AGENT-14, done).
- A task's `game` is one plain folder name, refused otherwise at creation and update, and approvals never reach a folder whose real path leaves `engine/games/` (AGENT-19, done).
- approval gates cover `#[path]` and `include!` targets and the gate map, cap parsing, fail closed on a half-removed workspace, and check a diff digest at done (AGENT-18, review).

**To do**
- **P1 debt (v1 contents):** the merge queue; post-merge rollback; the orchestrator writing provenance trailers; links from collaboration's changelist review (the studio's).
- **P4:** content agents for terrain, foliage, splines and procgen; **v2:** harness plans and test-first by default, merge-queue bisect.
- **P6:** live-ops tasks from telemetry.
- **P7 (v3):** 500 concurrent runs, autonomous revert.

#### 48. Engine MCP: `euc_engine_mcp`, `euc_agent_surface`, `euc_knowledge` (L6, surface at L0)

Roadmap: P1 **v1** module catalogue, spec search · P2 ↑ editor automation · P3 ↑ multi-world · P4 v2 · P5 ↑ · P6 ↑ · P7 v3

**Done**
- `AgentSurface`, `ToolDesc`, schema-checked `Registry` with permissions, discovery and a rotating audit log.
- `eucalyptus-mcp` over stdio (MCP revisions 2024-11-05 to 2025-11-25): tools, prompts, batches.
- Namespaces: `engine_*`, `asset_*` (with PNG preview), `session_*`/`ecs_*` headless sessions, `tasks_*` (`tasks_get` lists a task's review links, AGENT-14), `settings_*`, `games_*`, and studio `editor_*` tools while a studio serves.
- New-game generation through `euc_knowledge::new_game`.
- Hash-chained audit segments with ed25519 seals, rolled by size and age, and `eucalyptus-mcp audit-verify` (MCP-03, done).
- The sync lane: `SyncLane` queues agents' world-touching calls and drains them at the kernel's `AgentSync` phase within `mcp.sync_budget_us`, at least one a frame; abandoned calls never run (MCP-05, done).
- Networked sessions: `netsim_open` runs a server and up to 32 clients on `LoopbackNet` in one process, each behind its own seeded link; `netsim_stats`, `netsim_observe`, `netsim_link_set`, `netsim_disconnect`, `netsim_reconnect`, `netsim_run_until`; a state hash per side and call-log replay to the same hashes; snapshots refused (MCP-10, review).
- Streamable HTTP at `/mcp` (`serve --http`, `mcp.http_bind`): a session and registry per client; loopback only unless every client presents its own token (`--token-key` with no `--token`), checked before any body is read; sessions bound to their token, capped per token and ended when idle (`mcp.http_session_idle_s`); bounded request reads under a deadline, and a reply deadline that starts when the reply is ready; no TLS (MCP-04, done). One quota count per token across HTTP sessions, and one token for a `--task` run (MCP-27, done).
- Tool contracts: every tool ships examples that must pass its input schema, checked for all served tools, and the catalogue export `eucalyptus-mcp catalogue` for search and `DocFreshness` (MCP-09, done).
- `euc_engine_mcp_client`: typed Rust calls to every tool, generated from the committed catalogue, over in-process, stdio and HTTP with equal results (MCP-08, done).
- Process sessions: `session_open` `mode: "process"` runs a session, and a game plugin, in a `eucalyptus-session` child with wall-time and memory limits, from a warm pool (`mcp.session_pool_size`); a game's panic ends only its session; process sessions share the cap of 8 open sessions, pools are kept for four plugin and memory pairs, expired sessions are stopped on the next tool call, and a plugin must be inside the project. `session_run_until`, a call log per session, and `eucalyptus-mcp replay` to the same hash under session and world grants only (MCP-06, done).
- `#[agent_tool]`: a tool as a doc-commented function, its schema from the argument type's reflection; `engine_*` ported with schemas unchanged (MCP-01, done).
- ed25519 capability tokens with scopes, expiry and per-token quotas; `eucalyptus-mcp serve --task` issues one per run with a key it never stores (MCP-02, done).
- Session access for module surfaces: `SessionAccess` and `SessionMut` in `euc_agent_surface`, implemented over the host's sessions, with `physics_*` as the first surface on it (MCP-15, done).
- `xtask check-deps` refuses agent code in shipping and server builds: below L6, `euc_agent_surface` only as an optional dependency under `tools` (MCP-16, done).
- Resource store: results over `mcp.inline_result_max_bytes` go to a capped `euc://` store (`mcp.resource_store_max_mb`) with a preview or a thumbnail inline, read through `resources/*` or paged with `resource_read`; `bench_capture_1080p` (MCP-07, done).
- The typed client caps replies at 64 MiB, times a whole reply and connects with a timeout (MCP-32, review).
- `SessionAccess::ids` fails fast inside `with_session` (MCP-26, review).
- a started sync-lane call reports its real outcome, and abandoned calls are pruned (MCP-28, review).
- session children, live, warm and UDP, count against one server-wide budget of 64 (MCP-30, review).
- stored results are read by range, files are per kind, live stores are locked against sweeps, and text pages always advance (MCP-31, review).

**To do**
- **P1 debt (v1 contents):** `render.capture_frame`, `input.replay` and metrics tools; spec, symbol and decision search tools; token renewal and workspace binding; audit export to the provenance index; a live-world surface on the sync lane; `euc://` resources; calling `new_game::refresh_readme`.
- **P2:** asset edits as commands (agents edit actors and graphs only today); PIE worlds served as sessions.
- **P3:** `Networked` sessions (one server and N clients).
- **P4 (v2):** `ProcessGpu` sessions, tool profiles, state subscriptions.
- **P7 (v3):** session forks, federation.

#### 49. Verification: `euc_verify`, `euc_verify_harness` (L6)

Roadmap: P1 **v1** · P2 ↑ golden images · P3 ↑ bots, net soak · P4 v2 streaming gates · P5 ↑ · P6 ↑ 150-player soak · P7 v3

**Done**
- `#[euc_test]` harness, seeded fixture world, benchmarks.
- Gates as data (`verify/gates/*.ron`), changed-crate suite selection, runner with retries, hashed `GateReport`, `euc-verify`.
- Findings and repro bundles; `GoldenStore` with FLIP-like compare and heatmaps, person-only approval; determinism checker; perf baselines with Mann-Whitney verdicts; `xtask budgets-sync`.
- `xtask determinism` in `xtask ci`: the ECS headless world twice in lockstep for `verify.determinism_smoke_ticks` ticks, once serially and once on the parallel executor with N threads (the core count, at least 2), then a non-deterministic fixture that must be caught; `gate.determinism` proposed for the qa-lead.
- Flake quarantine on the main line with a follow-up task, shown in every report; run folders pruned after `verify.repro_retention_days` (VER-02, done).
- No game has gates now: the P2 game's bot and screenshot gates went with it in October 2026.
- `euc_verify_bots`: `PlaytestBot` and `Detector`, scripted (waypoint scripts) and explorer (Go-Explore with snapshots, scored on coverage) bots that act only through `InputFrame`s on a `BotWorld`, `BotRun`, stuck, fall-through, out-of-bounds, physics-explosion and hitch detectors from `verify.detect.*`, and a fixture grid map (VER-03, done).
- `SessionWorld`: bots on engine-mcp sessions through `input_inject` and the new `session_observe`, the soft-lock detector, one restoring bot per run, per-world hitch, and `bench_bot_act` against the 50 µs limit (VER-11, done).
- Hit-registration scenarios: `euc_verify_bots::hitreg` plays `HitCase`s (hitscan, projectile or melee at a target on a constant path) through the player path in a fixed scene, with 23 cases (one crouched, GAME-26) whose hit, miss, zone and damage are worked out by hand, run twice for determinism (VER-04, done).
- Streaming gates (VER-06, done): `euc_verify_bots::streaming` drives, flies and teleports a source through a generated streamed world on world partition, and checks pop-ins, holes, spawns per tick, teleport waits, lap-to-lap growth and leaks against world partition's target and hard limits; `drive_300`, `fly_500`, `teleport_random` and `circuit`.
- `budgets-sync` reads each row's target by unit (`Quantity::parse_all`, one tokenizer for budget cells): the first number in the hard limit's unit, or a count cell's only number; `k`/`M` scale counts; a ` / ` before a word means per; an unread target is a printed note and the hard limit stays enforced (VER-12, done).
- The net soak's desync row compares every replicated component, and the unfired-shot row has a run-level fault (VER-13, review).

**To do**
- **Now (P2, the one unmet row):** goldens and screenshot gates for a game; a CI step for the gates (no workflow runs `euc-verify` or a nightly schedule); filling the 249 empty baselines with samples; gates opting into quarantine; goldens per extra GPU class.
- **P1:** replay goldens for a P1 game (waits on the game).
- **P3:** the HUD in the bot observation, the economy detector, the net soak driver, 16-client soak and the hit-registration cases over the network, fuzz and mutation workers, hidden variants.
- **P4 (v2):** streaming gates (300 km/h drive, hitches, memory slope), visual-bug classifier.
- **P5–P6:** city traversal bots, 150-client soak.
- **P7 (v3):** flagship soaks.

### Build and ops

#### 50. Build system: `euc_build`, `xtask` (L5)

Roadmap: P1 **v1** · P2 ↑ · P3 ↑ · P4 v2 distributed builds · P5 ↑ · P6 ↑ · P7 v3

**Done**
- Cargo workspace; `xtask check-deps` (layers and peers from `engine/layers.ron`, shared with the plan validator; BUILD-05, done), `check-settings`, `ci`, `package`, `repro`, `budgets-sync`.
- `deny.toml`; `.github/workflows/engine.yml` (fmt, clippy, tests, layer check, cargo-deny), run by hand only, since the account has no Actions minutes (`xtask ci` is the check before a merge); `playtest.yml` for archives.
- `euc_build` names the required checks.
- Edition 2024 across the workspace, with the 2021 format style kept (BUILD-06, done); `collapsible_if` is fixed and denied like every lint, and the workflow runs `xtask ci`.
- `xtask ci` runs `engine/ci/pre-merge.ron` through `euc_build::run_pipeline`, stops at the first failure and writes a `CiReport`; `ci --affected` tests only the crates a change reaches (BUILD-08, done).
- `engine/ci/nightly.ron` runs every Nightly gate through `euc-verify run --trigger nightly --all` (`xtask ci --pipeline ci/nightly.ron`); nothing schedules it yet.
- Build profiles in `engine/ci/profiles.ron` (`dev`, `headless`, `client-ship`, `server-ship`) and `xtask build --profile`, which refuses an editor or tools feature in a shipping profile and a client or tool crate in a `server-ship` build, and puts sccache in front of rustc when it is installed (BUILD-07, done).
- `xtask hot-build -p <plugin>` builds a plugin crate's library in the dev profile, copies it under a name of its own in `target/hot/` and reports the build fingerprint read back out of it; `xtask check-hot-reload` lints plugin crates for statics, thread-locals and `'static` borrows; `xtask codegen` and `xtask schema` run the codegen steps in order and name the crate and spec of any tool not built yet (BUILD-09, done).
- a changed `Cargo.toml` selects xtask under `--affected`, and the manifest cross-check runs offline (BUILD-23, review).
- a peer edge across two layers is refused by the layer map and the layer check alike (BUILD-25, review).

**To do**
- **P1 debt:** the layer map checked against `cargo metadata`; the editor, console and cook-worker profiles; the build-time baseline; the schema, cvar and bindgen tools the codegen driver runs; advisories and `cargo-vet`; forge hook; agent surface.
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
- Manifest format 2 records each `.mpak`'s Merkle root; `verify_install` checks mpaks through their roots and signatures (PKG-01, done).
- A pipeline `Package` step and `xtask ci --pipeline`; `package_pack` and `package_verify` agent tools signed with a per-run dev key (PKG-02, done).
- The `package_*` agent surface lives here behind the `tools` feature; `euc_engine_mcp` registers it (PKG-12, done).
- A `package_*` path argument is plain `/`-separated names, with no root, drive or UNC prefix, `..`, `\` or `:` on any OS, and must resolve through links under the project root (PKG-20, done).
- A link inside a packed folder (runtime, content, PSO, notices) whose target is outside that folder fails the pack, and nothing is copied from it (PKG-21, done).
- `euc-package package --target linux-server`: the dedicated server's OCI image layout and `images/server.json` with blake3 and sha256 digests, user 65532, the binary as entrypoint, the UDP port, a feature proof from the build's closure, and a static binary required unless `package.server_base_image` names a base (PKG-03, done).
- Playtest archives with cooked content were built by `playtest.yml`, run by hand; the workflow moved out with the games.
- A link to a folder inside a packed folder is refused by name, and notices read a dependency's licence file only from its own folder (PKG-22, review).

**To do**
- **P2:** the first-launch hitch gate on the reference GPU; a warm-up that lasts past the first launch (needs RHI's on-disk cache); signature check during warm-up; loading-screen progress; Epic adapter.
- **P3:** assembling a dynamically linked server onto `package.server_base_image`; deterministic layer compression; pushing to a registry.
- **P4:** delta applicator and patching.
- **P5:** console targets, certification reports, mod packer; real code signing, notarisation and a store upload (needs a person with certificates and accounts, PKG-05).
- **P6 (v2):** live patch at a cell boundary with a mount swap, DLC entitlements.
- **P7 (v3):** streaming-host image, multi-store patch automation.

#### 52. Telemetry and live ops: `euc_telemetry` (L5)

Roadmap: P1 S reads local crash reports · P2 ↑ · P3 **v1** uploads · P4 ↑ · P5 ↑ · P6 v2 live ops · P7 v3

**Done**
- Reads diagnostics' `CrashReport` (`find_reports`), with the build id and session from the report, and maps it to a `CrashUpload`; its own report type and text parser are gone.
- The registry loads a game's cooked `telemetry/events.ron` after the engine's events; the game client forwards each settings commit as `settings.applied`.
- HTTPS upload: `HttpsTransport` over `euc_tls` (rustls with ring), checked against the OS trust store or PEM roots, behind the `https` feature (TELE-03, done).
- Compressed batches: one zstd frame of the batch JSON through `euc_compress`, the spool keeping JSON, ingest refusing an oversize frame from its header, and a JSON fallback on 415 (TELE-09, done).
- Consent and region at ingest: uploads declare consent and the account's residency region in headers; ingest drops what the consent does not cover, refuses regions it does not serve (421) and bad headers (400), keeps each region apart, needs crash consent, and expires by each region's retention; the signed policy document's format and checks; an invalid region pauses uploads and a region change loses nothing (TELE-10, done). Crash reports without consent where a region allows it are TELE-14.
- The spool is purged on consent withdrawal: one rule, run at once on every consent change, on the kill switch and when an uploader is attached, with `*.tmp` files removed and consent read again before every request and spool write; a crash neither sent nor spooled keeps its local report (TELE-15, done).
- Crash reports before the player chooses (TELE-14, done): `Consent::Unasked`, written only by a true first launch and never offered, so a lost, reset or roamed value reads as `none`; a minimal crash (no message, no session) goes only while the signed config lists the account's region, and ingest stores it only under the region's signed `crashes_without_consent`; choosing Nothing removes what is spooled.
- Network and session events (TELE-04, done): `net.stats`, `net.connect`, `net.disconnect`, `net.prediction`, `net.server`, `online.session` and `online.error`, every code-like prop a closed list checked at build and at ingest; a client reports its own link at `telemetry.perf_hz` under consent and a server reports all links together at 1 Hz with bots apart; the reporters take plain numbers, so telemetry links no networking crate without its `net` feature.
- refused telemetry batches are dropped and counted, not spooled (TELE-21, review).

**To do**
- **P1 debt:** a crash-free figure across closed playtests that return their reports (needed for the P1 and P2 exit criteria).
- **P3 (v1):** event registry and sink, consent, upload and ingest, symbolication, remote config, perf and session events.
- **P6 (v2):** experiments, heatmaps, alerts, regression tasks.
- **P7 (v3):** the same at flagship scale.

---

## Cross-cutting items waiting on a decision

- **Licences not chosen:** OpenUSD (blocks USD import), DirectStorage SDK (optional Windows IO backend).
- **Reference hardware:** budgets in every spec are unmeasured; GPU numbers so far come from lavapipe (a software rasteriser).
- **Miri:** not published for toolchain 1.99.0, so ECS and the audio queue have not run under it.
