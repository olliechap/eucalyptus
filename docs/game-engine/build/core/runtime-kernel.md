# Runtime kernel build spec (`euc_kernel`, `euc_client`)

| | |
|---|---|
| Module spec | [core/runtime-kernel.md](../../modules/core/runtime-kernel.md) |
| Crates | `euc_kernel` (L0), `euc_client` (L5); `euc_kernel_macros` is specified, not built |
| Level now | v1 partial plus the phase 3 network phases |
| Next level | v1 complete (M1), server loop (P3b), v2 pool and pipelined frames (P4) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `euc_kernel/src/lib.rs` (1,118 lines): `JobSystem` with four FIFO priority lanes, `JobHandle::wait`
  that helps while waiting, `for_each_chunk`; `TickClock` (default 120 Hz, at most 8 ticks a frame,
  `TickTime`, `nudge_time_scale`); `FramePacer` (caller supplies time); `FrameLoop` with
  `FramePhase` callbacks including `NetReceive`, `PostTick`, `NetSend`; `App` with
  `EnginePlugin { name, dependencies, build }`, `AppMode { Editor, Headless }`, `step_frames`,
  `step_ticks`, `step_net_ticks`.
- `euc_kernel/src/pie.rs` and `pie/game.rs`: the studio's Play protocol (`PieArgs`, `PieLink`,
  `TickGate`, `PieGame`, `PieSimulation`).
- `euc_client` (2,012 lines): the game window, `Features`, 2D, 3D and 2D-over-3D clients,
  `ClientArgs`, `content_source`, starter scenes. Tests in `euc_client/tests/client.rs`.
