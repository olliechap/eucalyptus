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
| M0 | S | — | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-a.md` A7; record `reviews/done-sweep/KERN-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### KERN-02 `ProfilerHooks` trait

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-a.md` A6; record `reviews/done-sweep/KERN-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### KERN-03 Borrow-safe `scope` and `join`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | L | — | done |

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

**Fix (done-sweep finding A1, review; reviewed in `reviews/kern03-pr513-review.md`).** A panicking
`ProfilerHooks` method could unwind out of `scope` while borrowed jobs ran, or drop a job unrun. The
pool now catches a panic in the job, wait and park hooks, `Job::run` never unwinds or drops a job
unrun, and a drop guard in `scope` finishes the wait on any unwind; with nothing pending the guard
returns at once and runs nothing. It differs from the ruling's wording in two ways, both accepted
in the review (U3, U4):
- A hook's panic is caught and dropped where it happens, not resumed in the caller after the wait:
  `wait_end` runs in a `Drop`, and a profiler's panic is not the waiting caller's. The panic hook
  prints it; nothing counts it yet.
- The guard keeps running queued jobs while a job is pending, instead of only blocking on the
  condvar: the shuffle mode has no workers, so a guard that did not help would hang there.

No hook can make `scope`'s wait unwind any more, so the guard in `scope` is defence in depth:
`scope_guard_finishes_the_wait_on_an_unwind` drives the guard itself, and removing it from `scope`
fails no test. Tests: `scope_survives_a_panicking_profiler`,
`scope_guard_finishes_the_wait_on_an_unwind`, `scope_guard_runs_nothing_when_nothing_is_pending`,
`a_panicking_job_hook_still_runs_the_job`, `a_panicking_park_hook_leaves_the_worker_alive`. The two
`scope` tests that slept use a channel instead. `xtask miri` runs the `scope` tests under Miri after
`euc_memory`'s.

Miri then found a second fault, there since KERN-03 was built and the one `std::thread::scope` had:
the pool's job held the scoped closure as a plain value, so the closure's borrows were still
arguments of a running call after the job lowered the count, while the caller could already free
them. The job now holds the closure in a `MaybeDangling` (a `MaybeUninit`), takes it out, runs it and
drops it before it touches the count. Miri caught it in `parallel_for_visits_every_index_once`
(`ci-logs/kern03-unwind-miri-a6e65d1.log`), but only on some schedules: an earlier Miri run of the
same code had passed. `scope_job_tail_outlives_its_borrows` holds a job just after it lowers the
count (a test-only seam in `Scope::spawn`) while the test frees what it borrowed, so Miri reports
the fault on every run when the wrapper is removed.

Follow-ups from that review, none of which holds this WP:
- A `JobStats::hook_panics` counter, so a hook's caught panic is visible beyond the panic hook's
  print (U3). Whether the pool then removes a profiler that panicked is a person's decision.
- No test makes `scope`'s own wait unwind, so removing the guard from `scope` fails none (U4).
- `scope` hangs, rather than unwinds, if `submit` panics after the count went up (U6); and
  `Profiler::set` drops the old hooks under its write lock (U6).
- The Miri step names its `scope` tests by filter and does not check how many ran, and its
  must-run rule ignores `euc_kernel/Cargo.toml` and edits to the step's own test list (U8).
- Miri runs one schedule in ci; run three seeds of the kernel's `scope` tests there (about 100 s
  each on four cores, so about 5 minutes more). A Tree Borrows run. loom is not used (U7, V6, V7).

**Settings.** None. **Done when.** `cargo test -p euc_kernel` 20 times in a row; `cargo run -p xtask -- ci`.

**Review.** Claude reads every `unsafe` line (lifetime erasure). Every block has `// SAFETY:` and a test.

The done sweep's Still open items (`reviews/done-sweep/batch1-ruling-a.md` A1 to A3) are met by the
fix above, the recommended ones too: the sleeps became a channel and ci's Miri step runs the
`scope` tests (`reviews/kern03-pr513-review.md`).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/kern03-pr513-review.md` U1 to U10 and V1 to V7, which close `reviews/done-sweep/batch1-ruling-a.md` A1 to A3, with the 20 runs of `cargo test -p euc_kernel` logged (`ci-logs/kern03-unwind-20-runs-11edc6d.log`, "runs that failed: 0 of 20"; `euc_kernel` is unchanged from 11edc6dc to cff5ffed), Miri over seeds 0 to 8 (`ci-logs/kern03-unwind-miri-seeds-11edc6d.log`) and the debug-on run (`ci-logs/kern03-unwind-debug-on-cff5ffe.log`); the follow-ups above do not hold it; record `reviews/done-sweep/KERN-03.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### KERN-04 Deterministic and shuffle job modes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | KERN-03 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-a.md` A6, with the architect's sign-off (delegated) for the peer edge `("euc_kernel", "euc_math")`; record `reviews/done-sweep/KERN-04.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### KERN-05 Read kernel settings at boot

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | KERN-04 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-a.md` A2, with the architect's sign-off (delegated) for the peer edge `("euc_kernel", "euc_reflect")`, the two non-live Session keys accepted as built, and KERN-23 filed; record `reviews/done-sweep/KERN-05.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### KERN-06 Latency markers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | KERN-02 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-a.md` A3, with the architect's sign-off (delegated) for the `("euc_diagnostics", "euc_kernel")` edge (`engine/layers.ron`:211); record `reviews/done-sweep/KERN-06.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### KERN-07 Frame pacing and Play's pause and step in the game window

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | KERN-06 | done |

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
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-20): the manual check from Done when, on a machine with a display. In the studio (its own
  repository), Play a game in Standalone. Pause stops its fixed ticks while the window keeps drawing
  and responding, Step advances exactly one step, Resume carries on, and Stop closes the window.
  Record the game, the studio commit and the OS here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-a.md` A3, with the display Person check carried to VER-23, filed here; record `reviews/done-sweep/KERN-07.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### KERN-08 App state machine

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | KERN-01 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-a.md` A5, with KERN-26 filed; record `reviews/done-sweep/KERN-08.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### KERN-09 Kernel agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | KERN-06 | done |

**Goal.** Agents read job pool state, tick rate, latency markers and the plugin list, and pause or
step a headless session, through `kernel.*` tools.

**Read first.** Module spec [Agent surface](../../modules/core/runtime-kernel.md#agent-surface);
`euc_agent_surface` and how `euc_ecs` registers its surface.

**Tests.** Contract tests in the `euc_agent_surface` style for each tool.

**Done when.** `cargo test -p euc_kernel -p euc_engine_mcp`; the tools appear in
`surface_namespaces`; `cargo run -p xtask -- ci`.

**Review.** Mutating tools need `session.manage`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-a.md` A5 (sample, passed); record `reviews/done-sweep/KERN-09.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### KERN-10 Server tick loop

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | KERN-01, KERN-05 | done |

**Goal.** A server or headless app sleeps to each tick deadline on an injected clock, runs
`NetReceive`, `Tick`, `PostTick`, `NetSend` and `AgentSync`, drops deadlines instead of spiralling
after a stall, and reports each tick's busy time against `kernel.server_tick_budget_ms`, with
nothing allocated per tick.

**Read first.** Module spec item 18, task slicing step 10, "Fixed-step accumulator", "Performance
budgets" (the server jitter row) and "Data formats and schemas"; roadmap P3 server budget (≤ 3 ms
at 60 Hz); `docs/game-engine/settings.md`; `App::step_net_ticks`, `TickClock`, `FrameLoop::run_phase`
and `AppDesc::from_settings` in `lib.rs`; `euc_transport/tests/common/alone.rs` and
`hot_path_alloc.rs` (the counting-allocator pattern).

**Change.** New `euc_kernel/src/server.rs` (the clock trait and its two clocks, `TickReport`,
`ServerRunSummary` and its histogram). `lib.rs`: `App::run_server`, a private `net_tick()` shared
with `step_net_ticks`, `AppDesc::server_tick_budget_ms`, `KernelError::ServerLoopInPresentingApp`.
`runtime-kernel.settings.ron`, the module spec and `progress.md` as below. No new crate dependency.

**API.**

```rust
/// A monotonic clock a loop reads and sleeps on. Time never decreases.
pub trait LoopClock {
    fn now_ns(&self) -> u64;
    /// Returns once `now_ns() >= deadline_ns`; at once if it already is.
    fn sleep_until(&mut self, deadline_ns: u64);
}
/// Real time: reads the given clock (a server passes `euc_platform::now_ns`) and sleeps with
/// `std::thread::sleep` until the deadline. No spin.
pub struct SystemLoopClock { /* … */ }
impl SystemLoopClock { pub fn new(now_ns: impl Fn() -> u64 + Send + 'static) -> Self; }
/// Time that moves only when told: `sleep_until` jumps to the deadline. For tests, and for
/// sessions that run a server faster than real time.
pub struct ManualLoopClock { /* … */ }
impl ManualLoopClock { pub fn new(start_ns: u64) -> Self; pub fn handle(&self) -> ManualTime; }
#[derive(Clone)] pub struct ManualTime { /* … */ } // Send + Sync
impl ManualTime { pub fn now_ns(&self) -> u64; pub fn advance(&self, ns: u64); }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickReport {
    pub tick: Tick,
    pub start_ns: u64,    // clock reading as NetReceive began
    pub late_ns: u64,     // start_ns minus this tick's deadline
    pub busy_ns: u64,     // NetReceive start to AgentSync end: wall time, not thread CPU time
    pub dropped: u64,     // deadlines dropped just before this tick
    pub overran: bool,    // busy_ns > one period
    pub over_budget: bool, // busy_ns > kernel.server_tick_budget_ms
}
#[derive(Clone, Debug)]
pub struct ServerRunSummary {
    pub ticks: u64, pub dropped: u64, pub overruns: u64, pub over_budget: u64,
    pub max_busy_ns: u64, pub p99_busy_ns: u64, pub max_late_ns: u64,
    /* private: fixed busy-time histogram over the whole run */
}
impl ServerRunSummary { pub fn busy_percentile(&self, q: f64) -> u64; }

impl App {
    pub fn run_server(
        &mut self,
        clock: &mut impl LoopClock,
        stop: impl FnMut() -> bool,
        on_tick: impl FnMut(&TickReport),
    ) -> Result<ServerRunSummary, KernelError>;
}
pub struct AppDesc { /* existing */ pub server_tick_budget_ms: f64 } // default 3.0
pub enum KernelError { /* existing */ ServerLoopInPresentingApp { mode: AppMode } }
```

**Steps.**
1. `run_server` returns `ServerLoopInPresentingApp` when `self.mode().presents()`; Server,
   Headless and Test run. It sets the tick clock's nudge bound to 0 (servers tick at scale 1.0)
   and reads the rate once; the rate is fixed for the run.
2. `origin` is the first clock reading. Slot *s* is due at
   `origin + ⌊s × 1_000_000_000 / hz⌋`, computed in `u128` with saturating adds, never by adding
   a truncated period. Every clock reading is latched: `now = max(now, last_now)`.
3. Each iteration: if `stop()` is true, return. If `now` is before the next deadline, call
   `sleep_until(deadline)` and read the clock again. Otherwise count the slots due,
   `due = ⌊((now − origin + 1) × hz − 1) / 10⁹⌋ − next_slot + 1`, the last slot whose deadline has passed (in `u128`); if it is over
   `max_catchup_ticks`, drop `due − max_catchup_ticks` slots: the deadline moves on by whole slots and stays on the grid, and the count goes to
   `TickReport::dropped`, the summary and `TickClock`'s dropped counter (`dropped_ticks()`, which
   `kernel_status` reports). The reading that made the decision is `start_ns`.
4. The tick: clear `frames.ran` (keeping its capacity), then `net_tick()` (the clock's `step`,
   `frame += 1`, the five phases with the fixed `dt`), which `step_net_ticks` also uses; read the
   clock for `busy_ns`; update the summary; call `on_tick`. Phase callbacks never see wall time.
5. The summary's busy histogram is log-linear, with 16 sub-buckets per power of two (≤ 6.25%
   error); values under 1 µs share the first bucket and values over 2³⁶ ns the last. It is held
   inline, so its size does not depend on the run's length, and nothing allocates. A percentile
   is the upper edge of the bucket holding that rank, clamped to `max_busy_ns`, so it never
   under-reports.
6. `AppDesc::from_settings` reads `kernel.server_tick_budget_ms` (0.5 to 100) like the other keys.
7. Doc comments: `stop` is checked before the first tick and before every sleep, so stopping
   takes at most one period plus one tick; the kernel installs no signal handler (a server binary
   maps SIGTERM to its stop flag); after `run_server` returns, the caller runs any final flush;
   a second call continues the tick numbers.

**Tests** (an injected clock; nothing sleeps).
- `server_loop_runs_phases_in_order`: three ticks log the five phases in order each tick, tick
  numbers rise by one, and `last_step_log` holds only the last tick's callbacks.
- `server_loop_sleeps_to_each_deadline`: at 60, 120 and 128 Hz, over 1,000 ticks, every deadline
  `sleep_until` receives is `origin + ⌊k × 10⁹ / hz⌋` (tick 60 at 60 Hz is due at exactly
  `origin + 1 s`), rising strictly.
- `overrun_reported`: a `Tick` callback advances the clock by 1.5 periods; that tick has `overran`,
  the next starts at once with `late_ns > 0`, and no sleep goes backwards.
- `a_long_stall_drops_ticks_instead_of_spiralling`: at 128 Hz, where the period is a whole
  7,812,500 ns, a 20-period stall with `max_catchup_ticks` 8
  runs 8 catch-up ticks back to back and drops 12; the first of them reports `dropped == 12`,
  `clock().dropped_ticks()` is 12, and the next deadline is on the original grid.
- `every_slot_is_run_or_dropped_once`: a property test with busy times and stalls drawn from a
  seeded `euc_math` RNG: `ticks + dropped` equals the slots elapsed, `late_ns` stays under
  `max_catchup_ticks × period`, and deadlines stay on the grid.
- `a_clock_that_goes_backwards_is_latched`: a clock that steps back gives no panic, no negative
  `late_ns` or `busy_ns`, and no earlier deadline.
- `a_clock_near_u64_max_does_not_panic`: start a few periods below `u64::MAX`; stop after 10 ticks.
- `stop_is_checked_every_tick`: `stop` true at once runs no tick and no sleep; `stop` after 5
  runs exactly 5.
- `run_server_twice_continues_ticks`.
- `run_server_refuses_a_presenting_app`: Windowed and Editor refused; Server, Headless and Test run.
- `server_sim_does_not_see_wall_time`: two runs with different busy times, stalls and a prior
  `nudge_time_scale(1.02)` give the same per-tick `(tick, frame, dt)` log in the phases, with `dt`
  equal to `1 / hz`.
- `p99_covers_the_whole_run`: 10,000 ticks at 1 ms, with 2% of them at 10 ms in the first second,
  report p99 within 10 ms plus 6.25% and never above `max_busy_ns`; with 0.5% at 10 ms, p99 is
  within 1 ms plus 6.25%.
- `over_budget_follows_the_setting` and `app_desc_reads_server_tick_budget` (it rejects 0.1 and 200).
- `system_clock_returns_at_once_past_the_deadline`: with a fake `now` past the deadline,
  `sleep_until` returns without sleeping.
- `server_loop_allocates_nothing_per_tick`: one test in its own `harness = false` binary
  (`euc_memory::CountingAllocator`, the `alone` helper copied in): a run of 4,096 ticks allocates
  exactly as much as a run of 16.

**Settings.** Add to `runtime-kernel.settings.ron`, section `Time`, after `kernel.max_time_scale_nudge`:

```ron
        (
            // The roadmap's P3 server budget is 3 ms a tick at 60 Hz; the spec gives no range.
            // 0.5 to 100 ms covers every allowed tick rate (100 ms is one tick at 10 Hz).
            key: "kernel.server_tick_budget_ms",
            name: "Server tick budget",
            help: "Busy time a server tick may take before it counts as over budget. It only reports; the loop never cuts a tick short.",
            section: "Time",
            kind: Float(min: 0.5, max: 100),
            default: 3.0,
            unit: "ms",
            scope: Game,
            restart: true,
            phase: 3,
            live: true,
            spec: "Data formats and schemas",
        ),
```

Add its row to the spec's "Data formats and schemas" table:
`| kernel.server_tick_budget_ms | 3 ms | Server tick busy-time budget (roadmap P3: ≤ 3 ms at 60 Hz). 0.5–100. Reported per tick; never enforced |`.
No other key changes; `kernel.spin_before_park_us` stays the idle worker spin.

**Docs.** The spec's Implementation status gets a "Done (server loop, KERN-10, review)" paragraph
(busy wall time, not thread CPU time; the kernel still reads no clock of its own); the kernel row
in `progress.md` notes the server tick loop at review.

**Done when.** `cargo test -p euc_kernel`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** The clock is injected and tests never sleep; nothing allocates per tick; no phase sees
wall time; no new crate edge; only `kernel.server_tick_budget_ms` gains `live: true`.

**Built (2026-11-06).** As written. `server.rs` holds the clocks, `TickReport`, `ServerRunSummary`
and the histogram; `lib.rs` has `App::run_server`, `net_tick`, `AppDesc::server_tick_budget_ms`
and `KernelError::ServerLoopInPresentingApp`. Step 3's due count is the last slot whose
deadline has passed, `⌊((now − origin + 1) × hz − 1) / 10⁹⌋`, so the count agrees with the
deadlines when the period is not a whole number of nanoseconds (`last_due_slot_matches_the_deadlines`).
The allocation test runs one tick before counting, so the callback log has its capacity, then
compares 16 ticks with 4,096. Tests: `tests/server_loop.rs` (the fourteen above),
`tests/server_alloc.rs`, `app_desc_reads_server_tick_budget` in `lib.rs`, and two histogram and
slot tests in `server.rs`.

**Still open.**
- Filed as KERN-24 (`reviews/done-sweep/batch12-ruling-a.md` A2): thread CPU time per tick, the 128 Hz `server_tick_soak` against
  the spec's jitter row (its reference-machine run carried to VER-20 through KERN-24), and
  publishing `euc.kernel.server.*` metrics from `TickReport`.
- The spec's open question on a kernel → platform edge stays open; this WP does not need it.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-a.md` A2, with the rule 11 lead at `tests/common/alone.rs`:52 ruled acceptable and KERN-24 filed; record `reviews/done-sweep/KERN-10.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### The v2 job pool, split (was KERN-11)

KERN-11 (P4, XL, depends on KERN-04) was split on 2026-12-10 into seven packages, as its outline
asked (deques, counters, parking, topology) with async jobs on their own:

| WP | What | Size | Depends on |
|---|---|---|---|
| KERN-11a | A fixed-capacity Chase-Lev deque of job tokens and the job record arena, with loom models | M | KERN-04 |
| KERN-11b | The `Normal` mode on per-worker, per-priority deques, an injector and the priority sweep | L | KERN-11a |
| KERN-11c | Atomic counters: allocation-free `spawn`, `JobHandle` on a counter, `spawn_after` | L | KERN-11b |
| KERN-11d | Help-while-waiting by priority, and `Background` aging | M | KERN-11c |
| KERN-11e | Spin-then-park on a per-worker event | M | KERN-11b |
| KERN-11f | Thread topology: P-cores, E-cores and pinned workers | L | KERN-11b |
| KERN-11g | Async jobs (`spawn_async`) | L | KERN-11c, KERN-11e |

KERN-12 now depends on KERN-11d and KERN-11e. The seven come to about 22 agent-days against the
outline's 8: the outline's XL did not count loom models, the allocation guarantees the pool has
gained since (KERN-31, KERN-34, ECS-35) or the platform's topology half.

**What every part keeps.** These hold after each of the seven, and each WP's tests include the
existing ones that pin them, unchanged:
- **The ordered modes.** `JobMode::Deterministic` (both forms) and `JobMode::Shuffle` keep
  today's single locked queue, its order and its tests (KERN-04, KERN-41's
  `a_deterministic_app_on_a_shared_pool_keeps_its_order_under_decode_traffic`). Only the `Normal`
  mode with workers moves onto the deques. The locked queue stays in the crate as the ordered
  modes' queue, renamed `OrderedQueue`.
- **No workers.** A pool with no workers (a browser build, KERN-32; the single-thread modes) runs
  its jobs inline exactly as now and makes no deques, no arena and no worker events.
- **Zero allocation on a reserved pool.** `tests/scope_alloc.rs`, `euc_ecs`'s `tests/wave_alloc.rs`
  (0 allocations a warm run, ECS-35) and `euc_physics`'s `tests/batch_jobs_alloc.rs` pass
  unchanged. `Reservation`'s fields and meaning do not change: `queue_depth` now also sizes the
  record arena and the injector, so a reserved pool still never grows.
- **`Scope` soundness.** A scoped job runs exactly once and is never dropped unrun (the SAFETY
  argument in `Scope::spawn`), its closure's borrows end before it lowers its scope's count
  (`scope_job_tail_outlives_its_borrows`), and `scope` returns only after every job it spawned has
  ended (invariant 4).
- **The shared pool.** `App::with_jobs` and `KernelError::JobPoolMismatch` (KERN-15, KERN-41) are
  unchanged.
