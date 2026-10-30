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

## Module rules for implementers

1. All engine parallelism goes through `JobSystem`; no other crate spawns threads (README §8.2 lists
   the exceptions).
2. A wait never parks while runnable jobs of equal or higher priority exist.
3. `scope` returns only after every job spawned inside it completes.
4. Simulation never reads wall-clock time; it uses `TickClock`.
5. Ticks are `u64` and monotonic; ticks and frames are never conflated.
6. Deterministic mode output does not depend on worker count.