- **Missing:** a borrow-safe `scope` and `join`, work stealing, async jobs, deterministic and shuffle
  modes, the `ProfilerHooks` trait (diagnostics has a separate struct), latency markers, the server
  loop, reading any `kernel.*` setting (14 keys, none live), pause and step in the game window, frame
  pacing under the client (the client's frame is the window redraw, capped at 0.1 s).

## Work packages

### KERN-01 Run modes that refuse presentation plugins

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | S | — | review |

**Goal.** An `App` knows whether it may present (window, GPU, audio), and a server or test app refuses
a plugin that needs presentation, so a dedicated server cannot pick one up by accident.

**Read first.** Module spec items 14 and 18 of [What to build](../../modules/core/runtime-kernel.md#what-to-build);
`App::add_plugin`, `AppMode`, `EnginePlugin` in `lib.rs`.

**Change.** `euc_kernel/src/lib.rs`; callers of `AppMode::Editor`/`Headless` keep compiling.

**API.**

```rust
pub enum AppMode { Windowed, Editor, Headless, Server, Test }
impl AppMode { pub fn presents(self) -> bool; } // Windowed and Editor only
pub trait EnginePlugin: Send + Sync {
    fn name(&self) -> &'static str;
    fn dependencies(&self) -> &'static [&'static str] { &[] }
    fn needs_presentation(&self) -> bool { false }   // new, default false
    fn build(&self, app: &mut App);
}
pub enum KernelError { /* existing */ PresentationInHeadless { plugin: &'static str, mode: AppMode } }
```

**Steps.** Add the variants; `add_plugin` returns `PresentationInHeadless` when
`needs_presentation() && !mode.presents()`. Mark the renderer, audio-device and UI plugins (if they are
`EnginePlugin`s; grep `impl EnginePlugin`) as needing presentation.

**Tests.** `server_app_refuses_presentation_plugin`, `headless_app_accepts_sim_plugin`,
`windowed_app_accepts_presentation_plugin`.

**Settings.** None. **Done when.** `cargo test -p euc_kernel`; `cargo build --workspace`;
`cargo run -p xtask -- ci`.

**Review.** No new dependency in `euc_kernel`.

### KERN-02 `ProfilerHooks` trait

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** The kernel calls an installed profiler on job begin and end, wait begin and end, park and
unpark, and frame boundaries, at zero cost when none is installed.

**Read first.** Module spec item 17 and the `ProfilerHooks` part of the
[Public API sketch](../../modules/core/runtime-kernel.md#public-api-sketch); `euc_diagnostics`'
`ProfilerHooks` struct (DIAG-01 replaces it with an implementation of this trait).

**API.**

```rust
pub trait ProfilerHooks: Send + Sync + 'static {
    fn job_begin(&self, name: &'static str, priority: TaskPriority) {}
    fn job_end(&self, name: &'static str) {}
    fn wait_begin(&self) {}
    fn wait_end(&self) {}
    fn park(&self) {}
    fn unpark(&self) {}
    fn frame_mark(&self, frame: u64) {}
}
impl JobSystem { pub fn set_profiler(&self, hooks: std::sync::Arc<dyn ProfilerHooks>); }
```

**Tests.** `hooks_see_every_job` (a counting implementation sees N begins and N ends for N jobs),
`no_hooks_installed_is_default`.

**Settings.** None. **Done when.** `cargo test -p euc_kernel`; `cargo run -p xtask -- ci`.

**Review.** The no-hooks path is one relaxed atomic load or less per job.

### KERN-03 Borrow-safe `scope` and `join`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | L | — | review |

**Goal.** Callers can spawn jobs that borrow local data, with every job finished before `scope`
returns; ECS parallel waves (ECS-04) run on it.

**Read first.** Module spec item 5 of [What to build](../../modules/core/runtime-kernel.md#what-to-build)
and invariant 4; `JobSystem::spawn` and `JobHandle::wait`.

**API.**

```rust
impl JobSystem {
    pub fn scope<'env, R>(&self, f: impl for<'s> FnOnce(&Scope<'s, 'env>) -> R) -> R;
    pub fn join<A, B, RA, RB>(&self, a: A, b: B) -> (RA, RB)
    where A: FnOnce() -> RA + Send, B: FnOnce() -> RB + Send, RA: Send, RB: Send;
}
pub struct Scope<'s, 'env> { /* … */ }
impl<'s, 'env> Scope<'s, 'env> {
    pub fn spawn(&'s self, desc: JobDesc, f: impl FnOnce() + Send + 's);
}
```

**Steps.** Follow the `std::thread::scope` soundness pattern: a counter the scope waits on (helping
while it waits), and a panic in any job resumed in the caller after all jobs finish.

**Tests.** `scope_jobs_can_borrow_stack_data`, `scope_waits_for_all_jobs`,
`scope_propagates_panic_after_joining`, `nested_scopes_do_not_deadlock` (depth 4 on 2 workers),
`join_returns_both`.

**Settings.** None. **Done when.** `cargo test -p euc_kernel` 20 times in a row; `cargo run -p xtask -- ci`.

**Review.** Claude reads every `unsafe` line (lifetime erasure). Every block has `// SAFETY:` and a test.

### KERN-04 Deterministic and shuffle job modes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | KERN-03 | review |

**Goal.** A job system can run jobs in one fixed order, single-threaded or not, or in a seeded random
legal order to flush out order bugs.

**Read first.** Module spec item 16; settings `kernel.deterministic`, `kernel.shuffle_seed`.

**API.**

```rust
pub enum JobMode { Normal, Deterministic { single_thread: bool }, Shuffle { seed: u64 } }
impl JobSystem { pub fn with_mode(workers: usize, mode: JobMode) -> Self; pub fn mode(&self) -> JobMode; }
```

**Tests.** `deterministic_mode_same_order_any_worker_count` (record job ids in completion order at 1
and 8 workers); `shuffle_same_seed_same_order`; `shuffle_different_seed_different_order`.

**Settings.** `kernel.deterministic` and `kernel.shuffle_seed` become `live: true` once `App::new`
reads them (KERN-05).

**Done when.** `cargo test -p euc_kernel`; `cargo run -p xtask -- ci`.

**Review.** Shuffle uses `euc_math::HashRng` or `Rng`, never `thread_rng`.

### KERN-05 Read kernel settings at boot

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | KERN-04 | review |

**Goal.** `App` takes `kernel.workers`, `kernel.tick_rate`, `kernel.max_catchup_ticks`,
`kernel.max_frame_dt`, `kernel.max_time_scale_nudge`, `kernel.deterministic` and
`kernel.shuffle_seed` from resolved settings.

**Read first.** `docs/game-engine/settings.md`; how `euc_client` resolves player settings
(`Client::open`); `euc_reflect::settings` (`Resolved`, `Values`).

**API.** `impl AppDesc { pub fn from_settings(values: &euc_reflect::settings::Resolved) -> Result<Self, KernelError>; }`
(check the resolved-values type name in `euc_reflect::settings`).

**Tests.** `app_desc_from_settings_uses_rows`, `app_desc_rejects_zero_tick_rate`.

**Settings.** Set `live: true` on exactly the seven keys above in `runtime-kernel.settings.ron`.

**Done when.** `cargo run -p xtask -- check-settings`; `cargo test -p euc_kernel`; `cargo run -p xtask -- ci`.

**Review.** No key gets `live: true` that the code does not read.

### KERN-06 Latency markers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | KERN-02 | review |

**Goal.** Each frame records input sample, sim start and end, render submit and present times, and
publishes them as metrics.

**Read first.** Module spec item 12; `euc_diagnostics::MetricRegistry`.

**API.**

```rust
pub enum LatencyPoint { InputSample, SimStart, SimEnd, RenderSubmit, Present }
pub struct LatencyMarkers { /* frame, [Option<u64>; 5] in ns from euc_platform::now_ns */ }
impl FrameLoop { pub fn mark(&mut self, p: LatencyPoint, t_ns: u64); pub fn last_markers(&self) -> &LatencyMarkers; }
```

`euc_client` marks `InputSample` and `Present`; the frame loop marks the sim points.

**Tests.** `markers_recorded_in_order`, `missing_marker_is_none`.

**Settings.** None. **Done when.** `cargo test -p euc_kernel -p euc_client`; `cargo run -p xtask -- ci`.

**Review.** The kernel takes the time as an argument (no clock read inside the kernel's sim path).

### KERN-07 Frame pacing and Play's pause and step in the game window

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | KERN-06 | review |

**Goal.** The client's frame runs on the kernel's `FrameLoop` and `FramePacer`, and the studio's Play
can pause, resume and step a windowed game (today only Simulate can).

**Read first.** Module spec [Game client](../../modules/core/runtime-kernel.md#game-client);
`euc_client/src/run.rs`, `client.rs`; `pie::TickGate`, `PieGame::run_with_window`.

**Change.** `euc_client/src/run.rs`, `client.rs`; `euc_kernel/src/pie/game.rs`.

**Steps.** Drive the window's redraw from `FramePacer::pace` using `euc_platform::now_ns`; feed the
fixed tick through `TickGate` so `PieCommand::Pause`/`Step` work while the window stays responsive.

**Tests.** `client_pauses_and_steps_under_play` (headless device, offscreen client, scripted
`PieLink` input); `pacer_caps_frame_dt`.

**Settings.** `kernel.pacing` and `kernel.pacing_hz` become live if the client reads them here.

**Done when.** `cargo test -p euc_client -p euc_kernel`; manual: in the studio (its own repository), Play
a game in Standalone, pause and step work; `cargo run -p xtask -- ci`.

**Review.** A game's headless bot run still passes against the changed engine.

Still open:
- Person check: the manual check from Done when, on a machine with a display. In the studio (its own
  repository), Play a game in Standalone. Pause stops its fixed ticks while the window keeps drawing
  and responding, Step advances exactly one step, Resume carries on, and Stop closes the window.
  Record the game, the studio commit and the OS here.

### KERN-08 App state machine

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | KERN-01 | review |

**Goal.** Games share a small state stack (boot, menu, loading, play, pause and game-defined states)
with run conditions, instead of each game writing its own.

**Read first.** RFC-002's `kernel::state` row (direction review, "Every proposal"); gameplay
framework spec's game modes, to keep the two from overlapping.

**Steps.** First add the item to the module spec's **What to build** (it is not there yet) in this
WP's PR, then build it.

**API.**

```rust
pub trait AppStateKind: Copy + Eq + std::fmt::Debug + Send + Sync + 'static {}
pub struct AppStates<S: AppStateKind> { /* stack */ }
impl<S: AppStateKind> AppStates<S> {
    pub fn push(&mut self, s: S); pub fn pop(&mut self) -> Option<S>; pub fn replace(&mut self, s: S);
    pub fn current(&self) -> Option<S>; pub fn entered(&self) -> Option<S>; pub fn exited(&self) -> Option<S>;
}
```

**Tests.** `push_pop_replace`, `entered_and_exited_last_one_frame`.

**Done when.** `cargo test -p euc_kernel`; `cargo run -p xtask -- ci`.

**Review.** No game-specific states in the engine.

### KERN-09 Kernel agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | KERN-06 | review |

**Goal.** Agents read job pool state, tick rate, latency markers and the plugin list, and pause or
step a headless session, through `kernel.*` tools.

**Read first.** Module spec [Agent surface](../../modules/core/runtime-kernel.md#agent-surface);
`euc_agent_surface` and how `euc_ecs` registers its surface.

**Tests.** Contract tests in the `euc_agent_surface` style for each tool.

**Done when.** `cargo test -p euc_kernel -p euc_engine_mcp`; the tools appear in
`surface_namespaces`; `cargo run -p xtask -- ci`.

**Review.** Mutating tools need `session.manage`.

### KERN-10 Server tick loop

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | KERN-01, KERN-05 | todo |

**Goal.** A server app sleeps to each tick deadline, runs `NetReceive`/`Tick`/`PostTick`/`NetSend`,
and records CPU time per tick against the server budget.

**Read first.** Module spec item 18; task slicing step 10; roadmap P3 server budget (≤ 3 ms at 60 Hz).

**API.**

```rust
pub struct TickReport { pub tick: Tick, pub cpu_ns: u64, pub overran: bool }
impl App { pub fn run_server(&mut self, stop: impl Fn() -> bool, now_ns: impl Fn() -> u64) -> Vec<TickReport>; }
```

**Tests.** `server_loop_runs_phases_in_order`; `overrun_reported` (a tick that takes longer than its
period, with an injected clock).

**Done when.** `cargo test -p euc_kernel`; `cargo run -p xtask -- ci`.

**Review.** The clock is injected; tests never sleep.

### KERN-11 v2 job pool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | KERN-04 | todo |

**Scope.** Per-priority Chase-Lev deques with an injector, anti-starvation aging for `Background`,
help-while-waiting by priority, spin-then-park, thread topology (P-cores and E-cores), async jobs.
Split into deques, counters, parking and topology when expanded; loom tests required.

**Spec.** [What to build](../../modules/core/runtime-kernel.md#what-to-build) items 1 to 8, task slicing step 8.

### KERN-12 Pipelined frames and render phases

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | KERN-11, REND-03 | todo |

**Scope.** `FrameUpdate`, `RenderRecord` and `Submit` phases; frame N's render recording overlaps
frame N+1's simulation; `kernel.frames_in_flight` live; late input sampling in the pacer.

**Spec.** Items 10 and 11.

### KERN-13 v3 topologies and critical-path reports

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | KERN-12 | todo |

**Scope.** Console core maps, NUMA-aware stealing on servers, job-graph caching, machine-readable
critical-path reports for agents.

**Spec.** [Evolution path](../../modules/core/runtime-kernel.md#evolution-path) v3.

### KERN-14 Move the `kernel_*` agent surface into `euc_kernel`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | MCP-15 | review |

**Scope.** The `kernel_*` tools live in `euc_engine_mcp/src/kernel.rs` today. Move them into `euc_kernel`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. `euc_kernel` is at L0 like `euc_agent_surface`, so the move needs the peer edge `("euc_kernel", "euc_agent_surface")` in `engine/layers.ron`, a protected file whose change goes to the protected-file review first. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Notes (implementer).** Ollie approved the peer edge `("euc_kernel", "euc_agent_surface")` on 2026-10-24, after the protected-file review approved it with conditions; the edge, its comment and the reworded `euc_agent_surface` comment in `engine/layers.ron` follow them. The surface is `euc_kernel/src/agent_surface.rs`: `KernelSurface::new(Arc<dyn SessionAccess>)`, `SessionKernel` (the host's part; `SessionKernel::headless` builds it) and `KernelControl` (pause and time scale, the surface's own part). Its unit tests drive it over a small fake host; the old host tests moved unchanged to `euc_engine_mcp/tests/kernel.rs`. Tool names, schemas and versions are unchanged. The ECS edge (ECS-15) is not part of this change.

### KERN-15 One job pool per game process

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | IO-12 | todo |

**Scope.** After IO-12 a windowed game has the client's pool (content decode) and its `App`'s
pool, each `kernel.workers` threads. `App` can be built over an existing `Arc<JobSystem>`, and the
client shares its pool with the game's `App`, its `SimJobs` and its content, so the process runs
one pool. Decide how the deterministic and shuffle modes, which order simulation jobs, coexist
with streaming decode on the same pool (decode on a Normal-mode lane, or a second pool only in
those modes). Test: a windowed client with an `App` runs `kernel.workers` worker threads.

**Spec.** Module spec items 4, 8 and 16; [io-streaming](../../modules/assets/io-streaming.md),
Threading.

### KERN-16 2D clients without the world stack

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | — | review |

**Goal.** A 2D game's client links the canvas, UI, input, sound and settings, and none of the 3D
world features: `euc_client` gets a `world` feature, on by default, and a game built with
`default-features = false` compiles no characters, materials, lighting, sky, VFX or physics.

**Read first.** Module spec [Game client](../../modules/core/runtime-kernel.md#game-client);
`euc_client/src/features.rs`, `client.rs`, `starter.rs`, `tests/client.rs`; `xtask/src/server.rs`
(`closure_sides`); `engine/ci/pre-merge.ron`. The motivation: a `ClientDesc::two_d()` game
compiled `rapier3d` through `euc_char_render`, `euc_lighting` and `euc_vfx`. Background
(optional, outside this repository): the requesting game's notes; this WP is complete without
them.

**Change.** `euc_client/Cargo.toml` (`[features] default = ["world"]`; `euc_char_render`,
`euc_env_render`, `euc_lighting`, `euc_materials`, `euc_post`, `euc_vfx` and `euc_package` (for
its `prewarm`, which pulls `euc_materials`) become optional and `world` enables them), `features.rs`, `client.rs`, `starter.rs`, `lib.rs`, `tests/client.rs`;
`xtask/src/server.rs` or a new `xtask/src/closure.rs`; `engine/ci/pre-merge.ron`; the module
spec's Game client section and Implementation status; `progress.md` row 1.

**API.**

```rust
// Behind `world`: WorldFeatures, shading_models, FEATURES, FEATURES_WORLD_2D, EmptyScene,
// WorldFeatures::light_debug. Always present: Features, FEATURES_2D, EmptyCanvas, Camera,
// ClientDesc (both pipelines), Client::render, Client::render_2d, Client::shot.
pub struct Features {
    #[cfg(feature = "world")]
    pub world: Option<WorldFeatures>,
    pub canvas: Option<Canvas2d>,
    pub ui: UiFrameHandle,
}
impl Features {
    pub fn add(renderer: &mut Renderer, pipeline: PipelineKind, canvas: bool) -> Result<Self, String>;
    /// The 3D features. Exists only with `world`, so 3D calls in a 2D build fail to compile.
    #[cfg(feature = "world")]
    pub fn world(&self) -> Result<&WorldFeatures, String>;
}
```

`ClientDesc::new` keeps `PipelineKind::Deferred` as its default, so a 3D game reads the same; a
client built without `world` refuses `deferred` and `visbuffer` in `Client::open` and
`Client::headless` with an error naming the feature, so the mistake shows at start, not as a
blank frame.

**Steps.**
1. Make the six crates optional behind `world` and put the 3D code behind `#[cfg(feature =
   "world")]`. `Client::shot` resets post history and reads exposure only when the world is there.
2. Gate the world tests in `tests/client.rs` per test; the 2D tests run in both builds.
3. Add an `xtask` closure check, run by the existing `server check` step so CI gains no step: the
   normal closure of `euc_client` with no default features contains none of `euc_char_render`,
   `euc_lighting`, `euc_env_render`, `euc_materials`, `euc_vfx`, `euc_physics`, `euc_geometry`,
   `euc_weather`, `rapier3d`. `euc_post` stays in the 2D closure: `euc_settings`' session locks
   read its `PostProfileRules`, and it links no 3D crate (reviewer-approved, 2026-10-30). The list
   is a constant beside `FORBIDDEN`, with this WP's id. The check also follows the crate's own
   dev-dependencies, which `--all-targets` builds, and fails if they turn on any of its features.
4. Add a pre-merge step after clippy, named `clippy 2d client`: `cargo clippy -p euc_client
   --no-default-features --all-targets -- -D warnings`, so the 2D build compiles in CI.
5. The Game client section says that Cargo unifies features across a workspace: if any member of
   a game's workspace enables `euc_client`'s defaults, every member gets `world`.

**Tests.** `two_d_client_without_world_opens_and_draws` (headless, `--no-default-features` build
only, through the 2D test path); `deferred_needs_the_world_feature` (no-world build: `open` and
`headless` refuse `deferred` with the message); the closure check's unit test against a fixture
metadata document, in the style of `server.rs`'s tests.

**Settings.** None.

**Done when.** `cargo test -p euc_client`; `cargo test -p euc_client --no-default-features`;
`cargo tree -p euc_client --no-default-features -e normal | grep -c rapier3d` prints 0;
`cargo run -p xtask -- check-server`; `cargo run -p xtask -- ci`.

**Review.** No `cfg` leaks a world type into an always-present signature; the default build's
public API is unchanged (`cargo public-api` diff or a read of `lib.rs`); the new CI step is on
clippy's artifacts and adds minutes, not a full rebuild. `engine/ci/pre-merge.ron` is a protected
area: qa-lead approves the new step.

### KERN-17 Headless shots, canvas restore and GPU frame time

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | — | review |

**Goal.** `--shot` works on a machine that cannot open a window, a lost GPU device no longer
blanks a 2D game, and the diagnostics overlay shows the GPU's frame time next to the CPU's.

**Read first.** `euc_client/src/run.rs`, `client.rs` (`open`, `headless`, `recover_device`,
`render_2d`), `starter.rs`; `euc_renderer/src/canvas.rs`; `Renderer::pass_timings`;
`euc_client/src/overlay.rs` and `euc_diagnostics::publish_frame`. Background (optional, outside
this repository): the requesting game's notes (2D notes 07 and 11); this WP is complete without
them.

**Change.** `euc_client/src/run.rs`, `client.rs`, `overlay.rs`; `euc_renderer/src/canvas.rs`;
`euc_diagnostics` frame metrics (one gauge); the runtime-kernel and renderer module specs'
Implementation status; `progress.md` rows 1 and 16; the diagnostics module spec's Implementation
status; `progress.md` row 7.

**API.**

```rust
// euc_client
/// With `desc.offscreen`, runs without an event loop or window: a headless device, the game's
/// frames until it returns false. Otherwise as before.
pub fn run<G: Game, F>(desc: ClientDesc, make: F) -> Result<(), String>;

// euc_renderer
impl Canvas2dFeature {
    /// A canvas feature that draws through an existing handle, so a game's clone survives a
    /// device loss. Its textures upload again from the handle's CPU copies.
    pub fn with_canvas(canvas: Canvas2d) -> Self;
    pub fn over_world_with(canvas: Canvas2d) -> Self;
}
impl Canvas2d {
    /// Marks every live texture for upload from its CPU copy (the last `add_texture` or
    /// `update_texture` data). The client calls it when it rebuilds the features.
    pub fn reupload_all(&self);
}
// euc_diagnostics: FRAME_METRICS gains "euc.frame.gpu_us" (gauge, µs, like euc.frame.time_us):
// the sum of the last read pass timings, published only while passes are timed.
```

**Steps.**
1. `run`: when `desc.offscreen`, build `Client::headless(desc)`, `start_game`, then call
   `frame` until it returns false or errors; no `EventLoop` is created. `ClientArgs::apply` already
   sets `offscreen` for `--shot`.
2. `Canvas2d` keeps each live texture's RGBA (it already holds it until upload; keep it after, in
   the shared state, freed by `remove_texture`). `recover_device` builds the canvas feature from the
   existing handle (`with_canvas` / `over_world_with`) and calls `reupload_all`, so the game's
   handle and texture ids stay valid. `take_device_lost` still reports the loss for 3D content.
3. The client publishes `euc.frame.gpu_us` each frame from `Renderer::pass_timings` (it already
   reads them for the agent surface), and the overlay's frame page shows it with the CPU frame
   time; while passes are not timed its row stays in place and shows as not measured.
4. The client docs (module spec, Game client) say that Mesa's lavapipe (`mesa-vulkan-drivers`)
   is enough for offscreen shots, as the GPU tests already fall back to it.

**Tests.** `offscreen_run_draws_without_an_event_loop` (`run` with an offscreen 2D desc and a game
that draws three frames and quits returns `Ok` after three frames; the offscreen path is a
function with no winit type in it, so it cannot open a window); `canvas_handle_survives_recovery`
(headless 2D client, a texture added through the game's handle, `Device::simulate_loss`, one
frame: the same handle and texture id draw the texture again, checked by capture);
`canvas_reupload_restores_textures` (unit, CPU side: live textures are queued again, removed ones
are not); `gpu_frame_gauge_is_published` (headless client with pass timing on: the gauge is
present and above 0; with timing off it is absent).

**Settings.** None.

**Done when.** `cargo test -p euc_client -p euc_renderer`; `env -u DISPLAY -u WAYLAND_DISPLAY
cargo test -p euc_client offscreen_run_draws_without_an_event_loop` passes on Linux; `cargo run -p
xtask -- ci`.

**Review.** The windowed path is unchanged; the offscreen path never constructs a winit type;
CPU copies are freed on `remove_texture` and not duplicated per update; the gauge is not published
when timing is off. The renderer spec states that the canvas keeps a CPU copy of each live texture
(RAM equal to the textures' size) so it survives a device loss.

### KERN-18 2D clients without the 3D importers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | KERN-16, AUD-12 | review |

**Scope.** With `world` and `opus` off, `cargo tree -p euc_client --no-default-features -e
normal` still lists `gltf`, `meshopt`, `ufbx`, `parry3d` and `euc_physics_cook`: `euc_client`
depends on all of `euc_asset_pipeline`, and so does `euc_renderer`, which needs only
`CookedTexture`, `TextureFormat` and `encode_png` at run time and the source loader for its 3D
mesh previews. KERN-16's closure check passes because its list names `euc_physics` but none of
these. Give `euc_asset_pipeline` a default `mesh` feature that holds the glTF, FBX and OBJ
importers, mesh optimisation and meshlets, and the collider cook (with `euc_physics_cook`); a build
without it refuses a mesh or scene source with an error naming the feature, as `opus` does for
Opus. `euc_renderer` turns the pipeline's default features off and puts its mesh previews behind a
`mesh-preview` feature of its own; `euc_client`'s `world` turns both on. Add `gltf`, `meshopt`,
`ufbx`, `parry3d` and `euc_physics_cook` to KERN-16's 2D-forbidden list. A cook without `mesh`
gives the same build id as one with it for content that has no meshes, so the physics cook's
fingerprint joins the build id only when a collider was cooked. Commit the `Cargo.lock` change
(BUILD-17).

**Spec.** The runtime-kernel spec's Game client section; the asset-pipeline spec's cook targets
and features; KERN-16; AUD-12 (the pattern for a default feature and its refusal message).

**Built.** `euc_asset_pipeline` has a default `mesh` feature (`gltf`, `ufbx`, `meshopt`,
`euc_physics_cook`); without it the importers, `optimize_mesh`, `build_meshlets`, `acmr`,
`encode_cooked_mesh`, `SourceLoader::load_mesh` and the collider cook are not compiled, a scene
source fails to cook and to load with `scene_import::mesh_off`. The collider format and cooker
fingerprint join a package's build id only when the package holds a cooked collider, so content
with no colliders gets the same build id from a build with or without `mesh`
(`no_mesh_and_mesh_builds_agree_on_build_ids_without_colliders`, run in both builds); this
changes, once, the build id of existing packages without colliders. The importers' versions moved to `scene_import.rs` so cache keys
do not change. `tools` and the cook binary require `mesh`; `euc_materials`, `euc_animation` and
`euc_verify` turn it on, `euc_client`'s `world` turns it on, and `euc_renderer` keeps it off (its
preview tests turn it on as a dev-dependency), so no renderer feature or type move was needed.
`server::LEAN` forbids `euc_physics_cook`, `gltf`, `meshopt`, `parry3d` and `ufbx` in the
`euc_client` and `euc_asset_pipeline` rows. A renderer row was not added: its own
`test-scene` dev-dependency trips the rule that dev-dependencies turn on none of a lean crate's
features, and the client's row covers its closure. The pre-merge pipeline gains `test no mesh
cook`, which runs `no_mesh_build_refuses_scenes`.

**Resolution (delegated review, 2026-10-30):** item 2 of Ollie's P3c decision (moving the
cooked-texture types the renderer reads out of `euc_asset_pipeline`, in
`reviews/2d-engine-recommendations-decision.md`) is deferred. The `mesh` feature already meets the goal: the
2D client's normal closure provably links no importer (`server::LEAN`, `cargo tree`), so the move
waits for the Follow-up below, when a simulation or server crate needs those types. Ollie marks
this Decided.

**Follow-ups.** `euc_renderer` still depends on `euc_asset_pipeline`, now without the importers,
for `CookedTexture`, `TextureFormat` and `encode_png`; APIPE-17 (#263) adds `SpriteSheetIr` and
`ClipIr` to that list, and `ClipIr`'s timing is meant for simulation code too. When a simulation or
server crate needs them, move these runtime types into a format crate with no cook code, as
`euc_physics_format` is for colliders (see `reviews/apipe17-pr263-review.md`, "For later WPs").

## Module rules for implementers

1. All engine parallelism goes through `JobSystem`; no other crate spawns threads (README §8.2 lists
   the exceptions).
2. A wait never parks while runnable jobs of equal or higher priority exist.
3. `scope` returns only after every job spawned inside it completes.
4. Simulation never reads wall-clock time; it uses `TickClock`.
5. Ticks are `u64` and monotonic; ticks and frames are never conflated.
6. Deterministic mode output does not depend on worker count.
