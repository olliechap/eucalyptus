# Runtime kernel (`euc_kernel`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-19 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | core |
| Layer | L0 Foundation |
| Crate(s) | `euc_kernel`, `euc_kernel_macros` (`#[plugin]`, `job!` helpers), `euc_client` (the game client, at L5: see [Game client](#game-client)), `euc_server` (the dedicated-server host, at L5: see [Dedicated server](#dedicated-server)) |
| Depends on | [memory](memory.md); [platform](platform.md), [math](math.md) and [reflection](reflection.md) as assumed peer L0 edges (see Interface requests) |
| Used by | Every runtime module (all parallel work is kernel jobs); [ecs](ecs.md) executor; [diagnostics](diagnostics.md) (implements the `ProfilerHooks` trait; diagnostics depends on the kernel, not the reverse); apps and editor through `App`; games through `euc_client`, which opens their window and runs their frames |
| Phase first needed | P1 (v1), v2 by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** A priority job pool: four FIFO lanes, most urgent first. `JobHandle::wait` runs queued jobs while it waits, so nested waits cannot starve the pool, and a job that panics reaches its waiter while the worker survives. A pool dropped on one of its own workers, because a job held the last reference, joins none of its workers (that one cannot be joined, and in the deterministic mode it holds the turn the others wait for): each finishes its job, finds the queue shut down and ends on its own (IO-12). Every job runs under its `JobDesc::tag` (`euc_memory::with_tag`), so its allocations are charged there, and `App::run_server` owns the process's memory frame and ends it once a tick (KERN-37, done). A fixed `TickClock` (default 120 Hz) that produces at most eight ticks per frame and counts the ticks it drops. `App` plugins with missing-dependency and duplicate checks. `AppMode` is `Windowed`, `Editor`, `Headless`, `Server` or `Test`; only `Windowed` and `Editor` present (`AppMode::presents`), and `add_plugin` refuses a plugin whose `needs_presentation` is true in the other modes (`KernelError::PresentationInHeadless`), so a server cannot pick up a window, GPU or audio-device plugin by accident. No engine plugin needs presentation yet: the renderer, audio device and UI are not `EnginePlugin`s. A `FrameLoop` that runs phase callbacks in phase order each frame, with `Tick` callbacks once per fixed tick. `FramePacer` (caller-supplied time) and ordered `for_each_chunk`. `Stopwatch` is the wall-clock stopwatch for profiling in code that runs on the fixed tick, where `Instant::now` is linted against (never fed into sim state). The `ProfilerHooks` trait: `JobSystem::set_profiler` installs one, and the pool calls it on job begin and end (with name and priority), wait begin and end, worker park and unpark, and each frame `App::step_frames` runs; with none installed a job costs one relaxed atomic load. `JobSystem::zone(name)` opens a named zone through the hooks' `zone_begin` and `zone_end` until its guard drops, for spans of work that are not one job (animation's `euc.animation.*` steps); without a profiler it allocates nothing. `JobSystem::scope` spawns jobs that borrow the caller's data and returns only when all of them have finished, running queued jobs while it waits, and resumes a job's panic in the caller after the rest finish; `join` runs two closures on it. Its `unsafe` (erasing the job's lifetime, as `std::thread::scope` does, and a `MaybeDangling` wrapper that holds the scoped closure inside the pool's job, so that no reference the closure borrowed is still an argument of a running call once the scope may return) has `// SAFETY:` comments, unit tests and a Miri run. A profiler hook that panics cannot break that: the pool catches a panic in `job_begin`, `job_end`, `wait_begin`, `wait_end`, `park` or `unpark` where it happens (the panic hook prints it and the pool carries on), so `Job::run` never unwinds and never drops a job unrun, a worker survives it, and `scope` returns normally; a drop guard in `scope` also finishes the wait if anything unwinds out of it, so `scope` cannot unwind while a job is pending (`scope_survives_a_panicking_profiler`, `scope_guard_finishes_the_wait_on_an_unwind`). A panic in `frame_mark`, `zone_begin` or `zone_end` still reaches its caller. CI's Miri step runs the `scope` tests (`xtask miri`, on the nightly it pins), and may not be skipped when a change touches `euc_kernel/src`. `AppStates<S>` is the app state stack (item 21) over a game's own `AppStateKind` enum: `push` covers, `pop` and `replace` exit, `entered` and `exited` hold until `next_frame`, and `in_state` and `in_stack` are its run conditions. `JobSystem::with_mode` takes a `JobMode` (item 16): `Deterministic` runs one job at a time in spawn order on one FIFO lane, priorities ignored, and runs a job spawned from inside a job there and then, so jobs end in the same order at any worker count, and `single_thread: true` runs them all on the spawning thread; `Shuffle { seed }` keeps one queue with no workers and runs jobs on the threads that wait for them, drawing each from a seeded `euc_math::Rng`, so the order is legal, random and the same for the same seed (a job nobody waits for runs when the pool drops). Job IDs are not exposed yet; the tests record their own. `AppDesc::from_settings` reads `kernel.workers` (0 is the core count minus 2), `kernel.tick_rate`, `kernel.max_catchup_ticks`, `kernel.max_frame_dt` (frame time beyond it is dropped and counted), `kernel.max_time_scale_nudge`, `kernel.deterministic` and `kernel.shuffle_seed` (above 0 picks the shuffle mode) from resolved settings; all seven rows are live. Apps boot from them (KERN-23): `kernel_settings(config, session)` resolves the built-in `runtime-kernel.settings.ron` (`KERNEL_SETTINGS`) over a game's `config/runtime-kernel.ron` and layers a session's values last, checked as a session's are, and `AppDesc::from_game_config` turns that into an `AppDesc`. A new game's program (the new-game flow's `src/main.rs`) builds its Simulate app, its `PieGame` tick rate and its window's `ClientDesc::kernel` that way; the client's job pool takes `kernel.workers` and the job mode from it (a shuffle seed runs the window deterministically, since nothing waits for its streaming jobs). Play passes `Session` settings as `--pie-setting key=value` (`PieArgs::settings`); the kernel checks only the keys in its `kernel.` prefix and leaves another module's to it. A headless session's kernel is `SessionKernel::from_desc` over the catalogue's values with the session's last: its world's pool is always deterministic, and `kernel.shuffle_seed` above 0 shuffles it (`kernel_status` reports the seed); the sandbox keeps its own tick rate. A packaged game reads no `config/` folder yet, so it keeps the defaults. Latency markers (item 12): `FrameLoop::mark(point, t_ns)` records `InputSample`, `SimStart`, `SimEnd`, `RenderSubmit` and `Present` for the frame, and `last_markers()` returns the last finished frame (it finishes on present, or when a point comes round again). The kernel reads no clock: `App::set_latency_clock` gives `step_frames` the time for the sim points. The client marks the input sample in `begin_frame`, and the render submit and present in `render`, from `euc_platform::now_ns` (`Client::latency`); a game that steps its own sim marks it with `Client::mark_latency`. `euc_diagnostics::publish_latency` sets the seven `euc.kernel.latency.*` gauges (`LATENCY_METRICS`). The frame-pacing hook (RHI-07): `FramePacingHook` (`sleep` before input sampling, `marker` for each marker) registers on a `LatencyLog` or with `FrameLoop::set_pacing_hook`, and `step_frames` calls `LatencyLog::pace` before each frame's phases. The RHI's `FallbackLatency` implements it. `LatencyPoint::GpuDone` is marked with `LatencyLog::mark_gpu_done` on one of the last four submitted frames, without finishing a frame; `last_gpu_done` is the newest frame with every marker, and diagnostics publishes its span, `euc.kernel.latency.submit_to_gpu_done_us`, with the others. Photon time is not built.

**Done (Play protocol).** `euc_kernel::pie` is the protocol between the studio's Play and a game (editor-shell (studio) EDSHELL-D12). `PieArgs` takes the `--pie` flags out of a game's command line. `Hello`, `status_line` and `bye_line` write the lines a game prints on stdout. `PieLink` reads the studio's commands from stdin on a thread, and the end of stdin means stop. `TickGate` lets a fixed-tick loop pause, resume and run single steps. It writes its JSON by hand, so the kernel gains no dependency. `PieGame` is the game's side of Play in one call, so every game gets it from the engine: it writes the hello from the flags and what the game says about itself (name, tick rate, notes, its own start, whether it can start at the camera or open the studio's level), runs Simulate's fixed-tick loop with pause, step, status and stop, and says bye. A game supplies a `PieSimulation` (start where the flags ask, step one tick, report its state as JSON); an `App` is one, stepping its `Tick` phase. A game with a window passes it to `run_with_window`, and the studio's stop ends the process until the window takes pause and step; a game with no window simulates in Standalone too and says so. Every game the new-game flow makes uses it.

**Done (game client).** `euc_client` runs a game's window, so every game gets one from the engine ([Game client](#game-client)). `euc_client::run(desc, make)` owns the winit event loop. `Client::open` opens, in order, the player's settings (`euc_settings`, in the save folder named after the program, with the rows the game honours), the window as their display settings say or at a fixed size (`euc_platform`), the GPU device for it and its swapchain (`euc_rhi`), the package's first-launch PSO warm-up (`euc_package::prewarm`), the first launch's quality pick from the GPU probe, the renderer with the standard features (`Features`: skinned characters, materials with the standard surface material, lighting, the analytic sky and height fog, particles, post and the UI), input with the game's actions and the menus' bridge (`euc_input`, `euc_ui`), the game's content, and sound on the output device or headless (`euc_audio`). The game is made in the client, the client applies the player's settings (each feature reads its rows from the module settings files through them), and then the game starts. Each frame the client hands the game itself (`Game::frame`): the game steps its world, submits its UI and draws with `Client::render`. The client pushes the window's input (raw mouse motion only while the cursor is captured), resizes the swapchain, tells sound about focus, mixes headless sound, and carries out the Settings screen (`run_settings`). A screenshot run (`ClientDesc::offscreen`) draws offscreen with the defaults, and `Client::shot` saves a settled frame as a PNG. `ClientArgs` takes `--size`, `--silent` and `--shot`, `content_source` finds a game's content (its variable, then the cook's `content.mpak` beside the executable or in a macOS bundle, then the crate's `content/`) and `Client::content` opens it as the asset pipeline's `Content`, which loads from either with the same calls (`Audio::load_bank` reads a bank and its sounds through it), and `EmptyScene` is the lit ground, box and orbiting camera a new game shows until it draws its own. Play's Standalone opens the same window through `PieGame::run_with_window`. Every game the new-game flow makes runs on it and name their content through `content_source`. Tests: `euc_client/tests/client.rs`, on a headless device.

**Done (diagnostics overlay, DIAG-06).** The client draws `euc_diagnostics`' overlay pages with `euc_ui` over the game: a panel of the page's title and one row per metric (name, value and a 120-frame sparkline) on a HUD screen of its own in the game's tree, so it never takes focus. `Client::update_ui(ui, cx, dt)` adds or updates the panel, updates the tree with the frame's menu input and submits it; `Client::overlay_ui(ui)` only adds the panel, for a game that updates and submits its tree itself. A game that draws no UI tree shows no overlay. The client owns the overlay's `Metrics` and `MetricRegistry` (`Client::metrics`, `Client::metric_registry`): `begin_frame` publishes the frame time, FPS and the latency gauges, the memory gauges twice a second while the memory page shows, and samples every page; a game publishes its job pool's gauges there. The overlay key (`ClientDesc::overlay`, `OverlaySettings`) cycles frame, memory, jobs, net and off, and does not reach the game's actions (`Client::push_input`). `ClientDesc::new` starts it hidden so screenshots stay the same; a game passes `OverlaySettings::from_lookup` of its config to start on `diag.overlay`'s page. Test: `overlay_draws_frame_page_rows`.

**Done (2D games).** The game client honours the render pipeline: `ClientDesc::pipeline` (or `ClientDesc::two_d()`) picks `forward2d`, and the client then adds the renderer's pixel canvas instead of the 3D world features. `Features` holds `world: Option<WorldFeatures>` (characters, materials, lighting, sky, particles, post), `canvas: Option<Canvas2d>` and the UI; `Client::render_2d` draws the canvas with the UI on top, and screenshots work for both. `EmptyCanvas` is the starter scene a new 2D game shows until it draws its own. A game can have both: `ClientDesc::two_d_with_world()` keeps `deferred` with the world features and adds the canvas over them (`ClientDesc::canvas`, `Canvas2dFeature::over_world`, `FEATURES_WORLD_2D`). Each frame the game either submits an overlay canvas frame and draws the world with `Client::render`, so text boxes and menus sit over the 3D scene, or submits a whole canvas frame and calls `Client::render_2d`, which covers the world. `two_d()` and 3D-only clients are unchanged. A GPU test checks a quad over the lit starter scene and a whole frame covering it. A 2D game's voxel view was the first user.

**Done (2D builds, KERN-16, done).** `euc_client` has a `world` feature, on by default, that turns on the 3D world features and everything only they need: characters, materials, lighting, the sky and fog, particles, post's world handle, `EmptyScene`, `shading_models`, `FEATURES`, `FEATURES_WORLD_2D` and the materials' first-launch PSO warm-up (`euc_package` with `prewarm`). A 2D game depends on `euc_client` with `default-features = false`: its client links the canvas, the UI, input, sound, settings and telemetry, and no characters, materials, lighting, sky, particles, geometry, weather or physics (`rapier3d` left the closure). `Client::open` and `Client::headless` refuse `deferred` and `visbuffer` in such a build before a window or device exists, with `NO_WORLD`. `euc_post` stays in the 2D closure because the player settings' session locks read its profile rules. `xtask check-server` also checks the lean builds in `server::LEAN` (the 2D client's closure, and that none of its own dev-dependencies turns one of its features back on, since `--all-targets` builds them), and the pre-merge pipeline lints `euc_client` with no default features (`clippy 2d client`). Tests: `tests/client_2d.rs` runs in both builds; `tests/client.rs` needs `world`.

**Done (2D builds without the importers, KERN-18, done).** `world` also turns on `euc_asset_pipeline`'s `mesh` feature. Without it the 2D client's closure has no glTF, FBX or OBJ importer, no `meshopt`, and no collider cook (`euc_physics_cook`, `parry3d`); `euc_renderer` reaches the pipeline for cooked textures and PNG encoding only, with `mesh` on just for its preview tests. `server::LEAN` forbids those crates in the client's and the pipeline's rows.

**Done (a lean 2D client links neither post nor TLS, KERN-19, done).** `euc_settings`' `SessionLocks::from_post_rules` is behind its new `post` feature, which `world` turns on, so `euc_settings` no longer pulls `euc_post` into a 2D client. `euc_client` takes `euc_telemetry` without default features and has its own `https` feature, in the default set, that turns on telemetry's HTTPS upload: a 3D game keeps it, and a client without default features uploads only over the loopback transport, or not at all, and links no `euc_tls`, `rustls` or `ring`. The client's `server::LEAN` row now forbids `euc_post`, `euc_tls`, `rustls` and `ring` too.

**Done (headless shots, canvas restore and GPU frame time, KERN-17, done).** `run` with `ClientDesc::offscreen` (a `--shot` run) makes no event loop and no window: it builds `Client::headless` and steps the game's frames until it returns false, so a screenshot works on a machine that cannot open a window; Mesa's lavapipe (`mesa-vulkan-drivers`) is enough for that, as the GPU tests already fall back to it. A lost device no longer blanks a 2D game: the client builds the new canvas feature from the game's existing `Canvas2d` handle (`Canvas2dFeature::with_canvas`, `over_world_with`) and calls `Canvas2d::reupload_all`, so the game's clone and its texture ids stay valid. A headless client recovers onto a device that keeps its pipelines in memory, as it started, so two in one process never share the program's pipeline cache file. While the renderer times passes, the client publishes `euc.frame.gpu_us` (the sum of the newest timed frame's passes), and the overlay's frame page shows it beside the CPU frame time; with timing off the gauge is absent and its row shows as not measured (`—`, no sparkline). Tests: `tests/client_2d.rs` (`offscreen_run_draws_without_an_event_loop`, `canvas_handle_survives_recovery`, `gpu_frame_gauge_is_published`) and `tests/client.rs` (`canvas_overlay_survives_recovery_over_the_world`).

**Done (shots after play, several shots and replayed input, KERN-20, done).** `ClientArgs` reads `--shot PATH --shot-at N` or `--shot PATH@N` (repeatable, each with its frame; digits after the last `@` only, so a path may hold an `@`), `--replay FILE` and `--record FILE`; a lone `--shot PATH` is the game's own settled shot, as before. `apply` hands them to `ClientDesc::shots` (`FrameShot { path, frame }`, sorted, two at one frame refused), `replay` and `record`. On an offscreen client with frame shots, `begin_frame` steps a fixed 1/60 s and counts frames (`Client::frame_index`, from 0); the first draw of a shot's frame saves it (`shot PATH (frame N)` on stdout), and `run` ends after the last, or fails naming the shot when the game stops first or a shot's frame ends without a draw (`frame N was not drawn (shot PATH)`), rather than spinning or shooting a later frame. `--replay` decodes an `euc_input::InputRecording` before the game starts and `Input::sample` feeds it one sample a frame from frame 0 in place of the devices, with `begin_frame` taking each frame's time from the gaps between samples, then the fixed step past its end; `--record` starts input's recorder and `Client::finish_run` writes the `.mrec` when the run stops, in a window or offscreen. Tests: `tests/frame_shots.rs` (two shots in one headless run land at their frames, a game that stops first fails, a frame the game skips drawing fails, a replayed session presses on the same frames and what it records replays the same, an unreadable replay stops the client), in both builds, and the argument parsing in `args.rs`.

**Built (films, KERN-51, review).** `--film DIR@FROM-TO/EVERY` expands to one frame shot for each picture (`DIR/frame_00120.png`, at most 10,000), so a scripted or replayed run is filmed in one go. `ClientDesc::shot_warm` (`--shot-warm N`, `all` for every frame) is how many frames before each shot are drawn, `FILM_WARM` = 8 for a film and every frame for `--shot`. Every frame is still played on the fixed step, and textures still stream; `Client::render` returns without drawing on the others, and waits for materials before it draws. `Client::draws_this_frame` tells a game which kind of frame it is in. State that lives only on the GPU (particles, temporal history) moves on only in drawn frames. A shot's folder is made if it is missing. Tests: `a_film_plays_every_frame_and_draws_only_near_its_pictures`, `a_film_is_a_run_of_shots`.

**Done (phase 3 network phases).** `FramePhase` gains `NetReceive` (before the frame's ticks), `PostTick` (once after them) and `NetSend` (after `PostTick`), in the spec's order. `FramePhase::priority` maps input and network phases to `Critical`, simulation to `High` and the rest to `Normal`; `is_latency_critical` and `phase_job` give latency-critical work its job description. `App::step_net_ticks` runs a server or headless networked loop: `NetReceive`, `Tick`, `PostTick`, `NetSend` per tick. `TickTime { tick, fraction }` with `TickClock::now`, fractional-tick conversion and `rewound` for lag compensation. `TickClock::nudge_time_scale` clamps to `1 ± max nudge` (default 0.05, the `kernel.max_time_scale_nudge` default and the top of its range, by delegated review on 2026-11-06 with NETC-01; servers set 0), and `App::clock_mut` exposes it to clock sync. Transport's `TransportPlugin` uses the network phases.

**Done (agent surface).** The `kernel` namespace (KERN-09) reads and drives the kernel of each headless session. Every session owns a headless `App` (deterministic single-threaded job mode) beside its world, and its world's systems run on that session's deterministic pool. `kernel_status`, `kernel_job_stats`, `kernel_latency` and `kernel_plugins` need `world.read`; `kernel_pause`, `kernel_resume`, `kernel_step_ticks`, `kernel_step_frames`, `kernel_set_tick_rate` and `kernel_set_time_scale` need `session.manage` and go to the audit log like every call. A session opens paused (EMCP-D6): its frames still run but tick only once resumed, and `kernel_step_ticks` (like `session_step`) advances it either way. The tick rate is also a `TickRate` world resource, so a system's step is `1 / rate`. A headless session marks only sim start and end, from a wall-clock stopwatch the world never reads. Job stats are the pool's totals; per-priority wait times, per-worker use, `kernel.top_jobs` and `kernel.invariants` are not built, since the pool keeps no per-job timings. The tool names use underscores (EMCP-D9). It lives in `euc_kernel` behind the `tools` feature, over an optional `euc_agent_surface` without `host` (KERN-14): `KernelSurface::new` takes the host's `SessionAccess`, `SessionKernel::headless` builds a session's kernel, which the host keeps and returns as a session part, and the pause and time scale an agent sets are the surface's own part of each session. `euc_engine_mcp` only registers it, and its kernel tests run unchanged against the real sessions (`tests/kernel.rs`). A build without `tools` links none of it.

**Done (window pacing and Play).** KERN-07. The client's frame time comes from a `FramePacer` on `euc_platform::now_ns`, capped at `MAX_FRAME_S` (`FramePacer::set_max_dt`; `restart` after a load). `ClientDesc::pacing` takes a `Pacing`: `Vsync` (the default, paced by the swapchain), `FrameCap(hz)`, where the event loop waits until `FramePacer::next_due` before the next redraw, or `Unlimited`. The game sets it, and when it shows the player's frame cap rows (`kernel.pacing` and `kernel.pacing_hz`, both live, player machine rows since SET-04; `euc_kernel::PACING_KEY` and `PACING_HZ_KEY`) `Client::apply_settings` replaces it: a cap of 0 Hz follows the monitor's refresh rate, and low latency paces with the display while the RHI's provider waits. The studio's Play reaches a game's window: `PieGame::run_with_play_window` says in the hello that the window pauses and steps, and hands the window the link; `ClientDesc::play(link, paused)` makes the client read pause, resume, step, status and stop each frame, through a `TickGate`. A game steps its fixed ticks by `Client::play_ticks(due)`: all of them while running, none while paused and exactly a step's ticks, while its frames go on. Stop closes the window, and `run` sends the last status and the bye (`stopped`, `quit` or the error). `client_pauses_and_steps_under_play` drives an offscreen client with a scripted link. The manual check (Play a game in Standalone from the studio and pause and step it) needs a person with a display.

**Done (eject and possess).** For SHELL-01. `PieCommand` gains `eject` and `possess`. A game whose window can leave the player's camera says so with `PieGame::window_ejects(true)`, and the hello then carries `"eject":true` (it is left out otherwise, so an older studio reads the hello as before). The window answers with a `camera` line, `{"pie":"camera","ejected":true|false}`, each time the camera changes. Ejecting does not pause: the game keeps ticking unless the studio pauses it too. The game owns its camera, so the client only tracks the state: a game reads `Client::play_ejected()` and draws from a free camera while it is true, leaving the player's camera where it was for possess. The same scripted client test checks eject and possess. No game honours eject yet (the templates use `run_with_window`), so the studio's button stays disabled for them, with the reason.

**Done (`LateLatch` phase, INPUT-02).** `FramePhase::LateLatch` runs after `AgentSync` and immediately before `Extract`, at `Critical` priority, and `App::step_frames` marks the new `LatencyPoint::LateLatch` (between `SimEnd` and `RenderSubmit`) as it starts, when a latency clock is set. `LATENCY_SPANS` gains `euc.kernel.latency.input_to_latch_us`, published by diagnostics with the others.

**Done (`AgentSync` phase, MCP-05). `FramePhase::AgentSync` runs once a frame after `NetSend` and before `Extract`, at `Normal` priority, and after `NetSend` in each `App::step_net_ticks` tick. The engine MCP's sync lane drains agents' world-touching calls there, off the network path.

**Done (server loop, KERN-10, done).** `App::run_server(clock, stop, on_tick)` runs a server or headless app's tick loop on an injected `LoopClock` (`euc_kernel/src/server.rs`). `SystemLoopClock::new(now)` reads the given clock (a server passes `euc_platform::now_ns`, the one the client hands to `set_latency_clock`, so the kernel still reads no clock of its own) and sleeps with `std::thread::sleep`, with no spin; `ManualLoopClock` moves only when told, through a `Clone + Send` `ManualTime`, for tests and for servers run faster than real time. Slot *s* is due at `origin + ⌊s × 10⁹ / hz⌋`, in `u128` with saturating adds, so deadlines never drift, and every reading is latched so time never goes back. After a stall the loop runs at most `kernel.max_catchup_ticks` ticks back to back and drops the older deadlines, staying on the original grid; drops go to each `TickReport`, the `ServerRunSummary` and `TickClock::dropped_ticks`. Each tick clears the callback log and runs the five network phases through the private `net_tick` that `step_net_ticks` shares, at time scale 1 (the nudge bound is set to 0), so phases see only tick numbers and the fixed `dt`. `TickReport { tick, start_ns, late_ns, busy_ns, dropped, overran, over_budget }` reaches `on_tick` after `AgentSync`; `busy_ns` is the tick's work from `NetReceive` to the end of `AgentSync`: thread CPU time when the clock has a thread clock (`LoopClock::thread_cpu_ns`; `SystemLoopClock::with_thread_clock(euc_platform::time::thread_cpu_ns)`, `ManualLoopClock::with_thread_clock` for tests; KERN-24), else wall time; `wall_ns` is always wall time, `cpu_time` says which, and `overran` is judged on wall time. The summary's p99 comes from a fixed log-linear histogram over the whole run (16 sub-buckets per power of two, at most 6.25% over, clamped to the max). `kernel.server_tick_budget_ms` (default 3 ms, 0.5 to 100) is read by `AppDesc::from_settings` and only reports. `stop` is checked before the first tick and before every sleep; a second call continues the tick numbers; presenting apps get `KernelError::ServerLoopInPresentingApp`. Nothing allocates per tick (`tests/server_alloc.rs`).

**Done (clock requests, NETC-13, done).** A phase callback asks for a time-scale nudge with `PhaseContext::request_time_scale_nudge(scale)`; the request goes into the frame loop's `ClockRequests` (the last request in a phase wins) and `App` applies it through `TickClock::nudge_time_scale`, clamped, after the phase, in `step_frames`, `step_ticks` and every networked tick. A nudge asked for in `NetReceive` changes the next frame's tick count. Netcode's client plugin uses it; game slow motion stays a separate factor, not this nudge.

**Done (parallel-for, KERN-21, done).** `JobSystem::parallel_for(range, chunk, f)` calls `f(index)` for every index, `chunk` indices per job. `JobSystem::parallel_chunks_mut(slice, chunk, f)` calls `f(offset, part)` for each `chunk`-long part of a slice. Both are built on `scope`. A chunk of 0 counts as 1, and work that fits in one chunk runs inline. With no workers (the single-thread deterministic and shuffle modes) the jobs run on the caller. A panic in one job reaches the caller after the rest finish. The crate docs have an example that fills an image by bands of rows. Tests: every index is visited once in each of the five pool configurations, the image matches in every mode and band size, and a panicking chunk is resumed in the caller.

**Done (parallel rows, KERN-22, done).** `JobSystem::parallel_rows(width, rows_per_job, buffers, f)` splits a `&mut [T]` or a tuple of two to four of them into row bands in step, through the `RowBuffers` trait, so a CPU frame kept as several per-pixel arrays is drawn by bands without `unsafe`.

**Done (smoke drawn at its gameplay volume, GAME-44, done).** `euc_client`'s `gameplay-vfx` feature (off by default) adds `draw_smoke(world, tick)` and `install_smoke_occluders`. The frame system `client.smoke_occluders` sets the occluder of the `Occluding` `euc_vfx::Emitter` on each `euc_gameplay::SightBlocker`'s entity to `smoke_volumes_at` at `sight_tick`, keeping its colour, so a client draws smoke where the server's sight stops. Test: `tests/client_smoke.rs`.

**Done (animated poses in the character draw, CHAR-18, done).** `euc_client`'s `world` feature links `euc_animation` and adds `write_character_poses` and `install_character_poses`: the `Extract` system `client.character_poses`, after `anim.palette`, writes each animated `SkinnedCharacter`'s `CharacterPose` from the pose drawn between ticks, in model space. A game installs it with `AnimationPlugin`. See the character-rendering spec. Test: `tests/character_poses.rs`.

**Review (crowd frames, CHAR-07).** With `world`, `euc_client` adds the crowd glue between animation and character rendering, which may not depend on each other: `bake_crowd_atlas` bakes a skeleton's clips into an `AnimTexture` at 30 Hz through animation's own `PhaseOnly::sample_pose` and `Pose::write_palette`, and `install_crowd_frames` adds the `Extract` system `client.crowd_frames`, after `anim.palette`, which keeps a `CrowdFrame` (clip key, phase drawn at the frame's `TickAlpha`, `ModelFacing`) on every `CrowdCharacter` entity exactly while animation runs it as a `PhaseOnly`. `WorldFeatures::crowds` is the feature's `Crowds` handle. For `TickAlpha` the crate gains a direct optional `euc_physics` dependency under `world`, which already linked it (`reviews/p5/next-wp-after-wpart15-ruling.md`, follow-up ruling). See the character-rendering spec. Test: `tests/crowd_frames.rs`.

**Review (population tiers, CHAR-29).** Natively, `world` also links `euc_population`, a target dependency left out of wasm32 because population does not build there. `install_population_tiers` adds `client.population_tiers` to `Extract`: an exclusive system with no anchor that writes each character entity's `CharacterTier` (character rendering's LOD table row) from its `PopulationMember.tier`, maps `Virtual` to `Minimal`, and leaves a game's `Player` alone. The game installs it beside `install_population`, `install_character_poses` and `install_crowd_frames`. Test: `tests/population_tiers.rs`.

**Done (zones stay on their thread, KERN-25, done).** A profiler `Zone` is not `Send`, so it ends on the thread it began on.

**Done (server loop soak, thread CPU time and metrics, KERN-24, done).** Busy time is thread CPU time on a clock with a thread clock (above). `euc_diagnostics::publish_server_tick` sets the `euc.kernel.server.*` metrics (`SERVER_METRICS`: ticks, dropped ticks, overruns and over-budget ticks as counters; the last tick, busy, wall and late time as gauges) from each `TickReport`, as a server's `on_tick`. `tests/server_soak.rs` holds `server_tick_soak`, an ignored release bench at 128 Hz on real time that measures tick start spacing against the jitter row; its reference-machine run is a person check (VER-20). The loop still sleeps with no spin: no spin margin or setting exists until the reference run shows plain sleep misses the row.

**Built (one job pool per game process, KERN-15, done).** `App::with_jobs` builds an app over a pool the process already runs, and `App::shared_jobs` hands it out; `euc_client::Client::app` builds the game's app on the client's pool, and a world shares it as `SimJobs(Arc::clone(client.jobs()))`, so a windowed game runs `kernel.workers` threads in all. Normal and Deterministic modes share the pool, the decode jobs taking their place in the deterministic spawn order; `JobMode::Shuffle` keeps a pool of its own for the app, since a shuffled pool runs only jobs someone waits for and nothing waits for streaming decode. An app asked for another mode, or for a worker count the pool does not run, is refused with `KernelError::JobPoolMismatch` rather than run on the pool as it is, and a deterministic app's jobs end in their own order while decode jobs share the pool (KERN-41, done). `DedicatedServerDesc::jobs` and `NetClientDesc::jobs` hand the headless hosts a pool: `Some` builds the app with `App::with_jobs`, so the game installs its world's physics with `PhysicsPlugin::with_jobs` on the same pool and a Deterministic host runs one pool, not two; `None` keeps `App::new` (KERN-43, done; test `euc_client/tests/net_hosts.rs` `deterministic_hosts_run_on_the_pool_their_worlds_share`).

**Done (plugin shutdown hook, KERN-27, done).** `EnginePlugin::shutdown` returns an optional `ShutdownHook` (`Box<dyn FnOnce(&mut App, Duration) + Send>`): `add_plugin` only borrows a plugin, so the app takes the hook after `build`, rather than calling the sketch's `shutdown(&self, &mut App)` later. `App::shutdown` runs the hooks once, in reverse plugin order, each given what is left of `SHUTDOWN_LIMIT` (2 s), and returns the plugins whose hooks ran; dropping an app that was not shut down shuts it down, except while a panic unwinds. `ready`, `finish`, the topological sort and logging jobs still running at the limit are not built; the pool drains when its last owner drops, which since KERN-15 may be the client and not the app. `euc_replication`'s server finishes a running replay recording in its hook, given at least `REPLAY_SHUTDOWN_FLOOR` (100 ms) even when earlier hooks used up the limit, and its drop stays the backstop.

**Built (the v2 pool's deque and record arena, KERN-11a, done).** Two crate-private building blocks, used by nothing yet (KERN-11b moves the `Normal` mode onto them): a fixed-capacity Chase-Lev deque of 8-byte job tokens (`src/deque.rs`, Lê et al. 2013's fixed-size form with its C11 orderings, no `resize`, a full deque refuses the push, no `unsafe`) and an arena of job records (`src/arena.rs`: chunks of 256 slots that never move, each slot a generation and state word moved by CAS so exactly one claim wins, a tagged Treiber free list shared by all threads and a per-worker `LocalFree` list). A reserved arena and deque allocate nothing (`tests/arena_alloc.rs`). Their atomics come from `src/sync.rs`, which is loom's under `--cfg loom`; the loom models (`tests/loom_deque.rs`, `tests/loom_arena.rs`) run in `cargo run -p xtask -- loom`, a ci step that runs them when the pool's lock-free files change, and the Miri step covers the new modules' unit tests. They are reachable from `tests/` only through the `#[doc(hidden)]` `pool_parts` module, which is not API.

**Built (the `Normal` mode on deques, an injector and the priority sweep, KERN-11b, review).** A `Normal` pool with workers keeps its queued jobs in the KERN-11a arena and passes tokens (`src/worker.rs`). Each worker owns one deque per `TaskPriority` (256 tokens each); a job spawned on a worker goes to its deque, and a job from any other thread, or one a full deque refuses, goes to the injector, one lock over a FIFO lane of tokens per priority. Every thread looking for work runs one sweep: for each priority from `Critical` to `Background`, its own deque (newest first), then the other workers' deques (oldest first) from a start drawn from its own `euc_math::Rng` stream (seeded by its index; a thread that is not a worker rotates its start), then the injector's lane. So a `Critical` job never waits behind queued `Normal` work (`critical_job_runs_before_queued_normal_work`). `parallel_for`, `parallel_chunks_mut` and `parallel_rows` from a worker push their parts to its deque, from another thread to the injector under one lock. Waking keeps KERN-36's rule (a push into an empty deque or an empty injector wakes one parked worker, and a worker that takes a job and sees more wakes the next); a worker counts itself idle, fences and looks at every deque and the injector once more before it parks on the condvar, and a pusher fences after its push before it counts idle workers, so a push is never missed. `reserve` sizes the arena and the injector's lanes; the deques keep their fixed size, since a thief may be reading one. `JobStats` gains `stolen` and `injected`. The ordered modes (`Deterministic`, `Shuffle`) keep their locked queue and loop unchanged. Tests: `tests/sweep.rs`; release benches in `tests/bench_pool.rs`.

**Still to do.** Work-stealing (the pool on the deques, KERN-11b), `spawn_after`, async jobs, pipelined frames, the render phases (`FrameUpdate`, `RenderRecord`, `Submit`), reading `kernel.max_time_scale_nudge` from settings, diagnostics implementing `ProfilerHooks` (DIAG-01: `euc_diagnostics::ProfilerHooks` is still a separate struct that wraps closures in Tracy spans), `#[plugin]`, `job!`, and the rest of this spec. For the game client: the kernel's `FrameLoop` under it (the client's frame is still the window's redraw; when it runs `FrameLoop`, the window installs `euc_gameplay::FramePresentationPlugin`, GAME-29), games stepping by `Client::play_ticks` (the new-game templates still call `run_with_window`), more than one window or view, and the templates' starter scenes (the empty scene stands in for them).

**Done (the client in a browser, PLAT-24, done).** In a `wasm32-unknown-unknown` build `euc_client::run` takes the page's `<canvas id="euc-canvas">` (or appends one), hands the game to the page's event loop with winit's `spawn_app` and returns at once; frames come from the browser's animation frames, the window keeps the page's size instead of the player's display mode, and the client's warnings, a game's error and a panic go to the browser's console. Offscreen runs and frame shots are native only. The kernel's `Stopwatch` and the diagnostics clocks read `web-time`, which works there. A job pool in a browser build starts no workers whatever it is asked for, so its jobs run inline on the page's thread in spawn order (KERN-32, done). A browser build turns off the client's `https` and `opus`, and turns `online` on only with the services' `online.web_origins` listing the page's origin (ONLN-26) (`docs/games.md`, "Browser builds"); `xtask check-server` resolves the client with `world`, `online` and `net` for wasm32 and finds no TLS or async runtime, a resolve and not a compile (KERN-39, done).

**Built (the first-frame mark, VER-52, done).** In a browser, `web::started()`, called at the client's first whole frame, sets the User Timing mark `euc:first-frame` (`performance.mark`) once per page, in every build, release included, and the client logs `euc: first frame quality <preset>, render scale <scale>`. `xtask web-budget` reads the mark's `startTime` as the time to first frame, and `xtask web`'s smoke checks that a page holds exactly one.

**Look features in the game client (KERN-28, KERN-29, done).** The client's material runtime registers the standard Surface, Masked and Translucent materials, so `PbrMaterialData` of any alpha mode adds (masked cards cut themselves and their shadows, double-sided ones draw their backs). An offscreen client forces post's render scale to `ClientDesc::shot_scale` (default 1, full resolution, over `r.post.scale` and dynamic resolution; `--shot-scale S` sets it, `None` keeps the settings), and the `shot` line prints the render scale.

**Scene spawning (KERN-30, done).** With `world`, `Client::spawn_scene(path, &SceneOptions)` imports a glTF, GLB, OBJ or FBX scene, uploads its static meshes' parts, its textures with mips and its materials as standard PBR instances (named `{path}/{name}`, so scenes sharing material names load side by side) once per path, removing what it added if the load fails, and spawns every mesh node at its world transform under the options' pose, with material overrides by name. The returned `SceneInstance` moves as one and despawns; skinned meshes are listed in `skipped`.

**Built (a spawned scene's own parts, KERN-54, review).** A `SceneInstance` keeps its file's node hierarchy and the clips that move nodes (shared by every spawn, `scene_rig.rs`), so a door, a lever, a drawer or a machine whose parts are rigid nodes needs no skin and no code that reads raw keys. `SceneInstance::clips` lists each clip and its length; `pose(scene, "open", seconds)` puts the nodes that clip has tracks for where it has them, and the nodes below them follow, so clips on different parts play together and a part stays where its last clip left it until `reset_pose`. `set_node(scene, "wheel", local)` moves one part from code, `node_local` reads its transform in its parent's space and `node_place` its place in the world, for nodes without a mesh too (where to hold a tool or start an effect). Only nodes that moved are placed again, with motion vectors, GI instances and texture streaming in step; `teleport` afterwards makes the change with no motion. Clips are sampled by `euc_animation` on `Skeleton::from_nodes`, so the keys, their interpolation and the 60 s limit are its own; a clip it refuses is listed in `skipped`. Limits: the game keeps the time (no blending, no events; a character's graph is `AnimGraph`); a parent scaled unevenly and turned loses the shear, as it does at rest. Test: `a_spawned_scene_poses_its_own_parts`.

**Batches without allocation (KERN-31, done).** `parallel_for` and `parallel_chunks_mut` queue their parts as jobs that hold no box and no completion: each part is a function pointer, a pointer to the batch on the caller's stack and an index, run under the same scope count and wait as `Scope::spawn`'s jobs, in the same lanes and order, so the deterministic and shuffle modes order them as before. Scoped jobs of every kind have no completion, so `Scope::spawn` allocates one box per job instead of two allocations. A finished scope's state goes back to a pool of at most 64 kept states (`SCOPE_STATES_KEPT`) once no job holds it; the scope's end waits for the last job to drop its clone, which it does at the next step after lowering the count. `JobSystem::reserve(queue_depth, scope_states)` sizes the queue lane batches use and makes the kept states up front, and returns once every worker thread has started (a thread's start allocates in the standard library). Once a pool is reserved for a batch's peak queue depth (the most parts queued at once, nested batches' parts included) and nesting (the most scopes at once), that batch allocates nothing, from the first one on and however the threads are scheduled, at 0 and 3 workers and in the ordered modes (`tests/scope_alloc.rs`; `euc_physics`'s `tests/batch_jobs_alloc.rs`). Without a reservation the lane and the kept states grow to the peaks the pool has met, so a batch that queues deeper or nests wider than any before it allocates for the growth. `JobSystem::reserved` reports the largest reservation granted on a pool, both counts 0 if none, so a caller that keeps a pool reserved can check it did (BEH-23).

**Every scoped path on a reserved pool (KERN-34, done).** `Scope::spawn` holds a closure of at most 64 bytes (`INLINE_JOB_BYTES`), aligned to at most 16, in the queued job itself, with no box; a larger one is boxed and counted in `JobStats::boxed_spawns`, and `Scope::spawn_inline` makes that a compile error instead (the ECS's waves use it). `parallel_rows` queues its bands as one batch on the caller's stack, as `parallel_chunks_mut` does, and `RowBuffers` is sealed. `JobSystem::reserve` takes a `Reservation { queue_depth, scope_states }`, clamps it to 16 MiB of queued jobs (`MAX_RESERVED_QUEUE_BYTES`; 64 KiB under Miri, KERN-55) and 64 states, never panics, and returns what it granted. On a reserved pool every scoped path then allocates nothing: batches, row bands and spawned jobs (`tests/scope_alloc.rs`), and an ECS wave's jobs (`euc_ecs`'s `tests/wave_alloc.rs`; the wave's own lists and prepared calls are ECS-33). A queued job is 128 bytes (64 before KERN-34). API changes in KERN-34: `JobStats` gains a public field (`boxed_spawns`), so a struct literal of it outside the crate needs it too; `RowBuffers` is sealed, so no type outside `euc_kernel` implements it; `reserve` takes a `Reservation` and returns one, and `reserved` returns a `Reservation` where it returned a tuple.

**A small scope's wake and wait (KERN-36, done).** A scope's caller with nothing left to run looks for its jobs' end 256 times, with spin-loop hints between (on a pool with workers and more than one CPU), before it parks on the scope's condvar, whose wake-up was the 200 µs floor of a small scope. `parallel_for`, `parallel_chunks_mut` and `parallel_rows` queue their parts under one lock in the `Normal` mode, and the queue counts its parked workers: only a job queued into an empty queue wakes one, and a worker that takes a job and leaves more wakes the next. A 32-job scope on 3 workers takes about 20 µs back to back rather than 257 (`tests/scope_wake.rs`, ignored, release); the ordered modes queue and run as before.

**The engine's networked hosts (KERN-35, done).** Both hosts own their network telemetry driver from `euc_telemetry::net` and step it once a tick, after the endpoint's poll, with what that poll produced. **Client:** `euc_client::NetClientLoop` (the client's `net` feature, on by default; a client without default features still links no networking crate) is made by `connect(NetClientDesc, source)` from a bound client endpoint and the connect token online services hand the player; it connects on transport's clock and runs transport's plugin, replication's client, netcode's client (with the game's input source) and the client world's schedule (`CLIENT_SCHEDULE`, `Tick` order 0) on a headless kernel `App` of its own. The game calls `frame(dt, &client.telemetry)` once a frame; after the frame (whose `NetReceive` polled once) the loop steps its `ClientNetTelemetry` with that poll's events, netcode's `PredictionStats` and the world's `InterpolationClock`. `quit` disconnects with `DisconnectReason::Closed`, flushes the goodbye, polls once more so `net.disconnect` is reported, and shuts the app down; a loop dropped without `quit` still closes its connection, unreported. **Dedicated server:** `euc_server::DedicatedServerHost` (its own crate since KERN-38, done; see [Dedicated server](#dedicated-server)) builds a headless `App` in `AppMode::Server` with the game's bound server endpoint behind transport's plugin, replication's `DedicatedServer` plugin, netcode's server plugin and its `LocalSeats` (`local_seats` opened at start), and the world schedule (`SERVER_SCHEDULE`), and runs on the server tick loop (`run`, over `App::run_server`; `step_ticks` for tests). It opens its `TelemetryClient` from `ServerTelemetryDesc` (the operator's `telemetry.*` settings, the registry and the build) with `SessionId::for_this_run()`, which the desc cannot override, and steps a `ServerNetTelemetry` in `NetReceive` at order 5 (`SERVER_TELEMETRY`), after `transport.poll` and before replication's and netcode's receives. Neither host makes a key or reads a token's contents: the game binds the endpoint with its key and passes the token it was given. The server host lives in `euc_server` (L5, side `server`, a peer edge to telemetry; `reviews/kern38-euc-server-shape-ruling.md`): it must sit at or above telemetry's layer to own a `TelemetryClient`, and the game client is a client crate a server may not link. Its closure is the one telemetry's former `server_host` feature had (telemetry with `net`, transport, netcode, the kernel, the ECS, input and replication), so no package is added to a server's build; `euc_telemetry` no longer has a `server_host` feature, and its `net` names only transport and netcode. No host links an async runtime (`xtask check-server`). Tested in `euc_client/tests/net_hosts.rs` over transport's in-memory loopback: a server host with two local seats and a client loop run 300 ticks at 60 Hz with telemetry on; the client sends `net.connect`, `net.stats` and `net.prediction` at 1 Hz and, on quit at 4 s, `net.disconnect` with `closed`; the server sends `net.server` once a second with `bots` 2 and one connect and one disconnect; with consent off, or `telemetry.upload` off, neither keeps any; with crash-only consent neither keeps a network event or builds one, and each keeps the one crash event the test emits (KERN-40, done); the server host also runs on `App::run_server` with a manual clock and its event carries this run's session (`euc_server/tests/server_loop.rs`).

**A browser client through the WebTransport gateway (KERN-45, done).** With `net`, on wasm32 only, `euc_client` has `WebGateway { url, certificate_hashes }` and `WebGateway::from_page()`, which reads `<meta name="euc-gateway">` (an `https` URL) and `<meta name="euc-gateway-cert-hashes">` (comma-separated SHA-256s in hex, either case). Only a build with `debug_assertions` honours the hashes; a release build drops them and warns once, relying on the web PKI. `WebNetConnect::open(&gateway, server, desc, deadline_ms)` opens `WebTransportIo` for the server the connect token names first, and `poll()` once a frame says `Opening`, `Ready(Box<Endpoint>)` (built with `Endpoint::web_transport` once the session is open; `max_datagram()` then gives its `maxDatagramSize`), or `Failed(text)` naming the gateway URL and the session's reason, never a token, when it closes first or misses its deadline. It never blocks and is page-thread only. `NetClientLoop` is unchanged: the game builds its `NetClientDesc` from the endpoint with `NetClock::Wall` and the token it got from online services. `xtask web --gateway URL [--gateway-cert-hash HEX]...` writes the metas and builds with debug assertions when hashes are given; a web release (`--package`) refuses hashes. `xtask web-net` plays the fixture page (`xtask/fixtures/web_net`, a lean `net` client) against the fixture server (`web_net_server`, a `DedicatedServerHost` with an empty world bound through `bind_server_endpoint`, a key drawn per run) and the gateway, all on loopback in headless Chromium with no certificate-bypass switch; it passes when the page connects and syncs within 30 s and closes, the server sees one connection relayed from 127.0.0.13 with no relay faults, the gateway drops nothing and the page logs no error. Measured in the container: connected and synced in about 0.3 s, `maxDatagramSize` 1,211 against a floor of 1,200, about 15 s a warm run (`ci-logs/p4w/kern45/`). Tests: `net_web::tests` (6, wasm32 in node on a stand-in WebTransport, in `xtask wasm-test`, which now also runs euc_client's library tests lean with `net`), and `xtask`'s page writer, flag, verdict and redaction tests. A page hidden longer than the connection timeout disconnects with `Timeout`, since the loop steps from the page's timer.

**A sample game through `update_ui` (KERN-46, done).** With the `mono-font` feature (`euc_ui/mono-font`), `euc_client::PanelSample` is the empty 2D canvas with a UI tree the game owns: a 13 px monospace panel of rows bound to signals and the drawn touch controls with their "turn your phone" prompt (UI-23). Each frame it sets its signals, keeps the tree's viewport and touch layout at the window's size and calls `Client::update_ui`, then `render_2d`. `tests/panel_sample.rs` draws it on a headless 2D client.

**UI scale and touch controls in the canvas (KERN-47, KERN-48, done).** `Client::ui_scale()` is the window's scale factor times `ui.scale`; `PanelSample` builds its tree and touch layout at it and sets them again when it changes. `euc_client::TouchCanvas` paints an `Input::touch_view()` (sticks, buttons with labels in the built-in bitmap font, aim, and the turn prompt while touch is in use) straight into a `CanvasFrame`, with no UI tree, for a 2D game that would otherwise link the UI only for its touch controls.

**A 3D example game (KERN-53, review).** `examples/third_person.rs` in `euc_client` joins the 3D crates in a client: an ECS world stepped by `TickClock`, a `euc_gameplay` pawn with an animated skinned body, `CameraRig` presented each frame with the late-latched look, and an enemy that follows a `PathCorridor` over a navmesh baked from the level's colliders. The guide's 3D pages (`docs/guide/start-3d.md` and the four it links) are written round it, and its tests run with the crate's.

**Built (code pins, SCRIPT-31, done; `Pinned` and `code_pin_method!`, SCRIPT-32a, done).** A holder keeps a value with its pin in `Pinned<T>`, which drops the value first, so its drop glue runs while the pin still refuses the unmap; `Pinned::of` pins a value by its own type, and a trait whose objects a holder keeps carries `code_pin_method!()`, a provided method compiled into the implementing crate. The module docs say what must be pinned and why a plugin's own statics need not be. `euc_kernel::code_pin` is a process-wide record of code addresses that holders outside the `World` keep: `CodePin::new(name, addr)` and `CodePin::of_type::<T>(name)` add one and dropping it removes it; `pins_in(range)` and `any()` list them, and `unmap_if_clear(range, unmap)` runs `unmap` only when no pin lies in the range, under the registry's lock. A plugin library's copy of the kernel adds its pins to the host's registry once linked (`code_pin::link`, `host_registry`; the plugin host links a library before any of its code runs), and each pin is removed from the registry it was added to. No unsafe code; its tests run under Miri. The scripting plugin host uses it to refuse unmapping a library whose code is still held ([scripting](../gameplay/scripting.md)).

**Built (slow motion and hit stop, KERN-52, review).** `TimeFlow` sits between real time and a `TickClock`: each frame it turns real seconds into game seconds, so slower time runs fewer whole ticks and the simulation stays deterministic. `set_speed` (0 to 4) eases to the speed the game stays at, `slow_motion(SlowMotion)` goes down, holds and comes back, and `freeze` stops the game for up to a second, with the other two waiting; `pause` stops all three where they are until `resume`, and refuses online (GAME-75); the game time of an ease is its exact integral, the same at any frame rate. `App::step_frames` runs its clock through `App::time_flow` (`FrameTime::dt` stays real), and `PhaseContext::request_time` changes it from a phase callback. The game client owns one too: `Client::time_flow`, `game_dt()` for the world's clock and `ui_dt()` for the interface; `Client::time` runs on game time, and telemetry and texture streaming on real time. `Client::slows_with_game` picks whether the interface and which sound buses follow. `euc_netcode`'s client plugin holds its app's flow at real time. This is not clock sync's `nudge_time_scale` (5% at most), which still multiplies it.

**Built (interface blending and `--hear`, KERN-56 and KERN-57, review).** `ClientDesc::ui_blend` mixes the interface's see-through colours in linear light or as paint programs do. `--hear FILE.wav@SECONDS` writes what a run sounds like.

**Built (another adapter when the first fails, KERN-58, review).** A window's client tries the next adapter when one cannot start or is lost before it drew much, and `--backend` names the API to start on.

**Built (the window answers while a client opens, KERN-59, review).** `run` opens a native client step by step: pipelines compile on other threads, a loading bar shows after 0.3 s, and `ClientDesc::loading` is told how far it is. KERN-61 is the rest.

**Built (the adapters that failed, KERN-60, review).** `Client::failed_adapters()` lists each adapter that could not run the game and what it said, and the log names the one in use instead.

**Built (a start that lets the window answer, KERN-61, review).** The device is made on another thread. `run_in_steps` makes the game a step at a time (`MakeStep`), with the game's own line over the loading bar, and the window answers between two steps. The first pictures are drawn unseen behind the bar. `ClientDesc::fullscreen` holds from the first loading picture.

## Purpose and scope

The kernel is the heartbeat of Eucalyptus. It owns every worker thread, turns all parallel work
into **jobs** on a work-stealing pool, and drives the engine's time: the fixed-step **tick** loop,
the variable-rate **frame** loop, and the pipelining of frames N, N+1 and N+2 across CPU and GPU.
It also boots and shuts down the engine through the `App` builder and the `EnginePlugin`
registration model, so every module plugs in the same way.

Competitive responsiveness in 150-participant sessions is mostly a scheduling problem: input and network work must never
queue behind streaming decompression or crowd animation. The kernel therefore has explicit
priorities, latency markers on the input-to-photon path, and a frame pacer that samples input as
late as possible. GTA-scale throughput is the other half: millions of entities per tick across
16+ cores with low per-job overhead.

**In scope**

- Work-stealing job system with priority classes, job handles, dependencies and scoped parallel-for.
- Async-task executor for long-lived, await-style jobs (streaming orchestration, network sessions) on the same workers.
- Frame/tick orchestration: fixed-step accumulator, variable render rate, `FramePhase` sequence, pipelined frames in flight.
- Frame pacing and latency markers (Reflex-style simulation start, input sample, render submit, present).
- Thread topology: worker count, core affinity (P-cores vs E-cores, CCX-aware), named threads.
- Time sources: monotonic engine time, tick time, frame time, pausable/scalable game time.
- `App` builder, `EnginePlugin` lifecycle (build, ready, finish, shutdown), plugin dependency ordering.
- Deterministic scheduling mode for tests and replays.
- `ProfilerHooks` trait so diagnostics can observe jobs without a dependency cycle.

**Out of scope (owned elsewhere)**

- ECS storage, system ordering, conflict detection: [ecs](ecs.md) (its executor submits kernel jobs).
- OS windows, event pump implementation, raw threads and timer syscalls: [platform](platform.md).
- IO completion threads and decompression scheduling: [io-streaming](../assets/io-streaming.md) (submits CPU decode work as kernel jobs).
- The audio real-time thread: [audio-engine](../audio/audio-engine.md).
- GPU queue submission and present: [rhi](../rendering/rhi.md) and [renderer](../rendering/renderer.md) (the kernel only paces when they run).
- Network clock synchronisation between client and server: [prediction-lag-compensation](../networking/prediction-lag-compensation.md) (`ClockSync` adjusts the kernel's tick rate scale).
- Profiler UI and metric storage: [diagnostics](diagnostics.md).

## What to build

1. **Worker pool**: N worker threads (default `cores − 2`, configurable), each with a Chase-Lev work-stealing deque per priority class plus a shared injector queue; main thread can participate in jobs while waiting.
2. **Job representation**: 64-byte job record (function pointer, 40-byte inline payload, counter pointer, priority, tag) allocated from per-thread pools; larger closures spill into the frame allocator.
3. **`JobHandle` and counters**: atomic completion counters (one per job group) supporting `wait`, `is_done`, and dependency chaining (`then`) without heap allocation on the hot path.
4. **Priority classes (`TaskPriority`)**: `Critical` (input, netcode, frame-critical systems), `High` (simulation), `Normal` (render prep, animation), `Background` (streaming decode, cooking, navmesh rebuild); strict ordering at dequeue with anti-starvation aging for `Background`.
5. **Scoped parallelism (`Scope`)**: borrow-safe `scope(|s| ...)` that guarantees all spawned jobs finish before return; `for_each_chunk(range, batch, f)` and `join(a, b)` helpers with caller-provided batch size.
6. **Async executor**: lightweight task executor polled by workers (`spawn_async`), with wakers that re-enqueue at the task's priority; used for multi-frame workflows such as cell loading. No blocking IO inside tasks.
7. **Waiting without blocking**: `wait` on the main or worker thread runs other jobs (help-while-waiting) of equal or higher priority; idle workers park on a futex-style event with spin-then-park tuning.
8. **Thread topology**: query core layout from [platform](platform.md), pin workers to physical cores, keep `Critical` work on P-cores, put `Background` overflow on E-cores; name threads for profilers.
9. **`TickClock`**: fixed tick rate (120 Hz offline; a networked session takes the server's 60 or 128 Hz), accumulator with max catch-up (`kernel.max_catchup_ticks`, default 8), interpolation alpha for rendering, tick counter as `u64`, time scale for slow-motion and server clock nudging.
10. **`FrameLoop`**: the frame orchestrator that runs `FramePhase`s in order, hands extracted data to render, and overlaps frame N render recording with frame N+1 simulation; configurable frames-in-flight (1 competitive, 2 default).
11. **Frame pacer**: targets display refresh or a frame cap; computes a late-sample deadline so input is read as close to simulation start as possible; supports VRR and low-latency present hooks provided by [rhi](../rendering/rhi.md).
12. **Latency markers**: per-frame `LatencyMarker` timestamps (input sample, sim start/end, render submit, present, photon if the platform reports it) exposed as metrics and to vendor low-latency SDK hooks.
13. **Time sources**: `EngineTime` (monotonic since boot, `f64` seconds), `GameTime` (pausable, scaled), tick time, frame delta with clamping; no module reads wall-clock directly.
14. **`App` builder and plugins**: `App::new().add_plugin(...)` with explicit plugin dependencies, deterministic plugin order, lifecycle callbacks, and a registry of what each plugin added (for diagnostics and agents).
15. **Startup and shutdown**: staged boot (memory → diagnostics → platform → reflection → plugins → first frame), graceful shutdown with job draining and a hard timeout; crash-safe shutdown path coordinated with [platform](platform.md) crash hooks.
16. **Deterministic mode**: single-queue FIFO scheduling per priority with deterministic job IDs, optional single-threaded execution, and a "shuffle" mode that randomises legal orders from a seed to expose order bugs.
17. **`ProfilerHooks` trait**: callbacks for job begin/end, wait begin/end, thread park/unpark, frame markers; zero cost when no hooks are installed.
18. **Server mode**: headless loop with no render phases, tick-driven sleep to the next tick deadline, CPU-time accounting per tick for the server budget.
19. **Agent surface**: inspect job pool state, change tick rate, pause/step ticks and frames, read latency markers, list plugins.
20. **Benchmarks and stress fixtures**: fork-join trees, many tiny jobs, mixed-priority contention, simulated frame workloads used by perf gates.
21. **App state stack (`AppStates<S>`)**: a small stack of app-level states a game defines as its own `Copy` enum (boot, menu, loading, play, pause and so on): `push`, `pop`, `replace`, `current`, and `entered`/`exited` that hold for the frame of the change, so systems can run on entry, exit or while a state is current. The engine defines no states. It is app flow only: a match's own flow (`WaitingForPlayers → Live → PostMatch`) stays in [gameplay-framework](../gameplay/gameplay-framework.md)'s `GameMode`, inside the game's play state.

## How it works

### Job system

```text
              submit(prio)                     steal (oldest first)
  any thread ─────────────► local deque[prio] ◄───────────────── other workers
                               │ pop (LIFO, newest first)
                               ▼
                     worker loop per thread:
                       1. pop local Critical..Background (in order)
                       2. steal from victims (randomised order, same priority sweep)
                       3. pop global injector (jobs from non-worker threads)
                       4. poll ready async tasks
                       5. spin ~2 µs, then park on event
```

- **Chase-Lev deques** (Chase and Lev 2005, with the Lê et al. 2013 weak-memory corrections) give
  LIFO pop for cache locality and FIFO steal for load balance. One deque per priority class per
  worker (4 × N deques) keeps priority checks O(1).
- **Priority sweep**: a worker always drains higher classes first, locally and then by stealing,
  before touching lower ones. `Background` jobs age: every 8 ms a waiting `Background` job is
  promoted one class, so streaming never fully starves even under sustained simulation load.
- **Counters** (Naughty Dog "fibers and counters" model, without fibers in v1): a job group shares
  one `AtomicU32` counter; `wait(counter)` helps by executing jobs until the counter reaches zero.
  Help-while-waiting only takes jobs of equal or higher priority, which prevents a `Critical`
  wait from getting stuck inside a long `Background` job.
- **Job payloads** are copied into the 64-byte record when small (most `for_each_chunk` closures
  capture two or three pointers). Larger closures allocate from the submitting thread's
  `FrameAllocator`; the frame allocator lifetime (frames in flight + 1) bounds how long a job may
  live, and jobs spanning more frames must use `spawn_async`.
- **Fibers**: v1 does not use fibers (stackful context switching is hard to make sound in Rust
  and interacts badly with thread-locals). Long waits use async tasks instead. v2 evaluates
  fiber-backed waits for deep dependency chains if profiling shows waiting overhead (see Evolution path).

### Scoped parallel-for

`Scope::for_each_chunk(0..n, batch, f)` splits the range recursively (binary splitting, like
Rayon's adaptive splitter) until pieces are ≤ `batch`, pushing the right half to the local deque
and processing the left half inline. Thieves take large halves first, so balance is good even
when per-item cost varies (crowd animation, culling). The scope's counter guarantees all pieces
finish before `scope` returns, which is what makes borrowing stack data sound.

### Frame and tick timeline

```mermaid
sequenceDiagram
    participant P as Pacer
    participant M as Main thread
    participant W as Workers
    participant R as Render CPU (jobs)
    participant G as GPU (via RHI)
    P->>M: wake at late-sample deadline
    M->>M: PumpOs (platform events)
    M->>W: InputSample + NetReceive (Critical)
    M->>W: Tick x k (fixed, k = 0..4)
    M->>W: PostTick
    M->>W: Extract frame N (read-only snapshot)
    M->>R: RenderRecord frame N (overlaps next frame)
    R->>G: Submit N
    G-->>P: Present N complete (latency marker)
    M->>W: FrameUpdate N+1 begins while R records N
```

`FramePhase` order per frame: `PumpOs → InputSample → NetReceive → Tick×k → PostTick → NetSend →
Extract → FrameUpdate → RenderRecord → Submit → Present`. The [ecs](ecs.md) maps its core schedules
onto these phases (`PreTick` = InputSample + NetReceive, `Tick`, `PostTick`, `Extract`, `Frame` =
FrameUpdate). RenderRecord and Submit run as jobs owned by [renderer](../rendering/renderer.md);
the kernel only orders them and enforces frames-in-flight.

### Fixed-step accumulator

```text
acc += min(frame_dt, max_frame_dt)        // max_frame_dt = 0.25 s, avoids spiral after a hitch
k = 0
while acc >= tick_dt and k < max_catchup:  // max_catchup default 8
    run Tick; tick += 1; acc -= tick_dt; k += 1
if k == max_catchup: acc = min(acc, tick_dt)   // drop excess, time runs slow instead of spiralling
alpha = acc / tick_dt                       // render interpolation factor in [0, 1)
```

`tick_dt` is `1 / tick_rate` scaled by `time_scale`. On clients, netcode's `ClockSync` nudges
`time_scale` within ±`kernel.max_time_scale_nudge` (default 5%,
so a 100 ms RTT step converges inside 2 s) to keep the client
tick slightly ahead of the server; on servers the scale is fixed at 1.0. The nudge changes tick
time only: `FrameTime` and the render clock are not scaled by it. Tick numbers are `u64` and never
wrap.

### Frame pacing and latency

The pacer predicts the duration of `InputSample → Submit` from an exponential moving average of the
last 32 frames plus a safety margin (p95), and sleeps the main thread until
`next_vsync − predicted_cpu_time − margin`. This is the same idea as NVIDIA Reflex and AMD Anti-Lag:
start the frame just in time so input is fresh and the GPU queue stays short. In competitive mode
frames-in-flight is 1 and the pacer targets an empty GPU queue at submit. Latency markers are
written to a lock-free ring (256 frames) read by diagnostics and the vendor SDK adapter in
[rhi](../rendering/rhi.md).

### Thread topology

```text
Core 0 (P)   Main thread (frame orchestration, OS pump, also runs jobs while waiting)
Core 1 (P)   reserved for Audio RT (euc_audio) and Network IO (server builds)
Core 2..N (P) Workers, all priorities
E-cores      Workers, Normal + Background only (configurable)
```

Topology comes from `Platform::cpu_topology()`. On consoles, the platform backend supplies the
fixed core map. Workers never migrate between cores once pinned; the OS may still preempt them,
which is why `Critical` work is short and help-while-waiting exists.

In a browser: the page's thread only (KERN-32); a threaded variant for cross-origin-isolated
pages is KERN-33 (P5), with the page's thread never waiting and JS objects pinned to it.

### Startup, plugins and shutdown

Plugins form a DAG (`EnginePlugin::dependencies`). `App::run` topologically sorts them with a
stable tie-break on plugin name, calls `build` (register types, resources, systems), then `ready`
polling (plugins may wait for async setup such as shader cache load), then `finish`, then starts
the frame loop. Shutdown runs `shutdown` in reverse order, drains jobs with a 2 s timeout, and
logs any job still running by tag.

### Game client

`euc_client` is the game client of README §5's `game-client` configuration: what every game links
to open its window and run. It is a crate of this module, not of the modules it assembles,
because a window's frame is the kernel's concern (the frame loop, startup and shutdown), and no
crate below can hold it: it puts together platform's window and display, the RHI's device and
swapchain, the renderer and every standard render feature, input, the UI runtime, player
settings and the audio engine, which sit from L0 to L4, so it sits at **L5**. It also runs
[packaging](../build-ops/packaging-deployment.md)'s first-launch warm-up
(`euc_package::prewarm::warm_pipelines`), a same-layer edge both specs list and `PEERS` records.
Nothing below L5 may depend on it, so a dedicated server leaves it out. The world features sit
behind its `world` feature (on by default), so a 2D game that turns it off links only the canvas,
the UI, input, sound and settings (KERN-16). Cargo unifies features across a workspace: if any
member of a game's workspace enables `euc_client`'s defaults, every member gets `world`, so a 2D
game keeps `default-features = false` on every edge to `euc_client`. A screenshot run
(`--shot`) needs no display: it runs on a headless device with no window (KERN-17), and Mesa's
lavapipe (`mesa-vulkan-drivers`) is enough for it, as the GPU tests already fall back to it. A
shot can wait for play: `--shot PATH@N` saves frame `N` on a fixed 1/60 s step, `--shot` repeats
for several in one run, and `--replay FILE` drives the game from frame 0 with a session that
`--record FILE` saved (KERN-20). `--film DIR@FROM-TO/EVERY` takes a run of pictures and draws
only the frames near each (KERN-51).

A game supplies only what is its own, as a `euc_client::Game`: it makes its world or session and
its scene in the client (`make`), starts where its command line asks (`start`), and each frame
steps its world, submits its UI and draws from its camera (`frame`), and pauses on focus loss if
it wants (`focus`). The client owns the window, the GPU, the renderer and its features, the
player's settings, input, the game's content and sound, and keeps the order that makes frames come out the same:
features in their order (characters, materials, lighting, the sky and fog, particles, post, UI),
the player's settings applied once the game is made and before it starts, and a screenshot as a
cut (materials compiled, post's history reset, ten warm frames, then the capture, on an
offscreen view of its own). Render settings stay where they are: each feature reads its own rows
from its module's settings file, through the player's settings, when the client applies them.

A game names where its content comes from (`ClientDesc::content`), and `content_source` finds it:
the crate's `content/` when it runs from cargo, or the cook's `content.mpak` that its package keeps
beside the executable. The client opens it as [asset pipeline](../assets/asset-pipeline.md)'s
`Content`, which reads through io-streaming and gives the same scenes, textures, sounds and files
from either, so game code never asks which it has.

### Dedicated server

`euc_server` is the dedicated-server host of README §5's `game-server` configuration, the server
mirror of the game client (KERN-38; `reviews/kern38-euc-server-shape-ruling.md`). Its
`DedicatedServerHost` assembles a headless `App` in `AppMode::Server` on the server tick loop
(`App::run_server`): the game's bound endpoint behind transport's plugin, replication's
`DedicatedServer` plugin, netcode's server plugin with its local seats, the world schedule, and
the server's telemetry (a `TelemetryClient` under the operator's configuration with
`SessionId::for_this_run()`, and a `ServerNetTelemetry` stepped after each poll). The game brings
what is its own as data (`DedicatedServerDesc`: endpoint and key, world, replication registry,
prediction, input schema) and adds its callbacks through `app_mut()`; a game's server binary
lives in the game's repository. It sits at **L5** because it owns a `TelemetryClient` (telemetry
is L5) and it ships, so it cannot be L6 tooling; the edge to telemetry is a same-layer peer both
specs list. Its side is `server`, so no client links it, and nothing below L5 depends on it. It
holds engine-side hosting only: protocol, replication and netcode logic stay in their modules,
game rules in the game's plugin crate, and each new L5 dependency is a new reviewed
`layers.ron` row.

### Deterministic mode

With `kernel.deterministic = true`: one global FIFO per priority (no stealing), job IDs assigned
from a counter in submission order, async tasks polled in ID order, `EngineTime` replaced by
tick-derived time. Combined with the ECS deterministic executor this makes runs reproducible across
worker counts. `kernel.shuffle_seed` enables seeded random legal orderings to flush out hidden
order dependencies in tests.

### Memory

- Job records come from per-thread `Pool<JobRecord>` ([memory](memory.md), tag `MemTag::Kernel`).
- Spilled closures and per-frame scratch use the per-thread `FrameAllocator`, reset when the
  frame that allocated it retires (after `frames_in_flight + 1` frames).
- Async tasks are boxed from a slab allocator with a per-task size budget (default 4 KB).

## Public API sketch

Signatures only; bodies omitted. Names here are canonical for the rest of the engine.

```rust
// ---------- Priorities and handles ----------
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Reflect)]
pub enum TaskPriority { Critical = 0, High = 1, Normal = 2, Background = 3 }

/// Completion handle for a job or job group. Copy, 8 bytes; cheap to pass around.
#[derive(Clone, Copy, Debug)]
pub struct JobHandle { /* counter index + generation */ }

impl JobHandle {
    pub const DONE: JobHandle;
    pub fn is_done(self) -> bool;
    /// Runs other jobs (same or higher priority) until done. Never parks the main thread
    /// while runnable work exists.
    pub fn wait(self);
}

/// Static description used by profiler and diagnostics. `name` follows `euc.<module>.<job>`.
#[derive(Clone, Copy, Debug)]
pub struct JobDesc { pub name: &'static str, pub priority: TaskPriority, pub tag: MemTag }

// ---------- Job system ----------
pub struct JobSystem { /* workers, deques, injector, counters */ }

impl JobSystem {
    pub fn global() -> &'static JobSystem;
    pub fn worker_count(&self) -> usize;
    pub fn current_worker(&self) -> Option<WorkerId>;

    /// Fire-and-track job. The closure must be 'static; use `scope` to borrow.
    pub fn spawn(&self, desc: JobDesc, f: impl FnOnce() + Send + 'static) -> JobHandle;
    /// Runs `f` after all `deps` complete; no thread blocks while waiting.
    pub fn spawn_after(&self, desc: JobDesc, deps: &[JobHandle], f: impl FnOnce() + Send + 'static) -> JobHandle;
    /// Borrow-safe structured parallelism; returns after every job spawned in the scope ends.
    pub fn scope<'env, R>(&self, f: impl for<'s> FnOnce(&'s Scope<'s, 'env>) -> R) -> R;
    /// Long-lived async work polled by workers (multi-frame workflows).
    pub fn spawn_async<F>(&self, desc: JobDesc, fut: F) -> AsyncHandle<F::Output>
    where F: Future + Send + 'static, F::Output: Send + 'static;

    pub fn stats(&self) -> JobStats;
    pub fn set_profiler_hooks(&self, hooks: &'static dyn ProfilerHooks);
}

pub struct Scope<'s, 'env> { /* counter, job system ref, invariant lifetimes */ }

impl<'s, 'env> Scope<'s, 'env> {
    pub fn spawn(&'s self, desc: JobDesc, f: impl FnOnce(&'s Scope<'s, 'env>) + Send + 'env);
    /// Splits `range` recursively into pieces of at most `batch` items.
    pub fn for_each_chunk(&'s self, desc: JobDesc, range: Range<usize>, batch: usize,
                          f: impl Fn(Range<usize>) + Send + Sync + 'env);
    pub fn join<A, B, RA, RB>(&'s self, a: A, b: B) -> (RA, RB)
    where A: FnOnce() -> RA + Send, B: FnOnce() -> RB + Send, RA: Send, RB: Send;
}

pub struct AsyncHandle<T> { /* task id */ }
impl<T> AsyncHandle<T> {
    pub fn is_done(&self) -> bool;
    pub fn try_take(&mut self) -> Option<T>;
    pub fn cancel(self);
}
impl<T> Future for AsyncHandle<T> { type Output = T; /* ... */ }

// ---------- Time ----------
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Reflect)]
pub struct Tick(pub u64);

/// A point between ticks: `tick` plus `fraction` in [0, 1). Canonical view time for
/// interpolation and lag compensation (physics `view_at`, netcode `LagCompensator`).
#[derive(Clone, Copy, PartialEq, PartialOrd, Debug, Reflect)]
pub struct TickTime { pub tick: u64, pub fraction: f32 }

/// ECS resource. Fixed-step simulation clock.
#[derive(Resource, Reflect, Debug)]
pub struct TickClock { /* rate, tick, accumulator, scale */ }

impl TickClock {
    pub fn tick(&self) -> Tick;
    pub fn tick_rate(&self) -> u32;          // 30, 60, 128 ...
    pub fn tick_dt(&self) -> f64;            // seconds, includes time scale
    pub fn alpha(&self) -> f32;              // render interpolation factor [0, 1)
    pub fn time_scale(&self) -> f64;
    pub fn set_tick_rate(&mut self, hz: u32) -> Result<(), KernelError>;
    /// Bounded nudge used by netcode ClockSync (clamped to ±kernel.max_time_scale_nudge).
    pub fn nudge_time_scale(&mut self, scale: f64);
    /// Current tick plus the accumulator fraction.
    pub fn now(&self) -> TickTime;
}

/// ECS resource. Variable-rate time for the current frame.
#[derive(Resource, Reflect, Debug)]
pub struct FrameTime { pub frame: u64, pub dt: f64, pub engine_time: f64, pub game_time: f64 }

// ---------- Frame loop ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub enum FramePhase {
    PumpOs, InputSample, NetReceive, Tick, PostTick, NetSend,
    Extract, FrameUpdate, RenderRecord, Submit, Present,
}

pub type PhaseFn = Box<dyn FnMut(&mut PhaseContext<'_>) + Send>;

pub struct FrameLoop { /* phases, pacer, frames in flight */ }

impl FrameLoop {
    pub fn add_phase_callback(&mut self, phase: FramePhase, order: i32, name: &'static str, f: PhaseFn);
    pub fn set_frames_in_flight(&mut self, n: u8) -> Result<(), KernelError>; // 1..=3
    pub fn set_pacing(&mut self, pacing: PacingMode);
    pub fn latency_markers(&self) -> &LatencyRing;
    pub fn request_exit(&mut self, code: ExitCode);
}

pub enum PacingMode { Vsync, FrameCap { hz: f32 }, Unlimited, LowLatency { target_hz: f32 } }

#[derive(Clone, Copy, Debug, Reflect)]
pub struct LatencyMarker {
    pub frame: u64,
    pub input_sample_ns: u64, pub sim_start_ns: u64, pub sim_end_ns: u64,
    pub render_submit_ns: u64, pub present_ns: u64, pub photon_ns: Option<u64>,
}

// ---------- App and plugins ----------
pub trait EnginePlugin: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn dependencies(&self) -> &'static [&'static str] { &[] }
    fn build(&self, app: &mut App);
    /// Polled until true before the first frame (async setup allowed).
    fn ready(&self, _app: &App) -> bool { true }
    fn finish(&self, _app: &mut App) {}
    fn shutdown(&self, _app: &mut App) {}
}

pub struct App { /* worlds, frame loop, plugin registry, config */ }

impl App {
    pub fn new(desc: AppDesc) -> App;
    pub fn add_plugin(&mut self, plugin: impl EnginePlugin) -> &mut Self;
    pub fn frame_loop(&mut self) -> &mut FrameLoop;
    pub fn jobs(&self) -> &'static JobSystem;
    pub fn plugins(&self) -> &[PluginInfo];
    /// Blocks the calling (main) thread until exit.
    pub fn run(self) -> ExitCode;
    /// Headless stepping for tests, servers and agents.
    pub fn step_frames(&mut self, n: u32);
    pub fn step_ticks(&mut self, n: u32);
}

pub struct AppDesc {
    pub mode: AppMode,                 // Client, Server, Editor, Headless
    pub workers: Option<usize>,        // None = cores - 2
    pub deterministic: bool,
    pub tick_rate: u32,
}

// ---------- Profiler hooks (implemented by euc_diagnostics) ----------
pub trait ProfilerHooks: Send + Sync {
    fn job_begin(&self, desc: &JobDesc, worker: WorkerId);
    fn job_end(&self, desc: &JobDesc, worker: WorkerId);
    fn wait_begin(&self, worker: Option<WorkerId>);
    fn wait_end(&self, worker: Option<WorkerId>);
    fn thread_park(&self, worker: WorkerId);
    fn thread_unpark(&self, worker: WorkerId);
    fn frame_mark(&self, phase: FramePhase, frame: u64);
}

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum KernelError {
    #[error("tick rate {0} Hz unsupported (allowed 10..=240)")]
    BadTickRate(u32),
    #[error("frames in flight must be 1..=3, got {0}")]
    BadFramesInFlight(u8),
    #[error("plugin dependency cycle: {0:?}")]
    PluginCycle(Vec<&'static str>),
    #[error("missing plugin dependency {missing} required by {by}")]
    MissingPlugin { missing: &'static str, by: &'static str },
    #[error("shutdown timed out with {0} jobs still running")]
    ShutdownTimeout(usize),
}
```

Example: a parallel culling pass inside a system.

```rust
fn cull_instances(jobs: &JobSystem, instances: &[InstanceCullData], out: &mut [u8]) {
    const DESC: JobDesc = JobDesc { name: "euc.geometry.cull", priority: TaskPriority::Normal, tag: MemTag::Renderer };
    jobs.scope(|s| {
        s.for_each_chunk(DESC, 0..instances.len(), 4096, |r| {
            // each chunk writes a disjoint slice of `out` (split via chunks_mut in real code)
        });
    });
}
```

## Data formats and schemas

- **Kernel config** (`kernel.ron` in the project, overridable by cvars and command line):
  `{workers: Option<u16>, e_core_policy: "background_only" | "all" | "none", tick_rate: u32,
  frames_in_flight: u8, pacing: PacingMode}`.
- **Job trace export**: when capture is enabled, job begin/end events go through `ProfilerHooks`
  to diagnostics (Tracy, Chrome trace JSON). The kernel defines no on-disk format of its own.
- **Latency marker record**: `LatencyMarker` above, serialised via `euc_reflect` for the agent
  surface and telemetry; nanoseconds since `EngineTime` epoch.
- **Plugin manifest** (generated at `App::run`, served to agents): JSON
  `{plugins: [{name, dependencies, systems_added, resources_added, phase_callbacks}]}`.
- **CVars owned**:

| CVar | Default | Notes |
|---|---|---|
| `kernel.workers` | `cores − 2` | Restart required |
| `kernel.tick_rate` | 120 offline; the server's 60 or 128 in a networked session | 10–240 |
| `kernel.max_catchup_ticks` | 8 | Fixed-step catch-up limit before time slows: about 66 ms at 120 Hz |
| `kernel.max_frame_dt` | 0.25 s | Clamp for frame delta after hitches/breakpoints |
| `kernel.server_tick_budget_ms` | 3 ms | Server tick busy-time budget (roadmap P3: ≤ 3 ms at 60 Hz). 0.5–100. Reported per tick; never enforced |
| `kernel.frames_in_flight` | 2 (1 in competitive) | 1–3. Equals the RHI's `rhi.max_frames_in_flight` |
| `kernel.pacing` | `LowLatency` competitive, `Vsync` otherwise | |
| `kernel.background_aging_ms` | 8 | Promotion interval for starving background jobs |
| `kernel.spin_before_park_us` | 2 | Idle worker spin time |
| `kernel.deterministic` | false | Forced true in replays and determinism tests |
| `kernel.shuffle_seed` | none | Seeded legal reordering in tests |
| `kernel.max_time_scale_nudge` | 0.05 | Bound on netcode clock nudging. Range 0.0–0.05. Servers ignore it (scale fixed at 1.0) |

## Integration points

| Module | Kernel consumes | Kernel provides |
|---|---|---|
| [memory](memory.md) | `FrameAllocator`, `Pool<T>`, `MemTag::Kernel`, `MemoryBudget` | Per-thread frame allocator instances and their reset at frame retire; worker thread IDs for per-thread arenas |
| [platform](platform.md) | CPU topology, thread creation/affinity/priority primitives, high-resolution timer, sleep-until, OS event pump entry point | Main-thread ownership; `PumpOs` phase calls the platform pump |
| [math](math.md) | `det::set_strict`, `det::assert_fp_env` | FP environment set identically on every worker at start |
| [diagnostics](diagnostics.md) | — (diagnostics implements `ProfilerHooks`) | `ProfilerHooks` callbacks, `JobStats`, `LatencyMarker` stream |
| [reflection](reflection.md) | `#[cvar]` registration for the cvars above (via a startup hook; see Interface request) | `TickClock`, `FrameTime`, `LatencyMarker` reflected for inspector and agents |
| [ecs](ecs.md) | — | `JobSystem`, `Scope::for_each_chunk`, `TaskPriority`, `TickClock`, `FrameLoop` phase callbacks, `EnginePlugin`, `App` |
| [io-streaming](../assets/io-streaming.md) | — | `Background` priority jobs for decompression; `spawn_async` for request orchestration |
| [renderer](../rendering/renderer.md) / [rhi](../rendering/rhi.md) | Present timing and low-latency SDK markers | `RenderRecord`/`Submit`/`Present` phases, frames-in-flight, pacer deadlines |
| [audio-engine](../audio/audio-engine.md) | — | Reserved core in topology; `Extract` phase for audio data |
| [prediction-lag-compensation](../networking/prediction-lag-compensation.md) | `ClockSync` output (time-scale nudges) | `TickClock::nudge_time_scale` (cvar range up to 0.05), `TickTime`, `NetReceive`/`NetSend` phases at `Critical` priority |
| [physics](../simulation/physics.md) | — | `TickTime` for rewound view times (`RewindBuffer::view_at`) |
| [transport](../networking/transport.md) | — | Server-mode loop with tick-deadline sleep |
| [input](../gameplay/input.md) | — | `InputSample` phase scheduled at the pacer's late-sample deadline |
| editor-shell (studio) | — | Pause/step, PIE `App` instances, plugin manifest |
| [telemetry-liveops](../build-ops/telemetry-liveops.md) | Server host → telemetry (peer L5, `euc_server` → `euc_telemetry`): `TelemetryClient`, `ServerNetTelemetry`; and the client's `ClientNetTelemetry` (peer L5 from `euc_client`) | Both hosts step the network telemetry drivers once a tick after the poll |
| [packaging-deployment](../build-ops/packaging-deployment.md) | `prewarm::warm_pipelines` (peer L5 edge from `euc_client`) | The game client runs it on the window's device before the renderer asks for pipelines |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` (via `euc_agent_surface`, `tools` only) | `kernel.*` commands (see Agent surface) |
| [verification](../ai-tooling/verification.md) | — | Deterministic and shuffle modes; headless `step_ticks` |

**Interface requests**

- **Kernel → platform dependency (peer L0)**: threads, affinity, timers and the OS pump live in
  [platform](platform.md), so `euc_kernel` depends on `euc_platform` (platform depends only on
  memory and math, so no cycle). Platform accepts this edge; under README §7.1 both specs list it
  and `PEERS` records it once code uses it.
- **Kernel → math (peer L0)**: workers set and assert the floating-point environment
  (`det::assert_fp_env`) and the app selects strict math (`det::set_strict`) from
  `AppDesc.deterministic`. Math has no dependencies, so no cycle.
- **CVar registration without depending on reflection**: [reflection](reflection.md) depends on
  memory and math only, so the kernel can depend on `euc_reflect` without a cycle. This doc
  assumes that peer L0 edge (kernel → reflect) for `TickClock` reflection and `#[cvar]`; reflection's
  spec must list it too (README §7.1).
- **`TickTime` (physics, netcode)**: provided. `TickTime { tick, fraction }` sits next to `TickClock`,
  and `TickClock::now` returns it. Physics no longer needs a local copy.
- **Game client → packaging (peer L5)**: `euc_client` calls `euc_package::prewarm` on first
  launch, with its `world` feature (the warm-up compiles the materials' pipelines). Packaging depends on nothing in this module at L5, so no cycle; both specs list the edge
  and `PEERS` records it.
- **Time-scale nudge (netcode)**: `kernel.max_time_scale_nudge` defaults to 0.05, the top of
  its range, so clock sync meets its 2 s target. Resolution (delegated review, 2026-11-06): 0.05 by
  the Decision Maker under Ollie's delegation of person-only calls; reasoning in
  reviews/netc01-expansion-review.md Q1. Ollie may override it. A 5% tick-rate change for a second or two is not
  visible; the render clock is unaffected.

## Performance budgets

Measured on the console-baseline reference machine (README §2.1, 16 cores, 14 workers) unless
stated. Benchmarks live in `euc_kernel/benches` and run as CI perf gates on a fixed runner class.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Spawn + execute empty job, single thread | ≤ 40 ns | 80 ns | `bench_spawn_empty` |
| Steal latency (victim push → thief start) | ≤ 300 ns | 1 µs | `bench_steal_latency` |
| `for_each_chunk` over 1M items, batch 4096, trivial body, 14 workers | ≤ 0.08 ms | 0.15 ms | `bench_par_for` |
| Fork-join tree, 100k leaf jobs | ≤ 1.5 ms | 3 ms | `bench_fork_join` |
| Parallel efficiency, synthetic 5 ms frame workload | ≥ 85% of linear speed-up at 14 workers | 75% | `bench_frame_sim` |
| `Critical` job start latency with all workers busy on `Background` | ≤ 50 µs p99 | 200 µs | `bench_priority_preempt` |
| Idle worker wake latency | ≤ 20 µs p99 | 100 µs | `bench_wake` |
| Kernel overhead per frame (orchestration, pacing, counters) | ≤ 0.1 ms | 0.25 ms | frame trace in `bench_frame_sim` |
| Pacer error (actual vs target frame start) | ≤ 0.3 ms p99 | 1 ms | `pacer_soak` |
| Fixed-step jitter (tick start spacing on server) | ≤ 0.2 ms p99 | 0.5 ms | `server_tick_soak` at 128 Hz |
| Input-sample to sim-start | ≤ 0.5 ms | 1 ms | latency markers |
| Allocation on job hot path | 0 heap allocations per small job | 0 | counting allocator test |
| Shutdown drain | ≤ 200 ms | 2 s | `test_shutdown` |

Engine-level context: the README allows ≤ 5 ms simulation critical path at 60 fps and ≤ 3 ms at
120 fps, and input-to-photon ≤ 25 ms in competitive mode. Kernel overhead must stay ≤ 3% of the
competitive frame (0.25 ms), and the pacer is responsible for keeping input-sample to present at
≤ 1 frame + GPU time.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `rayon` / `rayon-core` | 1.x (verify at implementation time) | 1 | Bootstrap `scope`, `join` and `for_each_chunk` in P1 behind `JobSystem` | No priority classes; no help-while-waiting by priority; global pool assumptions; no deterministic mode; no affinity control | Wrap only behind `euc_kernel` (no `rayon` types in public API). Replace in P4 with in-house deques so `Critical` jobs cannot queue behind bulk work. Why: competitive latency needs priority preemption at job granularity |
| `crossbeam-deque`, `crossbeam-utils` | 0.8.x | 0 → 1 | Chase-Lev deques and injector for the v2 in-house pool; `CachePadded` | Generic; no per-priority layout; epoch reclamation adds overhead | Use as-is for v2; fork in v3 if profiling shows reclamation cost, moving to fixed-capacity ring deques |
| `async-task` | 4.x | 0 | Task allocation and waker plumbing for `spawn_async` | None significant for our use | Keep; executor loop is ours |
| `futures-lite` / `pin-project-lite` | latest stable | 0 | Small async utilities inside kernel | — | Keep |
| `core_affinity` / `libc` / `windows` crates | latest stable | 0 | Affinity and thread priority, called via [platform](platform.md) only | Thin; no hybrid-core detection | Platform wraps them; kernel never calls OS APIs directly |
| `tokio` | 1.x | Not used in runtime | Considered as the async executor | Separate thread pool, IO-centric, competes with workers for cores | Rejected in runtime crates; allowed in backend services (`euc_online`) only |
| `bevy_tasks` | latest stable | Reference | Design reference for scoped tasks on top of `async-executor` | No priorities, no counters | Reference only |
| `loom` | latest stable | 0 | Model-checking deques, counters, park/unpark | Test-only, small models | Keep |
| `criterion` / `divan` | latest stable | 0 | Benchmarks | — | Keep |

Licences: all MIT/Apache-2.0. If wrapping `rayon` makes the v1 API awkward, skip it and start on
`crossbeam-deque` directly; the API sketch is designed so both fit behind it.

## Everything needed to be fully operational

- **Platform hooks**: CPU topology (P/E cores, CCX/L3 groups), thread creation with names,
  affinity and priority, high-resolution monotonic clock, precise sleep-until (waitable timers on
  Windows, `clock_nanosleep` on Linux), OS event pump entry point.
- **Memory hooks**: per-thread `FrameAllocator` instances with frame-retire reset; job record pools.
- **Diagnostics**: `ProfilerHooks` implementation feeding Tracy zones per job, per-worker
  utilisation metrics, latency marker graphs in the debug overlay.
- **ECS executor integration**: ECS ready-queue submits systems as kernel jobs with their priority.
- **Low-latency SDK adapter** (in [rhi](../rendering/rhi.md)) consuming `LatencyMarker` for Reflex/Anti-Lag.
- **Editor tooling**: "Kernel" panel showing workers, queue depths per priority, tick rate, frame
  pacing graph, latency breakdown; pause/step controls in the editor toolbar.
- **Headless runner**: `eucalyptus-mcp` uses `App::step_ticks` with deterministic mode for agents and CI.
- **Docs**: rustdoc on every public item with an example; `AGENT.md` with the invariants below.
- **CI gates**: unit, loom, Miri, perf benches, determinism-across-worker-counts test.
- **Agent surface** registered and contract-tested.

### Definition of done (v1, P1)

- [ ] All 20 "What to build" items exist behind the API in this doc (v1 job pool may wrap `rayon`).
- [ ] P1 game runs on `App` + `FrameLoop` with fixed 120 Hz tick and render interpolation.
- [ ] Priority classes exist in the API; v1 may map `Critical`/`High` to a separate small pool if the wrapped crate cannot preempt.
- [ ] Deterministic mode gives bit-identical ECS snapshot hashes across 1, 4 and 14 workers.
- [ ] Latency markers recorded every frame and visible in the overlay.
- [ ] Hard-limit budgets met; targets tracked.
- [ ] loom clean on counters and park/unpark; Miri clean on job record handling.
- [ ] No module other than the allowed list (README §8.2) spawns OS threads (`xtask check-threads` lint).

v2 (P4) adds: in-house priority deques with aging, help-while-waiting by priority, pacer with
late input sampling, server tick loop meeting the 128 Hz jitter budget, all targets met.
v3 (P7) adds: hybrid-core aware scheduling tuned per console, fiber-backed waits if justified,
150-participant server soak with no tick overrun.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Spawn/wait, `spawn_after` chains, scope borrows, `join`, cancellation of async tasks, plugin ordering and cycle errors | All listed behaviours covered; line coverage ≥ 90% for scheduler and counter modules |
| Concurrency | `loom` models: deque push/pop/steal, counter decrement and wait, park/unpark races, injector | All interleavings pass within loom's preemption bound 3 |
| UB | Miri on job record payload copy, scope lifetime erasure, async task vtables | Clean |
| Property | Random DAGs of jobs with random dependencies: every job runs exactly once, after its deps | 10k DAGs per CI run, 1M nightly |
| Priority | Saturate workers with `Background` jobs, inject `Critical`; measure start latency | p99 within hard limit |
| Starvation | Sustained `High` load for 10 s; `Background` jobs still complete | Every background job completes within 100 ms of submission under load |
| Determinism | ECS benchmark world + scripted inputs, 10k ticks, workers 1/4/14, deterministic mode | Bit-identical snapshot hashes every tick |
| Shuffle | Engine test suites under 32 shuffle seeds | All pass; any seed-dependent failure blocks merge |
| Fixed step | Synthetic frame times (spikes, slow frames, breakpoints) through the accumulator | Tick count and alpha match reference model exactly |
| Pacing | 10-minute run at 120 Hz with synthetic CPU load | Pacer error within budget; no frame > 2× budget |
| Perf | Bench suite above | Hard limits block merge; > 5% regression vs baseline blocks merge unless approved |
| Soak | 1-hour server soak at 128 Hz with 150 simulated players (from P6) | No tick overrun > 0.1%; no memory growth > 1% |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: `euc_kernel` with every public type from this doc as stubs; compile-only. Context: API sketch, workspace conventions.
2. **v1 job system over the bootstrap crate**: `spawn`, `scope`, `for_each_chunk`, `join`, `JobHandle`. Gate: unit tests, `bench_par_for` hard limit.
3. **Time and fixed step**: `TickClock`, `FrameTime`, accumulator with reference-model tests. Gate: fixed-step property tests.
4. **Frame loop and `App`**: phases, plugin DAG, startup/shutdown. Gate: plugin ordering tests, P1 sample app runs.
5. **ProfilerHooks + diagnostics wiring** (pairs with the diagnostics task). Gate: Tracy capture shows named jobs.
6. **Deterministic and shuffle modes**. Gate: determinism test across worker counts (with the ECS team).
7. **Agent surface**. Gate: contract tests.
8. **v2 pool** (P4): per-priority Chase-Lev deques, injector, aging, help-while-waiting, park/unpark. One agent per sub-part (deques, counters, parking, topology), integrated by a lead agent. Gate: loom suite + all priority/starvation tests + perf targets.
9. **Pacer and latency markers** (P3), paired with the rhi low-latency adapter. Gate: pacing soak, input-sample budget.
10. **Server loop** (P3): tick-deadline sleep, CPU accounting. Gate: server tick soak.

### Context to give agents

- This doc; memory `FrameAllocator`/`Pool` API; platform threading and timer API; the ECS
  "Scheduling" section; the crate's `AGENT.md`; loom models already written; benchmark baselines.
- For pool tasks: the "Job system" subsection verbatim plus the Chase-Lev paper's pseudo-code.

### Invariants to put in every prompt

1. All engine parallelism goes through `JobSystem`; no other crate spawns threads (README §8.2 exceptions).
2. A `wait` never parks a thread while runnable jobs of equal or higher priority exist.
3. Help-while-waiting never runs a lower-priority job than the one being waited on.
4. `scope` returns only after every job spawned inside it completes (soundness of borrows).
5. No heap allocation on the small-job path; spills go to the frame allocator.
6. Simulation code never reads wall-clock time; it uses `TickClock`.
7. Tick numbers are `u64` and monotonic; ticks and frames are never conflated.
8. Deterministic mode output is independent of worker count.
9. All `unsafe` has a `// SAFETY:` comment and a loom or Miri test.

### Known traps for agents

- Using `SeqCst` everywhere "to be safe", or weakening orderings to `Relaxed` to win a benchmark; every ordering needs a comment and a loom test.
- Blocking inside a job (mutex across a long operation, `std::thread::sleep`, synchronous IO); `xtask lint-jobs` flags known blocking calls.
- Holding a lock or `RefCell` borrow across `.await` in async tasks.
- Special-casing benchmark shapes (gates use randomised DAGs).
- Making `Critical` the default priority to fix a latency bug; priority inflation defeats the system. Default is `Normal`.
- Calling `wait` from inside a `Background` job on a `Critical` handle in a loop (priority inversion); use `spawn_after`.

### Human review required

- Any `unsafe` change, memory-ordering change, scheduling policy (priority rules, aging), pacer
  algorithm, deterministic-mode rules, and any relaxation of budgets.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under the `kernel.` namespace.
Reads need `world.read`. Mutating commands (pause, resume, step, tick rate, time scale) need `session.manage` and are recorded in the audit log.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `kernel.status` | — | `{mode, workers, tick_rate, tick, frame, frames_in_flight, paused, deterministic}` | None |
| `kernel.job_stats` | `{frames: n}` | `{per_priority: [{priority, submitted, completed, mean_wait_us, p99_wait_us}], per_worker_utilisation: [f32]}` | None |
| `kernel.top_jobs` | `{frames: n, limit}` | `[{name, count, total_ms, p99_us}]` | None |
| `kernel.latency` | `{frames: n}` | `[LatencyMarker]` plus summary `{input_to_present_p50_ms, p99_ms}` | None |
| `kernel.plugins` | — | Plugin manifest JSON | None |
| `kernel.pause` / `kernel.resume` | — | `{tick}` | Pauses/resumes the tick loop (frames still render) |
| `kernel.step_ticks` | `{count}` | `{tick}` | Advances a paused or headless app by `count` ticks |
| `kernel.step_frames` | `{count}` | `{frame}` | Advances by frames |
| `kernel.set_tick_rate` | `{hz}` | `{ok}` | Changes tick rate (rejected during a networked session) |
| `kernel.set_time_scale` | `{scale}` | `{ok}` | Game time scale; editor/headless only |

Invariants exposed to agents (`kernel.invariants`): the nine invariants from "Implementing with AI".

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1–P3 | Wrapped bootstrap pool; full API; fixed-step loop; plugins; deterministic mode; latency markers; agent surface | `Critical` start latency above hard limit under load; ECS scheduler overhead traced to the pool; P3 netcode needs priorities |
| v2 | P4–P6 | In-house per-priority deques, aging, help-while-waiting, pacer with late input sampling, server tick loop, hybrid-core topology | 150-participant server misses 128 Hz budget due to scheduling; console core maps need special handling; waiting overhead > 5% of frame |
| v3 | P7 | Console-tuned topologies, optional fiber-backed waits, NUMA/CCX-aware stealing on servers, job-graph caching (record a frame's job graph once and replay it), machine-readable critical-path reports for agents | — (10-year target) |

10-year notes: core counts will keep rising (32–64 on consoles and PCs) while per-core speed grows
slowly, so the critical path dominates. v3's critical-path analysis (which job chain bounded the
frame, and why) is exported to agents so they can restructure systems automatically.

## Risks and open questions

- **Soundness of scoped jobs.** Lifetime erasure in `scope` is a classic UB source. Mitigation: model on `std::thread::scope`/`rayon::scope`, Miri tests, human review.
- **Priority inversion** through shared locks in user code. Mitigation: lint against long-held locks in jobs; diagnostics reports waits > 100 µs with the holder's job name.
- **E-core scheduling on PC** is OS-controlled and varies by vendor. Mitigation: default to P-cores for `Critical`/`High`, measure per platform, cvar overrides.
- **Async and job mixing** can confuse agents (two ways to do parallel work). Mitigation: rule of thumb in `AGENT.md`: jobs for work that finishes this frame, async for multi-frame workflows; lint flags `spawn_async` inside `Tick` systems.
- **Pacer misprediction** causes missed vsync. Mitigation: p95 margin, automatic fallback to one extra frame in flight after 3 consecutive misses (single-player only).
- **Open question**: should the ECS executor own a dedicated "system" priority class separate from `High`? Current lean: no; systems carry their own `TaskPriority`.
- **Open question**: dependency edges kernel → platform and kernel → reflection are assumed (see Interface requests); the integration pass should confirm them.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| KERNEL-D1 | Work-stealing pool with per-priority Chase-Lev deques | Locality plus balance; O(1) priority selection | Single global queue (contention); thread-per-subsystem (idle cores, poor scaling) |
| KERNEL-D2 | Four priority classes with background aging | Input and netcode never wait behind streaming; streaming never starves | Unbounded numeric priorities (hard to reason about, inflation) |
| KERNEL-D3 | No fibers in v1; async tasks for multi-frame work | Fibers conflict with Rust thread-local and borrow assumptions; async is idiomatic | Stackful fibers everywhere (Naughty Dog model) |
| KERNEL-D4 | Atomic counters with help-while-waiting | Zero-allocation waits; no blocked cores | OS condition variables per job (slow, parks cores) |
| KERNEL-D5 | Fixed-step accumulator with max catch-up 8 and time slowdown | Avoids spiral of death; keeps sim deterministic | Variable step (breaks netcode); unlimited catch-up (hitch cascades) |
| KERNEL-D6 | Reflex-style late-start pacer in the kernel | Pacing must coordinate input, sim and present; only the kernel sees all three | Leaving pacing to the swapchain (adds a frame of latency) |
| KERNEL-D7 | Plugin DAG with stable name tie-break | Deterministic boot, reproducible bugs | Registration-order boot (order bugs) |
| KERNEL-D8 | `tokio` excluded from runtime crates | Second thread pool fights workers for cores | `tokio` for async work |