- **Tags and hooks.** Every job runs under its `JobDesc::tag` (KERN-37), profiler hooks are
  caught (KERN-03's fix), and workers are spawned guarded (KERN-42).

**Choices these WPs are written on**, ruled by Ollie on 2026-12-10 (PR #985, each on the recommended option; the `xtask loom` step runs in ci when the pool's sync files change):
- **In-house deques, not `crossbeam-deque`.** The module spec's Open-source table names
  `crossbeam-deque` for v2. It cannot keep KERN-34's guarantee: its `Injector` allocates a block
  every 63 pushes for as long as the pool runs, its deques grow by reallocation, and their
  memory is reclaimed through `crossbeam-epoch`, whose deferred frees allocate. A deque of fixed
  capacity that holds 8-byte tokens (a record index and a generation) in `AtomicU64` slots needs
  no reclamation at all, and its steal reads only atomics, so it has no racy read of a job.
  When a deque is full, the push goes to the injector instead of growing.
- **Jobs live in a record arena, not in the deque.** A job record (today's `Job`: 128 bytes since
  KERN-34) sits in a slot of the pool's arena with an atomic state (`Free`, `Queued`, `Claimed`)
  and a generation. Whoever pops or steals a token runs the job only if its claim (a CAS from
  `Queued` to `Claimed` at that generation) wins; a stale token is skipped. This is what lets a
  waiter run the very job it waits for wherever it is queued (KERN-11d), and lets aging move a job
  without touching another worker's deque.
- **`loom` as a dev-dependency.** `loom` 0.7 (MIT) is already in `Cargo.lock` through
  `tracy-client`; KERN-11a adds it to `[workspace.dependencies]` and to `euc_kernel`'s
  dev-dependencies under `cfg(loom)`. No runtime crate is added by any of the seven.
- **`JobHandle` stays `Clone`, not `Copy`.** The module spec sketches an 8-byte `Copy` handle on
  `JobSystem::global()`. The engine runs several pools in one process (tests, sessions, a Shuffle
  app beside the client's pool), so a handle keeps its pool (`Arc<Shared>`, cloned without
  allocating) beside its counter's index and generation.

### KERN-11a A fixed-capacity Chase-Lev deque and the job record arena

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | KERN-04 | done |

**Goal.** Two crate-private building blocks, tested on their own and used by nothing yet: a
work-stealing deque of job tokens with LIFO pop for its owner and FIFO steal for everyone else,
and an arena of job records that hands out, claims and frees slots without a lock. Both are
model-checked with loom.

**Read first.** Module spec [Job system](../../modules/core/runtime-kernel.md#job-system),
[Memory](../../modules/core/runtime-kernel.md#memory), invariants 5 and 9, "Known traps" (memory
orderings), "Human review required". Chase and Lev 2005 and Lê, Pop, Cohen and Zappa Nardelli
2013 ("Correct and efficient work-stealing for weak memory models"), whose C11 orderings the deque
follows. `src/lib.rs` (`Job`, `Work`, `Queue`, `Shared::run_next`), `src/scope.rs` (`InlineJob`,
`Part` and their SAFETY comments). README §7.3.

**Change.**
- `euc_kernel/src/sync.rs` (new): the atomics, `UnsafeCell` and `thread::yield_now` the pool uses,
  from `loom` under `cfg(loom)` and from `std` otherwise.
- `euc_kernel/src/deque.rs` (new): `Deque`, `Stealer`-side methods, `Token`.
- `euc_kernel/src/arena.rs` (new): `Arena`, `Slot`, `RecordState`.
- `euc_kernel/tests/loom_deque.rs` and `tests/loom_arena.rs` (new, `#![cfg(loom)]`).
- `engine/Cargo.toml`: `loom = "0.7"` in `[workspace.dependencies]`; `euc_kernel/Cargo.toml`:
  `[target.'cfg(loom)'.dev-dependencies] loom`, and `check-cfg` for `loom` in its lints.
- `xtask`: a `loom` step (`RUSTFLAGS="--cfg loom" cargo test -p euc_kernel --release --test
  'loom_*'`), run by `ci` and required when `euc_kernel/src/{sync,deque,arena,park,counter}.rs`
  changes, as MEM-17's Miri step is; `--allow-missing loom` is not offered, since loom is a
  dev-dependency and always builds.
- `xtask`'s Miri step: add `deque::` and `arena::` to `euc_kernel`'s filter.

**API.** Crate-private; no public change.

```rust
pub(crate) struct Token(u64);                  // record index (32 bits) | generation (32 bits)
pub(crate) struct Deque { /* AtomicI64 top, bottom; Box<[AtomicU64]>, capacity a power of two */ }
impl Deque {
    pub(crate) fn with_capacity(cap: usize) -> Deque;     // the only allocation
    pub(crate) fn push(&self, t: Token) -> Result<(), Token>; // owner only; Err when full
    pub(crate) fn pop(&self) -> Option<Token>;            // owner only, newest first
    pub(crate) fn steal(&self) -> Steal;                  // any thread, oldest first
    pub(crate) fn len_hint(&self) -> usize;
}
pub(crate) enum Steal { Empty, Retry, Taken(Token) }

pub(crate) enum RecordState { Free, Queued, Claimed }
pub(crate) struct Arena { /* chunks of Slot; per-worker free lists; a shared overflow list */ }
impl Arena {
    pub(crate) fn reserve(&self, records: usize);         // grows only
    pub(crate) fn alloc(&self, job: Job) -> Token;        // Queued; allocates only past the reserve
    pub(crate) fn claim(&self, t: Token) -> Option<Job>;  // CAS Queued -> Claimed at t's generation
    pub(crate) fn release(&self, t: Token);               // Claimed -> Free, generation + 1
}
```

**Steps.**
1. The deque is Lê et al.'s fixed-size variant: no `resize`, so no buffer is ever freed while a
   thief reads it. Slots are `AtomicU64`, so `steal` reads a slot with an atomic load and never
   copies a `Job`. Every ordering carries a comment naming the line of the paper it follows.
2. The arena is a list of chunks of 256 slots that never moves or shrinks while the pool lives,
   so a slot index stays valid; `reserve` adds chunks up front. A slot is a `RecordState` and a
   generation in one `AtomicU64` beside an `UnsafeCell<MaybeUninit<Job>>`. Free slots are kept on
   a per-worker list (the worker's own, no atomics beyond the state word) and a shared Treiber
   list with a tagged head for frees from other threads.
3. `claim` is the only way to read a job out of a slot. The `unsafe` blocks are the slot's write
   in `alloc` and its read in `claim`; their SAFETY argument is that the state word, moved by a
   CAS with `AcqRel`, gives exactly one thread the slot between `Queued` and `Free`.
4. A `Job` that drops unclaimed (the pool's drop) is claimed and run there, as today's queue
   drains on drop; the arena's own drop asserts no slot is `Queued`.

**Tests.**
- Unit (also under Miri): `deque_pop_is_lifo_and_steal_is_fifo`, `deque_push_reports_full`,
  `arena_reuses_slots_with_a_new_generation`, `a_stale_token_claims_nothing`,
  `reserved_arena_allocates_nothing` (a counting allocator in its own binary, as
  `tests/scope_alloc.rs`).
- Loom (`tests/loom_deque.rs`): owner pushes 3 and pops while 2 thieves steal; every token is
  taken exactly once and none is lost. One pop and one steal racing for the last item. A full
  deque's `push` returns its token.
- Loom (`tests/loom_arena.rs`): two threads claim one token, exactly one wins; a release racing a
  stale claim; a cross-thread free racing an alloc on the shared list (the ABA case the tag
  guards).
- Stress (normal build): 8 threads × 100,000 tokens through one owner and 7 thieves, the multiset
  taken equals the multiset pushed.

**Settings.** None.

**Done when.** `cargo test -p euc_kernel`; `cargo run -p xtask -- loom`;
`cargo run -p xtask -- miri`; `cargo run -p xtask -- ci`.

**Review.** Human review required (module spec): every `unsafe` block and every memory ordering.
Check each ordering against the paper, that no `SeqCst` stands in for a reason, and that each
loom model fails when its ordering is weakened by one step (the PR lists the mutations it tried).

**Built.**
- **Deque** (`euc_kernel/src/deque.rs`). Lê et al.'s fixed-size deque over `AtomicU64` slots of
  `Token`s (index low 32 bits, generation high 32), capacity rounded to a power of two (at least
  2); `push` returns `Err(token)` when full; no `unsafe`. Every ordering names its line of the
  paper's figure 1 (`push`, `take`, `steal`); the two `SeqCst` fences and the two `SeqCst` CASes
  are the paper's, and the comments say why a fence is the only way to get the store-load order.
- **Arena** (`src/arena.rs`). `Arena<T>` (the pool's `Job` from KERN-11b; generic so the models
  and the allocation test use small records): a table of 4,096 chunk pointers (1,048,576 records
  at most), chunks of 256 slots (4 under loom), each slot a state word (generation and
  `RecordState`), a free-list link and an `UnsafeCell<MaybeUninit<T>>`. `reserve`, `alloc`,
  `claim`, `release` as the API block, plus `alloc_local` and `release_local` over a worker's own
  `LocalFree` list (an intrusive list through the slots' links, touched only by its owner), and
  `state(token)` for tests. The shared free list is a Treiber stack whose head carries a tag
  every push and pop bumps. The `unsafe` is the record's write in `fill` and its read in `claim`,
  the chunk dereference in `try_slot`, the chunk frees and queued-record drops in `Drop`, and the
  `Sync` impl (`T: Send`, as `Mutex<T>`); each has a `// SAFETY:` comment. The drop drops any
  record still `Queued`, then asserts there was none (not while panicking).
- **Orderings, weakest that the models and the argument allow.** `fill`'s `Queued` store is
  release and `claim`'s CAS acquire (no release half: nothing reads the claimer's writes through
  the `Claimed` word); `release`'s CAS is relaxed, since the free list's release and acquire
  order the slot's reuse; `pop_free` loads the head with acquire and its CAS fails with acquire
  (both so the link it reads is the one stored with that head) and succeeds relaxed (a success
  reads the very value the acquire read); `push_free`'s CAS is release; chunk pointers are
  published release and read acquire.
- **Reach.** `#[doc(hidden)] pub mod pool_parts` re-exports both, documented as not API, so the
  loom models and the allocation test in `tests/` can drive them. Nothing else in the crate uses
  them yet; KERN-11b does.
- **loom.** `loom = "0.7"` in `[workspace.dependencies]` (0.7.2, already in `Cargo.lock`); in
  `euc_kernel` it is a `[target.'cfg(loom)'.dependencies]` entry rather than a dev-dependency,
  because `src/sync.rs` swaps the library's own atomics for loom's, and integration tests link the
  library built without `cfg(test)`. No build without `--cfg loom` sees it (`check-server` is
  unchanged). `unexpected_cfgs` lists `cfg(loom)`.
- **xtask.** `cargo run -p xtask -- loom [--base <ref>] [--always]` runs `cargo test -p euc_kernel
  --release --test 'loom_*'` with `RUSTFLAGS="--cfg loom"` in `target/loom`, when the change since
  the base (committed, uncommitted and new untracked files) touches `LOOM_PATHS` (`sync.rs`,
  `deque.rs`, `arena.rs`, `park.rs`, `counter.rs` under `euc_kernel/src/`, and `tests/loom_*`) or
  git cannot tell; otherwise it says it did not run. `ci/pre-merge.ron` runs it after `miri`
  (the pipeline's pinned step list in `euc_build` gains `loom`); `xtask` test
  `the_loom_step_runs_for_the_pools_sync_files`. The Miri step's `euc_kernel` filter gains
  `deque::` and `arena::`.

Tests:
- Unit (`deque.rs`, `arena.rs`): `deque_pop_is_lifo_and_steal_is_fifo`, `deque_push_reports_full`,
  `token_packs_index_and_generation`, `deque_stress_one_owner_seven_thieves` (800,000 tokens
  through one owner and seven thieves; the multiset taken equals the multiset pushed),
  `arena_reuses_slots_with_a_new_generation`, `a_stale_token_claims_nothing`,
  `local_lists_reuse_their_own_slots`, `the_arena_grows_past_its_reserve`,
  `releasing_an_unclaimed_token_panics`, `an_arena_dropped_with_a_queued_record_asserts`,
  `a_queued_record_is_dropped_with_the_arena`, `threads_share_one_arena`.
- `tests/arena_alloc.rs` (`reserved_arena_allocates_nothing`, own binary, counting allocator):
  100 rounds of 1,024 allocs (shared and local lists), pushes, steals, pops, claims and releases
  of 128-byte records on a reserved arena and deque allocate nothing, and the arena stays at its
  reserve.
- `tests/loom_deque.rs`: `owner_pushes_three_and_pops_while_two_thieves_steal` (preemption
  bound 3), `a_pop_and_a_steal_race_for_the_last_item`, `a_full_deque_returns_the_pushed_token`.
- `tests/loom_arena.rs`: `two_claims_of_one_token_one_wins`,
  `a_claim_on_another_thread_sees_the_record` (token passed through a relaxed atomic, so only the
  arena's orderings carry the record; loom's `UnsafeCell` checks the read), `a_release_racing_a_stale_claim`,
  `a_cross_thread_free_racing_an_alloc` and `the_free_lists_tag_guards_the_aba_case` (bound 3).

Mutations (each ordering weakened one step, loom run; logged in the PR):
- **Caught:** deque push's release fence; pop's and steal's `SeqCst` fences (to `AcqRel`);
  steal's acquire load of `bottom`; arena `claim`'s acquire; `fill`'s release; `pop_free`'s
  acquire head load and acquire failure order; `push_free`'s release; the free list's tag
  (removed from push and pop).
- **Not caught, kept, with the reason:** push's acquire load of `top` (it orders a thief's read
  of a slot before the owner's overwrite of it one lap later; that is a load-buffering outcome,
  which loom does not model); steal's acquire load of `top` and the `SeqCst` order of both
  CASes (the paper's; the `SeqCst` fences next to them already give loom's executions that
  order); chunk publication's release and acquire (they publish plain memory built behind a
  pointer, which loom does not track; the free list's and the token's own orderings also cover
  every path the models take). Weakening `release`'s CAS and `pop_free`'s success order was not
  caught either, and both are now relaxed, with the argument in their comments.

Checks: `cargo run -p xtask -- miri` passes on the pinned nightly (the kernel filter ran 50 tests, the new `deque::` and `arena::` among them; the two thread stress tests are ignored under Miri, with the loom models covering their races); `cargo run -p xtask -- loom` passes; the full `xtask ci` is the reviewer's run.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-b-ruling.md` row 9: MARK; built in #1007 (`e0be3a4d5`), #1014 (`218fd0e57`, a code-pin row); the human review of every `unsafe` block and memory ordering, and the qa-lead sign-off of the `loom` pre-merge step, given in the ruling; the loom models run at `d8f65f61f` in `ci-logs/dm/sweep-all-b-loom-d8f65f61.log`; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", every building PR an ancestor) and at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### KERN-11b The `Normal` mode on per-worker deques, an injector and the priority sweep

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | KERN-11a | review |

**Goal.** A `Normal` pool with workers gives each worker one deque per `TaskPriority` and the
pool one injector for jobs from threads that are not workers. Workers take work most urgent
first, from their own deques, then by stealing, then from the injector, so a `Critical` job never
waits behind a lane of `Normal` work on a single lock.

**Read first.** Module spec [Job system](../../modules/core/runtime-kernel.md#job-system) (the
worker loop diagram and "Priority sweep") and [Scoped parallel-for](../../modules/core/runtime-kernel.md#scoped-parallel-for);
KERN-11a; `src/lib.rs` (`Shared`, `enqueue`, `enqueue_batch`, `worker_loop`, `Drop for
JobSystem`), `src/scope.rs` (`reserve`, `spawn_parts`, `finish_scope`); the KERN-31, KERN-34 and
KERN-36 Built paragraphs; `tests/scope_alloc.rs`, `tests/scope_wake.rs`.

**Change.** `src/lib.rs`, `src/scope.rs`, `src/worker.rs` (new: the worker loop and its sweep);
`tests/sweep.rs` (new); `tests/bench_pool.rs` (new, ignored release benches).

**API.** No public change. `JobStats` gains `stolen: u64` and `injected: u64` (a public struct
literal outside the crate needs them, as KERN-34's `boxed_spawns` did).

**Steps.**
1. A worker thread knows its index (a thread-local set as it starts, keyed by the pool as
   `TURN` is). `enqueue` from a worker pushes the job's token to that worker's deque for the
   job's priority; from any other thread, or when the deque is full, it goes to the injector, a
   lock with one `VecDeque<Token>` per priority (today's `Queue`, holding tokens).
2. The sweep, for each priority from `Critical` to `Background`: pop the worker's own deque, then
   steal from the other workers in an order drawn from a per-worker `euc_math::Rng` stream (seeded
   from the worker's index; never `thread_rng`), then pop the injector's lane. The first claim that
   wins runs.
3. `parallel_for`, `parallel_chunks_mut` and `parallel_rows` from a worker push their parts to its
   deque (the spec's binary splitting is not needed: parts are already at most `chunk` long, and
   thieves take the oldest first). From another thread they go to the injector under one lock, as
   KERN-36 batches them.
4. `help` (a waiting thread) runs the same sweep. A non-worker thread has no deques of its own and
   only steals and reads the injector.
5. Wake-ups keep KERN-36's rule: a push into an empty deque or lane wakes one parked worker if one
   is parked, and a worker that takes a job and sees more wakes the next. Parking stays on the
   condvar until KERN-11e.
6. `reserve` sizes each worker's deques to `queue_depth.div_ceil(workers)` rounded up to a power of
   two (at least 64), the injector's lanes to `queue_depth`, and the arena to `queue_depth +
   workers`, all within `MAX_RESERVED_QUEUE_BYTES` as now.
7. Drop: set shutdown, wake all, drain by claiming every `Queued` record, join as today.

**Tests.**
- Existing, unchanged: every `euc_kernel` test, `tests/scope_alloc.rs`, `tests/scope_wake.rs`,
  `euc_ecs` `tests/wave_alloc.rs`, `tests/parallel.rs`, `euc_physics` `tests/batch_jobs_alloc.rs`.
- `critical_job_runs_before_queued_normal_work` (fill every worker's `Normal` deque with 1,000
  gated jobs, spawn a `Critical` job, release the gate: it starts before the 1,000th `Normal`).
- `jobs_spawned_on_one_worker_are_stolen_by_the_others` (one worker spawns 64 jobs that each
  record their thread; at least 2 threads ran them on a pool of 4; `JobStats::stolen` > 0).
- `full_deque_overflows_to_the_injector` (capacity 64, spawn 1,000 from one worker; all run once).
- `every_job_runs_once_under_contention` (8 threads × 10,000 mixed-priority spawns and waits).
- Benches (ignored, release, through `euc_verify_harness`'s bench as `scope_wake.rs` does):
  `bench_spawn_empty`, `bench_steal_latency`, `bench_par_for`, `bench_fork_join`,
  `bench_frame_sim`. Their rows are already in `verify/baselines/reference/euc_kernel.json`
  without samples; the reference-machine run is a person check.

**Settings.** None.

**Done when.** `cargo test -p euc_kernel` 20 times in a row; `cargo test -p euc_ecs`;
`cargo test -p euc_physics --test batch_jobs_alloc`; `cargo run -p xtask -- loom`;
`cargo run -p xtask -- miri`; the benches logged in release on a cloud container, before and
after (`scope_wake.rs` too); `cargo run -p xtask -- ci`.

Still open:
- Person check: the five benches on the console-baseline reference machine against their rows, with `scope_wake.rs`'s 32-spawn back-to-back p90 logged in the same run (`reviews/p4-other-ai-prs-ruling.md` §7).

**Review.** Human review required (scheduling policy). The ordered modes' code paths are
untouched (diff them). `scope_wake.rs`'s medians do not regress by more than 10%.

**Built (review).** `src/worker.rs` holds the deques, the injector, the sweep and the
`Normal` worker loop; `lib.rs` sends a `Normal` pool with workers there (`Shared::steal`) and
leaves the ordered modes' queue, `worker_loop` and `help` path as they were. Each worker owns
four deques (one per priority) and records its index in a thread-local keyed by the pool, as
`TURN` is. `enqueue` and `enqueue_batch` put the job in the arena and push its token to the
worker's deque or the injector; `help`, the waits and `Drop` run the sweep. A claimed record is
released before its job runs. One change from step 6: the deques are 256 tokens each for the
pool's life and `reserve` does not resize them, because a thief may be reading a deque's buffer
and resizing would need a reclamation scheme; `reserve` sizes the arena (`queue_depth + workers`)
and every injector lane (`queue_depth`), so a reserved pool still queues without allocating
(`scope_alloc.rs`, `batch_jobs_alloc` unchanged and passing). Waking: a worker counts itself idle
under the queue lock, fences (`SeqCst`) and looks at every deque and the injector again before
it waits; a pusher fences after its push and, if any worker is idle, notifies under the same lock.
`Drop` sets shutdown, wakes all, sweeps until nothing is left, joins, and sweeps once more; a
worker leaves only when shutdown is set and nothing is queued anywhere. The park protocol uses
`std` atomics, not `src/sync.rs`, so the loom models do not cover it; KERN-11e replaces it.
Checks run here: `cargo test -p euc_kernel` 20 times in a row, `cargo test -p euc_ecs`,
`euc_physics --test batch_jobs_alloc` (0 allocations at 0 and 3 workers), `xtask loom --always`.
`xtask miri` passes (on its pinned nightly).

Wake-ups, after the first benches. The first build doubled `scope_wake.rs`'s medians (32-part
`parallel_for` 30 to 65 µs, spawns after idle 32 to 67 µs): every take that left work behind
sent a notice while a woken worker was still counted idle, each a lock and a system call, and
the waiting caller sent them too. Three changes: a waker takes the worker it wakes off the idle
count under the queue lock (`Stealing::woken` holds wakes sent and not yet taken, so a spurious
wake-up still leaves the counts right); a batch from outside the pool wakes one worker and the
workers that take its parts wake the rest, while a waiting caller that helps wakes none; and the
injector counts its tokens per lane, and a sweep passes a deque whose length hint is empty, so a
`Normal` sweep takes no lock and no fence for the empty `Critical` and `High` levels.

Benches, release, on this container (4 cores, 3 workers), interleaved runs of the same binaries
before (main at 6bd9eb10) and after. `scope_wake.rs` medians: 32 spawns back to back 241 to 274
and 78 to 259 µs (p90 255 to 282 and 498 to 554: when the caller's spin runs out it waits out the
200 µs timeout more often than before); 32-part `parallel_for` back to back 25 to 33 and 21 to 27
µs; spawns after 1 ms idle 32 to 35 and 14 to 15 µs; `parallel_for` after idle 31 to 36 and 13
to 14 µs. `bench_pool.rs` (copied onto main for the before run): `bench_fork_join` 149 to 155
and 154 to 163 ms for 100k leaves; `bench_frame_sim` 3.94 to 4.00 and 4.00 to 4.03 ms (94 to 95%
and 93 to 94% of linear on 4 threads); `bench_par_for` 1.75 to 2.86 and 1.74 to 1.77 ms over 1M
items; `bench_spawn_empty` 1.02 to 1.18 and 1.15 to 1.38 µs a job; `bench_steal_latency` 5.7 to
6.4 and 5.5 to 5.6 µs. A caller that runs every job itself (its one worker held busy) takes 8.0
µs for a 32-part `parallel_for` and a 32-job scope where main takes 5.8: about 35 ns a job for the
arena and the sweep. `bench_fork_join` overflows the 2 MiB stack of the test thread, on main as
on this branch: a thread waiting on a `join` from outside the pool runs whatever it steals, each
inside the last wait, so its stack grows with every steal. Its numbers above are with
`RUST_MIN_STACK=268435456`. KERN-11d's own-scope rule is where a bound belongs (its step 5).

**Held (done sweep 8).** `reviews/done-sweep/sweep8-ruling.md` row 3: HOLD FOR HARDWARE, as `reviews/p4-other-ai-prs-ruling.md` §7 rules; the scheduling policy is confirmed there, and the p90 regression (about 280 to 540 µs) is accepted until KERN-11e. It stays `review` until all three hold: (1) the person check above on the console-baseline reference machine; (2) a full `xtask ci` with Miri run, not skipped, on a main that holds #1080 (`0727dd490`): main `2b25b29c7`'s ci skipped Miri and loom because nothing had changed against its own base, and the wake-up commit came after #1080's last full gate; (3) `tests/bench_pool.rs` names `bench_fork_join`'s `RUST_MIN_STACK` workaround in the bench's own comment until KERN-11d bounds the stack (§7 condition 5). The ruling's other conditions are in the plan: KERN-11e's p90 bar and loom scope (condition 2) and the injector's fairness as KERN-50 (condition 3).

### KERN-11c Atomic counters: allocation-free `spawn`, `JobHandle` on a counter, `spawn_after`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | KERN-11b | todo |

**Goal.** A job's completion is an atomic counter in a table the pool owns, so `JobSystem::spawn`
of a closure that fits the inline slot allocates nothing on a reserved pool (the budget row
"0 heap allocations per small job"), a scope counts its jobs without a mutex, and a job can be
queued to start when other jobs end without any thread blocking for it.

**Read first.** Module spec items 3 and 5, [Job system](../../modules/core/runtime-kernel.md#job-system)
("Counters"), invariants 2 to 5; `src/lib.rs` (`Completion`, `JobHandle`, `submit`), `src/scope.rs`
(`ScopeState`, `keep_scope_state`, `WaitForJobs`, `InlineJob`); KERN-11a and KERN-11b.

**Change.** `src/counter.rs` (new), `src/lib.rs`, `src/scope.rs`; `tests/counters.rs` (new);
`tests/loom_counter.rs` (new); `tests/spawn_alloc.rs` (new, its own binary).

**API.**

```rust
impl JobSystem {
    // Unchanged signature; now holds a closure of at most INLINE_JOB_BYTES in the record.
    pub fn spawn(&self, desc: JobDesc, job: impl FnOnce() + Send + 'static) -> JobHandle;
    pub fn spawn_inline(&self, desc: JobDesc, job: impl FnOnce() + Send + 'static) -> JobHandle; // too large: compile error
    /// Queues `job` once every handle in `deps` has ended. No thread waits for them.
    pub fn spawn_after(&self, desc: JobDesc, deps: &[&JobHandle], job: impl FnOnce() + Send + 'static) -> JobHandle;
}
#[derive(Clone)] pub struct JobHandle { /* Arc<Shared>, counter index, generation */ }
impl JobHandle {
    pub fn is_done(&self) -> bool; pub fn panicked(&self) -> bool; pub fn wait(&self); // unchanged
}
```

**Steps.**
1. A counter is a slot in a table beside the arena: a pending count (`AtomicU32`), a status
   (pending, done, panicked), a generation, the number of live handles, and the head of an
   intrusive list of dependent records (`spawn_after`). A counter is freed when it has ended and
   its last handle drops; until then `is_done` and `panicked` answer from it.
2. `spawn` takes a counter and a record, and holds the closure inline when it fits (as KERN-34's
   `Scope::spawn` does); a larger one is boxed and counted in `JobStats::boxed_spawns`.
3. `ScopeState` keeps its panic slot but its pending count becomes the counter's atomic; the
   last job to lower it wakes the scope's waiter (the condvar until KERN-11e). The scope state's
   pool (KERN-31) stays, and `keep_scope_state`'s yield loop is replaced by the counter's handle
   count, so a scope no longer spins on `Arc::strong_count`.
4. `spawn_after`: the new record is allocated `Queued` but not pushed; its pending-deps count is
   `deps.len()` and it is pushed (Lock-free, CAS) onto each dep's dependent list. A dep that ends
   closes its list (swaps in a closed marker) and lowers each dependent's count; the one that
   reaches 0 pushes the record to the ending thread's deque at the record's priority. A dep that
   has already ended counts at once. A panicked dep still releases the dependent (the dependent
   runs; it can read `panicked()` from its own copy of the handle).
5. Every counter ordering is commented and modelled in loom.

**Tests.**
- `tests/spawn_alloc.rs`: on a pool reserved for the run, 10,000 `spawn` and `wait` pairs of a
  closure capturing 48 bytes allocate nothing, at 0 and 3 workers; `boxed_spawns` stays 0.
- `spawn_after_runs_after_every_dependency` (a diamond and a chain of 1,000; record order).
- `spawn_after_on_finished_and_panicked_dependencies`.
- `no_thread_blocks_for_spawn_after` (a pool of 1 worker: a dependent of a job that waits on a
  channel the test fills last still completes once the channel is filled, with the worker free).
- `handle_outlives_its_counters_reuse` (wait on an old handle after 10,000 more spawns: done, not
  confused with the slot's new job).
- Loom (`tests/loom_counter.rs`): two jobs lowering one counter and a waiter; a dependent pushed
  onto a list while the dep closes it (it runs exactly once); handle drop racing the end.
- Existing tests unchanged, KERN-03's `scope_job_tail_outlives_its_borrows` under Miri.

**Settings.** None.

**Done when.** As KERN-11b, plus `cargo test -p euc_kernel --test spawn_alloc`; `cargo test
--workspace` (every `spawn` caller: `euc_io`, `euc_audio`, `euc_ui_core`, `euc_char_render`,
`euc_diagnostics`); `cargo run -p xtask -- ci`.

**Review.** Human review required (orderings, `unsafe`). `JobHandle` keeps `Clone` and its
methods (see the split's decisions). The deps list allocates nothing.

### KERN-11d Help-while-waiting by priority, and `Background` aging

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | KERN-11c | todo |

**Goal.** A thread that waits runs only jobs at least as urgent as the work it is doing, so a
`Critical` wait never sinks into a long `Background` job (invariant 3), yet never parks while it
could run its own awaited job. A queued `Background` job is promoted one class each
`kernel.background_aging_ms`, so streaming never starves under steady simulation load.

**Read first.** Module spec item 4 and 7, "Priority sweep", invariants 2 and 3, "Known traps"
(priority inversion, `Critical` by default); KERN-11b and KERN-11c.

**Change.** `src/worker.rs`, `src/lib.rs` (`help`, `JobHandle::wait`), `src/scope.rs`
(`finish_scope`), `src/settings.rs` and `AppDesc` (`background_aging_ms`); `tests/priority.rs`
(new).

**API.**

```rust
pub struct AppDesc { /* … */ pub background_aging_ms: u32 }   // kernel.background_aging_ms
impl JobSystem { pub fn set_background_aging(&self, every: Duration); }
pub struct JobStats { /* … */ pub promoted: u64 }
```

**Steps.**
1. Each thread keeps the priority of the job it is running (a thread-local; `Critical` for a
   thread running no job, such as the main thread). A wait's floor is that priority.
2. `help` runs the sweep from `Critical` down to the floor only. Two exceptions keep a wait from
   deadlocking: the waited job itself (a `JobHandle` claims its own record wherever its token
   sits) and a scope's own jobs (a scope's waiter may claim any record of its scope, found from
   its own deque first) run whatever their priority.
3. Aging: `Background` jobs never go to a worker's deque; they go to the injector's `Background`
   lane with the time they were queued (from the pool's monotonic clock; the kernel owns real
   time). A sweep at class `c` takes the lane's head when its age puts it at `c` or more urgent:
   one class per period, so after three periods it competes as `Critical`. Promotion is computed
   on read, so nothing scans or moves jobs. `JobStats::promoted` counts jobs that ran above their
   class.
4. `AppDesc::from_settings` reads `kernel.background_aging_ms`, and `App::new` applies it to a
   pool it makes; an app on a shared pool leaves it as the pool's owner set it.
5. A waiting thread runs helped jobs inside its wait, so each one it steals adds to its stack;
   KERN-11b's `bench_fork_join` (100k leaves, joined from the test thread) overflows a 2 MiB
   stack. Count a thread's nested waits, and past a bound (about 16) let a wait run only the
   step 2 exceptions (its own waited job and its scope's own jobs), which cannot deadlock it.

**Tests.**
- `critical_wait_never_runs_background_work` (a `Critical` job waits on a `Critical` handle while
  a 50 ms `Background` job is queued: it does not run it; it runs the handle's job directly).
- `waiting_on_a_lower_priority_job_runs_it` (a `High` job waits on a queued `Normal` job on a pool
  whose other workers are all blocked: completes, no deadlock).
- `scope_waiter_runs_its_own_background_jobs` (a `Critical` scope of `Background` jobs ends).
- `deep_fork_join_from_outside_fits_the_stack` (`bench_fork_join`'s 100k-leaf fork, joined from a
  thread with a 2 MiB stack, on 3 workers: completes).
- `background_job_runs_under_sustained_high_load` (workers kept full of `High` jobs for 200 ms
  with aging at 8 ms: a `Background` job starts within 4 periods plus one `High` job).
- `aging_promotes_one_class_per_period` (on a manual clock seam: ages 0, 1, 2, 3 periods take
  classes `Background`, `Normal`, `High`, `Critical`).
- Bench `bench_priority_preempt` (ignored, release; its row exists).

**Settings.** `kernel.background_aging_ms` becomes `live: true` (the settings file and the module
spec's status move in this WP's PR).

**Done when.** As KERN-11b; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

Still open:
- Person check: `bench_priority_preempt` on the reference machine against its row (50 µs p99).

**Review.** Human review required (priority rules, aging). The two deadlock exceptions are the
only places a wait runs below its floor.

### KERN-11e Spin-then-park on a per-worker event

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | KERN-11b | todo |

**Goal.** An idle worker spins for `kernel.spin_before_park_us`, then sleeps on an event of its
own, and a push wakes one sleeping worker in well under the 100 µs hard limit, without the
pool's queue lock or a condvar timeout in the path. Scopes and handles wait on the same events.
It is the next kernel WP and lands before any P4 gate that judges frame time or hitches on the job
pool: KERN-11b's 32-spawn back-to-back p90 rose from about 280 to 540 µs on the 200 µs timeout this
WP removes, and that must not outlive it (`reviews/p4-other-ai-prs-ruling.md` §7, condition 2).

**Read first.** Module spec item 7, budgets "Idle worker wake latency" and "`Critical` job start
latency"; KERN-36's Built paragraph (the 200 µs floor and the spin it added);
`src/lib.rs` (`worker_loop`, `JobHandle::wait`'s 200 µs timeout), `src/scope.rs`
(`finish_scope`, `scope_spin_rounds`); KERN-11b.

**Change.** `src/park.rs` (new), `src/worker.rs`, `src/lib.rs`, `src/scope.rs`, `src/counter.rs`,
`src/settings.rs` and `AppDesc` (`spin_before_park_us`); `tests/loom_park.rs` (new).

**API.**

```rust
pub struct AppDesc { /* … */ pub spin_before_park_us: u32 }   // kernel.spin_before_park_us
impl JobSystem { pub fn set_spin_before_park(&self, spin: Duration); }
```

**Steps.**
1. An event count: one `AtomicU64` epoch for the pool plus a sleeping flag per worker. A worker
   that found nothing reads the epoch, spins (`spin_loop` hints, checking for work) for the set
   time, announces it will sleep, checks for work once more, then parks with
   `std::thread::park` (allocation-free). A push bumps the epoch and unparks one sleeping worker
   (`Thread::unpark`) chosen by a bitmask of sleepers, never all.
2. `JobHandle::wait` and a scope's wait register as a waiter of their counter and park the same
   way; the last decrement unparks them. The 200 µs condvar timeouts go.
3. `scope_spin_rounds` folds into the shared spin (0 with no workers or one CPU, as now).
4. `AppDesc::from_settings` reads `kernel.spin_before_park_us` (0 parks at once).

**Tests.**
- Loom (`tests/loom_park.rs`): a push racing a worker going to sleep never leaves the job queued
  with every worker parked (the lost wake-up); a counter's last decrement racing its waiter's park;
  and the KERN-11b wake rule it replaces, a waker taking the woken worker off the idle count.
- `idle_pool_wakes_for_one_job` and `burst_wakes_at_most_one_worker_per_job` (park and unpark hooks
  counted).
- `spin_zero_parks_at_once`.
- `tests/scope_wake.rs` and bench `bench_wake` (ignored, release; its row exists): the back-to-back
  and after-idle medians logged before and after.

**Settings.** `kernel.spin_before_park_us` becomes `live: true`.

**Done when.** As KERN-11b; `scope_wake.rs`'s 32-spawn back-to-back p90 at or below main's before
KERN-11b (at most 300 µs on the same 4-core container), as well as the medians;
`cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

Still open:
- Person check: `bench_wake` on the reference machine (20 µs p99 target, 100 µs hard limit).

**Review.** Human review required (orderings). No `notify_all` on a push; no lock on the push path.

### KERN-11f Thread topology: P-cores, E-cores and pinned workers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | KERN-11b | todo |

**Goal.** The platform reports the machine's cores (performance or efficiency, and L3 groups),
the pool pins each worker to a core and names it, and under `kernel.e_core_policy` workers on
efficiency cores take only `Normal` and `Background` work (`background_only`), any work (`all`),
or are not started (`none`).

**Read first.** Module spec item 8 and [Thread topology](../../modules/core/runtime-kernel.md#thread-topology),
"Risks" (E-core scheduling); [platform](../../modules/core/platform.md) item 10 and its
`CpuTopology`, `CoreMask` and `set_current_thread_affinity` sketch; `euc_platform`'s thread code
(`spawn_guarded`) and its `libc` and `windows-sys` features; KERN-11b.

**Change.**
- `euc_platform/src/topology.rs` (new): `cpu_topology()`, `set_current_thread_affinity`; Linux from
  sysfs (`/sys/devices/system/cpu/cpu*/topology`, `cpu_capacity`, and the hybrid PMU lists
  `/sys/devices/cpu_core/cpus` and `/sys/devices/cpu_atom/cpus`), Windows from
  `GetLogicalProcessorInformationEx` (`EfficiencyClass`) and `SetThreadGroupAffinity`, macOS from
  `sysctl hw.perflevel*` with no pinning (QoS class instead: `pthread_set_qos_class_self_np`
  `QOS_CLASS_UTILITY` for an E-core worker). wasm: one core, no pinning.
- `euc_kernel/src/topology.rs` (new): the worker plan; `src/worker.rs` (each worker's class
  mask); `AppDesc` (`e_core_policy`); `src/settings.rs`.
- `windows-sys` features `Win32_System_SystemInformation` and `Win32_System_Threading` are
  already on; no new crate.

**API.**

```rust
// euc_platform
pub struct CpuTopology { pub cores: Vec<CoreInfo>, pub l3_groups: Vec<CoreMask> }
pub struct CoreInfo { pub id: u32, pub kind: CoreKind, pub l3_group: u32 }
pub enum CoreKind { Performance, Efficiency }
#[derive(Clone, Copy)] pub struct CoreMask(pub u128);
pub fn cpu_topology() -> CpuTopology;
pub fn set_current_thread_affinity(mask: CoreMask) -> Result<(), PlatformError>;

// euc_kernel
pub enum ECorePolicy { BackgroundOnly, All, None }               // kernel.e_core_policy
pub struct PoolDesc { pub workers: usize, pub mode: JobMode, pub e_cores: ECorePolicy, pub topology: Option<CpuTopology> }
impl JobSystem { pub fn with_desc(desc: PoolDesc) -> Self; pub fn worker_cores(&self) -> Vec<Option<CoreInfo>>; }
pub struct AppDesc { /* … */ pub e_core_policy: ECorePolicy }
```

**Steps.**
1. Plan: core 0 (P) is the main thread's, core 1 (P) is left for audio and network IO, workers
   take the remaining P-cores first, then E-cores per the policy; `kernel.workers` 0 keeps "core
   count minus 2". A machine that reports no kinds is all performance cores.
2. A worker's sweep skips classes its mask excludes, so under `background_only` an E-core worker
   never claims `Critical` or `High` work, including by stealing.
3. Pinning failure (permissions, a container's cpuset) is logged once and the worker runs
   unpinned; a topology from the test seam (`PoolDesc::topology`) plans without touching the OS.
4. Worker names stay `euc-worker-{n}`, with the core kind for profilers (`euc-worker-{n}-e`).

**Tests.**
- `euc_platform`: topology parsed from three fixture sysfs trees (all-P, Intel hybrid, Arm
  big.LITTLE by `cpu_capacity`) generated by the test; `affinity_pins_the_current_thread` (Linux:
  `sched_getaffinity` after the call).
- `euc_kernel`: `e_core_workers_never_take_critical_work` (a seam topology of 2 P and 2 E cores,
  1,000 mixed jobs, record each job's worker class); `policy_none_starts_no_e_core_workers`;
  `unpinnable_worker_still_runs`.

**Settings.** `kernel.e_core_policy` becomes `live: true`.

**Done when.** As KERN-11b; `cargo test -p euc_platform`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

Still open:
- Person check: run the pool on a hybrid Intel machine under Windows and Linux and check the
  worker plan the pool logs against the machine's cores.

**Review.** Platform `unsafe` (FFI) has SAFETY comments; the kernel calls no OS API itself.

### KERN-11g Async jobs (`spawn_async`)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | KERN-11c, KERN-11e | todo |

**Goal.** Multi-frame work (a cell load, a navmesh rebuild) runs as a future the pool polls,
woken at its own priority, without a thread blocking for it and without an async runtime.

**Read first.** Module spec item 6, [Memory](../../modules/core/runtime-kernel.md#memory) (the
per-task budget), "Risks" (async and job mixing), [Deterministic mode](../../modules/core/runtime-kernel.md#deterministic-mode)
("async tasks polled in ID order"), AGENTS.md (no async runtime in a client or server crate;
`xtask check-server`); KERN-11c and KERN-11e.

**Change.** `src/task.rs` (new), `src/lib.rs`; `tests/async_jobs.rs` (new);
`src/settings.rs` and `AppDesc` (`async_task_budget_kb`).

**API.**

```rust
impl JobSystem {
    pub fn spawn_async<F>(&self, desc: JobDesc, fut: F) -> AsyncHandle<F::Output>
    where F: Future + Send + 'static, F::Output: Send + 'static;
    /// Polls ready tasks on a pool with no workers. A no-op with workers.
    pub fn poll_async(&self) -> usize;
}
pub struct AsyncHandle<T> { /* task */ }
impl<T> AsyncHandle<T> {
    pub fn is_done(&self) -> bool;
    pub fn try_take(&mut self) -> Option<T>;
    pub fn cancel(self);
}
impl<T> Future for AsyncHandle<T> { type Output = T; }
pub struct AppDesc { /* … */ pub async_task_budget_kb: u32 }
```

**Steps.**
1. In-house: a task is an `Arc` holding its pinned future, state and output slot, with a
   `std::task::Wake` waker that queues a poll job at the task's priority (through the arena, so a
   wake allocates nothing). `async-task` is not added. A task's future larger than the budget is
   refused in debug builds and counted (`JobStats::async_over_budget`) in release. Spawning a task
   allocates (multi-frame work, not the per-tick path).
2. Polls run as ordinary jobs, so priorities, aging and help-while-waiting apply. A task is never
   polled on two threads at once (a `Polling` state; a wake during a poll repolls once after).
3. Ordered modes: the deterministic mode queues polls in its one FIFO, so tasks are polled in id
   order; the shuffle mode draws them as any job. A pool with no workers (a browser, the single
   thread modes) polls on `poll_async`, which `App::step_frames` calls once a frame, and on
   `try_take`.
4. Cancel drops the future on the next poll slot and resolves the handle as cancelled; dropping a
   handle does not cancel (detach).

**Tests.**
- `async_task_completes_across_frames` (a future that waits on a flag set three frames later, in
  an `App` stepping frames; at 0 and 3 workers, and each ordered mode).
- `waker_requeues_at_the_task_priority`, `task_is_never_polled_twice_at_once` (a waker fired from
  4 threads during a poll), `cancel_drops_the_future`, `deterministic_polls_in_id_order` (same
  order at 1 and 8 workers), `browser_pool_polls_on_poll_async` (no-worker pool).
- `xtask check-server` passes: no `tokio`, `async-std`, `smol` or `async-executor` in any client
  or server closure.

**Settings.** `kernel.async_task_budget_kb` becomes `live: true`.

**Done when.** As KERN-11b; `cargo run -p xtask -- check-server`; `cargo run -p xtask -- ci`.

**Review.** No async runtime crate; nothing blocks inside a poll; the "jobs for this frame, async
for multi-frame work" rule is in the crate docs.

### KERN-12 Pipelined frames and render phases

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | KERN-11d, KERN-11e, REND-03 | todo |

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
| P3a | S | MCP-15 | done |

**Scope.** The `kernel_*` tools live in `euc_engine_mcp/src/kernel.rs` today. Move them into `euc_kernel`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. `euc_kernel` is at L0 like `euc_agent_surface`, so the move needs the peer edge `("euc_kernel", "euc_agent_surface")` in `engine/layers.ron`, a protected file whose change goes to the protected-file review first. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_kernel --features tools`; `cargo test -p euc_engine_mcp --test kernel`; `cargo run -p xtask -- ci`.

**Notes (implementer).** Ollie approved the peer edge `("euc_kernel", "euc_agent_surface")` on 2026-10-24, after the protected-file review approved it with conditions; the edge, its comment and the reworded `euc_agent_surface` comment in `engine/layers.ron` follow them. The surface is `euc_kernel/src/agent_surface.rs`: `KernelSurface::new(Arc<dyn SessionAccess>)`, `SessionKernel` (the host's part; `SessionKernel::headless` builds it) and `KernelControl` (pause and time scale, the surface's own part). Its unit tests drive it over a small fake host; the old host tests moved unchanged to `euc_engine_mcp/tests/kernel.rs`. Tool names, schemas and versions are unchanged. The ECS edge (ECS-15) is not part of this change.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-a.md` A2, with the Done when line added; record `reviews/done-sweep/KERN-14.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### KERN-15 One job pool per game process

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | IO-12 | done |

**Scope.** After IO-12 a windowed game has the client's pool (content decode) and its `App`'s
pool, each `kernel.workers` threads. `App` can be built over an existing `Arc<JobSystem>`, and the
client shares its pool with the game's `App`, its `SimJobs` and its content, so the process runs
one pool. Decide how the deterministic and shuffle modes, which order simulation jobs, coexist
with streaming decode on the same pool (decode on a Normal-mode lane, or a second pool only in
those modes). Test: a windowed client with an `App` runs `kernel.workers` worker threads.

**Spec.** Module spec items 4, 8 and 16; [io-streaming](../../modules/assets/io-streaming.md),
Threading.

**Tests.** `euc_client` `the_games_app_shares_the_clients_job_pool`: a client with
`kernel.workers` 3 and the game's `App` from `Client::app` share one pool of three workers; the
app dropping first leaves the client's jobs running; a shuffled app has a pool of its own. The
kernel's own tests unchanged.

**Done when.** `cargo test -p euc_kernel -p euc_client`; `cargo run -p xtask -- ci`.

**Built (review).** Provisional on: nothing.

- `euc_kernel::App` holds its pool as `Arc<JobSystem>`. `App::with_jobs(desc, jobs)` builds an
  app over a pool the process already runs, taken as it is (its workers and mode were its
  maker's), and `App::shared_jobs` hands the pool out for a simulation resource. `App::new` is
  `with_jobs` over a new pool, as before. The pool now drains when its last owner drops.
- `euc_client::Client::app(desc)` builds the game's `App` on the client's pool, so content
  decode, the simulation and the client's jobs share `kernel.workers` threads; a world shares it
  too with `SimJobs(Arc::clone(client.jobs()))`, which `PhysicsPlugin` then keeps instead of
  making its own.
- The modes, decided: the client's pool already runs in the game's mode, with Shuffle made
  Deterministic (IO-12), so Normal and Deterministic share it. In Deterministic mode the decode
  jobs take their place in the one spawn order beside the simulation's, which keeps the
  simulation's own jobs in their order. `JobMode::Shuffle` keeps a second pool for the app: a
  shuffled pool has no workers and runs only the jobs someone waits for, and nothing waits for
  streaming decode.

Still open:
- The new-game scaffold's program does not build an `App` beside its window yet (the window
  and Play's Simulate are separate paths), so nothing a starter writes calls `Client::app`;
  a game that runs both uses it.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch38-ruling-a.md` (MARK); post-merge read `reviews/p4-pr935-postmerge-review.md`, its asks built by KERN-41 (`reviews/p4m-pr938-review.md`); record `reviews/done-sweep/KERN-15.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, tree dc689693). Every dependency is `done`.

### KERN-16 2D clients without the world stack

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | — | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the KERN-16 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### KERN-17 Headless shots, canvas restore and GPU frame time

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | — | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the KERN-17 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### KERN-18 2D clients without the 3D importers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | KERN-16, AUD-12 | done |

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

**Follow-ups.** Done by APIPE-21: `CookedTexture`, `TextureFormat`, `SpriteSheetIr`, `ClipIr` and
the wire codec moved into `euc_asset_format`, a format crate with no cook code, as
`euc_physics_format` is for colliders. `euc_renderer` links the pipeline only under `tools`. The
move was decided ahead of the trigger above in `reviews/cooked-types-move-decision.md`, which
supersedes this WP's deferral; the Resolution line above is unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-a.md` A6 (sample, passed), with APIPE-26 filed and the qa-lead's approval of the "test no mesh cook" step cited from `reviews/genericity-pr264-review.md`:121 and :224; record `reviews/done-sweep/KERN-18.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### KERN-19 A lean 2D client links neither post nor TLS

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | KERN-18 | done |

**Scope.** With `euc_client`'s `default-features = false`, `cargo tree -i` still shows `euc_post`
(through `euc_settings`, which depends on it unconditionally) and `euc_tls` with rustls and ring
(through `euc_telemetry`, whose default `https` feature `euc_client` keeps). A 2D game's first
release build took about 12 minutes. Put `euc_settings`'s post-dependent code behind a feature
that `euc_client`'s `world` feature turns on, and depend on `euc_telemetry` with
`default-features = false`, turning `https` on from a client feature that the default set includes
(so a 3D game keeps HTTPS upload unchanged and a lean client uploads only over loopback or not at
all). Extend KERN-18's dependency check so a client without default features links neither
`euc_post` nor `euc_tls`. Record the before and after release build time of the 2D starter in the
PR.

**Spec.** KERN-18 (the `world` feature and its check); the player-settings spec's dependency on
post; the telemetry spec's transports (TELE-03); AGENTS.md on TLS.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo run -p xtask -- check-server` (the `euc_client` LEAN row includes `euc_post`, `euc_tls`, `rustls` and `ring`); `cargo run -p xtask -- ci`.

**Built (review).** Provisional on: KERN-18 (review).
- **Settings.** `euc_settings` has a `post` feature (`dep:euc_post`) gating
  `SessionLocks::from_post_rules` and the tests that build post rules (its unit tests and
  `phase3.rs`'s competitive-lock test, with `euc_post` as a dev-dependency). `euc_client`'s
  `world` feature turns it on.
- **Telemetry.** `euc_client` takes `euc_telemetry` with `default-features = false` and has an
  `https` feature (`euc_telemetry/https`) in its default set, so a 3D game keeps HTTPS upload.
- **Check.** The client's `server::LEAN` row adds `euc_post`, `euc_tls`, `rustls` and `ring`;
  `check-server` passes, and `cargo tree -p euc_client --no-default-features -e normal -i` finds
  none of them, while the default build still links `euc_tls`.
- **2D starter release build** (`cargo build --release` from a clean target, the starter's
  `Cargo.lock`, engine patched to local paths, 4 cores here): before 229 s and 312 packages
  (`euc_post` and `euc_tls` linked), after 213 s and 297 packages (neither). The 12 minutes in
  the scope was another machine; the share saved is about 7%.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-a.md` A3, with the Done when line added; record `reviews/done-sweep/KERN-19.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### KERN-20 Screenshots after play, several shots and replayed input

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | KERN-17 | done |

**Scope.** `--shot PATH` saves one frame at start, so an agent checking anything that needs play
(exploration, a menu three screens in) has to build an autopilot into its game. Extend
`ClientArgs`: `--shot-at N` takes the shot after N frames (fixed frame step, so it is
repeatable), `--shot` may repeat with `--shot-at` as `PATH@N` to save several shots in one run,
and `--replay FILE` feeds an `euc_input::InputRecording` into the input runtime from frame 0, so a
recorded session drives the game to a state before the shot. `--record FILE` saves one. Keep the
offscreen, no-window behaviour of KERN-17. Tests: argument parsing, two shots in one headless run
land at their frames, and a replayed recording reproduces a recorded action sequence frame for
frame. Update the client usage string and `docs/games.md`.

**Spec.** KERN-17 (offscreen shots); the input spec's recording and replay; the verification
spec's screenshot comparisons.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_client`; `cargo run -p xtask -- ci`.

**Built (review).** Provisional on: KERN-17 (review).
- **Flags.** A lone `--shot PATH` stays the game's own settled shot, so existing games and the
  starters are unchanged. `--shot-at N` gives the frame of the one `--shot` without its own
  `@N`; two bare shots without it, `--shot-at` with none or two, two shots on one frame and a
  bad frame are errors. Only digits after the last `@` make a frame.
- **Frames.** `ClientDesc::shots`, `replay` and `record`; `FrameShot` is exported. Frames are
  counted by `begin_frame` (`Client::frame_index`, from 0). An offscreen client with frame shots
  steps 1/60 s; the first draw of a shot's frame is saved after it renders, through the same
  capture as `--shot`. `run` stops after the last shot and fails, naming it, when the game quits
  first, or when a shot's frame ends without a draw (`Client::missed_shot`), so a game idle on
  that frame fails instead of spinning, and no later frame is shot in its place.
- **Replay.** `Input::replay` feeds one recorded sample a frame through `InputRuntime::feed` in
  place of the devices, and `begin_frame` takes the frame's time from the gap to the sample
  before (the fixed step for the first and past the end), so a dt-driven game steps as the
  recorded run did. `--record` runs input's recorder from the first sample, and
  `Client::finish_run` writes the `.mrec` for both the window and offscreen runs; a write
  failure fails the run.
- **Tests.** `tests/frame_shots.rs`, in the default build (ci's `test` step; the game is a 2D canvas, so it needs no world feature): two shots at frames 3 and 7 in one run (the
  square's position in each PNG gives its frame; the run ends on frame 7; time is 8/60 s), a shot
  past the game's last frame fails, a game that skips its draw on the shot frame fails with
  `frame 3 was not drawn`, a replayed session presses on frames 5, 12 and 13 (a release
  and press on one sample included), its time follows the recording, what that run records
  replays to the same sequence, and an unreadable `.mrec` stops the client before the game. The
  flag parsing is unit-tested in `args.rs`. The usage string and `docs/games.md` are updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B5, with its Tests line corrected (the default build only) and the Done when line added; record `reviews/done-sweep/KERN-20.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### KERN-21 A parallel-for over the job pool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | XS | KERN-03 | done |

**Scope.** `JobSystem::scope` already lets jobs borrow stack data, but game code that wants to
split rows of a CPU-drawn frame over the pool has no helper or example. Add
`JobSystem::parallel_for(range, chunk, f)` and `parallel_chunks_mut(slice, chunk, f)` over
`scope`, running inline in the deterministic single-thread mode, and an example in the crate docs
that fills an image by rows. Tests: every index visited once, results identical in every kernel
mode, a panic in one chunk reaches the caller.

**Spec.** The runtime-kernel spec's job system and its modes; `scope.rs`.

**Built (review).** In `scope.rs`: `parallel_for(&self, range: Range<usize>, chunk, f: impl Fn(usize)
+ Sync)` and `parallel_chunks_mut<T: Send>(&self, slice, chunk, f: impl Fn(usize, &mut [T]) +
Sync)`, where the `usize` is the part's first index in the slice. Both spawn one
`euc.kernel.parallel` job per chunk on `scope`, so the existing soundness argument and panic
handling carry over. A chunk of 0 counts as 1, and work that fits in one chunk runs inline
without a scope. The pool runs scoped jobs on the caller when it has no workers, so the
single-thread deterministic and shuffle modes need no separate path. The crate docs' example
fills a 320 × 180 image by eight-row bands.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-a.md` A5 (no item of its own; it waited on KERN-03) and `reviews/kern03-pr513-review.md` ("Marking done"); record `reviews/done-sweep/KERN-21.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### KERN-22 Parallel rows over several buffers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | XS | KERN-21 | done |

**Scope.** A CPU-drawn frame is often several per-pixel arrays (colour, depth, a kind, a shade
flag). `parallel_chunks_mut` splits one slice; splitting four in step needed a struct of all four
per pixel. Add `JobSystem::parallel_rows(width, rows_per_job, buffers, f)` over a `&mut [T]` or a
tuple of two to four of them, with no `unsafe`. Tests: four buffers of different element types
give the same frame in every kernel mode and band height; one and two buffers; empty buffers;
mismatched lengths panic.

**Spec.** The runtime-kernel spec's job system; `scope.rs`.

**Built (review).** `JobSystem::parallel_rows<B: RowBuffers>(width, rows_per_job, buffers, f:
impl Fn(usize, B) + Sync)` in `scope.rs`, where the `usize` is the band's first row. The public
`RowBuffers` trait splits every buffer at the same element with `split_at_mut`; it is
implemented for `&mut [T]` and tuples of two to four `RowBuffers`. Bands are scoped jobs as in
`parallel_chunks_mut`, a frame that fits one band runs inline, and it panics on a width of 0,
buffers of different lengths, or lengths that are not whole rows.

Tests (`scope.rs`): `parallel_rows_splits_several_buffers_in_step`,
`parallel_rows_rejects_buffers_of_different_lengths`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-a.md` A8 (read as Class C); record `reviews/done-sweep/KERN-22.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### KERN-23 Boot apps from resolved kernel settings

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | KERN-05 | done |

**Goal.** Off the P3b → P4 gate. Filed by the KERN-05 done ruling (`reviews/done-sweep/batch11-ruling-a.md` A2). `AppDesc::from_settings`
has no caller outside its own tests: every `App::new` on main passes `AppDesc::default()` or a
literal, so a game's `config/runtime-kernel.ron` setting `kernel.tick_rate` changes nothing,
although the studio shows the row live. The scaffolded game's `app()` and its `PieGame` tick rate,
`euc_client`'s boot and the session hosts that make an `App` build their `AppDesc` with
`AppDesc::from_settings` over the game's resolved settings (and the session's values).
- `kernel.deterministic` and `kernel.shuffle_seed` become `live: true`, since REFL-10 lets a
  Session row be live once read.
- Until this lands, either take `live` off the five Game rows, or say in `runtime-kernel.md` that
  they reach only an `App` built through `from_settings`. When it lands, the module spec's
  "until Play and headless sessions deliver session settings" goes.

**Tests.** A scaffolded game whose `config/runtime-kernel.ron` sets `kernel.tick_rate: 60` runs
Play at 60 Hz. A session opened with `kernel.deterministic: true` runs its jobs in
`JobMode::Deterministic`.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (settings).

**Built.** `euc_kernel/src/settings.rs`: `KERNEL_SETTINGS` (the settings file, built in),
`kernel_catalogue`, `kernel_settings(config, session)` (the game's `config/runtime-kernel.ron`,
missing meaning defaults, resolved, then the session's values checked as `SessionValues` and
layered last) and `AppDesc::from_game_config`. Play passes `Session` settings as repeated
`--pie-setting key=value` (`PieArgs::settings`). Since Play passes every `Session` setting of the
game, `resolve` checks only the keys in the kernel's `kernel.` prefix and leaves another module's
(`net.lag_ms`) to it, so such a key cannot stop a scaffolded game from booting; an undeclared key
inside the prefix is still refused (review A-S1). The new-game flow's `src/main.rs` reads
`config/` beside its manifest and builds its Simulate app, its `PieGame` tick rate and its
window's new `ClientDesc::kernel` from it; `euc_client`'s job pool takes workers and job mode
from `ClientDesc::kernel` instead of the player store (a shuffle seed runs the window
deterministically). `euc_engine_mcp`'s `session_open` builds the session kernel with
`SessionKernel::from_desc` over the catalogue's values with the session's last; the world's
pool stays deterministic and a shuffle seed shuffles it (`kernel_status` reports
`shuffle_seed`); the sandbox keeps its 60 Hz. `kernel.deterministic` and `kernel.shuffle_seed`
are live, and `kernel.shuffle_seed` gained `restart: true` (the pool's mode is fixed at boot).
The test apps in other crates' tests and `euc_gameplay_net`'s netsim harness keep literals:
they are fixtures with their own rates, not a game's boot. A packaged game ships no `config/`
yet, so it boots on the defaults. Tests: `settings.rs` (`a_game_config_sets_the_tick_rate`,
`session_values_pick_the_job_mode`, `a_session_cannot_set_a_game_row_or_a_bad_value`,
`a_session_key_of_another_module_is_left_to_it`,
`a_missing_config_keeps_the_defaults`, `a_config_that_does_not_read_is_an_error`,
`the_built_in_settings_file_reads`), `pie.rs` (`flags_round_trip_and_leave_the_rest_in_order`
with settings), `euc_knowledge` `a_game_saving_a_tick_rate_plays_at_it` (with a `net.lag_ms`
flag beside the kernel's), `euc_engine_mcp`
`a_session_runs_its_jobs_in_the_mode_its_settings_pick` (a session's world pool is
deterministic whatever `kernel.deterministic` says, so there `true` and `false` both give spawn
order and the test checks both, saying so; review N6), `euc_client`
`client_job_pool_follows_kernel_workers`. No test compiles a scaffolded game: the flow's test
checks the program's calls and runs the same calls over the folder the flow wrote.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row KERN-23; record `reviews/done-sweep/KERN-23.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### KERN-24 Server loop soak, thread CPU time and metrics

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | KERN-10 | done |

**Goal.** Off the P3b → P4 gate. Filed by the KERN-10 done ruling (`reviews/done-sweep/batch12-ruling-a.md` A2) for KERN-10's Still
open: a `server_tick_soak` at 128 Hz against the spec's jitter row (≤ 0.2 ms p99), run on the
reference machine (its Person check carried to VER-20 when this lands); `euc.kernel.server.*`
metrics published from `TickReport`; `busy_ns` measured as thread CPU time once `euc_platform`
has a thread clock. If plain sleep misses the jitter row, a spin margin arrives with its own
setting here.

**Tests.** The metrics appear in a headless session's metrics after N ticks on
`ManualLoopClock`; the soak is an ignored release bench.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (server tick loop).

**Built.** `euc_platform::time::thread_cpu_ns()` (`clock_gettime(CLOCK_THREAD_CPUTIME_ID)`
on Linux, Android, macOS and iOS; `GetThreadTimes`, kernel plus user, on Windows; `None` in a
browser), two `unsafe` calls with `// SAFETY:` comments in the crate that may hold them, checked
for Windows, macOS and wasm32 with `cargo check --target`. `LoopClock::thread_cpu_ns` (default
`None`); `SystemLoopClock::with_thread_clock` and `ManualLoopClock::with_thread_clock` /
`thread_handle`. `TickReport` gains `wall_ns` and `cpu_time`: `busy_ns` is thread CPU time when the
clock has a thread clock, else wall time, `over_budget` reads it, and `overran` reads `wall_ns`.
`euc_diagnostics::SERVER_METRICS` and `publish_server_tick` publish `euc.kernel.server.*`. The soak
is `tests/server_soak.rs` `server_tick_soak`, `#[ignore]`, run with `cargo test -p euc_kernel
--release --test server_soak -- --ignored --nocapture` (`EUC_SOAK_S`, default 60 s); it prints the
spacing jitter p99 and max and fails past the 0.5 ms hard limit. **Person check (VER-20):** run it
on the reference machine against the 0.2 ms p99 row. A 10 s run in the shared build container,
under other builds' load, measured 1.78 ms p99: that says nothing about the reference machine, so
no spin margin or setting was added; if the reference run misses the row, a spin margin and its
setting arrive then. No server binary calls `run_server` yet, so nothing passes the platform's
thread clock to it in shipped code. Tests: `euc_platform` `the_thread_clock_counts_this_threads_work`;
`euc_kernel` `busy_time_is_thread_cpu_time_when_the_clock_has_one`,
`system_clock_reads_the_thread_clock_it_is_given`; `euc_diagnostics`
`server_ticks_publish_as_registered_metrics` (a headless app, N ticks on `ManualLoopClock`).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row KERN-24; MARK WITH CARRY, the server soak's Person check carried to VER-20 (already at `verification.md`:2055); record `reviews/done-sweep/KERN-24.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### KERN-25 A profiler zone ends on the thread that began it

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | — | done |

**Goal.** Off the P3b → P4 gate. Filed by the ANIM-02 done ruling (`reviews/done-sweep/batch15-ruling-b.md` B6). `Zone` holds an
`Arc<dyn ProfilerHooks>`, so it is `Send`; a zone dropped on another thread pops that thread's span
stack (`TracyProfiler::close`), which ends the wrong zone or none. Make `Zone` `!Send` (a
`PhantomData<*const ()>`). Today only `euc_animation` calls `zone`, so the change costs nothing now.

**Tests.** A compile-fail doc test that sends a `Zone` to another thread.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (profiling).

**Built.** `Zone` holds a `PhantomData<*const ()>`, so it is neither `Send` nor `Sync` and a profiler zone cannot end on another thread than the one it began on. Test: a `compile_fail` doctest that moves a zone into `std::thread::spawn`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row KERN-25; record `reviews/done-sweep/KERN-25.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### KERN-26 Every app state change in a frame is observable

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | XS | KERN-08 | done |

**Goal.** Off the P3b → P4 gate. Filed by the KERN-08 done ruling (`reviews/done-sweep/batch16-ruling-a.md` A5). `entered` and `exited`
are single slots (`states.rs`:16 to :17), so two changes in one frame, such as `replace(Loading)`
then `replace(Play)`, lose Menu's exit and Loading's entry, and a game's on-exit teardown never
runs. Keep `entered`/`exited`, and add ordered `entries()` and `exits()` cleared by `next_frame`.

**Tests.** Two replaces in one frame report both exits and both entries in order.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (item 21).

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_kernel`; `cargo run -p xtask -- ci`.

**Built (review).** `AppStates` keeps `entered` and `exited` and adds `entries()` and `exits()`, every state entered and exited this frame in order, cleared by `next_frame`. Test: `two_replaces_in_one_frame_report_both_exits_and_both_entries_in_order`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-b.md` B9, with the Done when line added; record `reviews/done-sweep/KERN-26.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### KERN-27 A plugin shutdown hook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | KERN-26 | done |

**Goal.** Filed by the review of PR #559 (`reviews/p3b-batch1-pr559-review.md` P5). Give `Plugin` a
`shutdown` hook the app runs in reverse plugin order when it exits, within the spec's 2 s drain
limit (item 15). REPL-30 finishes a running replay when `ReplicationServer` is dropped because no
such hook exists; move that finish into the hook and keep the drop as a backstop.

**Tests.** Plugins see `shutdown` once, in reverse order, on a normal exit; a replay recorded by a
headless server is finished by the hook, not the drop.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (item 15).

**Built.** `EnginePlugin::shutdown(&self) -> Option<ShutdownHook>`, where `ShutdownHook`
is `Box<dyn FnOnce(&mut App, Duration) + Send>`: `add_plugin` borrows its plugin, so the app
takes the hook after `build` instead of keeping the plugin (the spec's sketch has
`shutdown(&self, &mut App)`; a person may want the sketch updated). `App::shutdown()` runs the
hooks once, in reverse plugin order, each given what is left of `SHUTDOWN_LIMIT` (2 s), and
returns the names that ran; `Drop for App` shuts down an app that was not, except while a panic
unwinds. `ReplicationPlugin`'s hook (a server core only) finishes a running recording through
`ReplicationServer::finish_replay_at_shutdown`, within the time left and at most
`REPLAY_SHUTDOWN_WAIT`, but at least `REPLAY_SHUTDOWN_FLOOR` (100 ms): handed zero after earlier
hooks used up the 2 s, the finish would time out at once and, having taken the recorder, leave the
drop nothing to retry (review N4). So an app whose earlier hooks overran the limit may run past it
by at most the floor. The server's `Drop` calls the same function as the backstop. Tests:
`euc_kernel` `plugins_shut_down_once_in_reverse_order` (shutdown, a second shutdown, a drop, a
panic's unwind); `euc_replication` `tests/handshake.rs`
`a_recording_is_finished_by_the_shutdown_hook_not_the_drop` (the file is whole while the server
is still alive) and `a_recording_left_by_a_panic_is_finished_by_the_drop`, and
`the_shutdown_hook_waits_at_least_the_floor_and_at_most_the_limit`. Not built: draining
jobs against the limit and logging jobs still running (the pool drains when its last owner drops,
which since KERN-15 may be the client and not the app).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row KERN-27; record `reviews/done-sweep/KERN-27.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### KERN-28 Every standard material domain in the game client

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | — | done |

**Goal.** Filed from a game's engine request. The client's material runtime registered only the
opaque standard material, so `PbrMaterialData` with `PbrAlphaMode::Mask` failed with `unknown
material or instance standard.masked` (and `Blend` with `standard.translucent`). Register every
standard domain the deferred pipeline draws.

**Tests.** `euc_client` `tests/look.rs`: `masked_cards_cut_holes_in_themselves_and_their_shadows`
(a red `Mask(0.5)` card with a checkerboard alpha over a grey ground under a near-overhead sun:
about half the card is cut, and the ground seen through the holes is as bright as the open
ground, so the shadow is cut too; the image is the golden `tests/goldens/masked_card.png`, FLIP
on a software driver, rewritten with `EUC_LOOK_BLESS=1`) and `double_sided_masked_cards_draw_their_back_faces` (from
below, a double-sided card draws, a one-sided one does not), and
`translucent_cards_blend_over_the_ground` (a `Blend` card tints the ground seen through it).

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (Game client).

**Built.** `WorldFeatures::add` registers the standard Surface, Masked and Translucent
materials; Foliage's registers itself with its first stage. Masked shadows were already drawn by
lighting from the runtime's `MaskedShadowDraw`s. `MeshData::plane(half_x, half_z)` was added to
`euc_renderer` for a card or tile. `EUC_LOOK_DUMP=dir` saves the test images.

Still open:
- Translucent surfaces are drawn after the environment's analytic fog and distance haze, so
  those do not reach them (ENV-28).
- Person check: a run on real GPU hardware.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-b.md` KERN-28; record `reviews/done-sweep/KERN-28.md`. Carried to VER-23: the look test on real GPU hardware with `EUC_LOOK_DUMP`, and a look at the masked-hole and shadow images.

### KERN-29 Offscreen shots at full resolution

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | POST-05 | done |

**Goal.** Filed from a game's engine request. `r.post.scale` defaults to 0.67 and dynamic
resolution drops further on a slow GPU, so shots on lavapipe were drawn at about a third of
their size. An offscreen client draws its world at render scale 1 unless asked otherwise.

**Tests.** `euc_client` `offscreen_shots_draw_at_full_resolution` (scale 0.5 and DRS on still
draw at 1; `--shot-scale 0.5` draws at 0.5; `shot_scale: None` keeps the settings) and
`args::tests::shot_scale_parses_within_its_range`.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (Game client),
[post-upscaling.md](../../modules/rendering/post-upscaling.md).

**Built.** `PostHandle::force_render_scale(Option<f32>)` wins over `r.post.scale` and
dynamic resolution while set (DRS stops steering and reading GPU time), and
`PostHandle::render_scale()` says the scale the next frame draws at. `ClientDesc::shot_scale`
(default `Some(1.0)`) is forced on every offscreen client; `--shot-scale S` (0.33 to 1) sets it
and `None` keeps the game's and player's settings. The `shot …` line prints `render scale`.
A change from the request: it does not try to tell whether the game set `r.post.scale` itself;
a game that wants its own scale in shots sets `shot_scale` to `None`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-b.md` KERN-29; record `reviews/done-sweep/KERN-29.md`.

### KERN-30 Spawn a scene file with its materials in one call

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REND-37, MAT-22 | done |

**Goal.** Filed from a game's engine request. Getting a glTF, OBJ or FBX model on screen took the
game's own code to import it, upload its meshes and textures, build its materials and spawn each
node. One call does it, with the scene's own materials or ones the game names.

**Tests.** `euc_client` `tests/scene_spawn.rs`: `one_call_spawns_every_part_with_its_own_material`
(an OBJ with a `.mtl` of two materials draws red and blue from one call; a second spawn uploads
no new geometry), `overrides_replace_a_material_by_name_and_the_scene_moves_as_one` (an override
by material name draws green; `set_transform` turns the whole scene),
`scenes_that_share_material_names_load_side_by_side` (two files whose materials share names
each draw their own colours), `a_failed_load_leaves_nothing_behind_and_can_be_retried` (a load
that fails on its second material takes the first back out, so a retry fails the same way, and
the fixed file loads; `euc_renderer`'s `released_parts_give_their_pool_space_back` covers the
geometry release the rollback uses) and `a_missing_scene_is_an_error_naming_it`; and the unit test of
the node placement.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (Game client).

**Built.** With the `world` feature, `Client::spawn_scene(path, &SceneOptions) ->
Result<SceneInstance, String>` imports the scene through `Content::scene`, uploads each static
mesh's parts (`upload_parts`), its textures with mips (normal maps as normal maps, alpha-cut base
colours keeping their coverage, MAT-22) under `{path}/texture{i}`, and its materials as standard
PBR instances named `{path}/{name}` (`{path}#{i}` for an unnamed one or a name the file
repeats, which cannot meet a named one), so scenes sharing material names load side by side (`pbr_from_ir`, also public,
as is `mesh_data_from_ir`), then spawns every mesh
node at its world transform under `SceneOptions`' position, rotation and scale. `overrides` swap
a scene material by name; `cast_shadows` sets the shadow flag. The upload happens once per path
and later spawns reuse it. `SceneInstance` lists its nodes and their instances, moves as one
(`set_transform`) and `despawn`s. A load that fails part way removes the materials and
geometry it added (`MeshPool::release_geometry`; `upload_parts` also rolls back its own
uploads), so a retry starts clean; its textures are named by path and replaced by the retry.
Changes from the request: the call is on the client, which
owns the renderer and material runtime, rather than on `Content`; skinned meshes are left out and
listed in `skipped` (they are characters: `Characters::spawn_parts`, CHAR-19), as are textures
that fail to load.

Still open:
- Unloading a scene's meshes, textures and materials (they stay until the client closes).
- Cameras, lights and animation in the scene file.
- Cooked scenes from a package take the same path; only the folder path is tested.
- `SceneInstance` has no teleport, so a large move smears motion vectors for a frame.
- Node placement composes position, rotation and scale; a non-uniform scale under a rotated
  child is approximated.
- A texture used by both an alpha-cut and an opaque material gets the options of whichever the
  load meets last.
- The failed-load test fails on the second material, before any mesh upload, so the geometry rollback (`release_geometry`) is covered by `euc_renderer`'s unit test only (#721 re-review N6).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch46-ruling-b.md` B1; record `reviews/done-sweep/KERN-30.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; reviewed in `look-pr721-review.md` (re-review clear); `tests/scene_spawn.rs` at L2431 to L2435). Every dependency is `done`.

### KERN-31 Scoped spawns without allocation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | | done |

**Goal.** Filed by the PHYS-43 review (`reviews/p4m-b9-pr731-review.md`, S4).
`JobSystem::scope` and `parallel_chunks_mut` allocate two per job (the job's `Box` and its
`Arc<Completion>`) and one per scope, so a warm batch of 32 jobs makes 65 allocations. That breaks
PHYS-03's rule that a warm batch allocates nothing beyond `out` (PHYS-43), and it is why BEH-23's
perception rays cannot go on jobs without breaking `perceive_alloc`'s zero-allocation rule. Keep
scoped jobs and their completions in a slab the pool reuses, so a warm scope of a size it has
seen allocates nothing, without changing the deterministic and shuffle modes' order.

**Tests.** `euc_physics` `tests/batch_jobs_alloc.rs` reports 0 allocations for a warm batch at 0
and 3 workers; a scope test with a counting allocator in `euc_kernel`; Miri on the slab (it is in
`MIRI_PATHS`); the determinism double run unchanged.

**Built (review).** Batch parts are a new kind of queued job (`Work::Part`: a function pointer,
the batch's address and an index) with no box and no `Arc<Completion>`; `Job.completion` is
`None` for every scoped job. `parallel_for` and `parallel_chunks_mut` use them; `parallel_rows`
keeps a boxed job a band. Scope states come from a pool of at most `SCOPE_STATES_KEPT` (64) and
go back once the count is zero and no job holds a clone (the job drops it straight after
lowering the count, and the scope's end waits for that step). Allocations, warm, 16 rounds of
three batches: 0 at 0 and 3 workers, deterministic on 3 workers and on one thread, and shuffle
(`tests/scope_alloc.rs`); `batch_jobs_alloc.rs` now asserts 0 for the physics sweep and ray
batches at 0 and 3 workers (it allowed 65). Tests in `scope.rs`: a panicking part is counted,
waited for and resumed; states are reused across 2,000 scopes, the pool stays bounded past 72
nested scopes, and every kept state is idle; nested batches on one pool; a batch's parts run in
the order main ran them in before KERN-31, under four shuffle seeds. Miri over seeds 0 to 7 on
the scope tests (`ci-logs/p4m/kern31-miri-seeds.log`).

**Review fix (#757 B1).** "Warm" was not enough: on a loaded machine `scope_alloc` saw 1 to 3
allocations in most runs. Two causes: the queue lane and the kept states grew past what the
warm-up reached when a later batch queued deeper or nested wider, and a worker thread that had
not yet started ran the standard library's own thread start (which allocates its name for the
stack-overflow handler) inside the measured rounds. `JobSystem::reserve(queue_depth,
scope_states)` now sizes the `Normal` lane and makes the kept states up front, and returns once
every worker has started. The promise is conditional on it: once the pool is reserved for a
batch's peak queue depth and nesting, that batch allocates nothing, from the first one on,
however the threads are scheduled. `scope_alloc` reserves and runs no warm-up;
`batch_jobs_alloc` reserves too. Both passed 10 of 10 runs under a busy loop on every core
(`ci-logs/p4m/kern31-alloc-under-load-cd40369-b.log`, load about 4.4 on 4 vCPUs). The order test compares against literals
recorded on main (`ci-logs/p4m/kern31-shuffle-golden-main-cc21260.log`).

**Still open.** `Scope::spawn` (the ECS's parallel waves, `join`) still allocates one box a
job, and `parallel_rows` one boxed job a band: KERN-34.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (jobs).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #14; the Still open line is KERN-34's; record `reviews/done-sweep/KERN-31.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### KERN-32 The job pool has no workers in a browser

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | XS | PLAT-24 | done |

**Goal.** A browser build has one thread, so `JobSystem` starts no workers there whatever
`kernel.workers` says (today a game that sets it panics in `thread::spawn`), and jobs run inline in
the order deterministic mode uses. The overlay and `kernel_*` tools report 0 workers.

**Tests.** `JobSystem::with_mode(4, ..)` on wasm32 reports 0 workers (a `wasm-bindgen-test`, or a
cfg-gated unit test of the clamp function on native).

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (jobs).

**Built (review).** `JobSystem::with_mode` takes its worker count from the private
`pool_workers(requested, mode, threads)`, and `threads` is false on `target_family = "wasm"`, so a
browser pool has 0 workers in every mode and `worker_count()` (which the overlay's jobs page and
`kernel_job_stats` read) says 0; with no workers every job runs inline on the spawning thread, in
spawn order. Tests: `tests::a_build_without_threads_starts_no_workers` (the clamp, on native) and
`tests::a_browser_pool_has_no_workers` (wasm32 only; compiled by `cargo check -p euc_kernel
--target wasm32-unknown-unknown --tests`, not run, since the repository has no wasm test runner).
Noticed, out of scope: `cargo clippy -p euc_kernel --target wasm32-unknown-unknown --all-targets`
fails on an existing `drop_non_drop` in `pie.rs`'s tests (`xtask ci` does not run that check).
Provisional on: PLAT-24.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 9 and Q2: `reviews/done-sweep/retro-KERN-32.md` approve; `a_browser_pool_has_no_workers` passes on wasm32-wasip1 (`extra-b32-ruler.log` L71 to L76); filing: BUILD-33, ci runs the wasm-only tests (F1); record `reviews/done-sweep/KERN-32.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### KERN-33 Threads in a browser: the job pool on Web Workers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | KERN-32, VER-33, BUILD-43, ECS-37 | blocked: VER-33 rule (reviews/kern33-threads-ruling.md) |

**Goal.** In the threaded web variant (BUILD-43) on a cross-origin-isolated page, the job pool runs
workers as Web Workers that share the module's memory, so 3D games get more than one core. The
single-threaded build is unchanged and stays the default. The ruling is
`reviews/kern33-threads-ruling.md` (Q1, Q3). Ollie's order of 2026-12-01 holds: the work starts
only when VER-33's numbers meet that ruling's rule.

- **Spawning.** `euc_kernel` defines a `WorkerSpawner` hook and takes no new dependency.
  - Under `cfg(all(target_family = "wasm", target_feature = "atomics"))`, the client installs
    `euc_platform`'s web spawner. That spawner is a small JS shim: a module worker that
    instantiates the same module on the shared memory and calls an exported entry running the
    pool's worker loop.
  - The pool starts with no workers, runs jobs inline as KERN-32 does, and adds each worker when it
    reports ready. Nothing waits for a worker to start, because a worker begins only after the
    page's thread yields.
  - Without the hook, or on a page that is not isolated, it has 0 workers, as today.
- **Count.** `min(navigator.hardwareConcurrency - 2, kernel.web_workers_max)`, with at least 0.
  - `kernel.workers` still caps it.
  - Deterministic and shuffle modes keep their semantics.
  - Declare `kernel.web_workers_max` in `runtime-kernel.settings.ron`: Int 0 to 16, default 4,
    unit "workers", scope Game, restart, phase 5, not live until this WP reads it.
- **The page's thread never waits.** No path on the page's thread may reach
  `memory.atomic.wait`, which traps there in Chrome.
  - `finish_scope`, `JobHandle::wait` and the pool's own locks help with queued jobs and spin with
    backoff on the page's thread. Workers may park.
  - Audit every `std::sync` lock that a job and the page's thread can both reach. At least these:
    - `euc_memory`'s tag flush;
    - the diagnostics metrics registry;
    - asset and IO caches;
    - ECS resources.
  - Move each audited lock to a kernel `PageSafeMutex`, which spins and helps on the page's thread
    and is plain `std::sync` elsewhere. List the audit in the Built paragraph.
- **A page-thread lane.** Jobs marked `JobDesc::page_thread` are popped only by the page's thread.
  These go there, each documented as page-thread only:
  - stream refills that hold a WebCodecs decoder (`euc.audio.stream_decode`, AUD-22);
  - the WebTransport socket's poll (`euc_transport::web`);
  - `fetch` drivers (`euc_online::fetch`, IO-17's range fetcher);
  - anything else the audit finds holding a JS object.
  On native, and in the single-threaded web build, the flag changes nothing.
- **Reporting.** The overlay and `kernel_*` report the live worker count. The client prints
  `euc: threads <n> workers (cross-origin isolated)` or `euc: single thread (<reason>)` once, at
  start.

**Tests.**

- On native: the count clamp. Late-joining workers: a pool that gains workers mid-scope finishes
  it, and the deterministic and shuffle goldens are unchanged.
- A page-thread job never runs off the spawning thread.
- `PageSafeMutex` under contention, with loom where the lock-free files change (`xtask loom`).
- In `xtask wasm-test` under the threaded build:
  - a scope on the page's thread with 4 workers completes, with no `atomic.wait` executed on the
    page's thread (an instrumented build traps if it is);
  - 0 workers when the spawner is absent.
- Miri on the new pool paths.

**Done when.**

- The threaded fixture runs jobs on workers in VER-54's smoke, and the single-threaded build's
  tests are unchanged.
- The module spec's Implementation status, Thread topology and `progress.md` are updated.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (jobs, thread topology);
[web-play.md](../../web-play.md) ("Threads").

**Human review required.** The page-thread never-wait guarantee, and every `unsafe` on the worker
entry.

### KERN-34 Scoped spawns and row bands without a box

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | KERN-31 | done |

**Goal.** Filed by the KERN-31 review (`reviews/p4m-b11b-pr757-review.md`, S1). KERN-31 queues
`parallel_for` and `parallel_chunks_mut` parts with no box, but `Scope::spawn`, which the ECS's
parallel waves and `join` use, still boxes each job, and `parallel_rows` spawns one boxed job a
band. Queue those without an allocation on a reserved pool as well: for example a `Part` over a
batch of row bands built on the caller's stack, and for `Scope::spawn` a closure stored inline
in a fixed-size job slot, falling back to a box only when it is larger than the slot.

Two API follow-ups from the same review (N7, N8) go in with it. `JobSystem::reserve` gains a
`# Panics` section for a capacity overflow such as `reserve(usize::MAX, _)`, or clamps the
request so it cannot panic. Its two positional `usize` counts (queue depth, scope states), which a
caller can swap without a compile error, become named fields of a small struct or two methods.

**Tests.** `scope_alloc.rs` adds `Scope::spawn` and `parallel_rows` rounds on a reserved pool and
reports 0 in every mode; a test for whatever `reserve` does at `usize::MAX`; an ECS wave of systems on jobs allocates nothing for its jobs; Miri on
the new paths; the deterministic and shuffle orders unchanged from main (a golden as KERN-31's).

**Built (review).** Plan and ruling: `plans/p4m-b14-plan.md`, `reviews/p4m-b14-plan-ruling.md` (K1 to K9).
- `Scope::spawn` holds a closure of at most `INLINE_JOB_BYTES` (64) bytes, aligned to at most 16, in the job itself (`Work::Inline`): a 16-aligned slot of `MaybeUninit<u8>` with a call and a drop function and the scope's state, run as `Part` runs (the closure is read out and dropped inside `call`, and the count is lowered after it returns). A job dropped unrun drops its closure. A larger or over-aligned closure is boxed as before and counted in `JobStats::boxed_spawns`. `Scope::spawn_inline` refuses one at compile time; the ECS's waves use it.
- `parallel_rows` queues its bands as one batch on the caller's stack through `spawn_parts`, cutting each band from base pointers taken once by consuming the buffers. `RowBuffers` is sealed (an API change: no type outside `euc_kernel` implements it).
- `JobSystem::reserve` takes a `Reservation { queue_depth, scope_states }` and returns what it granted, which `reserved` reports. The depth is clamped to `MAX_RESERVED_QUEUE_BYTES` (16 MiB) of jobs and the states to 64, so no request panics.
- `Job` grows from 64 to 128 bytes. The interleaved before-and-after measurements (`bench_projectile_sweeps` and a `parallel_for` and `Scope::spawn` round) are in `ci-logs/p4m/kern34-k2-bench.log`.
- Tests: `scope_alloc.rs` adds `Scope::spawn` and `parallel_rows` rounds and asserts 0 allocations and 0 boxed spawns in every mode; `scope.rs` tests the inline path (borrows, a panic, nested spawns, an unrun job's drop), the boxed fallback for a 128-byte and a 32-aligned closure, `parallel_rows` over one, two and four buffers, the clamp at `usize::MAX`, and the shuffle golden (seeds 1, 7, 42 and 9001 from main) and deterministic orders for spawned jobs and bands; `euc_ecs/tests/wave_alloc.rs` shows a wave's jobs allocate nothing. Miri runs `scope.rs`'s tests (`ci-logs/p4m/kern34-miri-*.log`). The ECS's own wave allocations are ECS-33.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (jobs).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 8, reviewed in `reviews/p4m-b14a-pr834-review.md`, its C1 merged-head gate met by the b15a run with Miri; record `reviews/done-sweep/KERN-34.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### KERN-35 The engine's networked client loop and dedicated server host

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | KERN-10, TELE-23 | done |

**Goal.** Filed by TELE-23 (`reviews/p4m-b14-plan-ruling.md`, Q1 and T1). No engine crate runs a
networked client loop or a dedicated server: a game's host owns the endpoint, the transport,
replication and netcode plugins and the telemetry calls (`docs/games.md`, "Network telemetry").
Build both hosts. The dedicated-server host runs on KERN-10's server tick loop: a headless `App`
with the server's endpoint, replication and netcode server plugins and local seats, and a
`TelemetryClient` opened under the operator's configuration with `SessionId::for_this_run()`. The
client's networked loop in `euc_client` connects with a token from online services, installs the
client plugins and closes the connection on quit. Each owns its telemetry driver from
`euc_telemetry::net` (the `net` feature): the server host a `ServerNetTelemetry`, the client loop a
`ClientNetTelemetry` beside its connection with its `PredictionStats` and `InterpolationClock`,
each stepped once a tick after the endpoint's poll. Where the server host lives (a crate that may
depend on `euc_telemetry`, as `euc_client` does at L5) is part of the WP and follows `layers.ron`;
no host links an async runtime (`xtask check-server`).

**Tests.** A headless dedicated-server host and a client loop over the loopback run N ticks with
telemetry on: the client sends `net.connect`, `net.stats`, `net.prediction` and `net.disconnect`
and the server `net.server` with the expected fields; with consent off, or `telemetry.upload`
off, they send none.

**Done when.** Both hosts exist and own `ClientNetTelemetry` and `ServerNetTelemetry`;
`docs/games.md`'s "Network telemetry" says the engine host steps them.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (Game client, server tick
loop); [telemetry-liveops.md](../../modules/build-ops/telemetry-liveops.md) ("Network and session
events").

**Built.** Provisional on: TELE-23 (done). Both hosts own their driver and step it once a tick, after the endpoint's poll, with what that poll produced.
- **Client, `euc_client::NetClientLoop`** (new `net` feature, on by default: the default client already links transport through `online` and physics through `world`, so it adds netcode and replication; without default features the client links no networking crate, as `xtask check-server`'s lean row requires). `NetClientLoop::connect(NetClientDesc, source)` takes a bound client endpoint and the connect token from online services, connects on transport's clock, and runs transport's plugin, replication's client, netcode's client and the client world's schedule (`CLIENT_SCHEDULE`) on a headless `App` of its own. `frame(dt, &TelemetryClient)` runs one frame, then steps its `ClientNetTelemetry` with that frame's poll, netcode's `PredictionStats` (through `NetcodeClient::inspect`) and the world's `InterpolationClock`. `quit` disconnects with `Closed`, flushes, polls once more so the driver reports `net.disconnect`, and shuts the app down; `Drop` closes an unquit connection without reporting.
- **Dedicated server, `euc_telemetry::DedicatedServerHost`** (telemetry's `server_host` feature, which turns on `net`; `net` now also names its kernel, ECS, input and replication edges; netcode already linked them, so a server's build gains no package). `DedicatedServerHost::new(DedicatedServerDesc)` builds an `AppMode::Server` app with the game's bound server endpoint, replication's `DedicatedServer` plugin, netcode's server plugin, `local_seats` opened in its `LocalSeats`, and the world schedule (`SERVER_SCHEDULE`); `run` is `App::run_server`, `step_ticks` is `App::step_net_ticks`. Its `TelemetryClient` is opened from `ServerTelemetryDesc` (operator settings, registry, build) with `SessionId::for_this_run()`, which the desc cannot set, and a `ServerNetTelemetry` is stepped in `NetReceive` at order 5 (`SERVER_TELEMETRY`), after `transport.poll` (0) and before replication (10) and netcode (20).
- **Where the server host lives.** In `euc_telemetry`: a host that owns a `TelemetryClient` sits at or above telemetry's layer (5); `euc_client` is a client crate that links winit and the renderer, which a dedicated server must not; and a crate of its own (for example `euc_server` at layer 5, not 6 as first written: L6 never ships; corrected by `reviews/kern38-euc-server-shape-ruling.md`) is a new `layers.ron` row, a protected change. Telemetry with `net` is the one existing crate the layers and `check-server` allow.
- **Security.** Neither host makes a key or reads a token's contents: the game binds the endpoint with its own key and the client passes the token it was given to `Endpoint::connect`. Only the existing transport token and crypto paths are used. The tests mint their token with `TokenMinter` from keys derived from fixed strings, as the netcode and TELE-23 tests do, on loopback only.
- **Tests.** `euc_client/tests/net_hosts.rs` (`required-features = ["net"]`, so the workspace's tests run it): a server host with two local seats and a client loop over transport's in-memory loopback, 300 ticks at 60 Hz with telemetry on. The client sends `net.connect` (handshake measured, MTU), `net.stats` and `net.prediction` at 1 Hz with the expected props, and on quit at 4 s `net.disconnect` with reason `closed`; the server sends `net.server` five times with the expected props, `bots` 2, connections 0, 1, 1, 1, 0, one connect, one disconnect and no timeout; no address, port, client id or token is in any event. With consent off, or `telemetry.upload` off, neither keeps any. The server host also runs ten ticks on `App::run_server` with a `ManualLoopClock`, keeping one `net.server` whose session is `SessionId::for_this_run()`.
- **Docs.** `docs/games.md` "Network telemetry" says the engine's hosts step the drivers; the runtime kernel's and telemetry's Implementation status and `progress.md` are updated. `xtask/src/server.rs`'s lean-row comment now says the client's default `net` feature turns telemetry's `net` on.

Still open:
- Person check: decided (delegated, Decision Maker, 2026-12-08), batch46-ruling-b.md B2: the connect and quit paths and the telemetry step's place approved on p4m-pr932-review-sec.md checks 1, 6 and 7.
- Ruled (#932 review, M1, delegated architect, `reviews/p4m-pr932-review-sec.md`): the host stays in `euc_telemetry` for now, behind its own `server_host` feature rather than plain `net`, and KERN-38 moves it into a dedicated server-host crate with its `layers.ron` row, reviewed when it lands. `xtask check-server`'s `SERVER_BUILDS` rows check telemetry with `net` and with `server_host`, each with and without `https`, for presentation code and async runtimes (L1).
- Person check (accepted, #932 review): `net` on by default in `euc_client`; KERN-39 adds a browser-build row for it.
- `engine/ci/pre-merge.ron`'s comment on "clippy telemetry net" still says no workspace crate turns `net` on; it is a protected path, left as it is.
- Neither host ticks the `TelemetryClient`'s uploader: the operator sets and ticks the server's (`telemetry()`), and the client's is the game client's as before.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch46-ruling-b.md` B2; record `reviews/done-sweep/KERN-35.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; reviewed in `p4m-pr932-review-sec.md`; `net_hosts.rs` at L2401 to L2404; network-lead check decided). Every dependency is `done`.

### KERN-36 A small scope's wake and wait floor

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | KERN-34 | done |

**Goal.** Filed by the KERN-34 review (`reviews/p4m-b14a-pr834-review.md`, N3). A scope of 32 small jobs on a 3-worker pool takes about 240 µs however little the jobs do, on main before KERN-34 as after it: the waiting thread's `finish_scope` sleeps in a 200 µs `wait_timeout` when it finds nothing to run (new queued work does not signal that condvar), and an idle worker has to be woken for each batch. Find where the floor comes from with the profiler hooks, and cut it: for example signal the scope's condvar when its last job lowers the count (it does) and wake a worker per batch rather than per job, or spin briefly before the timed wait. The deterministic and shuffle orders must not change.

**Tests.** A release measurement of a 32-job scope and `parallel_for` before and after, interleaved, logged; the KERN-31 and KERN-34 order goldens and `scope_alloc.rs` unchanged; Miri on any changed wait path.

**Built.** Measured with `tests/scope_wake.rs` (`bench_scope_wake`, ignored, release: a 32-job scope and a 32-part `parallel_for` on 3 workers, 2,000 calls back to back and after 1 ms idle). The floor was the caller's own wait: with its queue empty and a few jobs still running on workers, `finish_scope` parked on the scope's condvar, and in this container the wake-up after the last job's notify came no sooner than the 200 µs timeout. A 20 µs timeout alone took the back-to-back scope from 257 µs to 8 µs, which located it. Changes: `finish_scope` first looks for the end and for queued work 256 times, with 32 spin-loop hints between looks (at most 8,192 hints, about 0.35 ms on recent x86 cores), before it parks as before, and only on a pool with workers and more than one CPU (`scope_spin_rounds`, PR #915 review C2: with no workers nothing else finishes a job, and on one CPU the spin would hold the core the workers need); `parallel_for`, `parallel_chunks_mut` and `parallel_rows` queue all their parts under one lock and wake at most one parked worker a part (`enqueue_batch`, the `Normal` mode with workers only; the ordered modes and a pool with no workers queue each in turn as before); and the queue counts parked workers, so a job queued into an empty queue wakes one only if one is parked, a job queued behind others wakes none, and a worker that takes a job and leaves more wakes the next. The order modes are unchanged: the deterministic and shuffle paths queue and run as before, and the KERN-31 and KERN-34 tests and `scope_alloc.rs` pass unchanged; `xtask miri` passes, with two new tests in `scope.rs`: `a_scope_spins_only_with_workers_on_more_than_one_cpu` and `batched_parts_and_parked_wakes_run_every_job_once`. Medians on this container (4 cores, release, interleaved runs), before and after: 32 spawns back to back 257 and 19 to 37 µs, after 1 ms idle 60 and 34 to 39 µs (p90 304 and 42 to 58); 32-part `parallel_for` back to back 298 and 26 µs, after idle 64 and 34 to 42 µs. A back-to-back spawn p90 still reaches 300 µs in some runs, when the spin runs out before the last job ends.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (jobs).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch46-ruling-b.md` B3; record `reviews/done-sweep/KERN-36.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; reviewed in `p4m-pr915-review.md` (C1, C2 met); scope tests at L5450, L5457 and under Miri at L22891). Every dependency is `done`.

### KERN-37 Memory's kernel half: a server's memory frame and jobs charged to their tag

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | MEM-13 | done |

**Goal.** Filed by the MEM-13 done ruling (`reviews/done-sweep/batch31-ruling.md` F1). MEM-13's open kernel half and
`reviews/done-sweep/conformance-ruling-2.md` C2, which MEM-13's entry says "a kernel WP should
be filed for". `run_server` claims `MemorySystem::claim_frame` when it starts (and, if another
owner holds it, runs without one, as a second client does) and calls `FrameOwner::end_frame` once
a tick; `JobSystem::submit` and the scope spawns run a job's closure under its `JobDesc::tag`
(`euc_memory::with_tag`), so its allocations are charged there.

**Tests.** A server run of N ticks ends N memory frames and a refusal decays by the hold; a job
tagged `MemTag::Audio` that allocates shows in `tag_stats(MemTag::Audio)`; the KERN-31 and
KERN-34 order goldens unchanged.

**Spec.** [memory.md](../../modules/core/memory.md) ("Budgets and pressure"),
[runtime-kernel.md](../../modules/core/runtime-kernel.md) (server tick loop, jobs).

**Built.** `App::run_server` claims `MemorySystem::claim_frame` when it starts, calls
`FrameOwner::end_frame` once a tick (after the tick's phases, before `on_tick`) and releases the
frame when it returns; when another owner holds it, the run goes without and ends no frame. Every
job runs under `euc_memory::with_tag` of its `JobDesc::tag`: the pool's `Job` carries the tag and
`Job::run` wraps the work in it, so handle jobs, boxed and inline scoped jobs and batch parts
(`PARALLEL_DESC`'s `Kernel`) are all charged to their tag, on a worker or run inline, and the
caller's own tag is restored after an inline run. Neither path allocates: `server_loop_allocates_nothing_per_tick`
and the KERN-31 and KERN-34 allocation and order tests pass unchanged. Tests: `tests/server_memory.rs`
(alone in its binary, since the frame is one per process): five ticks end five memory frames, a
refusal with a hold of 3 reads Hard for three ticks and then Ok, the run lets the frame go, and a
run while another owner holds it ends none; `tests/job_tags.rs` (with `EucAllocator` installed):
a spawned job and a scoped job tagged `MemTag::Audio` that allocate show in
`tag_stats(MemTag::Audio)`, with 0 and 2 workers, and the caller keeps its tag after an inline run.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-b.md` KERN-37, a retro read of #927 (`b524dbd6`) on main against `reviews/p4-pr927-postmerge-review.md`; record `reviews/done-sweep/KERN-37.md`.

### KERN-38 The dedicated-server host in a crate of its own

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | KERN-35 | done |

**Goal.** Filed by the #932 ruling on M1 (`reviews/p4m-pr932-review-sec.md`). KERN-35 put the
engine's dedicated-server host (`DedicatedServerHost`) in `euc_telemetry`, behind its
`server_host` feature. So a build-ops telemetry crate owns the server's app, replication,
netcode, local seats and world schedule. The ruling accepts that for now, and asks for the host
to move into a dedicated server-host crate (for example `euc_server`).

**Scope.**
- A new `server`-side crate holds the host, and it depends on telemetry's `net` for the driver.
- Its `engine/layers.ron` row is a protected change, reviewed when it lands.
- `euc_telemetry` drops `server_host` and the host's edges that only the host needs.
- `xtask check-server`'s `SERVER_BUILDS` rows follow it.
- `euc_client`'s `net_hosts` test uses the new crate.
- `docs/games.md` and the specs name the new home.

**Done when.** The host and its tests run from the new crate; `check-deps` and `check-server`
pass; `cargo run -p xtask -- ci` passes.

**Review.** The `layers.ron` row (architect). Networking code gets a person's review.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (server tick loop), KERN-35.

**Built.** Shape ruled before code: `reviews/kern38-euc-server-shape-ruling.md`
(architect, delegated; APPROVED WITH CHANGES, changes 1 to 10 followed).
- `engine/crates/core/euc_server`: side `server`, `ships = true`, `unsafe_code = "forbid"`,
  `disallowed_methods`/`disallowed_types` denied; telemetry with `net` (no default features), an
  `https` feature on by default (`euc_telemetry/https`); kernel, ECS, input, netcode, replication
  and transport as plain dependencies. `server_host.rs` moved whole (`git mv`) to its `lib.rs`;
  public names, callback names and orders and `SessionId::for_this_run()` are unchanged; only the
  paths change. The crate doc says it holds engine-side hosting only.
- `layers.ron`: `"euc_server": 5` after `euc_client`, and the peer `("euc_server",
  "euc_telemetry")`, in the ruling's wording; no other change.
- `euc_telemetry`: no `server_host` feature, module or re-export (no shim); `net` is transport and
  netcode only (kernel, ECS, input and replication were the host's).
- `xtask check-server`: `SERVER_BUILDS` replaces the two `server_host` rows with
  `("euc_server", &[])`; both telemetry `net` rows stay. `ci/code-pins/allow.ron`'s
  `DedicatedServerHost::run` row moved to `crates/core/euc_server/src/lib.rs`, still `host-only`.
- Tests: `euc_server/tests/server_loop.rs` (the host on `App::run_server` with a manual clock,
  moved from `net_hosts.rs`, no `required-features`); `euc_client`'s `net_hosts.rs` takes
  `euc_server` as a dev-dependency; the KERN-35 event goldens pass unchanged.
- Docs: README §5 and §6, the runtime-kernel spec (Crate(s), "Dedicated server", Integration
  points, Implementation status), the telemetry spec's Integration points, `docs/games.md`,
  `progress.md`, build-system.md's `server_host` note, KERN-35's "layer 6" corrected.
- Not done (protected, optional per the ruling): `ci/pre-merge.ron`'s "clippy telemetry net"
  comment and `ci/profiles.ron`'s `server-ship` packages.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-b-ruling.md` row 11: MARK; built in #1013 (`2fdd035b9`); reviewed in `reviews/p4w-pr1013-review.md` (architect and security, delegated; its conditions met), and its condition 1, the qa-lead sign-off of the two `engine/ci/` changes, given in the ruling; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", every building PR an ancestor) and at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### KERN-39 A browser-build check of the client's default `net`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | KERN-35 | done |

**Goal.** Filed by the #932 review (`reviews/p4m-pr932-review-sec.md`, L2). `xtask
check-server`'s `WEB_BUILDS` resolve `euc_client` with `[]` and `["world", "online"]` only.
KERN-35 put `net` in the client's defaults. So a browser game that keeps the defaults minus
`https` and `opus` gets replication and netcode on wasm32, and no row checks that build for TLS,
async runtimes or compiling on wasm32.

**Scope.** Do one of:
- Add `("euc_client", &["world", "online", "net"])` to `WEB_BUILDS`, plus a wasm32 `cargo check` of it in the pre-merge pipeline (`ci/pre-merge.ron` is protected: qa-lead).
- Or say in `docs/games.md` that browser builds turn `net` off until WebTransport hosts (TRAN-34, TRAN-35) are covered.

**Done when.** The row is in `check-server` and passes, or the docs say it. Either way,
`cargo run -p xtask -- ci` passes.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (game client), KERN-35.

**Built.** Both options, since the first alone cannot pass yet.
- `WEB_BUILDS` gains `("euc_client", &["world", "online", "net"])`. `check-server` resolves it on wasm32 and finds no TLS and no async runtime ("3 browser builds").
- A wasm32 `cargo check` of that build fails today, and so does one with `world` and `online`:
  - getrandom 0.2 (through ring) and 0.4 (through `euc_transport`) need their browser features;
  - more to the point, `euc_transport`'s UDP sockets (`euc_platform::open_udp`) have no wasm32 build.
  - That is TRAN-34's work, so no compile step goes into `ci/pre-merge.ron` now.
- `docs/games.md` has a new "Browser builds" section. A browser build turns off `https`, `opus`, `online` and `net` until TRAN-34 and TRAN-35, and keeps at most `world`. It also says the `check-server` row is a resolve, not a compile.
- `cargo check -p euc_client --no-default-features --features world --target wasm32-unknown-unknown` passes.
- Filed for TRAN-34 (noted there): the wasm32 compile check of this row, with getrandom's `js`/`wasm_js` features for ring and the transport.
- The `docs/games.md` snippet uses the workspace's `euc_client` line (`workspace = true`), as the #991 review's C2 asked (batch56-ruling B2).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/batch56-ruling.md` B2: MARK; the row passes `check-server` as a resolve and `docs/games.md` kept browser builds to `world` until TRAN-34 (its "Browser builds" section has since followed TRAN-34); the #991 review's C2 met, its `workspace = true` form in the marking PR; built in #991 (`abbbbfe24`), merged tree = #991's head (`e1953222`), on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"), both holding #991 and accepted for batch 56 by `reviews/done-sweep/batch55-ruling.md` ("The same log releases batch 56's holds"). Every dependency is `done`.

### KERN-40 Crash-only telemetry consent through the networked hosts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | KERN-35 | done |

**Goal.** Filed by the #932 review (`reviews/p4m-pr932-review-sec.md`, L3), restated by the
KERN-40 ruling (`reviews/kern40-consent-ruling.md`, Decision Maker, delegated under Ollie's
standing instruction). KERN-35's `net_hosts.rs` covers full consent, consent off and upload off
through both hosts. The engine's one partial level is `Consent::Crashes`: Crash allowed, Session
and Perf not. L3 assumed another partial state that `Consent` does not have, and that the driver
level covered it; the driver-level test for partial consent is TELE-23's
`nothing_is_kept_without_full_consent`, which covers `Crashes`. A consent-off test cannot catch a
host gate written as "anything allowed" (`allows_crashes()`, `!allows_nothing()`) instead of the
event's class, because at `None` all of them say no; at `Crashes` they differ.

**Tests.** `with_crash_consent_the_hosts_keep_only_crashes` in `euc_client/tests/net_hosts.rs`:
the session through both hosts over loopback with `consent: Consent::Crashes, upload: true` on
both sides, after asserting it connected:
- the client keeps no `net.connect`, `net.disconnect`, `net.stats` or `net.prediction`, and the
  server no `net.server`; neither keeps an event whose class is not `Crash`;
- positive control: one `crash` event emitted through each side's own `TelemetryClient` is kept,
  exactly that one, on each side; the leak-needle check runs over what was kept.

**Done when.** The test passes; `cargo test -p euc_client` passes. Mutation check (recorded in
the review, not committed): the client's Session gate or the server's Perf gate swapped for
`allows_crashes()` or `!allows_nothing()` fails the new test while the consent-off test passes.

**Spec.** [telemetry-liveops.md](../../modules/build-ops/telemetry-liveops.md) ("Network and
session events"), KERN-35; TELE-24 and TELE-25 (filed by the same ruling).

**Built.** `with_crash_consent_the_hosts_keep_only_crashes` as above. The sink refuses
an event its consent does not cover, so a wrong host gate alone would still keep nothing; the
test therefore also holds each side's `SinkStats::refused` at 0 (the hosts never build an event
their consent does not cover). Mutations in `euc_telemetry`'s `net.rs`: every Session gate as
`allows_crashes()` fails it with refused (2, 0); every Perf gate as `!allows_nothing()` fails it
with (6, 5); the consent-off test passes under both.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-b-ruling.md` row 12: MARK; built in #1013 (`2fdd035b9`); reviewed in `reviews/p4w-pr1013-review.md` (the consent ruling's C1 to C9 met); on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", every building PR an ancestor) and at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### KERN-41 An app on a shared pool gets the pool it asked for

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | KERN-15 | done |

**Goal.** Filed by the #935 post-merge review (`reviews/p4-pr935-postmerge-review.md`, F1 to F3).
`Client::app` built the game's app on the client's pool whatever `desc.job_mode` and
`desc.workers` asked for (Shuffle aside), so an app asked to be deterministic on a Normal client
ran Normal with no error. Nothing showed that a deterministic app's jobs keep their order now
that decode jobs share its pool, and the KERN-27 text still said the pool drains when the app
drops.

**Built.** `App::with_jobs`, and so `Client::app`, refuses with
`KernelError::JobPoolMismatch` (the mode and workers asked for, and the pool's) when
`desc.job_mode` is not the pool's mode, or `desc.workers` is set to a count the pool does not
run in that mode. `Client::app` still gives a Shuffle app a pool of its own. The KERN-27 entry
and the module spec say the pool drains when its last owner drops. Tests:
- `euc_kernel` `a_deterministic_app_on_a_shared_pool_keeps_its_order_under_decode_traffic`: a
  Deterministic or wrong-count app is refused on a Normal pool of 3; on a shared Deterministic
  pool of 3, the app's 96 nested jobs end in the order a pool of its own gives, run after run,
  while another thread spawns and waits on decode jobs on the same pool, until at least 20 of
  them have run among the app's (0 failures in 300 runs).
- `euc_client` `the_games_app_shares_the_clients_job_pool` adds the two refusals through
  `Client::app`.

Physics (PHYS-44, #936) takes a pool and builds no app: `SimJobs::of_app` hands a world the pool
of an app that has already passed this check, and `PhysicsPlugin::with_jobs` takes the pool it is
given. A world given no pool still gets a Normal shared pool in a Deterministic app; PHYS-46
is filed for that.

Still open: the review's Info notes (a game that reserves the client's pool sizes `queue_depth`
for decode bursts as well as a wave; the client-dropped-first case) are left for IO-12 and the
game's wiring of `Client::app`.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (KERN-15).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-a.md` R3, #938 merged tree e51f08f5 = the reviewed head `59a17947`, its condition log ci ok; #935 F1 to F3 closed; record `reviews/done-sweep/KERN-41.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### KERN-42 The kernel's threads guard their signal stacks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | PLAT-20 | done |

**Goal.** Filed by the PLAT-20 done ruling (`reviews/done-sweep/batch47-ruling-a.md` A1). The job
workers (`euc_kernel/src/lib.rs`, `euc-worker-N`) and play in editor's threads (`pie.rs`,
`pie/game.rs`) start without `euc_platform::guard_current_thread`, so a stack overflow in game
code there ends the process with no crash report (8 KiB std stack on Linux). Start them through
`euc_platform::spawn_guarded`, or call `guard_current_thread` first.

**Done when.** A test overflows a job worker's stack in a child process and the report names the
worker; `cargo run -p xtask -- ci`.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md); platform.md crash handling.

**Built.** The job workers (`euc-worker-N`), play in editor's stdin reader
(`pie-stdin`) and its stop watcher (`pie-watch`) start through `euc_platform::spawn_guarded`.
`euc_platform` moves from a dev-dependency of the kernel to a dependency (default features
off, so no window or gamepad code), and `engine/layers.ron` records the peer L0 edge both specs
already name (kernel spec and platform spec, Interface requests). `tests/worker_overflow.rs`
runs the test binary again as a child that installs the crash handler and overflows a job's
stack on a one-worker pool; the parent finds `report.json` and, on Linux, its `thread` is
`euc-worker-0`. On the x86-64 Linux container it was run on, the test also passes without
the change: std's own 8 KiB signal stack happened to be enough for the handler there, which
PLAT-20 calls too small to be sure of, so the test pins the report and the guard is what makes
it dependable.
`euc_platform::guard_current_thread` now does nothing under Miri, which delivers no signals and
cannot map a signal stack: without that, the guarded workers stopped the kernel's scoped-job
tests in the Miri step (`sigaltstack` is unsupported there). `xtask miri` passes.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-b-ruling.md` row 10: MARK; built in #960 (`69f82922b`); the `layers.ron` peer `(euc_kernel, euc_platform)` approved (architect, delegated) in the ruling; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", every building PR an ancestor) and at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### KERN-43 The headless hosts take the app's job pool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PHYS-47 | done |

**Goal.** Filed by the #986 review of PHYS-47 (`reviews/p4m-pr986-review.md`, C4b and the
ruling's amendment 1). `DedicatedServerHost` (`euc_telemetry/src/server_host.rs`) and
`NetClientLoop` (`euc_client/src/net.rs`) build their `App` with `App::new` from `desc.app`
after the game has built `desc.world`, so the game cannot install physics with
`PhysicsPlugin::install_in`. In a Deterministic host the only way past netcode's job-mode check
(PHYS-47) is `PhysicsPlugin::with_jobs` with a second pool of its own, the oversubscription
PHYS-44 removed.

**Scope.** `DedicatedServerDesc` and `NetClientDesc` take an `Arc<JobSystem>` and the hosts build
with `App::with_jobs` (KERN-41 checks the mode), so the game gives the same pool to its world
with `PhysicsPlugin::with_jobs`; or the host builds the app first and hands it to the game's world
builder. The review prefers the first, as additive and like `Client::app`.

**Tests.** A Deterministic dedicated server and client loop whose world shares the host's pool
pass netcode's check and run one pool; `cargo test -p euc_telemetry --test net_host` and
`cargo test -p euc_client --test net_hosts`.

**Built.** The first option, which the review preferred. `DedicatedServerDesc` and
`NetClientDesc` gain `jobs: Option<Arc<JobSystem>>`. With `Some`, `DedicatedServerHost::new`
(still forcing `AppMode::Server`) and `NetClientLoop::connect` build the app with `App::with_jobs`,
so KERN-41 refuses a pool whose mode or worker count is not the desc's. With `None` they build it
with `App::new` as before. Every existing desc, in tests and in the `web_net` and
`web_net_server` fixtures, passes `None`. The WP's paths predate the move to `euc_server`
(`DedicatedServerHost` is now in `euc_server/src/lib.rs`; `euc_telemetry/tests/net_host.rs` is
TELE-23's driver test and builds no host). The hosts' test is `euc_client/tests/net_hosts.rs`. Its `server_on` and `client_on` take an
optional pool and install the world's physics with `with_jobs` on it. Test:
`deterministic_hosts_run_on_the_pool_their_worlds_share`. A Deterministic server and client,
each given a pool, connect, and each app's pool is the same `Arc` as its world's `SimJobs`. With
`jobs: None` the test fails, because the host makes a second pool.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md); PHYS-44; PHYS-47; KERN-41.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep3-ruling.md` row 2: MARK; built in #1055 (`153f281da`), reviewed in `reviews/p4m-pr1055-review.md` (APPROVE WITH CONDITIONS; its conditions met: C1 by `ci-logs/p4m/b21-0f9ab37a-stamp.md`, with the squash tree `20dfc1e7` equal to the restamped head's, and C2 by KERN-49, filed in #1056 (`c4ddb964d`)); its tests `euc_client --test net_hosts` (5) and `euc_telemetry --test net_host` (4) pass in the base; on the green base ci at main `c4ddb964d`, segmented (`ci-logs/dm/main-c4ddb964-full-ci.log`: one HEAD and tree, `7f7ecaa0`, with clean porcelain at each segment's ends, resumed three times at that stamp, after a time limit in "foliage forest_dense gate", a container ENOSPC in "web storage" and a missing `wasm-bindgen-cli` in "browser smoke", each of which then ran whole and passed; every step from lockfile through cargo deny passed, "ci ok", `CI EXIT: 0`; the test step with the Khronos validation layer 1.4.304 on; Miri skipped as not installed, which `xtask miri` allows when the change since `origin/main` touches none of its paths; step logs in `ci-logs/dm/main-c4ddb964-steps/`). Every dependency is `done`.

## Module rules for implementers

1. All engine parallelism goes through `JobSystem`; no other crate spawns threads (README §8.2 lists
   the exceptions).
2. A wait never parks while runnable jobs of equal or higher priority exist.
3. `scope` returns only after every job spawned inside it completes.
4. Simulation never reads wall-clock time; it uses `TickClock`.
5. Ticks are `u64` and monotonic; ticks and frames are never conflated.
6. Deterministic mode output does not depend on worker count.

### KERN-45 A browser client joins a server through the WebTransport gateway

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | TRAN-34, TRAN-35, TRAN-41, KERN-39, VER-31 | done |

**Goal.** Filed by `reviews/ver34-scope-ruling.md`. TRAN-34 gave the transport a WebTransport socket
(`WebTransportIo`, `Endpoint::web_transport`) and TRAN-35 the gateway, but no client opens one:
`NetClientLoop` (KERN-35) takes an endpoint that only native code makes, no page names a gateway, and
`NetInstant::now()` reads `std::time::SystemTime`, which panics on `wasm32-unknown-unknown`, so a
`NetClock::Wall` loop in a browser fails at its first poll. This WP lets a game's browser client
connect to a dedicated server through the gateway, and proves it in headless Chromium.

**Read first.** `euc_client/src/net.rs` and `web.rs`; `euc_transport/src/web.rs`, `time.rs`,
`plugin.rs`, `config.rs` (`web_transport_config`); `euc_server/src/lib.rs` and TRAN-41's
`bind_server_endpoint`; `euc_webtransport_gw/src/main.rs`; `xtask/src/cdp.rs` and the `web --smoke`
driver (VER-31); `docs/games.md` "Browser builds"; `reviews/kern33-threads-ruling.md` (page-thread
rule); `reviews/ver34-scope-ruling.md` F2 and F5.

**Change.**
- `euc_transport`: `NetInstant::now()` on wasm32 reads `web_time::SystemTime` (`web-time` is already
  a workspace dependency); native is unchanged.
- `euc_client`, `net` feature, wasm32 only (new `src/net_web.rs`):
  - `WebGateway { url: String, certificate_hashes: Vec<[u8; 32]> }` and `WebGateway::from_page()`,
    which reads `<meta name="euc-gateway" content="https://...">` and
    `<meta name="euc-gateway-cert-hashes" content="<hex>,<hex>">`. Only `https` URLs are accepted.
    The hashes are honoured only in a build with `debug_assertions`; a release build ignores them and
    logs one warning, since a release page relies on the web PKI (#1013 review N1).
  - `WebNetConnect::open(gateway: &WebGateway, desc: EndpointDesc, deadline_ms: u32)` and
    `WebNetConnect::poll(&mut self) -> WebConnect`, where `WebConnect` is `Opening`, `Ready(Endpoint)` or
    `Failed(String)`. It opens `WebTransportIo`, is polled once a frame and never blocks, and builds the
    endpoint with `Endpoint::web_transport` once the session is `Open`. A failure names the gateway URL
    and the session's close reason, never a token. Its docs say it is page-thread only.
  - `NetClientLoop` is unchanged: the game builds its `NetClientDesc` from the `Ready` endpoint, with
    `NetClock::Wall`. The connect token comes from the game (online services, or for development the
    page); no engine API reads a token from a URL.
- `xtask`:
  - `xtask web --gateway URL --gateway-cert-hash HEX` (the hash repeatable) writes the two metas;
    `--release` refuses `--gateway-cert-hash`.
  - The fixture `xtask/fixtures/web_net` (a workspace member, like `web_2d`): a lean client
    (`--no-default-features --features net`, no `world`, no GPU context) that reads its gateway from the
    page and its connect token from the URL fragment (`#token=<hex>`, which the static server never
    receives), connects, and logs `euc: net open max_datagram=<n>`, `euc: net connected`, and
    `euc: net synced rtt_ms=<n>` once clock sync is done. It holds the connection for 10 s, quits and
    logs `euc: net closed`. Beside it, a native fixture server: a `DedicatedServerHost` with an empty
    world, bound through `bind_server_endpoint` on 127.0.0.1 with `net.trusted_gateways=127.0.0.13`, with
    a key drawn from the OS for each run.
  - `xtask web-net [--out <dir>]`:
    - It builds the fixture for wasm32 in release and starts the server.
    - It starts the gateway with `--dev-cert localhost --dev-cert 127.0.0.1 --relay-source 127.0.0.13
      --server <addr> --origin <page origin>`, and reads the SHA-256 the gateway prints.
    - It mints one connect token. Only the token reaches the page, never the key, and the token never
      goes on a command line or into the served files.
    - It serves the page on loopback and plays it in headless Chromium through `cdp.rs`.
    - Chromium gets no certificate-bypass or QUIC-forcing flag (`--ignore-certificate-errors*`,
      `--origin-to-force-quic-on`, `--webtransport-developer-mode`): the page pins by hash, as a
      developer's page does.
    - Every child is killed on exit, on failure and on SIGINT.
    - It passes when all of these hold:
      - the page logs `connected` and `synced` within 30 s and then `closed`;
      - the server saw exactly one connection, whose `peer_addr` is the page's loopback address and
        whose `remote_addr` is on 127.0.0.13;
      - the server's `relay_malformed`, `relay_peer_changed` and `relay_untrusted` are 0;
      - the gateway dropped no datagram (it prints its counters when it shuts down; add that print if it
        is missing);
      - there is no console error.
    - Its last line gives `max_datagram` beside the server's `net.mtu_floor`. If `max_datagram` is
      lower, the PR files a transport WP: the server must size packets to a relayed browser below its
      floor, or the gateway must refuse such a session (F5). VER-34 then depends on that WP.
    - A missing Chromium, wasm32 target, clang or `wasm-bindgen-cli` fails it unless
      `--allow-missing chromium`.
  - The ci step, under the measured rule in `reviews/ver34-scope-ruling.md` (b): "browser net smoke".
    It goes in `ci/pre-merge.ron` if the warm cost is 90 s or less, and in `ci/nightly.ron` otherwise.
    Both files are protected: qa-lead signs.
- Docs: `docs/games.md` "Browser builds" (the metas, the connector, hashes only for development, and
  what happens when a page is hidden: the loop is stepped from the page's frame, so a page hidden for
  longer than the connection timeout disconnects with `Timeout`); `web-play.md` "Checking it"; the
  runtime-kernel and transport specs' Implementation status; `progress.md`.

**Tests.**
- `euc_transport` (wasm, in node): `NetInstant::now()` returns a time after 2020-01-01, and a second
  read is not earlier than the first.
- `euc_client` (wasm, in node, on a stand-in WebTransport like TRAN-34's), added to
  `wasm_test::REQUIRED`:
  - the gateway parser takes an https URL and lowercase or uppercase hex, and refuses http, bad hex and a
    hash of the wrong length (tested through the parse function, with the debug switch as an argument);
  - `WebNetConnect` is `Ready` once the stand-in opens, `Failed` naming the URL when it closes first,
    and `Failed` at the deadline;
  - no failure text holds the token's bytes.
- `xtask`: the page writer (the metas, and the release refusal); the launch has no bypass flag; the key
  and the token appear in no served file, command line or log.
- `cargo run -p xtask -- web-net` passes twice in the container (logs in `ci-logs/p4w/kern45/`).

**Done when.** The tests pass, `xtask web-net` passes, the ci step is signed, and
`cargo run -p xtask -- ci` passes.

**Review.** Networking code (the transport's clock edge and the connector) gets a person's review;
delegated review is enough. qa-lead signs the `engine/ci` change.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md);
[transport.md](../../modules/networking/transport.md); [web-play.md](../../web-play.md) ("Online").

**Built.** As the runtime-kernel and transport specs' Implementation status say. Where it differs
from the text above, or adds to it:
- **`WebNetConnect::open(gateway, server, desc, deadline_ms)`** takes the server address too: the
  one the connect token names first. `WebTransportIo::open` needs it, since every datagram it hands
  back is from that address. `Ready` holds a `Box<Endpoint>` (clippy's large-variant lint).
- **`--release`.** `xtask web` always builds in release, which has no debug assertions, so a page
  whose hashes the client must honour is built with `CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true`:
  `--gateway-cert-hash` turns it on, and `xtask web-net` asks for it (`Args::debug_assertions`) since
  it writes the metas after the build. The release that refuses hashes is the web release,
  `--package`.
- **The token's path.** `web_net_server` mints the token with a 30 s life (`net.token_expiry_s`) and
  prints it on its stdout, which `xtask web-net` reads last, just before the page opens, and never
  logs (`redact`); the page gets it in the URL fragment through CDP's `Page.navigate`. After the run
  the output folder (site and logs) is searched for it. The key never leaves the server. The server
  stops a second after its connection closes, or when `xtask` closes its stdin, and prints its
  counters.
- **A transport fix the smoke found.** The first passing runs had the gateway drop 9 datagrams of
  1,428 to 1,452 bytes: the server's path MTU probes, larger than the browser session's 1,211-byte
  `maxDatagramSize`. A relayed connection is now held at `net.mtu_floor` (transport spec). F5's
  condition does not hold: `max_datagram` 1,211 is above the default floor, 1,200, so no transport
  WP is filed. A game that raises `net.mtu_floor` past 1,211 would send a browser packets it cannot
  take; that is worth a check when the gateway reads saved settings (TRAN-42).
- **Closing.** The page keeps its session open 1 s after `quit`, so the server's goodbyes reach it
  rather than a closed session the gateway would count as drops.
- **`xtask wasm-test`** also runs euc_client's library tests on wasm32, lean (`--no-default-features
  --features net`, `LEAN_CRATES`); euc_client's dev-dependencies other than `euc_asset_db` are now
  native-only, and `wasm-bindgen-test` is its wasm32 one.
- **`xtask check-server`** resolves the browser client with `net` too (`WEB_LEAN`).
- **ci.** `ci/pre-merge.ron` gains "browser net smoke" (`xtask web-net`, about 15 s warm, so
  pre-merge by the ruling's (b)) and "clippy browser net client wasm32" (`clippy -p web_net` for
  wasm32, which lints euc_client with `net`); qa-lead signed both in `reviews/tran41-pr1041-review.md` (delegated), "browser net smoke" on its C2, `timeout_min: Some(15)`, which is met.

Checked (`ci-logs/p4w/kern45/` and `ci-logs/p4w/pr1041-gate-804ab620c.log`): `xtask web-net` passed twice (`run1.log`, `run2.log`: connected and
synced in 302 and 284 ms, rtt 28 ms, 15 and 14 s); the targeted gate: fmt, clippy
with `-D warnings` on the changed crates natively and for wasm32, euc_transport's tests with and
without `tools`, euc_webtransport_gw's, euc_server's, euc_client's `net_hosts`, xtask's, `xtask
wasm-test` (33 tests), check-deps, check-server, check-settings, check-plan, check-lockfile and
check-feature-tests.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-a-ruling.md` row 3: MARK; built in #1041 (`957b5c311`) and #1043 (`b3c2794b9`), reviewed in `reviews/tran41-pr1041-review.md` (its conditions met); its two pre-merge steps signed there (qa-lead, delegated); `xtask web-net` in `ci-logs/p4w/kern45/` and the PR's gate; the base's "browser net smoke" passed and printed `max_datagram=1024`, below the 1,200 floor, the case TRAN-42 holds; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### KERN-46 A sample game whose UI goes through `update_ui`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | UI-22, UI-23 | done |

**Goal.** No engine sample used `Client::update_ui`, so a game moving its HTML panels into the
engine's UI had nothing to copy. Asked for by a game whose 13 px monospace panels stay in HTML for
now. One small sample game draws a monospace panel and the touch controls through `update_ui`, as
a 2D game builds the client, and is tested headless.

**Read first.** `euc_client/src/starter.rs` (`EmptyCanvas`, the starter scenes' shot path);
`client.rs` (`update_ui`, `render_2d`, `capture`); `tests/client_2d.rs`; UI-22 and UI-23.

**Change.** `euc_client`: the `mono-font` feature (`euc_ui/mono-font`), `src/panel_sample.rs`,
`tests/panel_sample.rs`; `ci/pre-merge.ron` (the lean client with `mono-font`, clippy and test).

**API.**

```rust
#[cfg(feature = "mono-font")]
pub struct PanelSample;   // a Game
impl PanelSample {
    pub fn input() -> InputDesc;
    pub fn new(client: &mut Client) -> Result<Self, String>;
    pub fn with_shot(self, path: Option<PathBuf>) -> Self;
    pub fn ui(&self) -> &UiTree;
    pub fn panel(&self) -> UiNodeId;
    pub fn touch(&self) -> &TouchUi;
}
pub const PANEL_SAMPLE_STYLE: &str;
```

**Tests.** `tests/panel_sample.rs`: `the_sample_draws_a_monospace_panel_through_update_ui`,
`an_upright_window_shows_the_turn_prompt`.

**Settings.** None.

**Done when.** `cargo test -p euc_client --no-default-features --features mono-font --test
panel_sample`, clippy of the lean client with `mono-font` natively and for wasm32,
`check-feature-tests`.

**Review.** The default client is unchanged; only a build with `mono-font` carries the font.

**Built.** `PanelSample` is `EmptyCanvas` with a UI tree the game owns: the bundled
monospace font added first-hand (`add_mono_font`), a panel at the top left with the theme's
`.mono` class at 13 px (`PANEL_SAMPLE_STYLE`) and three rows bound to signals (frame, time, window
size, labels padded so the values line up), and a `TouchUi` over a `thumb_layout` of one stick and
three buttons (the first aims) set on the client's input. Each frame it sets the signals, keeps the
tree's viewport and the touch layout at `Client::size()`, passes `Input::touch_view()` to the
touch UI and calls `update_ui`, then `render_2d`. Its shot path waits for the panel's glyphs before
drawing, so the shot shows the text whole. The test opens a headless 2D client at 640 by 360,
draws a shot, and checks the rows' font is JetBrains Mono at 13 px, the rows' advances are equal,
the panel's dark box is drawn over the floor with text in it, and no prompt shows; at 360 by 640 no
prompt shows until touch is in use, and then the prompt covers the window (UI-25). It ran on this container's software Vulkan
driver.

Still open:
- The sample is not wired to a binary or `xtask starter-check`; a starter template that uses it
  lives in its own repository.
- The row labels are data strings, not string-table keys, as a sample's debug panel; a game's
  panel uses `TextSource::key`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-a-ruling.md` row 13: MARK (the HOLD released: UI-22 and UI-23 marked in this change, and its addendum A2); built in #1045 (`e7c870d2f`), reviewed in that ruling (no PR review file) (its Review item met); its two pre-merge steps signed in that ruling (qa-lead, delegated); its wasm32 clippy with `mono-font` in `ci-logs/dm/sweep2-d-round3-15e8fcc03.log` (L300 to L462); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### KERN-47 The UI scale in the panel sample

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | KERN-46 | done |

**Goal.** `PanelSample` built its tree at `scale: 1.0`, so on a 3x phone its labels and touch
controls were a third of their size, and a game copying it did the same. The client gives the
UI scale, and the sample keeps the tree and its touch layout at it.

**Read first.** KERN-46; `euc_client/src/client.rs` (`scale_factor`); `euc_settings`
(`PlayerSettings::ui_scale`).

**Change.** `euc_client` (`Client::ui_scale`, `src/panel_sample.rs`).

**API.**

```rust
impl Client { pub fn ui_scale(&self) -> f32; } // scale_factor() times ui.scale
```

**Tests.** The panel sample's tests (run headless at scale 1).

**Settings.** None new (`ui.scale` is read).

**Done when.** `cargo test -p euc_client --no-default-features --features mono-font --test
panel_sample`, clippy of the lean client natively and for wasm32.

**Review.** A desktop window at scale 1 looks as before.

**Built.** `Client::ui_scale` is the window's scale factor times `ui.scale` (1 when not
finite or not above 0). `PanelSample` makes its tree at it and, whenever the window size or the
scale changes, calls `set_viewport(width, height, scale)` and sets a `thumb_layout` with
`ThumbLayout::scale` at it.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-d-ruling.md` row 6: MARK WITH CARRY (VER-23: a phone at a device pixel ratio near 3, and two displays of different scale); built in #1052 (`15e8fcc03`); no PR review on record: retro read in that ruling; the lean client's wasm32 clippy with `mono-font` in `ci-logs/dm/sweep2-d-round3-15e8fcc03.log`; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### KERN-48 Touch controls painted into the 2D canvas, with no UI

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | INPUT-20, UI-23 | done |

**Goal.** Drawing the touch controls through `TouchUi` and `update_ui` links the whole UI (layout,
shaping, text): a game's browser build grew from 5.9 MB to 7.8 MB for a few circles and labels. A
2D game paints the controls and the turn prompt straight into its canvas frame instead.

**Read first.** UI-23; `euc_renderer`'s canvas (`CanvasFrame`, `CanvasLayout`, `BitmapFont::debug`).

**Change.** `euc_client` (`src/touch_canvas.rs`). `euc_client` already depends on `euc_input` and
`euc_renderer`; no layer edge is added.

**API.**

```rust
pub struct TouchCanvasLook { pub label: String, pub aims: bool } // new(), aiming()
pub struct TouchCanvasStyle { pub ring: [f32; 4], pub rest: [f32; 4], pub held: [f32; 4],
    pub label: [f32; 4], pub prompt: [f32; 4], pub ring_px: f32, pub font_px: f32 }
pub struct TouchCanvas { pub buttons: Vec<TouchCanvasLook>, pub style: TouchCanvasStyle,
    pub landscape: bool, pub force_prompt: bool, pub prompt_text: String, /* textures */ }
impl TouchCanvas {
    pub fn new(canvas: &Canvas2d, buttons: Vec<TouchCanvasLook>) -> Result<Self, String>;
    pub fn set_buttons(&mut self, buttons: Vec<TouchCanvasLook>);
    pub fn prompt_shown(&self, view: &TouchView, width: u32, height: u32) -> bool;
    pub fn paint(&mut self, frame: &mut CanvasFrame, view: &TouchView, window: (u32, u32),
        scale: f32) -> Result<(), String>;
}
pub const TOUCH_CANVAS_TURN_TEXT: &str;
```

**Tests.** In `touch_canvas.rs`: `the_controls_land_under_the_fingers_and_only_while_shown`,
`a_hidden_button_is_not_drawn_and_labels_change_in_place`,
`the_prompt_asks_only_while_touch_is_in_use`, `circles_are_made_once_a_size`,
`the_painter_needs_no_ui`.

**Settings.** None.

**Done when.** `cargo test -p euc_client --no-default-features --lib touch_canvas`, clippy of the
lean client natively and for wasm32, `check-deps`.

**Review.** Nothing in the module names `euc_ui` or `euc_ui_core`; the look matches the default
theme's.

**Built.** `TouchCanvas` maps the view's window pixels to canvas pixels through the
frame's `CanvasLayout` and pushes quads on the frame's HUD (starting it if the game has not):
anti-aliased ring and disc textures it adds to the canvas once a size (at most 32 kept), labels
in the built-in 8×8 font at the whole-number scale nearest `font_px` times the scale, an aiming
button's reach ring, aim line and dot while held, and, while the prompt shows, a covering
background, a phone outline, a turn arc and the words. It skips hidden buttons and asks to turn as
UI-25 does. Its colours default to the theme's.

Still open:
- The wasm size was not measured here; `the_painter_needs_no_ui` only checks the module calls no
  UI code. A game measures its own build with and without `update_ui`. VER-60 builds its touch page both ways and records both sizes (sweep2-d-ruling row 7).
- Labels are ASCII in the 8×8 font; a game that wants its own font draws labels itself.
- Person check (carried to VER-23; sweep2-d-ruling row 7): the look beside `TouchUi`, and the controls under real fingers on a phone.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-d-ruling.md` row 7: MARK WITH CARRY (VER-23: the look beside `TouchUi` on a real phone); built in #1052 (`15e8fcc03`); no PR review on record: retro read in that ruling; `cargo test -p euc_client --no-default-features --lib touch_canvas` in `ci-logs/dm/sweep2-d-round3-15e8fcc03.log`; the wasm size it saves is measured by VER-60 (the touch page's release wasm before wasm-opt: 12,423,501 B with `TouchUi` through `update_ui`, 9,746,087 B with `TouchCanvas` alone at `a923ef84a`, 2,677,414 B or 21.6% less; gzipped 3,560,241 B and 2,722,983 B; the packaged figures after wasm-opt are VER-67's); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### KERN-49 A host given a pool puts it in the world, or refuses a world on another pool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | KERN-43, NETC-56 | todo |

**Goal.** Filed by the #1055 review of NETC-56 and KERN-43 (`reviews/p4m-pr1055-review.md`, C2).
After KERN-43 a game wires one pool through two places: the host desc's `jobs` and
`PhysicsPlugin::with_jobs` on its world. If it gives the desc pool A and the world pool B in the
same mode, netcode's PHYS-47 check passes and the host runs two pools, the oversubscription
PHYS-44 removed, with nothing to say so.

**Scope.**
- (a) When `DedicatedServerDesc` or `NetClientDesc` has `jobs: Some(pool)`, the host inserts
  `SimJobs(pool)` into a world that has none, and refuses a world whose `SimJobs` is a different
  `Arc`. The refusal names the desc's `jobs` and `PhysicsPlugin::with_jobs`. One field is then
  enough to wire the pool, and two pools that disagree can no longer pass.
- (b) Netcode's PHYS-47 refusal (`check_physics_jobs` in `euc_netcode/src/plugin.rs`) also tells a
  host user to pass the same pool as the desc's `jobs`.
- Consider a pointer-returning test accessor beside `NetcodeClient::physics_pool_modes`, so a test
  can check pool identity, not only mode (review N3).

**Tests.** In `euc_client/tests/net_hosts.rs`:
- a host given pool A whose world holds pool B (same mode) is refused, with the message naming
  both fixes;
- a host given A whose world has no `SimJobs` runs on A.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md); KERN-43; NETC-56; PHYS-47.

### KERN-50 A job injected from outside the pool is not starved within its priority

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | KERN-11b | todo |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §7 (KERN-11b, condition 3), at done sweep 8
(`reviews/done-sweep/sweep8-ruling.md`). In KERN-11b's sweep, at one priority a worker takes from
its own deque, then steals, then reads the injector. Workers that keep spawning their own `Normal`
work can hold off a `Normal` job submitted from the main thread for a long time.

**Scope.** Within a priority, a worker reads the injector first every N takes (for example 61, as
other work-stealing schedulers do), N a constant. The ordered modes (`Deterministic`, `Shuffle`)
are unchanged. KERN-11e may take this in instead; then this WP is closed into it.

**Tests.** A `Normal` job injected from outside runs within a bounded number of takes (N times the
worker count) while every worker keeps spawning `Normal` work; `critical_job_runs_before_queued_normal_work`
still holds; the loom models pass.

**Done when.** The tests above; `cargo test -p euc_kernel` 20 times in a row;
`cargo run -p xtask -- loom`; `cargo run -p xtask -- miri`; `cargo run -p xtask -- ci`.

**Review.** Human review required (scheduling policy), as KERN-11b.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (job system); KERN-11b.

### KERN-51 Filming a scripted run

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | KERN-20 | review |

**Goal.** Filed from engine feedback by a game built on the engine. Checking an animation without a GPU meant drawing every frame of a run, or a flag of the
game's own that did not.

**Scope.** `--film DIR@FROM-TO/EVERY` and `--shot-warm N|all` in `ClientArgs`, `ClientDesc::shot_warm`
and `Client::draws_this_frame`. No video encoder: the pictures are numbered for any tool.

**Tests.** `a_film_plays_every_frame_and_draws_only_near_its_pictures`, `a_film_is_a_run_of_shots`.

**Done when.** `cargo test -p euc_client --lib args`; `cargo test -p euc_client --test frame_shots`, with and
without `--no-default-features`; `cargo run -p xtask -- ci`.

**Review.** `--shot` alone still draws every frame, so shots taken before are unchanged.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md); KERN-20.

**Built (review).** As scoped. Ruling: `reviews/engine-feedback-ruling.md`.

### KERN-52 Slow motion and hit stop for games

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NETC-13, AUD-13 | review |

**Goal.** Filed from game feedback (round 2, entry 22). A game sets how fast its world runs, with an
ease in and out, and stops it for a moment on a big hit, choosing whether the interface and any of
its sounds slow down too. Until now `TickClock::nudge_time_scale` allowed 5% for clock sync, and the
only full time scale was an agent tool.

**Read first.** `euc_kernel/src/lib.rs` (`TickClock`, `App::step_frames`, `ClockRequests`);
`euc_client/src/client.rs` (`begin_frame`, `update_ui`); `euc_audio/src/engine.rs` (`mix_for`,
`update_voices`).

**Change.** `euc_kernel` (`src/time_flow.rs`, `App`, `PhaseContext`), `euc_netcode` (the client
plugin holds the flow at real time), `euc_audio` (a bus's speed), `euc_client`
(`src/slow_motion.rs`, `Client`), `docs/guide/time.md`.

**API.**

```rust
pub struct SlowMotion { pub speed: f64, pub ease_in_s: f64, pub hold_s: f64, pub ease_out_s: f64 }
pub struct TimeFlow { /* private */ }
impl TimeFlow {
    pub fn set_speed(&mut self, speed: f64, ease_s: f64);
    pub fn slow_motion(&mut self, slow: SlowMotion);
    pub fn freeze(&mut self, secs: f64);
    pub fn reset(&mut self);
    pub fn advance(&mut self, real_dt: f64) -> f64;
    pub fn speed(&self) -> f64;
    pub fn frozen(&self) -> bool;
    pub fn hold_real_time(&mut self);
    pub fn held(&self) -> bool;
}
impl App { pub fn time_flow(&self) -> &TimeFlow; pub fn time_flow_mut(&mut self) -> &mut TimeFlow; }
impl PhaseContext<'_> { pub fn request_time(&mut self, request: TimeRequest); }
impl AudioEngine { pub fn set_bus_speed(&mut self, bus: BusId, speed: f32) -> Result<(), AudioError>; }
pub struct SlowsWithGame { pub ui: bool, pub sound_buses: Vec<String> }
impl Client { pub fn game_dt(&self) -> f32; pub fn ui_dt(&self) -> f32; }
```

**Tests.** The game time a ramp, a hold and a freeze give is the same at 30, 60 and 240 frames a
second; a freeze runs no ticks and drops none; the speed a new call eases from is the current one;
a networked client's flow stays at 1; a bus at half speed plays its voices at half the rate and
leaves other buses alone, a virtual voice included.

**Settings.** None: how a game slows is its design, not a player's row.

**Done when.** `cargo test -p euc_kernel -p euc_audio -p euc_client -p euc_netcode`; `xtask ci`.

**Review.** With nothing asked, tick counts, alpha and `Client::time` are bit-for-bit what they were.

**Built (review).** As specified. `TimeFlow` also has `apply` (a `TimeRequest`) and `altered`; speeds
are bounded to 0 to 4 and a freeze to 1 s. `App::step_frames` advances the clock by the flow and
leaves `FrameTime::dt` real. The client's flow is its own (`Client::time_flow`), since a windowed game
steps its own clock with `game_dt()`; its sounds follow slow motion and not a freeze, so the hit that
froze the game is heard whole.

Still open:

- A server that slows its whole match for everyone: clients would follow its ticks, and clock sync
  would have to be told. No game has asked.

### KERN-53 The 3D guide and its example game

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | KERN-16, GAME-29, CHAR-18, NAV-02, INPUT-24 | review |

**Goal.** Filed from game feedback (round 2, entry 15): the guide pages and `docs/what-to-use.md`
explained 2D and isometric games only. A 3D game's camera, characters, animation, lighting and
navigation each existed with no page, and nothing in the repository joined them in a client.

**Read first.** `docs/guide/README.md` ("Keeping this guide right"); `euc_client/src/starter.rs`
(`EmptyScene`); `euc_gameplay/src/frame_plugin.rs` and `present.rs`; `euc_physics/src/tick_interp.rs`;
`euc_animation/src/fixture.rs`; `euc_nav/src/path.rs`; `euc_nav_build/src/physics.rs`.

**Change.** `euc_client/examples/third_person.rs` (new) and its dev-dependencies (`euc_gameplay`,
`euc_nav`, `euc_nav_build`); `docs/guide/start-3d.md`, `camera-3d.md`, `characters-3d.md`,
`lighting-3d.md`, `navigation-3d.md` (new); the guide's index and links; `docs/what-to-use.md`;
`.claude/skills/make-a-game/SKILL.md`. No engine API is added.

**Tests.** In the example, run by `cargo test`: `the_player_walks_where_the_view_looks_and_the_legs_move`,
`the_enemy_goes_round_the_wall_and_catches_a_player_who_stands_still`,
`the_same_input_gives_the_same_yard`, and, on a GPU device,
`a_key_walks_the_player_and_the_mouse_turns_the_camera`.

**Settings.** None.

**Done when.** `cargo test -p euc_client --example third_person`; its `--shot` shows the player, the
enemy and the yard; `xtask ci`.

**Review.** The pages say only what `main` has. The example holds no game's names, content or assets:
its bodies are boxes on the engine's test skeleton.

**Built.** As above. The simulation half of the example (`Yard`) links no client type, so its tests
need no GPU. The level's blocks are one list that collision, the picture and the navmesh are all made
from. What the pages found missing is in their "Not built yet" lists.

### KERN-54 Posing a spawned scene's own parts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | KERN-30, ANIM-34 | review |

**Goal.** Filed from engine feedback by a game built on the engine. A scene spawned by `Client::spawn_scene` could
not play the animations made on its own nodes, and a node's place in it was private.

**Scope.** `SceneInstance::clips`, `pose`, `set_node`, `reset_pose`, `node_local` and `node_place`,
over the file's hierarchy kept in `scene_rig.rs`.

**Tests.** `a_spawned_scene_poses_its_own_parts`.

**Done when.** `cargo test -p euc_client --test scene_spawn`; `cargo run -p xtask -- ci`.

**Review.** A scene nothing poses is placed bit for bit as before.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md); KERN-30, ANIM-34.

**Built (review).** As scoped. The game keeps the clip's time; blending and events stay with
`AnimGraph`.

### KERN-55 The largest reservation fills quickly under Miri

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | KERN-11b, KERN-34 | review |

**Goal.** Filed from BUILD-51's full check. `reserve_clamps_an_impossible_request` reserves the most a
pool grants, and since KERN-11b that fills an arena of 131,072 job slots. Under Miri the test took about
20 minutes of a 37-minute step. Containers without Miri skip the step, so most runs did not show it.

**Scope.** `MAX_RESERVED_QUEUE_BYTES` is 64 KiB under Miri (512 jobs, two arena chunks) and stays 16 MiB
everywhere else.

**Tests.** The existing `reserve_clamps_an_impossible_request`, under Miri and natively.

**Done when.** `cargo run -p xtask -- miri`; `cargo test -p euc_kernel`;
`cargo run -p xtask -- ci --affected --test-jobs 4`.

**Built (review).** As scoped. The whole Miri step took about 14 minutes, against about 37 before, and
passes; the three `reserve` tests together take 9 s under Miri. Native `euc_kernel` tests pass, the 114
library tests in 0.6 s. Ruling: `reviews/validation-layer-ruling.md`, item 5.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md) (job system).

### KERN-56 Mix the interface's see-through colours as paint programs do

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | RHI-49 | review |

**Goal.** From a game's feedback list, entry 13. A panel at half opacity came out lighter than in the design, because the engine mixes in linear light.

**Built (review).** `ClientDesc::ui_blend`: `UiBlend::Linear`, as before, or `UiBlend::Srgb`, which mixes the
interface as paint programs and browsers do. The 3D world is still lit and mixed in linear light. A
client with a pixel canvas keeps `Linear` and logs that it does.

**Tests.** `see_through_ui_mixes_the_way_the_game_asks` in `euc_client`: black at 80% over white is 124 in one and 51 in the other.

**Decided (the Decision Maker, 2026-12-25, not Ollie).** See `reviews/engine-feedback-5-ruling.md`.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md).

### KERN-57 Write what a game sounds like to a file

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | AUD-08 | review |

**Goal.** From a game's feedback list, entry 19. `--shot` shows an agent a frame, and nothing let one check the sound.

**Built (review).** `--hear FILE.wav@SECONDS`, up to 300, plays the game that long offscreen at 1/60 s a
frame and writes the mix, then ends. It goes with `--replay` and `--shot`. `ClientDesc::hear` sets the same
from code. `Client::take_hear_error()` says why a file was not written.

**Tests.** `euc_client`'s `frame_shots` and the argument tests.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md).

### KERN-58 Start on another adapter when the first fails

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | RHI-50, KERN-34 | review |

**Goal.** From a game's feedback list, entry 20. On a computer where the best adapter fails while its shaders are built, the client stopped with "Parent device is lost", though another adapter worked.

**Built (review).**
- `--backend auto|vulkan|dx12|metal|gl`, over the player's `rhi.api`; `ClientDesc::backend` from code.
- An adapter that gives no device, or whose device is lost or fails while the swapchain, the renderer or
  its features are made, is reported by name and the next is tried. When none is left the error names each and
  what it said.
- A device lost in its first 120 drawn frames counts against its adapter: the others go first, and an adapter
  that failed twice is not asked again. One lost later is made again on the same adapter, as before.
- An API asked for that is missing or cannot start is reported, and the game starts on another.
- An adapter that draws 120 frames has its earlier failures forgotten, and a device lost before it presents
  leaves the pipeline cache file as it was.
- **Limit.** A device lost while the game itself is being made still ends the run: a game is made once.
- Desktop windows only. A page keeps the browser's choice, and `Client::headless` takes the best adapter.

**Tests.** `adapters.rs`'s and `args.rs`'s unit tests. By hand on Linux with Mesa: see the pull request.

**Before `done`.** A Windows computer, and Wine, where the failure was seen: start with a Direct3D 12 adapter
that cannot build the shaders and a Vulkan one that can.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md).

### KERN-59 The window answers while a client opens

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | KERN-58, RHI-52, PKG-19 | review |

**Goal.** Entry 24. The window froze for several seconds at the first start, and the system offered to close the game.

**Built (review).**
- `euc_client::run` opens a native client step by step from its event loop. The package's warm-up walk and the
  renderer's pipelines compile on other threads, and the window answers a close or a resize meanwhile.
- A start that takes longer than 0.3 s shows a plain loading bar (`ClientDesc::loading_bar`, on by default), and
  `ClientDesc::loading` is told how far it is, with the stage and the count.
- `Client::open`, `Client::headless` and a device made again after a loss compile on several threads too, and return
  when done.

**Measured** (`third_person`, first run, 4 cores, Mesa's software Vulkan): the window was blocked for 6.8 s while
starting; now start-up pipelines take 2.6 s, with the window answering mostly within 45 ms and 0.36 s at worst.

**Limits.** Making the device, the first launch's quality pick and the game's own `make` still ran on the window's
thread; KERN-61 is the rest. A page is unchanged: it settles over its first frames.

**Tests.** `a_client_compiles_its_pipelines_on_other_threads`, and `loading.rs`'s unit tests. The window by hand under a
virtual display: closed while opening, and the bar seen.

**Before `done`.** A first start on a Windows computer.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md).

### KERN-60 A game can read which adapters failed

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | KERN-58, PLAT-49 | review |

**Goal.** From a game's feedback list, entry 26: a player whose game moved to a slower adapter was told nothing by it.

**Built (review).** `Client::failed_adapters()` lists each adapter that could not run the game, with its API and what
it said (`FailedAdapter`). The log ends that story with "using" and the adapter in use, at the start and after a
device lost later. The adapter in use is never in the list, one that draws 120 frames leaves it, and a page's list is always empty.

**Decided (the Decision Maker, 2026-12-26, not Ollie).** `reviews/engine-feedback-7-ruling.md`.

**Tests.** `adapters.rs`'s unit tests.

**Before `done`.** KERN-58's run on Windows or Wine, reading the list as well.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md).

### KERN-61 A start that lets the window answer, and full screen from the first picture

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | KERN-59, KERN-60 | review |

**Goal.** What entry 24 still asked for, and entry 30. The window stopped answering while the device was made, while the
game's own `make` ran and at the first full picture; and a game that keeps full screen as a setting of its own showed
its loading pictures in a window first.

**Built (review).**
- A native client finds its adapter and makes its device on another thread.
- `euc_client::run_in_steps`: the game is made a step at a time. Each step returns `MakeStep::Done(game)` or
  `MakeStep::NotYet { fraction, line }`, the window answers between two steps, and the bar goes on with the game's own
  line over it in `ClientDesc::loading_font`. `run` is unchanged and still calls `make` once.
- The first pictures are drawn into images nobody sees while the bar stays, and the window shows the game once the GPU
  has finished one (`Device::unfinished_frames`).
- `ClientDesc::fullscreen`: `Some(true)` or `Some(false)` holds from the first loading picture; `None` leaves it to
  the player's `display` settings.

**Measured** (a 3D game, 4 cores, Mesa's software Vulkan). The first full picture held the window for 11.2 s and now
0.63 s; making the device 0.1 s; the end of the client's opening 0.27 s.

**Limits.** One step of `make` still holds the window for as long as it takes, so a game splits its long ones. The
engine carries no font, so without `loading_font` (or the `mono-font` feature) the bar has no line. A page is
unchanged.

**Tests.** `client_2d.rs`, and the unit tests of `opening.rs`, `loading.rs` and `making.rs`. By hand under a virtual
display.

**Decided (the Decision Maker, 2026-12-26, not Ollie).** `reviews/engine-feedback-8-ruling.md`.

**Before `done`.** With KERN-59's: a first start on a Windows computer, in a window and full screen.

**Spec.** [runtime-kernel.md](../../modules/core/runtime-kernel.md).
