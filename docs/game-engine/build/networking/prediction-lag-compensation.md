# Prediction and lag compensation build spec (`euc_netcode`)

| | |
|---|---|
| Module spec | [networking/prediction-lag-compensation.md](../../modules/networking/prediction-lag-compensation.md) |
| Crates | `euc_netcode` (clock sync, NETC-01); `euc_netcode_macros` not built |
| Level now | v1 started: clock sync (NETC-01, review) |
| Next level | v1: 16 players at 60 Hz (P3b), rollback mode (P4), v2 at 150 players (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

`euc_netcode` has clock sync (NETC-01, review): `ClockSync`, which steers the predicted lead by time
dilation and owns the predicted tick, and `ServerTimingReport` with its bit-packed codec. Nothing
else is built. *Input* already has `InputFrame` with sub-tick edges, the codec and redundancy;
physics will have snapshots and the rewind buffer (PHYS-07, PHYS-08). Settings: 21 keys, none live.

## Work packages

### NETC-01 Clock sync

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | KERN-10 | review |

**Goal.** `ClockSync`, the client's clock controller, steers the predicted lead by time dilation
from the server's `ServerTimingReport` at a fixed 60 Hz. It owns the predicted tick, which never
goes backwards and never repeats. It resyncs only past 250 ms of error. `ServerTimingReport` has
a bit-packed codec that refuses malformed input.

**Read first.** Module spec What to build item 1, "Clock sync and time dilation", the API sketch,
"Data formats and schemas", the Performance row "Clock sync convergence", invariant 6 and NC-D2;
`docs/game-engine/settings.md` (the open nudge question); `reviews/netc01-expansion-review.md`;
`TickClock` and `App::step_frames` in `euc_kernel/src/lib.rs`; `TransportStats`; `NetCodec`,
`BitWriter` and `BitReader` (`euc_math/src/bits.rs`); replication's padding rule in
`euc_replication/src/wire.rs`. Do not negotiate 128 Hz here.

**Change.** New crate `crates/networking/euc_netcode`:
- `[package.metadata.euc] side = "shared"`, `ships = true`; `unsafe_code = "forbid"` and the
  shared-crate clippy bans.
- Dependencies `euc_kernel`, `euc_transport`, `euc_reflect` and `thiserror`; dev-dependency
  `euc_math`.
- `src/lib.rs`, `src/report.rs`, `src/clock.rs`, `tests/clock_sync.rs`.
- Workspace member, a `[workspace.dependencies]` entry, and `layers.ron` `"euc_netcode": 3` with the
  review's comment.

No transport or replication change. The kernel change is the nudge default below (Decision Maker
override of Q1, 2026-11-06).

**API.**

```rust
pub const TIMING_REPORT_SCHEMA_NAME: &str = "euc.netcode.timing";
/// The schema's hash in the channel layout. Bump on any change to the report's encoding.
pub const TIMING_REPORT_SCHEMA_VERSION: u64 = 1;
/// Ticks on the wire stay below 2^53, so they convert to f64 exactly.
pub const MAX_WIRE_TICK: u64 = 1 << 53;
pub const RESYNC_ERROR_MS: f64 = 250.0;

#[derive(Clone, Copy, Debug, PartialEq)] // not Reflect: reflection has no u64
pub struct ServerTimingReport {
    pub server_tick: u64,
    pub last_input_tick_applied: u64,
    /// Arrival margin of the newest input frame that arrived since the previous report: its tick
    /// minus the server's fractional tick at the packet's receive time. Negative is late. None
    /// when no input arrived. ±64 ticks, 1/16 tick on the wire.
    pub input_buffer_occupancy_ticks: Option<f32>,
    /// The server's current jitter-buffer target for this client. 0 to 7.9375, 1/16 tick.
    pub input_buffer_target_ticks: f32,
    /// Cumulative per connection, wrapping; compare with wrapping_sub.
    pub inputs_late: u16,
    pub inputs_dropped: u16,
}
impl NetCodec for ServerTimingReport { /* hand-written */ }
impl ServerTimingReport {
    pub fn to_bytes(&self, out: &mut Vec<u8>);
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NetcodeError>;
}

pub fn max_lead_ticks(max_lead_ms: u32, tick_hz: u32) -> u64; // ⌊ms × hz / 1000⌋

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClockSyncConfig { pub tick_hz: u32, pub max_nudge: f64, pub max_lead_ms: u32 }
// Default: 60, DEFAULT_MAX_TIME_SCALE_NUDGE, 300 (netcode.tick_hz,
// kernel.max_time_scale_nudge, netcode.max_lead_ms; nothing reads settings yet)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PredictedStep { Step { tick: u64 }, Resync { tick: u64 }, Hold }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportOutcome { Applied, Ignored }

pub struct ClockSync { /* estimators, filter, timeline */ } // a Resource from NETC-03
impl ClockSync {
    pub fn new(config: ClockSyncConfig) -> Result<Self, NetcodeError>; // only 60 Hz
    pub fn on_server_report(&mut self, report: &ServerTimingReport, stats: &TransportStats)
        -> ReportOutcome;
    /// Once per client kernel tick.
    pub fn advance(&mut self) -> PredictedStep;
    /// Nudges the clock, then keeps the scale the clock took.
    pub fn apply(&mut self, clock: &mut TickClock) -> f64;
    pub fn is_synced(&self) -> bool;
    pub fn predicted_tick(&self) -> u64;
    pub fn server_tick_estimate(&self) -> f64;
    pub fn lead_ms(&self) -> f32;
    pub fn lead_target_ms(&self) -> f32;
    pub fn time_dilation(&self) -> f32; // finite, within 1 ± max_nudge
    pub fn resyncs(&self) -> u32;
    pub fn holds(&self) -> u32;
}

pub enum NetcodeError { /* spec's */ MalformedTimingReport(&'static str), UnsupportedTickRate(u32) }
```

**Steps.**
1. **Codec.** `encode` writes the fields in this order, then pads to a byte with zeros:
   - `server_tick`, as a varuint;
   - `server_tick − last_input_tick_applied`, as a varuint;
   - a presence bit, then the margin as a zig-zag varint of round(ticks × 16), clamped to ±64
     ticks, with non-finite written as 0;
   - the target, as a varuint of round(ticks × 16), clamped to 0 to 7.9375;
   - `inputs_late` and `inputs_dropped`, as varuints.

   `from_bytes` refuses:
   - a truncated report;
   - an overlong varint;
   - `server_tick ≥ MAX_WIRE_TICK`;
   - `last_input_tick_applied > server_tick`;
   - a margin over ±64 ticks;
   - a target over 127/16;
   - a count over `u16`;
   - more than 7 trailing bits, or any set padding bit.

   It allocates nothing and never panics.
2. **Estimators.**
   - `lead_target = srtt/2 + target·tick_ms`, clamped below `max_lead_ms`, with no rttvar term: the
     server's adaptive target carries the jitter margin (PR #328 review R1). The target is the
     reported one, clamped to 0.5 to 3 ticks.
   - The server tick estimate is re-anchored at each applied report to `server_tick + srtt/2` and
     advanced by `1 / scale` per `advance`.
   - Non-finite or negative stats read as 0.
   - Tick arithmetic is checked `u64`.
3. **Steering.**
   - Fresh margins pass a median of 3, then an EWMA with α = 0.25.
   - `error = target − filtered`, in ticks.
   - `scale = 1 + clamp(gain·error, ±max_nudge)`, with a gain of 0.02 per tick, tunable and
     documented. Inside ±0.25 ticks the scale is 1.0.
   - The scale is always finite.
   - The lead estimate replaces the margin only at connect, after 3 reports with no margin, or when
     the margin is clamped.
4. **Timeline.**
   - The first applied report gives `Resync { tick: server estimate + lead_target }`.
   - A hard resync fires when |error| > 250 ms on 3 consecutive applied reports, or when the lead
     would pass `max_lead_ticks`. Its target moves the predicted tick by d:
     - d > 0: `Resync`;
     - d < 0: `Hold` for |d| calls, at dilation 1.0.
   - After either, the filter resets, and no resync fires for one srtt plus 3 reports.
   - Every `Step` is the previous tick plus 1. A tick returned is never returned again, and never
     goes lower.
   - A report not newer than the newest seen is `Ignored`.

**Tests.** `tests/clock_sync.rs`, over a deterministic link model:
- **The model.**
  - The server ticks at exactly 60 Hz.
  - The client's `TickClock` advances by 1/240 s frames with `apply` each frame.
  - The model measures each input's arrival margin as R2 defines it, and sends one report per
    server tick after a one-way delay.
  - It keeps its stats with RFC 6298 smoothing.
- `connect_converges`: within 2 s, after exactly one `Resync`.
- `rtt_step_100ms_converges_without_a_jump` (the gate). 50 → 150 ms and 150 → 50 ms, at nudge
  0.02 and 0.05:
  - the filtered margin is back inside target ± 0.5 ticks within 4 s at both nudges, and within
    2 s at 0.05;
  - it never leaves that band again after it first enters it;
  - all four times are printed;
  - after connect every `advance` is `Step(prev + 1)`, with no `Resync` and no `Hold`;
  - every frame's dilation is within 1 ± nudge.
- `client_stall_resyncs_forward`: a 500 ms client stall gives one `Resync` with a higher tick. A
  200 ms stall only dilates.
- `server_stall_holds_never_goes_back`: the server drops 30 ticks after a stall, and the client
  holds about 30 ticks.
  - `predicted_tick` never decreases, and no tick repeats.
  - The margin converges afterwards.
- `jitter_stays_in_dead_band`: Normal jitter with σ = 4 ms on a steady link gives no resync and
  no hold. The share of frames at a scale of 1.0 is printed.
- `one_late_spike_barely_moves_dilation`: one report 6 ticks late changes the dilation by less than
  0.005.
- `target_follows_the_server`: when the reported target moves from 1 to 2.5 ticks, the margin
  settles at 2.5.
- `dilation_never_leaves_the_bound`: 1,000 seeded random reports and stats, including NaN, zero,
  huge and negative values, at nudges 0, 0.02 and 0.05. The scale is finite and inside the bound,
  and no call panics.
- `same_inputs_same_outputs`: a recorded sequence of reports and stats gives identical steps and
  dilations bit for bit on two runs.
- `old_reports_are_ignored`; `only_60_hz`; `apply_reports_the_kernels_scale`: a config nudge of
  0.05 on a kernel bound of 0.02 reads back 1.02.
- **Codec tests** in `src/report.rs`:
  - a round trip, including 1/16 rounding, clamping, `None` and negative margins;
  - every refusal;
  - every 1- and 2-byte input, and 10,000 seeded random buffers, return without a panic;
  - `MAX_BITS` pinned;
  - a typical report is ≤ 10 bytes;
  - `TIMING_REPORT_SCHEMA_VERSION` pinned at 1.

**Docs.**
- The module spec:
  - Implementation status: `ClockSync`, `ServerTimingReport` and the codec, at review.
  - The crate table.
  - The API sketch, for `PredictedStep`, `ReportOutcome`, `advance`, `apply` and the report's
    fields.
  - "Data formats": the report layout and the `euc.netcode.timing` schema.
- In the netcode spec, the "Clock sync" paragraph, line 646, the Interface-requests "answered" line
  and the Risks "Clock convergence" bullet say the default was open for a person (0.02 in the code
  and files, 0.05 requested by NC-D2 and recommended by the review) and give the resolution.
- The build spec header and "Where the code stands"; `progress.md`; `layers.ron`.

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- check-server`; `cargo run -p xtask -- ci`.

**Review.**
- Dilation is bounded by the module spec's limits.
- The predicted tick is monotonic, with no double step.
- No wall clock in the crate.
- Decoding a malformed report cannot panic or dilate past the bound.
- A person reviews it (module rule 3).

**Still open.**
- The `kernel.max_time_scale_nudge` default. Resolution (delegated review, 2026-11-06): 0.05 by the
  Decision Maker under Ollie's delegation of person-only calls; reasoning in
  reviews/netc01-expansion-review.md Q1. `DEFAULT_MAX_TIME_SCALE_NUDGE` and its test, the default
  in `runtime-kernel.settings.ron`, the kernel spec, `settings.md` and the netcode settings header
  say 0.05, so `ClockSyncConfig::default` picks it up. Ollie may override it; keeping 0.02 would
  move the Performance row's target to 3 s and the kernel spec's lines to 0.02.
- `Packet.remote_send_time` is unused: srtt and the server's margin are enough at v1.

**Built (review).** `crates/networking/euc_netcode` as above, with these differences from the text:
- `ServerTimingReport` is not `Reflect` and the crate has no `euc_reflect` dependency: reflection
  has no `u64` (a `Value::I64` cannot hold every tick), so the `netcode.clock` agent tool decides
  how ticks reflect.
- The gain is 0.03 per tick, not 0.02: about 0.45 of the loop delay at 150 ms, so it settles
  without ringing, documented on the constant.
- After a resync, or the last tick of a hold, the filter restarts and nothing is decided until the
  server estimate has moved on by one srtt (the corrected inputs' uplink plus the report's
  downlink); the 3-report resync cool-down counts from then. Counting from the correction alone let
  margins from inputs sent before it fire a second resync.
- `rtt_step_100ms_converges_without_a_jump` steps at 15 s and asserts the margin is settled
  before the step. It was moved because the connect lead then carried 2·rttvar, and RFC 6298's
  first rttvar is R/2: at 150 ms a connect overshot by about 9 ticks and took 2.9 s to bleed off at
  0.05 (6.8 s at 0.02). The PR #328 review (R1) dropped the term, so connect now settles at once.
- `lead_target` has no rttvar term (PR #328 review R1), and `connect_converges` runs at 50, 80, 150
  and 250 ms at nudges 0.02 and 0.05, each with one `Resync`, no hold, and settled within 2 s.
- The lead never passes `max_lead_ticks` (PR #328 review R2). Past it, the correction is
  `min(margin correction, lead_target − lead, ⌊max_lead_ticks − lead⌋)`, always a hold. The lead
  estimate term is there because after a server stall the margins in the ring predate the jump
  (the stall test gives 15 holds of 30 without it). Within a tick of the bound the wanted scale is
  at most 1.0, so dilation never carries the lead past it; with the cap at the bound itself, a
  client at 650 ms held one tick every few hundred milliseconds. `lead_never_passes_max_lead` at
  650 and 700 ms RTT: no resync and no hold after connect, and the lead at most 292 ms.
- Printed: connect settles in 0.00 s at every case; a 100 ms RTT step settles in 1.1 s at 0.05
  and 2.3 s at 0.02; σ = 4 ms jitter leaves 94% of frames at a scale of 1.0; a 30-tick server
  stall gives 29 holds.

### NETC-02 Input sending and the server jitter buffer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-01, INPUT-09 | todo |

**Goal.** Clients send input frames with redundancy; the server buffers them per client, drops
out-of-window frames and synthesises missing ones with the flag set.

**Read first.** reviews/input09-expansion-review.md: netcode adds its `input` channel and
`.schema(euc_input::INPUT_SCHEMA_NAME, schema.hash())` to both ends' layouts in one helper, so the
channel never exists without its schema; on `Disconnected(LayoutMismatch)` the client logs its
layout hash and schema names.

> **From NETC-01.** The server's per-client buffer produces `ServerTimingReport` each tick
> (`timing_report(server_tick)`):
> - the margin as NETC-01 defines it, measured from the packet's receive time, not rounded to the
>   tick;
> - its current adaptive target;
> - cumulative wrapping late and dropped counts.
>
> The input window's upper bound is `server_tick + max_lead_ticks(netcode.max_lead_ms, hz)`.
> The layout helper adds `.schema(TIMING_REPORT_SCHEMA_NAME, TIMING_REPORT_SCHEMA_VERSION)`
> beside `euc.input`.

**Tests.** Losing 5 consecutive packets still delivers every tick; out-of-window inputs dropped.

**Done when.** `cargo test -p euc_netcode -p euc_input`; `cargo run -p xtask -- ci`.

**Review.** Synthesised input is visible to anti-cheat.

### NETC-03 Prediction and reconciliation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | NETC-02, ECS-10, PHYS-07, REPL-08, PHYS-18 | todo |

**Goal.** `PredictedComponent`, a history ring, `Reconciler` and `PredictionSet`: the client
predicts its pawn, compares with the server state, and re-simulates from the correction tick with
physics' `step_subset`. A client's physics world keeps awake unlisted dynamic bodies few (local cosmetic dynamics in their own `PhysicsWorld`, or on layers predicted bodies do not collide with); `bench_resim_window`'s scene states their count, and `bench_step_subset_quiet` is the physics figure it is read against.

> **From NETC-01.** NETC-03 writes the server's report into REPL-08's owner slot (`to_bytes`) and
> feeds it on the client (`from_bytes`, then `on_server_report`). It adds the
> `("euc_netcode", "euc_replication")` peer edge, which the NETC-01 review cleared. Each client
> kernel tick, one `ClockSync::advance`:
> - `Step`: predict that tick;
> - `Resync`: drop the prediction history, request full owned state, then predict that tick;
> - `Hold`: run no `PredictionSet` and send no input.
>
> `apply` runs in `NetReceive`, and the scale takes effect on the next frame. Headless clients
> (bots) step by frames, since `TickClock::step` ignores the time scale.

**Tests.** Property test: re-simulation matches the server; misprediction rows (< 5 cm for 99%).

**Done when.** `cargo test -p euc_netcode -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** Re-simulation has no side effects outside predicted state.

> **ECS-10 contract (delegated review, 2026-11-06).** `restore_columns` puts the set's values
> back on the captured entities that are still alive, and changes nothing else. It never
> spawns, despawns, revives or re-parents, and never moves ids. So NETC-03 owns predicted
> spawns and despawns, and its expansion decides how they work. The expected design:
> - A predicted despawn is deferred. The entity leaves `PredictionSet` queries through a marker,
>   and it is despawned when the server confirms the despawn or the window passes.
> - A predicted spawn newer than the rollback tick is despawned before re-simulation, or it is
>   matched by its prediction key. It is never matched by its `Entity`.
>
> Rules for `PredictionSet` systems:
> - They do not insert or remove `ChildOf`.
> - Their results do not depend on `Changed` or `Added` of rolled-back components.
> - Their results do not depend on iteration order across entities.
>
> Re-simulation captures every tick again, so a rollback over N ticks costs one restore and N
> captures.

### NETC-04 Visual smoothing and first-time events

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | NETC-03 | todo |

**Goal.** `NetVisualOffset` hides corrections over a few frames, and `first_time_predicted` stops
re-simulated ticks from re-firing footsteps, sounds and effects.

**Tests.** A re-simulated tick emits no second footstep.

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** Smoothing never affects simulation state.

### NETC-05 Interpolation of remote pawns

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-04 | todo |

**Goal.** `InterpolationBuffer` for remote pawns and props with adaptive delay and a starvation
counter.

**Read first.** Interpolation time advances on the render clock and the server estimate, never on
the dilated tick clock (NETC-01 review).

**Tests.** `bench_interp_450`; starvation counter on the `cross_continent` conditioner profile.

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** Extrapolation capped.

### NETC-06 Lag compensation and hit verdicts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | PHYS-08, GAME-13, PHYS-19 | todo |

**Goal.** `LagCompensator` checks `HitClaim`s against rewound hitboxes (≤ 250 ms) and returns
`HitVerdict`s, with sub-tick fire times.

**Tests.** Negative tests (claims outside the window, behind cover); the destroyed-cover fixture; the
16-player hit-registration suite (≥ 99% agreement at ≤ 150 ms RTT).

**Done when.** `cargo test -p euc_netcode -p euc_physics -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** A person reviews: the client never decides a hit. The server takes each shot's origin and direction from gameplay's `aim_of` (eye from
`eye_of`) on the shooter's state at the fire tick; a claim's `origin` is compared with it, never used.

### NETC-07 Projectiles, favour cap and cover rule

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-06 | todo |

**Goal.** Projectile lag compensation, a cap on how much the shooter is favoured, and the cover rule.

**Tests.** A target in cover longer than `cover_grace_ms` rejects; a legal sub-tick shot confirms.

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** Settings bounds enforced on the server.

### NETC-08 Agent surface and net captures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | NETC-06 | todo |

**Goal.** `netcode.*` tools (prediction stats, hit traces) and `.mnetcap` captures for bug reports.

**Tests.** Contract tests.

**Done when.** `cargo test -p euc_netcode -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Captures contain no tokens.

### NETC-09 Rollback sessions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | NETC-03, ECS-23 | todo |

**Scope.** `RollbackSession` for small deterministic games, separate from the shooter path. Gate:
checksum test; a person reviews the determinism requirement.

**Spec.** Task slicing step 8.

### NETC-10 150-player benches and owned vehicles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | NETC-07, VEH-14 | todo |

**Scope.** `bench_rewind_150x60` and `bench_rewind_48x128` inside budget; adaptive buffers; projectile
catch-up; owned vehicle prediction.

**Spec.** Task slicing step 9; Evolution path v2.

### NETC-11 v3: 128 Hz pockets and handoff

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | NETC-10, REPL-16 | todo |

**Scope.** 128 Hz in the densest pockets with 150 players; prediction survives shard handoff by
input replay.

**Spec.** Evolution path v3.

## Module rules for implementers

1. The server decides every outcome; the client predicts and is corrected.
2. Re-simulation is deterministic and side-effect free.
3. Networking code gets a person's review.
