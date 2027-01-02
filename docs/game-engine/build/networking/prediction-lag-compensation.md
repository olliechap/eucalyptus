# Prediction and lag compensation build spec (`euc_netcode`)

| | |
|---|---|
| Module spec | [networking/prediction-lag-compensation.md](../../modules/networking/prediction-lag-compensation.md) |
| Crates | `euc_netcode` (clock sync, NETC-01; input sending and the jitter buffer, NETC-02); `euc_netcode_macros` not built |
| Level now | v1 started: clock sync (NETC-01, done), input pipeline (NETC-02, done) |
| Next level | v1: 16 players at 60 Hz (P3b), rollback mode (P4), v2 at 150 players (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

`euc_netcode` has clock sync (NETC-01, done): `ClockSync`, which steers the predicted lead by time
dilation and owns the predicted tick, and `ServerTimingReport` with its bit-packed codec. It has the
input pipeline (NETC-02, done): the `input` channel and its schemas, the client's `InputHistory`
and `InputSender`, and the server's per-client `ServerInputBuffer`. It has prediction and
reconciliation (NETC-03, done): `PredictedComponent`, the shared `Prediction` systems,
`PredictionClient` with its history ring, sink and `ReconcileReport`, and `PredictionServer`.
It has visual smoothing (NETC-04, done): `NetVisualOffset` and `first_time_predicted`.
Nothing else is built. *Input* already has `InputFrame` with sub-tick edges, the codec and redundancy;
physics will have snapshots and the rewind buffer (PHYS-07, PHYS-08). Settings: 21 keys, none live.

## Work packages

### NETC-01 Clock sync

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | KERN-10 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-a.md` A1, with the architect sign-off (delegated) for its `engine/layers.ron` row and edge and the qa-lead sign-off (delegated) for `verify/baselines/reference/euc_netcode.json`; record `reviews/done-sweep/NETC-01.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### NETC-02 Input sending and the server jitter buffer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-01, INPUT-09 | done |

**Goal.** The client sends its unacked input frames with loss-adaptive redundancy on an
`Unreliable` `input` channel. Per client, the server keeps a pure jitter buffer that:
- refuses out-of-window, forged and flooded input;
- applies each tick's real frame, or a flagged synthesised one;
- adapts its target from measured arrival jitter;
- builds NETC-01's `ServerTimingReport`.

Every count reaches anti-cheat.

**Read first.**
- `reviews/netc02-expansion-review.md`, and `reviews/input09-expansion-review.md`: the channel
  never exists without its schema.
- Module spec What to build items 3 to 5, "Input pipeline", "Threading and memory", the Inputs block
  of the API sketch, "Data formats" and the budget rows.
- The anti-cheat spec, item 5.
- `euc_input/src/frame.rs`.
- `ChannelLayoutBuilder`, `Packet` and `TransportStats` in transport.
- `replication_channels` and `ReplicationChannels::from_layout`.
- NETC-01's `report.rs` and `clock.rs`.

**Change.**
- In `euc_netcode`: `src/channels.rs`, `src/input.rs`, `src/buffer.rs`,
  `tests/input_pipeline.rs` and `tests/bench.rs` (the engine's perf-gate benches are ignored tests).
- New dependency `euc_input = { workspace = true }`, which is `default-features = false`.
- No `layers.ron`, transport, input or replication change, and no setting change.

**API.**

```rust
// channels.rs
pub const INPUT_CHANNEL: &str = "input";
pub const INPUT_MESSAGE_SCHEMA_NAME: &str = "euc.netcode.input";
/// Bump on any change to the input message layout.
pub const INPUT_MESSAGE_SCHEMA_VERSION: u64 = 1;
/// `input` (Unreliable, priority 4) and the schemas `euc.input` = `schema.hash()`,
/// `euc.netcode.input` = 1 and `euc.netcode.timing` = 1. Both ends call it.
pub fn netcode_channels(b: ChannelLayoutBuilder, schema: &InputSchema) -> ChannelLayoutBuilder;
pub struct NetcodeChannels { pub input: ChannelId }
impl NetcodeChannels {
    /// Refuses a missing or mistyped `input`, a missing schema, a different `euc.input` hash
    /// or another netcode schema version.
    pub fn from_layout(layout: &ChannelLayout, schema: &InputSchema) -> Result<Self, NetcodeError>;
}
/// The layout hash, then each schema's name and value, for a `LayoutMismatch` log.
pub fn describe_layout(layout: &ChannelLayout) -> String;

// input.rs
pub const MAX_SENT_FRAMES: usize = 12;
pub struct InputHistory { /* fixed ring */ }
impl InputHistory {
    pub fn new(capacity: usize) -> Self;
    pub fn push(&mut self, frame: InputFrame) -> Result<(), NetcodeError>; // tick above the newest
    pub fn get(&self, tick: u64) -> Option<&InputFrame>;
    pub fn range(&self, from: u64, to_inclusive: u64) -> impl Iterator<Item = &InputFrame>;
    pub fn ack_through(&mut self, tick: u64);                               // never moves back
    pub fn newest_tick(&self) -> Option<u64>;
    pub fn acked_through(&self) -> Option<u64>;
}
pub struct InputSender { /* base redundancy, 1..=12 */ }
impl InputSender {
    pub fn new(base_redundancy: u8) -> Self;
    /// clamp(base + ceil(loss × 20), base, 12); non-finite or negative loss is 0.
    pub fn redundancy(&self, stats: &TransportStats) -> usize;
    /// Frames above the ack, newest last, at most `redundancy`, always the newest.
    pub fn encode(&self, history: &InputHistory, stats: &TransportStats, schema: &InputSchema,
                  out: &mut Vec<u8>) -> Result<usize, NetcodeError>;
}
pub fn decode_input_message(bytes: &[u8], schema: &InputSchema)
    -> Result<Vec<InputFrame>, NetcodeError>;

// buffer.rs
pub const MAX_MESSAGES_PER_TICK: u32 = 4;
pub struct InputBufferConfig { pub tick_hz: u32, pub max_lead_ms: u32, pub initial_target_ticks: f32 }
pub enum TakenInput { Real(InputFrame), Synthesized(InputFrame) }
pub enum ReceiveOutcome { Accepted { kept: usize }, Malformed, Flooded }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputBufferStats {
    pub real: u64, pub synthesized: u64,
    pub synthesized_streak: u32, pub longest_synthesized_streak: u32,
    pub late: u64, pub dropped_out_of_window: u64, pub duplicates: u64,
    pub malformed: u64, pub forged_flags: u64, pub flooded: u64,
}
pub struct ServerInputBuffer { /* preallocated ring, ≥ max_lead_ticks + 1, a power of 2 */ }
impl ServerInputBuffer {
    pub fn new(config: InputBufferConfig, schema: &InputSchema) -> Result<Self, NetcodeError>;
    /// `arrival_tick`: the server's fractional tick at the datagram's receive time.
    pub fn receive(&mut self, bytes: &[u8], arrival_tick: f64, server_tick: u64) -> ReceiveOutcome;
    /// Consecutive ticks only (`NonConsecutiveTake` otherwise).
    pub fn take(&mut self, tick: u64) -> Result<TakenInput, NetcodeError>;
    pub fn timing_report(&mut self, server_tick: u64) -> ServerTimingReport;
    pub fn target_ticks(&self) -> f32;
    pub fn occupancy_ticks(&self) -> f32;
    pub fn stats(&self) -> &InputBufferStats;
}
// NetcodeError gains MalformedInput(&'static str), EncodeInput(String), StaleInput { newest, got },
// Layout(&'static str), NonConsecutiveTake { expected: u64, got: u64 }
```

**Steps.**
1. **Message (`euc.netcode.input` v1), newest first** (ruled after the bench, below).
   - A 4-bit count, the newest frame whole (`InputFrame::write` against no frame), then each older
     frame delta-coded against the newer one before it (a negative zig-zag tick delta), then zero
     padding to a byte.
   - The decoder refuses a zero count, anything `InputFrame::read` refuses, ticks that do not
     decrease, and, when it reads the whole message, more than 7 trailing bits or a set padding
     bit. It never panics.
2. **Receive.**
   - Past `MAX_MESSAGES_PER_TICK` this tick, it counts `flooded` and returns without decoding.
   - It decodes newest first, down to the oldest tick a frame can still change: the first hole
     above `last_taken` (one past the contiguous high-water mark) or the oldest synthesised tick
     not yet counted late. Older copies are not decoded. If the part read is malformed it counts
     `malformed` and changes nothing else.
   - For each frame it clears `SYNTHESIZED`, counting `forged_flags`, then sorts the frame in this
     order:
     - **Above the window:** `last_taken < tick ≤ min(server_tick + max_lead_ticks,
       last_taken + ring_len)` is the window, with saturating arithmetic. A frame above it counts in
       `dropped_out_of_window`.
     - **At or below `last_taken`:** a synthesised tick not yet counted is `late`, counted once by
       the 64-tick bitmask. Anything else is a duplicate.
     - **Already buffered:** a duplicate, and the first copy wins.
     - **Otherwise** it is stored.
   - The margin sample is the newest kept frame's tick − `arrival_tick`. It updates `J` and is
     kept for the next report.
3. **Take.**
   - A real frame is `Real`.
   - Otherwise the synthesised frame of R3 is `Synthesized`, with the streaks counted.
   - Then the late bump decays (it halves on every 600th tick), the target slews, and the flood
     count resets.
4. **Target.**
   - `J += (|mᵢ − mᵢ₋₁| − J)/16`.
   - `raw = 0.5 + 2·J + late_bump`. The bump gains 0.25 per late tick and is capped at 2.5.
   - `target = clamp(raw, 0.5, 3.0)`. It rises at once and falls by at most 1/480 tick per tick.
   - It starts at `initial_target_ticks`.
5. **Report.** `timing_report(server_tick)`, after `take(server_tick)`:
   - the margin: the newest sample since the previous report, or `None`;
   - the target;
   - `last_input_tick_applied`: the newest tick taken `Real`, or 0;
   - `inputs_late` and `inputs_dropped`: `late` and `dropped_out_of_window` as wrapping `u16`.

**Tests.** `tests/input_pipeline.rs`, over a deterministic per-tick model (client history and
sender, a lossy link with a delay, the server buffer taking each tick):
- `five_lost_packets_still_deliver_every_tick` (the gate). At redundancy 6, any 5 consecutive lost
  packets lose no tick's frame on the way to the server.
  - With the model's client leading by about a 1-tick margin, the burst's ticks are late (each
    counted once), synthesised, and the target rises.
  - With the client leading by 6 ticks, every tick is `Real`.
- `out_of_window_inputs_are_dropped` (the gate).
  - Frames above `server_tick + max_lead_ticks` are counted and never taken.
  - Frames at or below the last taken tick never replace it.
  - A far-future frame gives no margin sample.
- `hostile_client_cannot_break_the_buffer`:
  - forged `SYNTHESIZED` is cleared and counted;
  - 100 messages in one tick: 4 decoded, 96 `flooded`;
  - random bytes: `malformed`, no panic;
  - ticks near `u64::MAX` and `MAX_WIRE_TICK`;
  - a non-consecutive `take` is refused;
  - the window never exceeds the ring.
- `redundant_repeats_are_deduplicated`.
- `an_older_frame_fills_a_hole_behind_a_held_one`: `[t, t−1 (held), t−2 (missing)]` fills t−2.
- `older_copies_are_not_decoded`: a held prefix stops decoding before a junk tail; a needed tail
  is read to the end and refused; an uncounted synthesised tick keeps decoding going.
- `late_input_is_counted_once_not_applied`.
- `missing_input_is_synthesised_and_flagged`: held buttons and view, cleared edges, zeroed aim
  assist, axes ×0.75 per tick by multiplication, the flag set, the frame quantised, streaks counted,
  and a real frame resets the streak.
- `target_adapts_to_jitter`:
  - σ = 0 slides from 1.0 to 0.5, never faster than 1/8 tick per second;
  - σ = 4 ms settles inside 0.8 to 1.3;
  - a 5-tick late burst raises it at once, and the bump halves in 10 s;
  - it is always inside 0.5 to 3.
- `timing_report_matches_netc01`: margin from the newest kept arrival, `None` with none, the target,
  the wrapping counts, `last_input_tick_applied ≤ server_tick`, and a `to_bytes`/`from_bytes` round
  trip.
- `clock_sync_closes_the_loop`: NETC-01's `ClockSync` is fed by this buffer's reports at 80 ms RTT
  and σ = 4 ms jitter, with exact arrival ticks and with arrival ticks quantised to the polled
  integer tick.
  - Both connect within 2 s with no `Resync` or `Hold` after connect, and no late tick in steady
    state.
  - The share of frames at a scale of 1.0 is printed for both.
- `sender_sends_only_unacked_frames`; `redundancy_rises_with_loss` (0% gives 6, 5% gives 7, 30%
  gives 12, NaN gives 6); `history_ack_never_moves_back`.
- `upstream_bytes_per_second`: printed at 0%, 5% and 30% loss with a typical schema. At 0% and 5%,
  ≤ 8 KB/s, including 37 bytes of overhead a packet.
- `worst_case_message_fits_the_mtu_floor`: 12 frames of the largest schema ≤
  `1000 − PACKET_OVERHEAD − 8` bytes, with the size printed.
- `layout_carries_the_schemas`:
  - the channel and the three schemas are there;
  - another `InputSchema` changes `layout_hash`;
  - `from_layout` refuses every case in the API's doc comment.
- Codec: a round trip; every refusal; 10,000 seeded random buffers without a panic; a typical
  6-frame message ≤ 64 bytes.
- `same_arrivals_same_outputs`: two runs give bit-identical taken frames, reports and stats.
- `tests/bench.rs`: `bench_input_buffer_150` through `euc_verify_harness` (ignored; the perf gate
  runs it).

**Docs.**
- The module spec:
  - Implementation status, as a `**Done.**` paragraph.
  - The Inputs block of the API sketch.
  - "Data formats": the v1 message, with interp delay and hit claims as later versions.
  - The budget row's How measured: `bench_input_buffer_150`.
  - The memory line.
- `budgets-sync --write`.
- `progress.md`.
- In NETC-03, a sentence: it logs `describe_layout` on `Disconnected(LayoutMismatch)`, and derives
  `arrival_tick` from `Packet.received_at` on KERN-10's tick grid.
- The settings rows stay not live.

**Done when.** `cargo test -p euc_netcode -p euc_input`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- check-server`; `cargo run -p xtask -- budgets-sync --check`;
`cargo run -p xtask -- ci`.

**Review.**
- Synthesised input is visible to anti-cheat: the flag, `TakenInput`, the streaks, and the
  forged, flooded, late, out-of-window and malformed counts.
- No client input can panic the server, grow its memory, or move a tick it has already taken.
- A person reviews it (module rule 3).

**Still open.**
- Transport: done by TRAN-15 (per-datagram receive time).
- P6 (NETC-10): at 128 Hz, send every second tick, with each message still carrying every tick's
  frame, to meet the 10/11 KB/s upstream row.

**Built (review).** As above, with these differences from the ruled text:
- **The layout is newest first** (Decision Maker ruling after the bench, 2026-11-06). Oldest
  first, the server had to decode all 6 frames of each message to reach the newest:
  `bench_input_buffer_150` measured 0.12 ms against the 0.1 ms hard limit, 0.091 ms of it
  decoding (about 100 ns a frame, inside input's own codec budget). Newest first, `receive`
  stops at the oldest useful tick, usually after 1 or 2 frames: 0.039 ms in release. It costs
  about 7 bytes a typical 6-frame message (46 → 53 bytes) and 11 bytes at the MTU worst case
  (688 → 699 of 958). The stop point also covers the oldest synthesised tick not yet counted
  late, which the ruling's "contiguous high-water mark" alone would skip, so late frames still
  raise the target.
- A malformed message is refused only for the part read: when decoding stops early, the unread
  tail is not checked, and nothing past the stop is used.
- `NetcodeError` also gains `EncodeInput(String)` (a frame that does not fit the schema) and
  `StaleInput { newest, got }` (`InputHistory::push` below the newest).
- `target_adapts_to_jitter` at σ = 4 ms asserts p1 ≥ 0.8 and p99 ≤ 1.35, with every value in
  0.8 to 1.4: the target rises at once and falls slowly, so it sits above 0.5 + 2.26σ (median
  1.14, p99 1.30, max 1.33).
- Synthesised axes are flushed to zero once the decay no longer moves them: quantisation rounds
  an axis one step from zero back to that step, so without it they held at ±1 step (0.0079 for 8
  bits) forever (PR review R1). From full scale they reach zero after 16 ticks; the test asserts
  within 32.
- Printed: closed loop at 80 ms and σ = 4 ms connects in 0.00 s with no late tick, 94% (exact) and
  98% (quantised) of frames at a scale of 1.0; upstream 4.8 KB/s at 60 Hz; the worst-case message
  699 bytes.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-a.md` A3, with the qa-lead sign-off (delegated) for its `verify/baselines/reference/euc_netcode.json` row; the release bench is `ci-logs/done-sweep/extra-b14.log`:58 to :71 and `budgets-sync` :72 to :76; record `reviews/done-sweep/NETC-02.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### NETC-03 Prediction and reconciliation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | NETC-02, ECS-10, PHYS-07, REPL-08, REPL-22, PHYS-18, REPL-24 | done |

**Goal.** `PredictedComponent`, a history ring, `Reconciler` and `PredictionSet`: the client
predicts its pawn, compares with the server state, and re-simulates from the correction tick with
physics' `step_subset`. A client's physics world keeps awake unlisted dynamic bodies few (local cosmetic dynamics in their own `PhysicsWorld`, or on layers predicted bodies do not collide with); `bench_resim_window`'s scene states their count, and `bench_step_subset_quiet` is the physics figure it is read against.

> **From NETC-01 (NETC-13's since the PR #337 review).** NETC-13 writes the server's report into REPL-08's owner slot (`to_bytes`) and
> feeds it on the client (`from_bytes`, then `on_server_report`). It adds the
> `("euc_netcode", "euc_replication")` peer edge, which the NETC-01 review cleared. Each client
> kernel tick, one `ClockSync::advance`:
> - `Step`: predict that tick;
> - `Resync`: drop the prediction history, request full owned state, then predict that tick;
> - `Hold`: run no `PredictionSet` and send no input.
>
> `apply` runs in `NetReceive`, and the scale takes effect on the next frame. Headless clients
> (bots) step by frames, since `TickClock::step` ignores the time scale.

> **From NETC-02 (NETC-13's since the PR #337 review).** NETC-13 logs `describe_layout` (a `tracing::warn!`) on
> `Disconnected(LayoutMismatch)`, and derives each message's `arrival_tick` from
> `Packet.received_at` on KERN-10's tick grid (`arrival_tick = tick_at(received_at)`). Since
> TRAN-15, `received_at` is each datagram's own receive time on the batched server backend, so
> the margin is unrounded there. Listen servers and hosts on `UdpIo` still stamp at the poll, so
> their margin comes in whole ticks; NETC-02's closed-loop test shows clock sync works either
> way. A server-side margin test conditions the server's IO (a conditioner stamps only the
> arrivals of the endpoint it wraps).

> **From REPL-04.** "Request full owned state" on `Resync` is a `SnapshotNack` naming the owned
> entities (replication's kind 6 on `snapshot`). The server's report arrives in the owner slot of
> the tick's first `SnapshotMsg`, newest only.

> **From REPL-08 and REPL-22.** Ownership: `Owner` on the proxies the client owns, from the
> first server tick heard at or after `at_tick`; `NetOwnership` on receipt (ahead of `at_tick`
> when the change was scheduled with lead), and `ReplicationClient::ownership(net)` for the
> current and pending state. Netcode starts predicting at `at_tick` on its own timeline; the
> server applies the change before that tick's simulation, so inputs for `at_tick` go to the
> new owner. The slot: `set_owner_slot(conn, bytes)` each tick after netcode's systems and
> before `NetSend`, `take_owner_slot()` on the client. `Resync` calls
> `request_full_state(owned)`. The reconciler is a `ReplicationSink` accepting predicted
> components with `owned: true`. The server routes inputs by `Owner` only. Listen-server host
> ownership (no `ConnectionId`) is this WP's to decide. `ownership_late` counts only an
> `Ownership` behind the server stream; NETC-03 measures lateness against its predicted tick.

> **From REPL-22 (sinks).** The reconciler's sink accepts `#[predicted]` components with
> `owned: true` and gets every state the client applies for an owned entity, contiguous per
> state in component id order, so one `on_server_state(entity, tick, ..)` takes them;
> `value.downcast_ref::<T>()` gives the typed value, and `value.owned()`, not `Owner`, says the
> route inside the call. On entry it gets the state at `at_tick`, or at the switch the newest
> held value, which may be older than `at_tick`; on exit `remove(.., Rerouted)`. Replication
> keeps the component in the world and never writes its value while routed.
> For this WP's expansion: an owned entity that is unchanged and acked is not sent (REPL-04's
> empty-delta skip), and under REPL-07's budgets absence would not mean unchanged, so a
> misprediction the server's state does not reflect is caught only at the next server change.
> Decide whether owned entities get an entry in every snapshot (a few bits each; the reviewer's
> lean) or absence is read as unchanged.

**Tests.** `tests/prediction.rs`: one server and two clients in one process; property test over
input scripts at 0% and 5% loss with jitter: a reconcile with no server change re-simulates
bit-identically, and after the settle client state equals server state at wire precision;
zero rollbacks on a clean link with deterministic input; a scheduled vehicle entry and exit
start and stop prediction at `at_tick` on the predicted timeline; a server state older than
the ring snaps; misprediction rows reported, not gated, with a remote pawn pushing the owned one
(raw simulation corrections per tick; the < 5 cm bound is on visible snaps: NETC-04, and the
`good_wifi` soak's budget row). `bench_resim_window` reported (gated by NETC-10).

**Done when.** `cargo test -p euc_netcode -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** Re-simulation has no side effects outside predicted state.

> **ECS-10 contract (delegated review, 2026-11-06).** `restore_columns` puts the set's values
> back on the captured entities that are still alive, and changes nothing else. It never
> spawns, despawns, revives or re-parents, and never moves ids. So netcode owns predicted
> spawns and despawns; NETC-14 builds them (PR #337 review). The expected design:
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

> **Expansion rulings (delegated review, 2026-11-06).** `PredictionSystems` is netcode's
> ordered list, registered with `Prediction::add_system` and run on the client (live and in
> re-simulation) and on the server in `Tick` for owned pawns; when ECS system sets land it
> becomes a set-restricted run with the same API. `Predicted` follows the predicted
> timeline: added and removed when the predicted tick reaches the change's `at_tick` (a late
> change starts at once and counts `late_ownership`). The client's live predicted tick uses
> `step_subset` over the predicted bodies, as re-simulation does. Tolerances are at least the
> codec's step. The history ring covers `netcode.max_rewind_ms`; an older server state snaps
> and counts `too_old`. `body_pose() -> Option<BodyPose>` moves predicted bodies on a
> correction. A listen-server host does not predict; its pawn carries `HostOwned`.
> `#[predicted]` is NETC-12.

**Built (review).** `euc_netcode`'s `src/predict.rs` and `src/reconcile.rs`, tested in
`tests/prediction.rs` (19 tests and `bench_resim_window`):
- `PredictedComponent: Replicated + Copy` (`matches`, and the defaulted `visual_error` and
  `body_pose`), the `Predicted` and `HostOwned` markers, and `Prediction`: `register::<T>()`,
  `add_system` (before the physics step) and `add_after_physics`. `PredictionContext` carries
  the tick, `first_time` (false in re-simulation) and `input(world, entity)`: the client's own
  frame, or on the server the `Owner`'s frame, or the host's for `HostOwned`.
- `PredictionClient`: `install` adds its sink; `predict(world, client, tick, input)` moves
  `Predicted` on the predicted timeline, runs the systems around `step_subset` over the
  predicted dynamic bodies, and captures the ECS columns (scoped to `Predicted`) and a filtered
  physics snapshot into a ring of `max_rewind_ms · tick_hz / 1000 + 1` slots (16 at 60 Hz).
  `reconcile(world, &InputHistory)` compares each predicted entity's newest server state with
  the history at its tick and returns a `ReconcileReport` (`compared`, `rollbacks`,
  `ticks_resimulated`, `max_position_error_m`, `components_mismatched`, `too_old`, `ahead`,
  `late_ownership`). A rollback restores the oldest mismatched tick, writes the server values and
  `body_pose`, and re-simulates to the newest tick, writing each later mismatched state at its
  own tick. `advance(PredictedStep)` handles `Step`, `Resync` (drop the ring and pending values,
  `request_full_state` of the predicted entities) and `Hold`. `resimulate(from)` replays without
  a server value; `predicted_at::<T>(entity, tick)` reads the history.
- `PredictionServer`: `update_predicted` keeps `Predicted` on entities with `Owner` or
  `HostOwned`; `run_before_physics` and `run_after_physics` run the same lists with each
  connection's input. `send_timing_report` and `take_timing_report` carry `ServerTimingReport` in
  the owner slot.

Differences from the text:
- The sink accepts predicted components on both routes. Values for an entity the client
  predicts go to the reconciler; the rest go into the world as replication would write them.
  With only the owned route, replication wrote server states older than `at_tick` over a vehicle
  the client had started predicting. Approved in the PR #337 review; see the NETC-05 note.
- A second, after-physics list (`add_after_physics`), for systems that read bodies back into
  predicted components.
- A server state at a tick before its entity was predicted (the history lacks the entity) is not
  compared. `late_ownership` also counts an ownership change with no notice ahead of it on an
  entity already mapped (a raw `Owner` write, or a notice that came with the state applying it).
- The sink writes a value for an entity it does not predict only when it changed, or when it is
  the first since the entity left prediction, as the world path does (PR #337 review, M1).
- Not built here, now their own WPs (PR #337 review): the client and server kernel plugins are
  NETC-13, and predicted spawns and despawns are NETC-14. Callers drive the cores, as the tests
  do.
- Quantisation, the long-term choice: an owner-lossless codec for predicted components
  (REPL-25), not the server snapping its own state, so the server's simulation keeps full
  precision. Until then, tolerances of two codec steps give zero rollbacks on a clean link, and
  a corrected client carries up to half a step of the server's quantisation.
- The test scene: two dynamic sphere pawns with no gravity, driven by input and read back after
  the step, a static wall, and a vehicle with no body moved by the same system. On each client
  the other pawn is a kinematic proxy at its newest server pose, and an awake dynamic ball that
  nothing predicts stands far off: the live tick must leave it where it is, so a live full
  `step` fails the bit-identical test. The property test runs 32 generated scripts (axes held
  10 to 40 ticks at random values, the pawns free to meet and hit the wall) at 0% loss and at 5%
  loss with 5% of frames 4 to 8 ticks late, with 4 ms jitter: each run re-simulates
  bit-identically and, once input is on time and the pawns stop, equals the server at wire
  precision with no rollback.
- **The misprediction rows, for a person's check.** With client 1 driving its pawn into client
  0's, which stands still and is pushed into the wall, client 0's 99th-percentile correction a
  tick is 6.6 cm (64 corrections in 300 ticks, 52 of them under 5 cm, the worst 6.7 cm): while
  it is pushed at 4 m/s, each tick corrects by about one tick's travel, because the pusher's
  proxy sits at its last server pose. Client 1 (the pusher) is 1.6 cm (worst 2.4 cm). The test
  reports the rows and does not gate them; the 5 cm bound is unchanged. With late input and no
  contact, every correction was under 8 mm. `bench_resim_window` (pawn and vehicle, 15 ticks) is
  ignored as a benchmark and not yet measured in release.

Person check (delegated review, 2026-11-06): accepted. The push row's 6.6 cm 99th percentile is
raw simulation correction under a continuous push against a proxy at its last server pose;
the < 5 cm bound applies to visible snaps after smoothing.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 2, with the architect's `engine/layers.ron` sign-off for `("euc_netcode", "euc_replication")` cited from `reviews/netc01-expansion-review.md`:354 to :355 and `reviews/netc01-pr328-review.md`:193; `bench_resim_window` run in `ci-logs/done-sweep/extra-b29.log` (median 0.0985 ms against 0.8 ms); record `reviews/done-sweep/NETC-03.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### NETC-04 Visual smoothing and first-time events

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | NETC-03 | done |

**Goal.** `NetVisualOffset` hides corrections over a few frames, and `first_time_predicted` stops
re-simulated ticks from re-firing footsteps, sounds and effects.

**Tests.** A re-simulated tick emits no second footstep. In NETC-03's push scene, the rendered
pawn's correction jump per frame is under 5 cm for 99% of corrections, with simulation
corrections up to about 7 cm a tick at 4 m/s.

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** Smoothing never affects simulation state.

**Built (review).** `euc_netcode`'s `src/smooth.rs`, tested in `tests/prediction.rs`:
- `NetVisualOffset { translation, rotation, half_life_s }`, a render-only component: drawn pose =
  simulated position + `translation`, `rotation · simulated rotation` (`render`). `add(error)`
  takes a correction (`VisualError`, new pose minus old, now with a `rotation`) and subtracts it,
  so the drawn pose does not move on the frame of the correction; `decay(dt_s)` halves it every
  half-life and settles it to zero under 0.1 mm. `decay_visual_offsets(world, dt_s)` runs it
  for every holder on the render clock and removes settled ones.
- `SmoothingConfig` (in `PredictionConfig::smoothing`): `half_life_ms` 50, `snap_distance_m` 2.0
  and `ignore_below_m` 0.001, the spec's < 1 mm ignored, 1 mm to 2 m eased, > 2 m snapped. A
  half-life of 0 snaps every correction. The settings keep no `live: true`: callers pass the
  config until NETC-13 reads them.
- `reconcile` captures the predicted components once before any correction and, for each
  entity it corrected (rollback or snap), sums the components' `visual_error`, reports it in
  `max_position_error_m` (snaps now count too) and adds it to the entity's offset.
  `NoVisualSmoothing` marks entities that never smooth (camera-attached weapons).
- `PredictionContext::first_time` is renamed `first_time_predicted`, the spec's name; it is
  false in re-simulation.

Differences from the text:
- `NetVisualOffset` is not `Reflect` (netcode has no reflection dependency); the rotation and
  quaternion helpers are local to netcode, since `euc_math::Quat` has no product yet.
- Nothing draws the offset yet: NETC-13 runs `decay_visual_offsets` on the render clock and has
  the transform extraction draw `render` (PR #338 review).

Tests (5): `a_resimulated_tick_plays_no_second_footstep` (late input, more than 10 rollbacks a
client, one footstep per predicted tick, none repeated);
`corrections_are_drawn_smoothly_in_the_push_scene` (NETC-03's push scene: 64 corrections up to
6.7 cm in the simulation, the drawn jump at each correction 0 for all of them, the easing at most
3.7 cm a frame); `smoothing_never_affects_the_simulation` (the same scene with smoothing off
simulates bit for bit the same); `the_offset_eases_snaps_and_ignores`;
`camera_attached_entities_never_smooth`. Mutations: re-simulating with
`first_time_predicted` true, not adding the offset, and adding it with the wrong sign each fail
a test.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch35-ruling-security.md` (MARK): the review's M1 landed (c62f8c06); client-side presentation only; record `reviews/done-sweep/NETC-04.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b35.log` (the standing rule, condition 2). Every dependency is `done`.

### NETC-05 Interpolation of remote pawns

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REPL-04, REPL-22 | done |

**Goal.** `InterpolationBuffer` for remote pawns and props with adaptive delay and a starvation
counter.

**Read first.** Interpolation time advances on the render clock and the server estimate, never on
the dilated tick clock (NETC-01 review).

> **From REPL-22.** NETC-05's sink accepts `#[interpolated]` components with `owned: false` and
> pushes `value.downcast_ref::<T>()` into `InterpolationBuffer<T>` at the call's tick. It gets
> every state the client applies (`changed()` says whether the value moved), so a still
> component still advances its buffer. Replication inserts the component on `Spawn` and removes
> it on the server's removal; NETC-05 writes the sampled value, and `remove(.., Despawned)` drops
> the buffer. On a switch to unowned, the reconciler gets `remove(.., Rerouted)` and this sink
> its first value; the world still holds the last predicted value, ahead of render time.
>
> **Correction (NETC-05's review, PR #370).** In delta mode (REPL-04) the server sends an entity
> only when it changed, so a still entity gets no value and its buffer stops advancing. The
> sampler holds it at its newest state (any change, a velocity reaching zero included, is sent),
> and starvation is counted per client, against the newest server tick heard.

> **From NETC-03.** The prediction sink takes predicted components on both routes and writes
> non-predicted entities' values to the world; NETC-05's buffers for a component that is also
> predicted sit behind that branch, not in a sink of their own.
> NETC-05 blends from it (NETC-04's `NetVisualOffset`) and counts no starvation for the entity
> until two states bracket render time; netcode may seed the buffer from the reconciler's
> server states.

> **From NETC-13's expansion review.** The REPL-22 note has NETC-05 write the sampled value
> into the world, and NETC-03's test assumes a remote pawn's proxy sits at its newest server
> pose: these conflict on `WorldTransform`. Decide in NETC-05's expansion. `VisualOffset` lets
> the proxy stay at the newest pose while the interpolated pose is drawn.

> **From GAME-39's review (PR #366).** Remote clients receive other players' networked
> projectiles (`euc_gameplay_net::NetProjectile`, condition All) but nothing steps, interpolates
> or draws them: they need an interpolation buffer like a remote pawn's. `NetProjectile` is a
> predicted pose carrier, so its buffer sits behind the prediction sink's non-predicted branch
> (the NETC-03 note above).

**Tests.** `bench_interp_450`; starvation counter on the `cross_continent` conditioner profile.

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** Extrapolation capped.

**Built.** Provisional on: REPL-04 and REPL-22 (`review`).
- **`src/interp.rs` (new).**
  - `Interpolated` (`interpolate(a, b, t, dt_s)`, `extrapolate(last, dt_s)`, and `pose()`, which
    the module spec's signature lacks: the pose the sampler draws). It is written by hand until the
    `#[interpolated]` derive; `hermite` and `lerp_angle` are the helpers.
  - `InterpolationBuffer<T>`: a component holding a ring of 8 `(tick, arrival, state)`, in tick
    order. A repeated tick replaces; an out-of-order one goes in its place; one older than a full
    ring is dropped; it never allocates. `sample(server_tick, cap_s)` gives `Sampled::Interpolated`
    between two states (held at the oldest before it), or `Extrapolated { value, age_s }` past the
    newest, run on by at most the cap.
  - `InterpolationClock`: a world resource the client plugin inserts, one per client, with
    `InterpolationConfig` (`interp_delay_min_ms` 16, `max_ms` 100, `extrapolate_cap_ms.pawn` 100)
    from `NetcodeConfig::interpolation`. `render_tick()` is the fractional server tick being
    drawn, which NETC-06's view time reads, rather than the spec's
    `ClockSync::interpolation_time()` (the module spec is renamed to match).
- **The render clock.** Render time advances on the real frame time, never on the dilated tick
  clock. The plugin's `netcode.client.render_clock` (`NetReceive` order 5, before replication's
  receive) moves it on, so a frame's states arrive at the frame's time. Server time is the
  newest server tick heard (`ReplicationClient::server_tick`), averaged against its arrival on
  that clock.
  - The delay targets 1.5 × the send interval + 2σ of arrival jitter, within the bounds.
  - While the buffers starve it grows to the ceiling within 100 ms. When healthy it shrinks
    toward the target by 2 ms/s, and grows to a higher target at the fast rate.
  - Render time never goes back: a growing delay holds it still until states catch up.
  - A server tick a second or more off the estimate restarts it.
- **Starvation is per client, counted against the newest server tick heard.** Replication sends
  an entity only when it changed (REPL-04), so a still entity's newest state stays put while
  newer snapshots arrive. A per-entity count would call it starved; it is extrapolated (with no
  velocity it holds) and counted in `extrapolated`, not as starvation.
  - A frame counts once some entity has had two states bracket render time.
  - `InterpolationStats` has `frames`, `starved_frames`, `samples`, `extrapolated` (run on by
    velocity), `held` (a still entity past its newest state) and `capped`.
- **The prediction sink feeds the buffers.** `Prediction::interpolate::<T>()` registers a
  predicted component as interpolated too. The sink's non-predicted branch then pushes every value
  it gets, changed or not, into the entity's buffer at the value's tick (REPL-22's note). An entity
  the client predicts has no buffer.
- **`WorldTransform` decided: the simulation keeps the newest server pose; the interpolated pose
  is drawn.**
  - Each frame, at `Extract` after the decay, `PredictionClient::interpolate` samples each remote
    entity's buffer at render time. It writes physics' `VisualOffset` as the offset from its
    `WorldTransform` to the sampled pose, with any `NetVisualOffset` on top.
  - NETC-03's kinematic proxies, movement and hit registration keep reading `WorldTransform`, and
    presentation reads `drawn_transform` (NETC-15).
  - A server entity waiting to replace a predicted spawn (`Unspawned`) is not drawn.
- **Handovers ease both ways, from NETC-03's note.**
  - An interpolated entity the client starts to predict loses its buffer. Its smoothing offset is
    set so it is drawn where it was last drawn, then decays.
  - An entity the client stops predicting keeps the pose it was last drawn at (`HandBack`) and its
    drawn offset, without the decay, until its first sample. That sample's smoothing offset starts
    from there and decays, so it eases back to the interpolated pose instead of jumping back by
    half the RTT plus the delay (review R1).
- **Gameplay.** `euc_gameplay_net` interpolates `NetPawn` (Hermite position with the velocities;
  yaw the short way; mode, grounded, crouched and hanging step at the later tick) and
  `NetProjectile`. A client's `follow_pawns` gives each remote projectile a `WorldTransform` at its
  newest state, so other players' projectiles are drawn (GAME-39's note).
- **Tests.**
  - Unit tests in `src/interp.rs`: Hermite and angles, buffer order and sampling, the extrapolation
    cap, delay settling, growth and shrinking, jitter and send rate, and the restart.
  - `tests/plugins.rs`:
    - `remote_pawns_are_interpolated_on_cross_continent`: one minute on the `cross_continent`
      profile. 5 and 1 frames starved of 3,658 (0.14% and 0.03%, budget 1%). Delay 32 and 35 ms.
      The drawn path's roughness is 0.12× and 0.10× the newest-state path's.
    - `an_outage_starves_and_the_delay_grows_to_its_ceiling`: 300 ms down. 16 starved frames, the
      delay at 100 ms within 5 frames, then shrinking.
    - `taking_over_a_remote_pawn_eases_its_drawn_pose`: the drawn pose does not move on the frame
      the client takes over, and settles on the predicted pose.
    - `giving_a_pawn_back_eases_its_drawn_pose`: when the server takes the pawn back, the drawn
      pose holds on the handover frame and no frame moves it more than 0.3 of the 0.85 m jump
      back; it settles on the interpolated pose. Mutations caught: no `HandBack` at release, and
      the sampler ignoring it.
  - `euc_gameplay_net`:
    - `a_remote_pawn_is_drawn_at_render_time`: the drawn feet are within 2 cm of the server's path
      at render time, behind the newest state while moving.
    - `another_players_projectiles_are_drawn_at_render_time`.
  - Mutations caught: no leave offset, no drawn offset, starvation never counted, and no growth
    on starvation.
  - `tests/alloc.rs`: steady interpolation of 64 entities allocates nothing.
  - `bench_interp_450`: 450 entities, a state for each pushed and each drawn, 0.094 ms median in
    release (budget 0.15 ms).
- **Still open.**
  - Only predicted component types can be interpolated: props, doors, NPCs and `AnimNetState`
    have no path yet. NETC-17 plans it. (Built by NETC-17: `Prediction::interpolate_only`.)
  - Remote projectiles vanish about one interpolation delay early: the despawn is applied at once,
    not at render time. Filed as NETC-46; built there (done).
  - The spec's per-class delay multiplier for entities updated at lower rates. Filed as NETC-46; built there (done).
  - Blending out the extrapolation error over 150 ms when data resumes. Filed as NETC-46; built there (done).
  - A swept check of extrapolation against static collision. Filed as NETC-46; built there (done).
  - Per-class caps: everything uses the pawn cap. Filed as NETC-46; built there (done).
  - The `#[interpolated]` derive (NETC-17).
  - The input message's interp delay (NETC-06's message version): done, as each frame's view lag
    (NETC-06 part A).
  - Seeding a buffer from the reconciler's states when an entity leaves prediction. Filed as NETC-46; built there (done).
  - Nothing reads `netcode.interp_delay_*` or `extrapolate_cap_ms` from settings yet;
    `NetcodeConfig` passes them. Filed as NETC-46; built there (done).

**From REPL-07.** Under a saturated budget an entity is sent at least every `tick_rate / min_hz`
ticks, and lower priorities wait that long. With the default class `min_hz` of 1, a far prop can
go up to 1 s without a state (58 ticks at p99 in `bandwidth_golden`), longer than the
extrapolation cap, so it freezes. An interpolated class should set `min_hz` so that `1 / min_hz`
is within the extrapolation cap. Near pawns are covered: within 100 m they waited at most 2
ticks.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-a.md` A5, with NETC-46 filed (P4m); record `reviews/done-sweep/NETC-05.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### NETC-06 Lag compensation and hit verdicts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | PHYS-08, GAME-38, PHYS-19 | done |

**Goal.** `LagCompensator` checks `HitClaim`s against rewound hitboxes (≤ 250 ms) and returns
`HitVerdict`s, with sub-tick fire times.

**Tests.** Negative tests (claims outside the window, behind cover); the destroyed-cover fixture; the
16-player hit-registration suite (≥ 99% agreement at ≤ 150 ms RTT).

**Done when.** `cargo test -p euc_netcode -p euc_physics -p euc_gameplay`; `cargo run -p xtask -- ci`.

**From REPL-06.** A hit claim on an entity that was not spawned on the shooter's client at the
claimed view tick is suspect. Replication answers `is_relevant(connection, net)` for the current
tick only; a "left at tick" record, if lag compensation wants one, is a NETC follow-up. A spatial
leave waits `repl.despawn_grace_s` (2 s), longer than the rewind window, so spatial leaves do not
starve lag compensation; a policy's drop does not wait.

**Review.** A person reviews: the client never decides a hit. The server takes each shot's origin and direction from gameplay's `aim_of` (eye from
`eye_of`) on the shooter's state at the fire tick; a claim's `origin` is compared with it, never used.

> **From GAME-38's review (PR #365).** Replace the hitscan in `fire_one` for networked weapons with
> the `LagCompensator` check. Origin and direction come from the server's own step at the input
> tick; a claim's origin is checked within a tolerance and never trusted. The server drains the
> client's `HitClaims` outbox (bounded to `LEDGER_TICKS` today, with nothing sending it): add the message
> that carries them and send each claim once.

> **From NETC-05's review (PR #370).** Remote entities' `WorldTransform` is their newest server
> pose; the player sees them at `InterpolationClock::render_tick()`, drawn through `VisualOffset`.
> - The client's hit trace must test the drawn poses: targets posed at `render_tick()`, sampled
>   from their `InterpolationBuffer`s, not their `WorldTransform`. Today GAME-38's `predict_fire`
>   traces the newest pose, so the cosmetic impact and the `HitClaim`'s target can disagree with
>   what the player saw (authority is safe: the server re-traces).
> - The input message carries `render_tick()` (the view time the server rewinds to), as a new
>   message version.

> **Note from the review of #408 (ACHT-11).** These numbers were measured with every server
> pawn's body, and so its rewind slot, a tick behind its step (two for a turning pawn's hit
> zones on alternate ticks). They stand as measured and are re-measured under NETC-20.
>
> **Re-measured under NETC-20.** The numbers here are the same with the server's pawns at their
> step's pose, and that says nothing for or against the fix: these checks cannot see a server
> pose that lags the view. The strafe suites aim at the centre of the chest or head, so an
> error under the volume's half-width (0.15 m for the head; main's worst was 0.134 m) still
> hits on both sides. The press scene aims 3 cm inside the head's trailing edge, and a lagging
> head moves onto that aim. The two press mutations are caught on the client's own trace.
> NETC-20's leading-edge control (`a_press_at_the_leading_edge_is_confirmed_in_the_head`) is
> the check that moves: 0 of 45 in the head on main, 45 of 45 after.
>
> **The step's live queries (NETC-20).** On the server, a live trace in the pawn and weapon step
> at tick N (a bot's shot, any host-authored trace) sees every other pawn where the last physics
> step left it, tick N-1, which is where rewind slot N-1 holds it; the shooter's own pose is its
> step's for N. A body created this tick outside the step first blocks in tick N+1's step; it is
> in rewind slot N from the tick it exists.

**Built (part A).** The view time on the wire, the lag compensator, and the server's hitscan in
the rewound world.
- **Input message v2.** After each frame, a presence bit and a varuint of its view lag: how far
  its tick is ahead of `InterpolationClock::render_tick()` when it was made, in 1/16 ticks, at
  most `MAX_VIEW_LAG` (256 ticks). `euc.netcode.input` is version 2, so a build at 1 has another
  layout hash and is refused at connect with `LayoutMismatch` (the transport and replication
  rule; `a_version_1_peer_is_refused`). `InputHistory::push_with_view` keeps the lag beside the
  frame; the server's `ServerInputBuffer` stores it per slot, and after a take
  `taken_view_time(tick)` is `tick − lag` (a synthesised frame keeps the last real frame's lag).
  The worst-case message grows from 699 to 725 bytes.
- **`LagCompensator`** (`src/lagcomp.rs`), a server world resource the plugin inserts with
  `NetcodeConfig::lag_compensation` (its interpolation ceiling from `NetcodeConfig::interpolation`).
  Each take, `observe` checks every connection's view time and puts a `ShotView` in
  `ServerInputs::views`; `PredictionContext::shot_view(world, entity)` gives it to the prediction
  systems.
  - **The ceiling, from measurements** (review R1 of #371). The lag is clamped to
    `(srtt + 2·rttvar + interp_delay_max) · hz + lead + slack`: transport's RTT for the connection,
    its newest arrival margin held within the server's own buffer target plus a tick (so sending
    early raises nothing), and the interpolation delay's ceiling. A client claiming the largest lag
    from connect is clamped there and counted (`ceiling_clamped`); at the defaults a cheat gains at
    most the gap between its real interpolation delay and 100 ms.
  - **The band, against sudden jumps.** A plain average and mean deviation for the first 16
    samples, then gains 0.05 and 0.1. After those, a lag outside `average ± (k · deviation +
    slack)` is moved into the band, under the ceiling, and counted. `k` and `slack` are
    `netcode.view_time_deviation_k` (2) and `netcode.view_time_slack_ticks` (1), declared in the
    settings file and not read yet. The lag is never under one tick, the newest recorded state.
  - **Per-connection signals for anti-cheat (ACHT-01).** `connection_stats(conn)` gives
    `ConnectionViewStats`: frames observed, clamped, over the ceiling, too old and missing, firing
    steps and those from synthesised frames (a lag switch's burst), a recent clamp rate over about
    a second, and the newest ceiling. Clamping is per frame; escalation is anti-cheat's.
  - **Too old.** A lag past `netcode.max_rewind_ms` rewinds to the window's oldest tick and is
    counted: the shooter must lead the target (the delegated review's favour-cap ruling of
    2026-11-07). Rejection as too old is for part B's `HitClaim`s.
  - **No view time.** Before the warm-up (or before the client's render clock starts) the shots
    trace the live world and count a live fallback. After it, the connection's average lag stands
    in, clamped like any other (`Estimated`), so a client cannot pick the rewound or the live world
    shot by shot.
  - `view_at(physics, tick, view)` maps the server tick onto physics' own step count (the systems
    for tick `S` run before its physics step, so the rewind buffer's newest tick is `S − 1`) and
    returns physics' owned `RewoundView`. It refuses a world with no rewind history
    (`NetcodeError::NoRewind`) and a time outside the window or after `S − 1`
    (`OutsideRewindWindow`, which carries the view's whole tick rather than a `TickTime`, since
    the error type is `Eq`).
  - The server plugin refuses physics whose `physics.rewind_ticks` is under the window's ticks
    + 1 (16 at 250 ms and 60 Hz), so no shot falls back to live for want of history.
- **The server's hitscan in the rewound world.** `pawn_capsule` is hit-relevant in every game, so
  physics records pawns' poses (`physics.rewind_ticks`, 32 by default; 0 is the opt-out). Measured
  in `euc_gameplay_net`: one pawn is one 44-byte record a tick, and the buffer's 33 slots, side
  table and cached trees take 4.7 KB, against PHYS-19's memory pin. For a client-owned pawn's
  hitscan shots, `euc_gameplay_net` sets `euc_gameplay_weapons::HitscanView` (the rewound
  `SceneQuery` for that shooter) around the weapon step, and `trace_hitscan` traces in it.
  - When no view can be built or the connection has not warmed up, the shots trace the live world
    and `live_fallbacks` counts it. `HitscanView { query: None }` rejects a shooter's shots; part A
    does not use it.
  - The host's and bots' shots trace the live world, which is what they see.
  - The aim solve's target-point trace still reads the live world (part B).
- **Tests.**
  - `tests/lagcomp.rs` over a real physics world: a strafing target hit where the shooter saw it
    and not where it is; a backtracked view clamped to the band; a view past the window rewound to
    its oldest tick, and physics' window and the present refused; destroyed cover blocking a shot
    from before.
  - Unit tests: the ceiling from measurements with the lead held; the largest lag from connect
    clamped to the ceiling; a drift of half a tick a second stopped at the ceiling and shown in the
    connection's counts; a missing view time live until warm, then estimated; the band following a
    real change of lag; view lags round-tripping and bounded; a version 1 peer refused.
  - `euc_gameplay_net`:
    - `the_server_traces_client_shots_where_the_client_saw_them`: each frame's lag is its tick less
      the render tick; the server's estimate agrees with the client's within half a tick; the
      honest lag (10.5 ticks at 30 ms each way) sits 3.8 ticks under its ceiling; all 25 firing
      steps traced in a rewound view, none clamped or falling back.
    - `a_client_that_stops_sending_view_times_is_still_rewound`.
  - `a_hitscan_view_replaces_the_live_world_for_its_shooter` (`euc_gameplay_weapons`), and the
    rewind-window refusal in `install_refuses_full_physics_and_mismatched_rates`.
- **Notes from the review.** A separate server rewind setting (Valve's `sv_maxunlag`): done in
  part B as `netcode.server_rewind_ms`. Making the two view-time settings live when the plugin
  reads settings: not yet.

**Built (part B).** Hit claims on the input wire, verdicts, the client's trace at the drawn poses,
the aim solve where the shooter saw the world, and the hit-registration suite.
- **Input message v3** (`src/claim.rs`). After each frame's view lag, its hit claims: a presence
  bit, a 2-bit count less one (at most `MAX_CLAIMS_PER_FRAME`, 4), and per claim the weapon slot,
  the low 8 bits of the shot's sequence number, the target's `NetEntity` if any, the hit zone,
  and the origin less the shooter's position in centimetres (3 × 14 bits, ±81.91 m). Only the
  newest `CLAIM_REDUNDANCY` (3) frames of a message carry claims, so a claim rides in three
  messages; the server's buffer keeps one copy per tick, and a synthesised frame has none. The
  worst-case message grows from 725 to 861 bytes (limit 958). A v1 or v2 peer is refused at
  connect (`an_older_peer_is_refused`). The client's prediction pushes into the `ClaimOutbox`
  resource (a fifth claim in a tick is counted as dropped), and the plugin moves it into the
  tick's frame. `ServerInputs::claims` and `PredictionContext::hit_claims(world, entity)` give
  the server's systems the tick's claims.
- **The server's rewind window** (review of #373, delegated ruling of 2026-11-08).
  `netcode.server_rewind_ms` (100 to 450, default 350) is the server's window for shots and the
  favour cap; `LagCompensationConfig::server_rewind_ms` replaces its `max_rewind_ms`, and the
  install check reads it. `netcode.max_rewind_ms` keeps only the client's prediction history
  (50 to 250, default 250), and `netcode.max_favor_ms` is removed. `physics.rewind_ticks` goes from
  32 to 48 (350 ms at 128 Hz is 45 ticks plus the newest), with three settings rules tying it to
  the window at 128 Hz (0 still turns rewind off). Measured: one pawn's capsule at 49 slots is
  5.6 KB of rewind memory (`RewindStats::memory_bytes`, up from 4.7 KB at 33); PHYS-19's pin case
  of 16 players × 20 colliders is about 0.68 MB at 48 ticks, within its 1 MiB.
- **Verdicts** (`src/lagcomp.rs`). `HitVerdict::judge` compares a claim with the server's own
  result for the shot, in order: a view past the window is `Rejected(TooOld)`; an origin further
  than `netcode.claim_origin_tolerance_cm` (50, declared, not read yet) from the server's is
  `Rejected(OriginMismatch)`; the same target and zone is `Confirmed`, the same target in another
  zone `Adjusted`; a claimed target the server did not hit is `Rejected(NoHit)`; a server hit with
  no claimed target is `ServerOnly` (review of the plan, counted per connection); both missing is
  `Miss`. Damage always comes from the server's trace: a verdict changes nothing in the world.
  `note_verdict`, `note_unclaimed` and `note_unmatched` keep `VerdictCounts` overall and per
  connection (`ConnectionViewStats::verdicts`). A claim that matches no shot the server fired that
  tick is counted `unmatched` (the fabricated-claim signal for ACHT-01) and is a disagreement; a
  claim judged before the warm-up (`ViewCheck::Missing`, traced live) is counted `warmup` only.
  `agreement()` is Confirmed, Adjusted and Miss over the judged claims less TooOld and warm-up,
  plus the unmatched.
- **Gameplay** (`euc_gameplay_net`). On a shot's first prediction, the client traces at the drawn
  poses and sends a claim for each hitscan shot (its first pellet). The server records each
  pellet it traces (`euc_gameplay_weapons::HitscanTraces`, set around a client's weapon step),
  matches each shot's first pellet with the claim of the same slot and shot number, once, sends
  `HitResolved { shooter, weapon, shot_seq, claim, verdict, rewind_ms }` and counts it; a shot with
  no claim is counted `unclaimed`, with no event. A claim's target is the replicated entity hit
  (a hit-zone collider's owner), whether or not it takes damage, since a client's copy has no
  `DamageTaker`. This differs from the spec's API sketch: the claim carries no view time, fire
  time, direction or seed (the frame's view lag and the server's own step give them), and
  `ServerOnly` is a verdict of its own.
- **The drawn poses.** `trace_hitscan_drawn` (and `DrawnBodies`, taken once a tick) trace a body
  with a `VisualOffset`, and every `ChildOf` descendant of one (hit-zone colliders on bones), where
  it is drawn: the live world once with those bodies left out, then each alone with the ray moved
  into its simulated frame, the nearest hit winning. Bodies with no `VisualOffset` on themselves or
  an ancestor trace at their live pose (props, doors and NPCs that are not interpolated wait for
  NETC-17; since NETC-17, only bodies with a hit-relevant collider are traced where drawn). Each per-body cast is still a cast of the whole world, kept to that body's hits
  (review N3: a body-only cast needs a physics filter, not done).
- **Hit zones are rewound.** `euc_gameplay::hit_zone_collider` builds a hit zone's collider
  hit-relevant, and `gameplay.hit_zones` (before `physics.sync_in`) marks any `HitZoneCollider`'s
  collider hit-relevant, so physics records it and the server rewinds it with its owner.
- **Late claims.** When a duplicate frame arrives with claims and the stored copy has none (a
  frame past the newest three of an earlier message), the buffer keeps the claims (review N1).
- **The aim solve.** `euc_gameplay::solve_aim_with` takes the trace that finds the aim's target
  point; `pellet_line_in` runs it at the drawn poses on a client and in the shooter's
  `HitscanView` on the server (the shoulder probe stays in the live world), so an
  over-the-shoulder shot converges on the same point on both sides.
- **Tests.**
  - `tests/hitreg.rs` in `euc_gameplay_net`: pairs of players 8 m apart, the shooter still with
    the default over-the-shoulder rig firing a hitscan rifle with no spread at its target as
    drawn, the target strafing and turning (up to 0.7 rad either way); every pawn has a head, a
    hit-zone child above its capsule, on both sides.
    - The CI cut, `claims_agree_with_the_servers_rewound_trace` (4 players, 30 ms each way):
      every claim a hit, 100% agreement over 90 claims, none unmatched. Mutations: tracing the
      server's shots in the live world gives 60%; running the aim solve in the live world gives
      20%.
    - `a_strafing_head_is_hit_in_the_head_zone`: a client drawing 80 ms or more back (so the
      target is drawn about 0.25 m from where it is simulated); every claim confirmed in the
      head zone. Mutations: leaving the descendants out of the drawn poses gives 51% (the rest
      `ServerOnly`); a head collider not hit-relevant gives 0% (`NoHit`).
    - Turning targets do not catch a rotation error in the drawn mapping, since the capsule and
      head sit on the pawn's vertical axis; `a_drawn_trace_hits_targets_where_they_are_drawn`
      (`euc_gameplay_weapons`) does (review N4, part done).
  - `a_claim_sent_three_times_under_loss_is_judged_once` (10% loss): each shot judged once or
    counted unclaimed, one event per verdict, no shot judged twice;
    `a_claim_arriving_late_joins_its_stored_frame` (`input_pipeline.rs`).
  - The 16-player suite, ignored for its run time:
    `cargo test -p euc_gameplay_net --test hitreg -- --ignored --nocapture`. With 2% loss, at the
    default 350 ms window:

    | Round trip | View lag | Claims | Too old | Warm-up | Unmatched | Unclaimed | Agreement | Mean rewind |
    |---|---|---|---|---|---|---|---|---|
    | 60 ms | 11.9 ticks | 360 | 0 | 0 | 0 | 0 | 100% | 164 ms |
    | 100 ms | 14.9 ticks | 360 | 0 | 0 | 0 | 0 | 100% | 235 ms |
    | 150 ms | 16.5 ticks | 360 | 0 | 0 | 0 | 0 | 100% | 270 ms |

    The view lag is the round trip plus the interpolation delay and the input lead (about 6
    ticks), so every claim at these round trips is inside the window.
  - `HitVerdict::judge`'s rules and the counts (unit test); `a_drawn_trace_hits_targets_where_they_are_drawn`
    (`euc_gameplay_weapons`); the claim codec round trip and clamps; `a_claim_sent_three_times_is_taken_once`
    and the worst-case message (`input_pipeline.rs`).
- **Not done, for follow-ups.**
  - Making `netcode.server_rewind_ms`, `netcode.claim_origin_tolerance_cm` and the two view-time
    settings live when the plugin reads settings.
  - A body-only cast for each drawn body (N3): done in NETC-07 (`QueryFilter::only`).
  - For ACHT-01: transport's ack delay inflates srtt, so compare it with the arrival margin;
    ignore ceiling clamps at connect while srtt is still 0, or seed the ceiling from the
    handshake's RTT; a synthesised frame repeats the last lag (harmless).
  - Sub-tick fire times, the favour cap and the cover rule are NETC-07's.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 9, with `sixteen_players_hit_registration` run in `ci-logs/done-sweep/extra-b29.log` (360 claims, agreement 1.0000); record `reviews/done-sweep/NETC-06.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### NETC-07 Projectiles, favour cap and cover rule

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-06, NETC-14, GAME-39 | done |

**Goal.** Projectile lag compensation, a cap on how much the shooter is favoured, and the cover rule.

**Tests.** A target in cover longer than `cover_grace_ms` rejects; a legal sub-tick shot confirms.

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** Settings bounds enforced on the server.

**Built.** One PR, on the plan the Decision Maker approved (`reviews/netc07-plan-review.md`, with
its amendment on sub-tick fire).

- **The favour cap** is `netcode.server_rewind_ms` (NETC-06's ruling): hitscan and projectiles
  both rewind at most that far, and the cover rule's grace fits inside it.
- **Projectiles in the shooter's view.** A client's projectile weapon aims in its `HitscanView` on
  the server and at the drawn poses on the client, as hitscan does. At launch the server stores
  the shot's rewind on the projectile (`ProjectileRewind`, server only): its view lag in ticks
  behind the newest recorded tick once the tick's physics has stepped, within the window. The
  rewind stays the same for the whole flight. Each server step sweeps the live world with
  `QueryFilter::skip_rewound` (no hit-relevant movers) and a view `LagCompensator::view_back`
  that far behind, which holds only the statics and the rewound movers, and takes the nearer hit
  (`euc_gameplay_weapons::fly_projectiles_seen` with `ProjectileSight::Rewound`); each
  hit-relevant mover is in exactly one of the two. Views are built once per distinct rewind a
  tick. The client sweeps its predicted projectiles at the drawn poses
  (`ProjectileSight::Drawn`), which are the same distance behind. Movers that are not
  hit-relevant are swept live; NETC-17 settles the client side: such a body is traced at its
  newest pose on the client and live on the server, never at its drawn pose. Projectile hits carry no claim; each
  hit on a replicated target is counted (`VerdictCounts::projectile_hits` and
  `projectile_in_cover`, apart from the claims). Catch-up stays with NETC-10.
- **Physics** gains two filter fields, used through struct update everywhere:
  `QueryFilter::skip_rewound` (leave out hit-relevant colliders on bodies that are not static)
  and `QueryFilter::only` (one body). `only` also settles NETC-06's N3: each drawn body is now
  cast alone.
- **The cover rule.** `LagCompensationConfig::cover_grace_ms` (`netcode.cover_grace_ms`, 0 = off).
  The server plugin refuses a grace longer than `server_rewind_ms`, and a settings rule says the
  same. `LagCompensator::cover_views` builds the views for the newest recorded tick and each
  tick back through the grace, once a tick, shared by every shot (`CoverViews`, cached in
  `euc_gameplay_net` by the newest tick, since hitscan runs before the physics step and
  projectiles after it). A target is in full cover at a tick when every ray from the eye to its
  sample points (each of its hit-relevant colliders' centres, its own and its hit zones', where
  they were then) is blocked by fixed geometry: the statics as they stood then, which the rewind
  buffer keeps since PHYS-20 (cover destroyed since, hit-relevant or not, and statics built or
  moved since left out before then). Movers (`skip_rewound`) and props that are not hit-relevant
  never count.
  In cover at every tick is `Rejected(TargetInCover)`. It applies only to a shot rewound further
  than the grace. The eye is the shooter's at the input tick for hitscan and the projectile's
  position at the start of its impact step for a projectile. The check runs before damage: for
  hitscan through `HitscanView::cover` (a `CoverTest` that `fire_one` asks once per shot and
  target, whatever its pellets), and for a projectile in `euc_gameplay_net`'s step, which plays
  the impact without authority. The claim's verdict is `Rejected(TargetInCover)`, counted per
  connection and left out of `agreement()` as `TooOld` is. The rule takes a hit's target as the
  hit zone's owner or the entity, damageable or not (`euc_gameplay_weapons::hit_owner`).
- **Spawn expiry** (NETC-14's note). A predicted spawn now expires once the server has been
  heard a window past its tick (`ReplicationClient::server_tick`), so at a round trip longer
  than the window a genuine spawn waits for its entity; before anything is heard, the window.
- **Sub-tick fire.** By the amendment: each frame's view time stays the render tick the client
  drew when it built the frame, in 1/16 ticks, interpolated between recorded ticks. The view time
  at the trigger press, with the client recording the render tick at the press, is NETC-18.
- **Settings.** `netcode.cover_grace_ms` is 0 to 450 (phase 3) with help on what counts as cover;
  the rule `cover_grace_ms ≤ server_rewind_ms`; the `physics.rewind_ticks ≥ 33` rule is keyed on
  `server_rewind_ms ≤ 250`; `server_rewind_ms`'s help ends "Changes need human review." None of
  these is read from settings yet: `NetcodeConfig::lag_compensation` carries them.
- **Tests.**
  - `euc_gameplay_weapons/tests/projectile_sight.rs`: a rewound mover is hit where the shooter
    saw it; a projectile passes where a mover is now but was not then; fixed geometry nearer
    than a rewound mover stops it; hit-relevant cover destroyed since still stops it in the
    shooter's past. Since PHYS-20 a projectile also stops on a destroyed static that is not
    hit-relevant, when it stood at the view time, as hitscan and the cover rule do. Mutation: sweeping the live world without `skip_rewound` fails the second.
  - `euc_physics/tests/rewind.rs`: `query_filters_leave_out_rewound_movers_or_keep_one_body`.
  - `euc_netcode/tests/lagcomp.rs`: a target in cover longer than the grace is refused; one that
    reached cover within the grace is not, after 4 rays; the rule is off at 0 and a mover between
    is not cover; destroyed cover counts for the ticks it stood; a view time between ticks is kept
    inside the band and the ceiling and clamped outside them. `tests/plugins.rs`: a grace past the window is refused at install.
  - `euc_gameplay_net/tests/cover.rs` (50 ms each way, drawn 80 ms back, rewinds of about 17
    ticks, 100 ms grace): the server moves the target behind a wall; a hitscan shot processed 8
    ticks later is `Rejected(TargetInCover)` with no `Damaged`, and with the rule off the same
    shot is confirmed and damages; a rocket in flight when the target moves, landing about 9 ticks
    later, does no damage, and with the rule off it does. Mutation: applying damage despite the
    rule fails the hitscan case.
  - `euc_gameplay_net/tests/hitreg.rs`: `a_shot_between_ticks_is_confirmed_in_its_zone` (every
    view time between ticks, each confirmed in the body zone).
  - `euc_netcode/tests/prediction.rs`: `a_shot_at_a_long_round_trip_is_confirmed_not_expired`
    (320 ms round trip). Mutation: expiring on the window fails it with 8 expired.
  - Bench, ignored: `bench_cover_rule_16` (16 clients on full auto, each landing a hit a tick, a
    quarter of the targets long behind the wall, 100 ms grace at 60 Hz): 40 rays and 0.03 ms a
    tick (release, this container), against a target of about 80 rays. It gives each target one
    collider; a real pawn with hit zones is about 260 rays.
- **Known limits** (review of #374), for NETC-18's note: the cover rule's statics are the live
  ones, so a destroyed static that is not hit-relevant is forgotten, and a static built or
  teleported inside the grace counts as cover at every tick (a hit refused wrongly).

> **From NETC-14's review (PR #362).**
> - A confirmed spawn changes `Entity`: the server's entity replaces the local one, reported in
>   `ReconcileReport::spawns_matched`. Long term, replication binds the server's net id to the
>   existing local entity (a `ReplicationClient` map rebind), so a confirmed spawn keeps its
>   `Entity`. NETC-16 took the other half: a match adopts the server's entity in place, with the
>   copy's history and no rollback. The `Entity` still changes at a match. The map rebind is still
>   open here, for keeping one `Entity` so presentation and gameplay references survive a match
>   without following `spawns_matched`.
> - From NETC-16's review (PR #368): a predicted spawn with a body is not adopted (the physics
>   history is kept by body, not by entity). Adopting one needs a body-keyed rebind in the physics
>   snapshot, when a predicted spawn with a body exists.
> - Expiry is the rewind window (250 ms at 60 Hz). Above about 250 ms RTT a genuine spawn expires
>   before its server entity arrives and then reappears unmatched: key expiry off the server tick
>   heard (spawn tick plus a margin), with a floor of the RTT.
> - A predicted despawn of a replicated entity that the server neither confirms nor overrules
>   waits for ever (an unchanged component may never be sent again): bound the wait.
> - Projectiles count against REPL-24's limit of 8 owned entities a tick, beside pawns and
>   weapons; a larger burst delays matching.

> **From NETC-05's review (PR #370).** Projectile favour and rewinds use the view time the client
> saw, `InterpolationClock::render_tick()`, and the client's trace tests drawn poses: see NETC-06's
> note.

> **From NETC-06's review (PR #373).** The favour cap is `netcode.server_rewind_ms` (default 350),
> the same key as the server's rewind window: `netcode.max_favor_ms` is gone, and projectile favour
> uses `server_rewind_ms` too (`LagCompensationConfig::server_rewind_ms`).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 11, with `bench_cover_rule_16` run in `ci-logs/done-sweep/extra-b29.log` (median 0.300 ms); record `reviews/done-sweep/NETC-07.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### NETC-08 Agent surface and net captures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | NETC-06, NETC-18 | done |

**Goal.** `netcode.*` tools (prediction stats, hit traces) and `.mnetcap` captures for bug reports.

**Tests.** Contract tests.

**Done when.** `cargo test -p euc_netcode -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Captures contain no tokens.

**Built.** Provisional on: NETC-06 and NETC-18 (both `done`). One PR, on the plan the Decision Maker
ruled (`reviews/netc08-plan-review.md`: `netcode_*` names with a Resolution note, `hitreg_scenario`
to NETC-19, binary plus zstd with the RON form left Open, captures allowed in a shipping client).
- **Captures** (`src/capture.rs`). `NetCapture`, in the client plugin's state, is a ring of
  `CAPTURE_TICK_BYTES` (4 KiB) slots, `netcode.capture_seconds × tick rate` long (2.4 MiB at 10 s
  and 60 Hz), allocated at install. Each predicted tick writes the tick, a flags byte, the
  clock-sync sample, the input frame's wire bytes, the reconcile report's six counts and largest
  error, the predicted components at that tick (`Erased::capture_predicted`, the codec's bytes
  keyed by net id and `name_hash`) and the server states reconcile compared since the last record
  (`PredictionClient` keeps them in a fixed buffer at reconcile time, before it clears them).
  Entries go through `RecordWriter::list`, which rolls an entry back whole when it does not fit and
  flags the record `RECORD_TRUNCATED`. `RECORD_SNAP` marks a record after a reconcile whose largest
  error passed `snap_distance_m`; `NetcodeClient::snap_seen(clear)` reports it. The file is
  `MNETCAP\0`, version 1 (`u16`), then one zstd frame at level 3 through `euc_compress` holding the
  header (tick rate, schema hash, `CARGO_PKG_VERSION` capped at 64 bytes, the component name
  table, first and last tick) and the records oldest first. `read_capture` and `read_body` decode
  it (a reader caps the body it inflates), and `CaptureFile::dump` writes one line a record.
- **Setting.** `netcode.capture_seconds` (Int 0 to 30, default 10, `live: true`) in
  `prediction-lag-compensation.settings.ron`, read by `NetcodeConfig::apply_settings` at install
  and `NetcodeClient::apply_settings` live: a new length reallocates the ring once and the same
  length does nothing (`CaptureStats::resizes`); 0 frees it and records nothing. Deviation from the
  ruling: it asked for scope Client, which the settings format does not have (Game, Project,
  Studio, Session), so the scope is Game. The help text says the engine never sends a capture.
- **Cost.** 3.2 µs a recorded tick in release, over 496 ticks of the two-pawn duel (this
  container, timed around the record call and then removed); allocation-free (`tests/alloc.rs`).
- **No secrets.** A capture holds only the netcode records above. The duel test scans the file
  and the decompressed body for the server's and client's keys, the sealed connect token, the
  join data, both addresses (bytes in both orders and as text) and the connection ids (as text and
  as a net id). The connect nonce is left out of the scan: it is public, and the test's nonce is
  mostly zeros.
- **Surface** (`src/surface.rs`, `tools` feature over optional `euc_agent_surface` and
  `serde_json`). `NetcodeSurface::with_client`, `with_server`, `with_endpoint` and
  `with_capture_dir`; tools `netcode_clock`, `netcode_buffers`, `netcode_prediction`,
  `netcode_hit` (`world.read`), `netcode_inject_latency` (`net.simulate`, a new `Permission`
  appended last so token bits keep their places) and `netcode_capture` (`capture`, writing
  `<dir>/<name>-<first>-<last>-<n>.mnetcap`). Each refuses with `not_found` when nothing of its
  kind is attached. The server gains `NetcodeServerPlugin::handle()` (`NetcodeServer`:
  `connections`, `buffer`, `inspect`, and `hits_at` with `tools`) and the client
  `NetcodeClient::capture`, `capture_status`, `snap_seen` and `input_status`. `euc_engine_mcp`
  turns `tools` on and registers the surface with nothing attached.
- **Hit log, tools only.** The server's `HitLog` (120 ticks × 32 rows, dropped rows counted) is
  filled from `HitResolved` in the server's `NetSend` callback and exists only with `tools`:
  `cargo tree -p euc_netcode -e normal` without it has no `euc_agent_surface`, and
  `a_build_without_tools_keeps_no_hit_log` builds only without it.
- **Tests.** `tests/plugins.rs`: `a_capture_of_the_duel_matches_its_golden_and_holds_no_secret`
  (120 records over two seconds, predicted states equal to the client's history, more than 100
  records with server states, the decoded dump against `tests/golden/duel.mnetcap.txt` with the
  build set to `golden`, `EUC_BLESS=1` to rewrite it, a second duel identical, and the secret
  scan), `capture_seconds_is_read_live`, and with `tools` the surface's contract, its refusals
  with nothing attached and with only `world.read`, and each tool read from a running duel.
  Unit tests in `capture.rs`: a compressed round trip keeping the last seconds, a tick past its
  slot, a resize, bad files. `tests/alloc.rs`: 1200 records allocate nothing, and length 0 records
  nothing. `euc_engine_mcp/tests/contract.rs`:
  `the_netcode_tools_are_listed_and_refuse_with_nothing_attached`.
- Still open: `netcode_hitreg_scenario` (NETC-19); attaching a capture to a bug report (the
  game's flow, which reads `snap_seen`); the RON form (Open in the spec).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 14, with `a_build_without_tools_keeps_no_hit_log` run in `ci-logs/done-sweep/extra-b29-2.log`; NETC-18 added to its Depends on, which it is Provisional on; record `reviews/done-sweep/NETC-08.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### NETC-09 Rollback sessions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | NETC-03, ECS-23 | todo |

**Conditions (PR 1087 ruling, 2026-12-15, `reviews/p4-architect-questions-2026-12-15-ruling.md`).** Each binds this WP:
- **P2P is a 2-player relay in the host, approved,** with authentication from TRAN-47 (Noise IK
  for listen servers). Until TRAN-47 lands, `PeerToPeer` runs only on loopback and dev tokens,
  `netcode.rollback.topology`'s `p2p` choice stays without `live: true`, and the host's relay has
  no authority: it forwards and compares checksums, never decides a frame.
- **`RollbackHello` compares four things:** the wire version, the input schema hash, the session
  config (`RollbackConfig`'s fields) and a simulation identity (a hash the game supplies of its
  schedule and rules); any mismatch refuses the session.
- **`RollbackLink::recv` does not allocate per message:** it fills a caller's buffer
  (`fn recv(&mut self, buf: &mut [u8]) -> Option<(u8, usize)>`), and a test counts no
  allocation in the steady state.


**Scope.** `RollbackSession` for small deterministic games, separate from the shooter path. Gate:
checksum test; a person reviews the determinism requirement. `VehicleSounds` (AUD-07) puts an `AudioEmitter` on a vehicle that is heard, and
`capture_world` refuses a component that its set does not list: list it, or say that such a world is not given to `VehicleSounds`.

**Spec.** Task slicing step 8.

**Goal.** A game whose whole simulation is small and deterministic (fighting, arcade, sports, the
P1 game if it adds online play) runs 2 to 8 players in GGPO-style rollback: every player
simulates every frame with the others' inputs predicted as their last, keeps a whole-world
snapshot a frame, and on a late real input restores and re-simulates up to
`netcode.rollback.max_frames`. Checksums of confirmed frames, exchanged every
`netcode.rollback.checksum_interval` frames, catch a desync within one interval. Nothing in the
shooter path (prediction, reconcile, lag compensation) changes or is used. Expanded from the
outline against `main` at `2b25b29c7`.

**Read first.** Module spec: Rollback mode, What to build item 19, the Rust API's rollback block
and `NetcodeError`, the settings table (`netcode.rollback.*`), the budget row `bench_rollback_8`,
Acceptance and Test plan rows for rollback, and the GGPO and `backroll` rows of the third-party
table (reference only, never a dependency). `euc_ecs`: `world_rollback.rs` (`WorldRollbackSet`,
`capture_world_into`, `restore_world`, `WorldRestore`, `timeline`), `World::state_view_ron` and
`state_hash`, `ExecutorMode`, `run_schedule`. `euc_math::det` (`set_strict`, `is_strict`).
`euc_input::frame` (`InputFrame`, `write_redundant`, `read_redundant`, the schema hash).
`euc_transport` (`Endpoint`, `loopback_pair`, `LoopbackNet`, channels). In `euc_netcode`:
`faults.rs` (the loopback fault model the prediction tests use) and `channels.rs`.

**Change.**
- `euc_netcode`: new `rollback/` module (`session.rs`, `link.rs`, `relay.rs`, `wire.rs`), behind
  no feature; it links nothing the shooter path does not already link (`euc_ecs`, `euc_input`,
  `euc_math`, `euc_transport`), and no async runtime.
- **Session.** `RollbackSession::new` refuses `NotDeterministic` unless the world's executor is
  `ExecutorMode::Deterministic` and `euc_math::det::is_strict()` is true; this is the
  determinism requirement a person reviews. It takes the game's `WorldRollbackSet` (the spec's
  signature has none; the set is what makes the snapshot whole) and preallocates a ring of
  `max_rollback_frames + 1` `WorldSnapshot`s, filled by `capture_world_into` before each frame is
  stepped, so the steady state allocates nothing.
- **Inputs.** Local input for frame `f` is added with `add_local_input` and scheduled for
  `f + input_delay_frames`. Each frame's inputs reach the world as the `RollbackInputs` resource
  (frame, one `InputFrame` a player, a predicted mask), written by the session before every step
  and re-simulated step; the game's systems read it and never the device. A missing remote input
  is predicted as that player's last real one (none: the default frame). When a real input
  differs from the prediction, the next `advance` restores the earliest differing frame's snapshot
  and re-steps to the present with `world.run_schedule()`. A real input that matches changes
  nothing.
- **Stall and pacing.** If the oldest unconfirmed frame is `max_rollback_frames` behind, `advance`
  steps nothing and reports `stalled`. Each input message carries its sender's newest frame, and
  `RollbackReport::frame_advantage` (local frame less the average of the remotes', over the last
  second) tells the game to wait a frame when it is ahead by more than one; the session never
  sleeps or owns the loop.
- **Checksums.** A frame is confirmed when every player's real input for it has arrived and it
  was stepped with them. When a confirmed frame is a multiple of `checksum_interval`, the session
  hashes its state (`World::state_view_ron` and FNV-1a 64, the hash every determinism check in
  the engine reads) and sends `(frame, hash)`. The text is kept until every remote's hash for that
  frame has arrived (at most two intervals' texts). A different hash stops the session:
  `advance` returns `Desync { frame, local, remote }`, and `desync()` gives a `DesyncInfo` with the
  frame, the player, both hashes and the local state text, which `write_dump(dir)` writes as
  `rollback-desync-<frame>-p<player>.ron`; each player writes its own, and an agent diffs them.
- **Link.** `RollbackLink` is the session's only view of the network: `send(to, bytes)` and
  `recv`. `LoopbackRollbackNet::new(players, faults)` links N sessions in one process with the
  loopback fault model (delay, jitter, loss, reorder). `RelayedLink` runs over one
  `euc_transport` client connection to a `RollbackRelay`, a small server type that forwards each
  input message to the other players and checks every checksum it forwards (it never simulates);
  it is `RollbackTopology::Relayed`, the settings default. `RollbackTopology::PeerToPeer` is the
  same relay run inside one player's process with the others connecting to it, limited to 2
  players here (the host's own link is loopback); direct mesh links and NAT traversal are not
  built.
- **Wire.** One unreliable message per frame a player: version, frame, ack (newest frame received
  from each player), the last `input_delay_frames + 3` input frames through
  `InputFrame::write_redundant`, and any pending `(frame, hash)` pairs. The input schema hash is
  checked at session start (`RollbackHello`, reliable); a mismatch refuses the session.
- Settings already exist and stay as declared; this WP reads `netcode.rollback.input_delay`,
  `max_frames`, `checksum_interval` and `topology` through `RollbackConfig::from_settings` and
  makes them `live: true` (read at session start, never mid-session). No new setting.
- No new crate and no third-party dependency.

**API.**

```rust
// euc_netcode::rollback
pub struct RollbackConfig {
    pub players: u8,                 // 2..=8
    pub input_delay_frames: u8,      // 0..=3
    pub max_rollback_frames: u8,     // 1..=8
    pub checksum_interval: u16,      // frames, 1..
    pub topology: RollbackTopology,
}
pub enum RollbackTopology { PeerToPeer, Relayed }
pub struct RollbackInputs { pub frame: u64, pub inputs: Vec<InputFrame>, pub predicted: u8 }
pub struct RollbackReport {
    pub frame: u64, pub stepped: u32, pub rolled_back: u32, pub stalled: bool,
    pub confirmed: u64, pub frame_advantage: f32,
}
pub struct DesyncInfo { pub frame: u64, pub player: u8, pub local: u64, pub remote: u64, pub local_state: String }
pub trait RollbackLink { fn send(&mut self, to: Option<u8>, bytes: &[u8]); fn recv(&mut self, buf: &mut [u8]) -> Option<(u8, usize)>; }

impl RollbackSession {
    pub fn new(cfg: RollbackConfig, local: u8, world: &World, set: WorldRollbackSet,
               link: Box<dyn RollbackLink>) -> Result<RollbackSession, NetcodeError>;
    pub fn add_local_input(&mut self, player: u8, frame: InputFrame) -> Result<(), NetcodeError>;
    pub fn advance(&mut self, world: &mut World) -> Result<RollbackReport, NetcodeError>;
    pub fn desync(&self) -> Option<&DesyncInfo>;
    pub fn stats(&self) -> RollbackStats; // frames, rollbacks, frames re-simulated, longest rollback, stalls, checksums compared
}
```

`advance` drops the spec's `tick_schedule` argument: the world owns its `Tick` schedule
(`World::run_schedule`). Both deviations from the spec's signatures are recorded in the spec's
Implementation status.

**Steps.**
1. `wire.rs`: the message and hello, with round-trip and malformed-input unit tests (no panic on
   any byte string; a fuzz target beside the input frame's).
2. `session.rs` on a `LoopbackRollbackNet`: inputs, prediction, restore and re-step, stall,
   confirmation, checksums, desync.
3. `relay.rs` and `RelayedLink` over `euc_transport`'s loopback pair, then `PeerToPeer` as the
   in-process relay.
4. The P1-scale fixture and `bench_rollback_8`; docs.

**Tests** (`euc_netcode/tests/rollback.rs`, on the P1-scale world ECS-23's `bench_world_rollback_8`
builds, its systems reading `RollbackInputs`):
- `two_players_on_a_clean_link_never_roll_back` with input delay 2 and one-frame latency.
- `a_late_input_rolls_back_and_matches_a_run_that_had_it_on_time`: every player's state hash at
  every confirmed frame equals a single-process reference run fed all inputs on time, over 600
  frames at 5 % loss with jitter, for 2, 4 and 8 players.
- `a_rollback_past_the_window_stalls_and_resumes`.
- `a_divergent_system_is_caught_within_one_checksum_interval` (the spec's Test plan row): one
  player's world runs one extra system that nudges one component from frame 100; both sessions
  report `Desync` at the first checksummed frame at or after 100, and the dumps differ in that
  component only. A clean run of the same length reports none.
- `a_world_not_in_deterministic_mode_is_refused` (parallel executor; strict maths off).
- `mismatched_input_schemas_refuse_the_session`.
- `the_relay_forwards_and_checks_and_never_simulates` and the 2-player `PeerToPeer` run over
  `euc_transport` loopback.
- `tests/alloc.rs`: 600 frames with rollbacks allocate nothing in `advance` outside the checksum
  frames.
- Bench `bench_rollback_8` (one restore and eight re-stepped frames with captures, the P1-scale
  world): budget 2 ms, limit 4 ms, measured in release and written in the Implementation status.

**Settings.** `netcode.rollback.input_delay`, `netcode.rollback.max_frames`,
`netcode.rollback.checksum_interval` and `netcode.rollback.topology` become `live: true`.

**Done when.** `cargo test -p euc_netcode`; `cargo bench -p euc_netcode --bench rollback` inside
budget; `cargo run -p xtask -- ci`.

**Review.** Networking code: a person reviews it. A person reviews the determinism requirement
(the deterministic executor and strict maths, refused otherwise), and whether `PeerToPeer` as a
relay inside one player's process is the right first meaning of that topology.

**Follow-ups to add on review.** Direct peer links with NAT traversal for more than 2
`PeerToPeer` players; a `netcode_rollback` agent tool (stats and the desync dump); spectators
fed confirmed inputs.

### NETC-10 150-player benches and owned vehicles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | NETC-07, VEH-14, NETC-13 | todo |

**Scope.** `bench_rewind_150x60` and `bench_rewind_48x128` inside budget; adaptive buffers; projectile
catch-up; owned vehicle prediction.

Carried from PHYS-06d (`reviews/physics-vehicles-recut-ruling.md`, 1): the cost of a rewound view on a grid
world at 150 players (0.7 µs a view inside a region and 1.5 µs on a corner of four, at 16 players).

**Tests.** The `good_wifi` bot soak measures the budget row "Misprediction visible snaps
(> 5 cm) ≤ 1% of corrections".

> **From NETC-13's expansion review.** The predicted tick still allocates: `update_predicted`'s
> `Vec`s, `holding()`, and moving `PhysicsWorld` out of and back into the world each `predict`.
> No KERN-10 no-allocation test covers the server path. Make both paths allocation-free here.

> **From ACHT-02's review (PR #390).** When netcode accepts 128 Hz, run `euc_gameplay_net`'s
> `a_two_minute_soak_of_eight_bots_is_clean` (`tests/anticheat.rs`) at 128 Hz with the same pass
> conditions: 0 movement and fire-rate findings at `Review` or above, 0 `Restrict`, and every
> discontinuity stamp explained by the script's respawns and warps. ACHT-02 could not run it
> networked, because netcode refuses any rate but 60 Hz until P6.

> **From NETC-14's review (PR #362).** Once any spawn has happened, three more `QueryState`
> builds allocate every tick: two in `PredictionClient::predict` (`expire_spawns`, and
> `update_predicted`'s local keys) and one in `reconcile` (`matched_spawns`). Cache the
> `QueryState`s, as `VisualDecay` does, or guard them with a pending count.

> **From NETC-13's PR #341 review.** Also here:
> - The server's arrival tick treats the poll time as the start of the tick.
> - `PhysicsPlugin`'s public `step_mode` field breaks struct literals of the plugin: add a
>   constructor note or make it `#[non_exhaustive]`.
> - `ServerInputs` is re-boxed and its frames cloned every server tick.

> **From GAME-38's review (PR #365).** The weapon step allocates on every predicted and resimulated
> tick: it collects the predicted pawns and weapons into `Vec`s, `WeaponStep.shots` is a `Vec`, the
> ledger's `ledger_begin` collects the weapons it decides, and the `WeaponLibrary` is removed and
> reinserted as a resource around the step. `follow_weapons` cloned the library every frame (now
> borrowed). Make the step allocation-free with the rest of the predicted tick. From GAME-39's
> review (PR #366): `gameplay_net.projectiles` collects three `Vec`s on every tick with a live
> projectile, re-simulated ticks included.

**Spec.** Task slicing step 9; Evolution path v2.

### NETC-11 v3: 128 Hz pockets and handoff

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | NETC-10, REPL-16 | todo |

**Scope.** 128 Hz in the densest pockets with 150 players; prediction survives shard handoff by
input replay.

**Spec.** Evolution path v3.

### NETC-12 `#[predicted]` derive

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | NETC-03 | done |

**Goal.** `euc_netcode_macros` derives `PredictedComponent` from `#[predicted]` and per-field
`#[predict(tolerance = ..)]`, and writes the `predicted` reflection attribute replication reads.

**Tests.** The derive matches a hand-written impl; `compile_fail` doctests for a non-`Copy` type,
a bad tolerance, and a field without a codec step.

**Done when.** `cargo test -p euc_netcode -p euc_netcode_macros`; `cargo run -p xtask -- ci`.

**Review.** No tolerance below the field's codec step.

**Built (review).** `euc_netcode_macros` (new, L3; `layers.ron` gains the crate and the
`euc_netcode` → `euc_netcode_macros` peer edge, which needs the architect's approval) and
`euc_netcode`'s re-export, `PredictedPose` and `tests/derive.rs`; reflection stores the new
namespaces (`euc_reflect_macros/src/foreign.rs`).
- The derive is `#[derive(PredictedComponent)]` with `#[predicted]` on the type, as replication's
  is `#[derive(Replicated)]` with `#[replicated]` (the REFL-04 ruling: an attribute macro after
  `derive(Reflect)` cannot add to reflection's output). Reflection stores `predicted`,
  `predicted.<k>` and `predict.<k>`, and declares neither as a helper.
- The step is the wire's: `(max - min) / (2^bits - 1)` from transport's key table, so a field
  with `precision = 0.01` over 128 m has a step of about 0.0078. Only an `f32` with `range` and
  `precision` or `bits` has one. Refused: a tolerance below the step, a tolerance on a field
  without one, a quantised field with no tolerance (an exact compare would always roll back),
  a tolerance on a skipped field, and anything but `tolerance` in `#[predict]`. A `#[net]` that
  transport refuses adds no second error here.
- `#[predicted(pose)]` makes `visual_error` `Some(PredictedPose::pose_error)` and `body_pose`
  `PredictedPose::pose_body`; the names differ from the trait's so a type implementing both has
  no ambiguous call. Without `pose` both are `None`.
- Enums compare by `==`, take no `#[predict]`, and refuse a quantised variant field.
- The trap, documented: a field whose own type quantises inside its `NetCodec` has no step
  the derive sees, so it compares by `==` and rolls back every tick until REPL-25. *(REPL-25,
  review: with `#[replicated(owner_exact)]` the owner gets it exact.)*
- Tests: NETC-03's scene (`tests/prediction.rs`) runs on the derived pawn. The derived pawn
  equals the hand-written `matches` (kept in `tests/derive.rs`) on 20,000 generated pairs, most
  at or near the tolerance edges; the pose calls delegate; reflection holds the attributes;
  `compile_fail` doctests for a non-`Copy` type, a tolerance below the step and a field with no
  step; 11 macro tests for every error.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 3, with the architect's `engine/layers.ron` sign-off for `"euc_netcode_macros": 3` cited from `reviews/netc12-pr339-review.md`:43, its condition cleared at :121 to :128; record `reviews/done-sweep/NETC-12.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### NETC-13 Netcode kernel plugins

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | NETC-03 | done |

**Goal.** `NetcodeClientPlugin` and `NetcodeServerPlugin` run netcode in the frame: the
`NetReceive` and `NetSend` systems, the `ClockSync` feed (`take_timing_report`, then
`on_server_report`, `advance` and `apply`), the `describe_layout` log on
`Disconnected(LayoutMismatch)`, each input message's `arrival_tick` from `Packet.received_at`,
and on the server the input take by `Owner` and the timing report into the owner slot before
`NetSend`. The From NETC-01 and From NETC-02 notes under NETC-03 give the order. It draws
NETC-04's smoothing through physics' render-only `VisualOffset`.

> **Resolution (delegated review, 2026-11-06)** of the expansion
> (`reviews/netc13-expansion-review.md`):
> - Kernel: `PhaseContext::request_time_scale_nudge` records into a kernel `ClockRequests`;
>   `App` applies it through `nudge_time_scale` after the phase, effective at the next
>   `advance`.
> - Physics: `PhysicsPlugin::with_step_mode(StepMode::External)` keeps `physics.step` as a
>   do-nothing anchor (`PhysicsWorld::step_mode`). The client plugin refuses `Full`. On the
>   server, `netcode.server.before` runs after `physics.sync_in` and before `physics.step`, and
>   `netcode.server.after` runs after `physics.step` and before `physics.sync_out`.
> - The client predicts from its `Tick` callback at `NETCODE_TICK_ORDER` (-10), before the world
>   schedule (order 0).
> - On every client tick, kinematic proxies reach their targets.
> - Lock order: replication core → netcode state → world → endpoint → events.
> - Prediction `dt` is the unscaled `1 / rate`. Install is refused when `tick_hz`, the kernel
>   rate and the physics rate differ.
> - Input: the `InputSource` trait (`fill(&InputRequest, &mut InputFrame) -> bool`). It is
>   called once per predicted tick, never on `Hold`. `false` pushes a neutral frame.
> - Drawing: `VisualOffset` and `drawn_transform` sit beside `WorldTransform`, and simulation
>   never reads them. Netcode writes the offset for predicted entities. `euc_char_render`
>   extraction draws `drawn_transform`.
> - Both offset components live as long as `Predicted`. Decay is a typed query in `Extract`
>   (order -100) on `FrameTime.dt`, with no insert, remove or allocation.

> **From NETC-04's review.** `decay_visual_offsets` collects a `Vec` a frame and inserts and
> removes the component as offsets come and settle. NETC-13 makes it allocation-free (a scratch
> buffer) with no insert or remove churn (keep the component on predicted entities and settle it
> to zero).

> **From NETC-12's review.** "Exactly one predicted component of an entity carries its pose" is
> per entity, so the derive cannot check it. Reconcile warns once, as a debug check, when two
> predicted components of one entity both return a `visual_error` or a `body_pose`.

**Tests.** One server and two clients in kernel loops on loopback: the lead settles, predicted
ticks advance through `Step`, `Resync` and `Hold`, and a pawn is predicted with no added input
delay.
- The drawn transform of a corrected pawn equals its simulated pose plus its offset, through
  `euc_char_render`'s `extract` into a `RenderWorld`.
- A steady frame of decay allocates nothing and inserts or removes nothing.
- NETC-03's scripts run through the plugins, with the world schedule running `sync_in` and
  `sync_out`, and re-simulate bit-identically.
- A client nudged to 1.05 predicts bit-identically to one at 1.0.
- The server schedule order is sync_in, before, step, after, sync_out.
- Install refuses `Full` on a client and mismatched rates.
- Edges in a `Hold` tick arrive in the next predicted frame.
- With nothing predicted, a proxy's body follows replication.
- A nudge requested in `NetReceive` changes the next frame's `advance` and is clamped.

**Done when.** `cargo test -p euc_netcode -p euc_physics -p euc_kernel -p euc_char_render`;
`cargo run -p xtask -- ci`.

**Review.** The order of systems matches the notes; no async runtime; no `euc_renderer` →
`euc_netcode` edge; no simulation path reads `VisualOffset`.

**Built (review).** `euc_netcode/src/plugin.rs`, `tests/plugins.rs` and `tests/alloc.rs`, with
the kernel's `ClockRequests`, physics' `StepMode`, `VisualOffset` and `drawn_transform`, ECS's
`World::add_system_between`, transport's `TransportPlugin::poll_time`, replication's
`ReplicationPlugin::host` and the host's accessors, and `euc_char_render`'s extraction of the drawn
pose. No `layers.ron` change.
- **Client.** `NetcodeClientPlugin::new(&replication, prediction, schema, source, config)`
  installs the prediction sink and refuses a non-client replication plugin, physics missing or in
  `Full`, a layout without the `input` channel, and rates that differ; `install` checks the
  kernel's rate. `NetReceive` (order 20, after replication's): the scale the kernel ran with,
  the timing report (`on_server_report`, `ack_through`), `reconcile`, then
  `request_time_scale_nudge(wanted_scale())`; the `describe_layout` warning on
  `Disconnected(LayoutMismatch)`. `Tick` at `NETCODE_TICK_ORDER` (-10): `advance`; on `Hold`
  the kinematic proxies step (`step_subset` with no predicted body) and the source is not asked;
  otherwise a neutral frame, `InputSource::fill`, quantised, into the history, and `advance`.
  `NetSend` (order -20, before transport's flush): the input message. `Extract` (-100):
  `VisualDecay` on `FrameTime.dt`. `NetcodeClient` is the handle for tools and tests.
- **Server.** `NetcodeServerPlugin::new(&replication, prediction, schema, poll_time, config)`
  refuses physics in `External` (a server world that never steps);
  `with_host_input` for a listen server's own pawn. `NetReceive` (20): each input message into
  its connection's `ServerInputBuffer`, its arrival tick from `Packet.received_at` against the
  poll time. `Tick` (-10): each buffer's `take` into the `ServerInputs` resource. The world
  schedule's `netcode.server.before` and `netcode.server.after` (`add_system_between`) run
  `PredictionServer` around `physics.step`. `NetSend` (-20): the timing report into the owner
  slot.
- **Drawing.** `NetVisualOffset` and physics' `VisualOffset` are attached and detached with
  `Predicted`; `smooth` adds in place and `VisualDecay` (a cached typed query) settles both to
  zero. `decay_visual_offsets` stays as a one-shot wrapper.
- **Debug check (NETC-12's review).** Reconcile warns once, in debug builds, when two predicted
  components of one entity both return a `visual_error` or a `body_pose`.
- **Tests.** `tests/plugins.rs` runs one server and two clients, each an `App` with the
  transport, replication and netcode plugins over the loopback link with a 30 ms conditioner.
  Over two settled seconds the lead varies by under two ticks and stays within two ticks under
  its target (the estimate reads about a frame low because a report waits for the client's next
  frame), the clock runs at 1.0 and nothing rolls back. The source is asked once per `Step` or
  `Resync` and never on `Hold`; a press sampled in a held tick goes out with the first predicted
  frame; each own pawn moves on its tick's own frame; re-simulation from ten ticks back is
  bit-identical; and both clients' predictions match the server at its tick. A teleport on the
  server is drawn through `VisualOffset` (drawn = simulated + offset every frame) and eases to
  zero. At 5% loss each way the clients roll back through the plugins and still match the
  server at its tick. Install refuses `Full` on a client, `External` on the server and
  mismatched rates; the server schedule order is checked; with
  nothing predicted the proxies reach their targets every frame, `Hold` frames included.
  `tests/alloc.rs`: 600 steady decay frames allocate nothing and change no archetype. The kernel
  test covers a nudge from `NetReceive` (applied after the phase, clamped), and
  `euc_char_render`'s `extraction_draws_the_visual_offset` the extraction.
- **Deviations.** The nudged client is checked against the server (every tick it still holds
  matches at wire precision, with no rollback over two seconds at 1.05, on
  `deterministic: false` physics, which steps the `dt` it is given), not against a second
  client at 1.0: two clients' predictions differ in when inputs reach the server, not in
  simulation. The drawn-pose scene test reads `drawn_transform`; extraction into a `RenderWorld`
  is `euc_char_render`'s unit test. The predicted tick's allocation count is not recorded yet
  (the NETC-10 note).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 4; record `reviews/done-sweep/NETC-13.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### NETC-14 Predicted spawns and despawns

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-03 | done |

**Goal.** The ECS-10 contract's design under NETC-03: a predicted despawn is deferred (a
`PredictedDespawn` marker takes the entity out of prediction queries, and it is despawned when
the server confirms or the window passes), and a predicted spawn newer than the rollback tick is
despawned before re-simulation, or matched to the server's entity by its prediction key, never by
its `Entity`. Gameplay supplies the keys.

**Tests.** A predicted projectile spawned and confirmed by key; one the server never spawns,
removed after the window; a rollback past a predicted spawn; a predicted despawn the server
overrules.

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- ci`.

**From REPL-06.** `NetDespawned` now means the entity left this client's view, not that it was
destroyed. An owned entity is never despawned to its owner by relevancy while its class keeps
`always_relevant_to_owner` (the default), so a `Despawn` of an owned entity is still a
destruction. A class that opts out cannot carry predicted spawns.

**Review.** Re-simulation never matches a spawn by `Entity`.

**Built.** `src/spawn.rs`. `PredictionContext::spawn(world, by, key)`: on the server a new
entity with the replicated `SpawnKey { key }` and `by`'s `Owner` or `HostOwned`, refusing (with a
warning) a second live entity with the same owner and key; on a client the owned server entity
under the key, else the local spawn under it, else a new entity with `Predicted` and
`PredictedSpawn { key, tick }` (`None` for a matched key whose server entity is gone). An owned
server entity under a key a local spawn holds waits out of prediction (`Unspawned`) from
`update_predicted` until `reconcile` matches it, so the two are never predicted together.
`reconcile` puts the key in a ledger kept for the window, reports the match in
`ReconcileReport::spawns_matched` (`SpawnMatch { key, local, server }`), and rolls back to the
tick before the spawn. A rollback takes every spawn after its tick out of prediction
(`Unspawned`): re-simulation's spawn under the key brings back the same local entity, or the
matched server entity, and `finish_spawns` despawns a local one it did not spawn again. It also
undoes predicted despawns after that tick. Without the history the server entity takes the
copy's predicted components (`Erased::copy`) and the copy goes. `predict` despawns local spawns,
and local predicted despawns, whose tick has left the window, and drops their ledger keys.
`PredictionContext::despawn` swaps `Predicted` for `PredictedDespawn { tick }` on a client; the
prediction sink keeps routing its server values to the reconciler, ownership updates skip it, and
a server state at or after the tick overrules it (a correction from that state); presentation
filters `Without<PredictedDespawn>`. Stats: `spawns_confirmed`, `spawns_expired`,
`despawns_overruled`. Tests in `tests/prediction.rs`: a predicted shot confirmed by key (both
clients fire under the same keys; each matches only its own; despawns confirmed; predicted state
matches the server's), one own shot per key after every step for 400 steps with each key's
one-shot effect played once, one the server never spawns removed after the window, a rollback
past a predicted spawn (the same entity, bit-identical), a predicted despawn the server overrules,
and the server refusing a second spawn under one owner and key. `euc_netcode` now depends on
`euc_reflect` for `SpawnKey`'s derive. Review: `reviews/netc14-pr362-review.md` (R1 to R4 done).

Still open:
- A spawn key is matched only against server entities this client owns; a game whose predicted
  spawns the server gives no owner needs another rule.
- A replicated entity whose predicted despawn the server neither confirms nor overrules waits for
  it; only local spawns go when the window passes.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 7; record `reviews/done-sweep/NETC-14.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### NETC-15 Drawn-pose readers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | NETC-13 | done |

**Goal.** Presentation reads the drawn pose: the camera rig's target, the audio listener and
emitters (`euc_audio_world`), and VFX and light attachments read `drawn_transform`. Movement, AI,
physics and hit registration keep `WorldTransform`.

**Tests.** A smoothed pawn moves by the same amount as the camera that follows it on the frame
of a correction; an emitter on it is heard at its drawn pose.

**Done when.** `cargo test` for the touched crates; `cargo run -p xtask -- ci`.

**Built (review).** `euc_physics::drawn_transform` now takes the `VisualOffset` of the nearest of
the entity and its `ChildOf` ancestors (16 links at most): an ancestor's offset moves the entity
rigidly, its translation added and its turn about the ancestor's position, so sockets, lights and
emitters on a smoothed pawn are drawn with it (`euc_char_render`'s extraction gets the same).
The nearest offset wins and offsets never compose: a child's own correction already holds its
parent's. Past 16 links (ECS refuses cycles, so only a runaway rig) the entity is drawn at its
simulated pose and a failed check is recorded. So that the walk reaches the smoothed entity, only
an entity whose own pose is smoothed has an offset: netcode gives one when an entity becomes
predicted only if one of its predicted components carries its pose
(`PredictedComponent::CARRIES_POSE`, set by `#[predicted(pose)]`), and on its first correction
that moves it otherwise (a pose carrier that came later, or a hand-written component); an entity
with `NoVisualSmoothing` has none at all, so an owned weapon and a camera-attached one are drawn
with their smoothed pawn.

The rule: cosmetic presentation reads `drawn_transform`; movement, AI, physics, hit registration
and anything that shows gameplay state (occluding smoke, hit volumes) read `WorldTransform`.
Readers:
- **Camera.** `euc_gameplay`'s `frame_rig` shifts the pose's shoulder and eye by the target's drawn
  offset before the rig updates, so tick and per-frame presentation both frame the drawn pawn; the
  third-person sweep starts from the shifted shoulder. Shots keep the simulated eye (`eye_of`), and
  the look's rotation is not smoothed. Two small effects while an offset eases: the boom can clip
  a wall by up to the offset, since its sweep starts from the shifted shoulder, and the crosshair
  and the shot origin differ by the offset.
- **Audio.** `AudioWorld::sync` places the listener and every emitter at its drawn pose; velocity
  by difference uses the simulated positions, so an offset easing out bends no pitch, and a
  `Velocity` component still wins.
- **VFX.** Spawned and `Emitter` effects follow their target's drawn pose. An occluding effect
  keeps the simulated pose, which is where its gameplay volume is (VFX-11).
- **Lights.** Point, spot, area and directional lights are extracted at their drawn pose.

Tests: `the_camera_follows_the_drawn_pawn` (`euc_gameplay/tests/present.rs`, first and third
person: after a correction's offset the view moves by exactly the offset, rotation unchanged, and
the simulated pawn matches a twin without the offset), `an_emitter_is_heard_at_its_drawn_pose`
(`euc_audio_world`, the listener, a pawn emitter and a `ChildOf` socket emitter),
`only_cosmetic_effects_follow_the_drawn_pose` (`euc_vfx/tests/smoke.rs`) and
`a_child_is_drawn_with_its_ancestors_offset` (`euc_physics`), with the offset written by hand as
netcode writes it, and `lights_are_extracted_at_their_drawn_pose` (`euc_lighting/tests/drawn_pose.rs`,
all four kinds, headless). In the push scene (`euc_netcode/tests/prediction.rs`),
`an_owned_child_is_drawn_with_its_smoothed_pawn` and
`a_camera_attached_weapon_follows_the_smoothed_camera` give client 0 two owned entities with no
pose of their own, one with `NoVisualSmoothing`, under its pawn: neither has an offset, and both
move by the pawn's drawn offset; `camera_attached_entities_never_smooth` now checks that a
`NoVisualSmoothing` pawn has no offset at all. `an_emitter_is_heard_at_its_drawn_pose` also checks
that an easing offset gives no Doppler. From the review (`reviews/netc15-pr360-review.md`): long
term the drawn poses should be computed once, in transform propagation, rather than by a walk per
reader. Provisional on: NETC-13 (done).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 5; record `reviews/done-sweep/NETC-15.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### NETC-16 Adopt matched spawns without re-simulating

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-14 | done |

**Goal.** A predicted spawn whose server state, at its tick, matches the local copy's history is
adopted in place, with no rollback: the server's entity takes the copy's place in the history
ring, or replication binds the server's net id to the local entity (NETC-07's long-term note),
so a confirmed spawn keeps its `Entity`. Only a mismatch re-simulates. From GAME-39's review
(PR #366): today every tick with a matched spawn rolls back the whole latency window, about
2.5× the client's prediction cost for an automatic projectile weapon at 150 ms RTT.

**Tests.** An automatic projectile weapon at 600 rounds a minute on a clean link: every spawn
matched, zero rollbacks; a match whose state differs still re-simulates; GAME-39's
`predicted_projectiles_match_server_spawns` asserts zero rollbacks.

**Done when.** `cargo test -p euc_netcode -p euc_gameplay_net`; `cargo run -p xtask -- ci`.

**From REPL-06.** As NETC-14's note: re-entry is a fresh `Spawn` with full state on the same
NetEntity, and an owned entity of an owner-always class never leaves its owner, so a matched spawn
is never undone by relevancy.

**Review.** History after adoption is the server entity's; no handle to the local copy survives
unless it is the same entity.

**Built.** Provisional on: NETC-14 (`done`).
- `reconcile` compares a matched server entity's newest state with its copy's history at that
  state's tick. If every component that state carries matches, the server's entity is adopted in
  place, with no rollback. It takes:
  - the copy's predicted components;
  - the local components a game names with the new `Prediction::carry::<T>()`;
  - the copy's values in every slot of the ring, through the new `ColumnSnapshot::rebind` in
    `euc_ecs`.

  The copy is then despawned, so the ring holds no handle to it. `ServerStateTick` says `Matched`,
  and `PredictionStats::spawns_adopted` counts these.
- **A mismatch** re-simulates from the tick before the spawn, as before. The server's state is now
  also written at its tick in that re-simulation, so a differing spawn converges in one rollback.
  It is labelled `Corrected`.
- **Nothing to compare** (an entity with a body, whose history the ring keeps by body and not by
  entity, or a state outside the ring): it re-simulates as before.
- **To compare, the server entity needs a state with a tick.** The sink now also keeps the values
  of an entity waiting to replace its copy (`Unspawned`) as pending, while still writing them to the
  world as before. A match waits for such a state while the copy is still inside the window.
- **Beyond the WP, a fix to NETC-14.**
  - The server's `PredictionContext::spawn` now makes an owned spawn `Predicted` at once, as the
    client's copy is. Before, it became predicted only on the server's next tick, so the systems
    after the spawning one stepped it on the client and not on the server.
  - The two sides then differed by one step at the spawn. That made every match a real mismatch
    that the per-match rollback had been hiding.
- `euc_gameplay_net` carries `ProjectileShot` and `ExternalStep`, so an adopted projectile flies
  on.
- **From the review (`reviews/netc16-pr368-review.md`):**
  - Before the copy goes, both on adoption and on the rollback path, netcode moves what
    presentation attached to the server's entity. The copy's children are re-parented (a despawn
    would take them with it), and the copy's `NetVisualOffset` and `VisualOffset` move over, so
    the drawn pose eases on from where it was.
  - A spawn is adopted only when every predicted component its copy holds was compared at that
    tick. If one was not sent at that tick, the match takes the rollback path.
  - `ColumnSnapshot::rebind` documents that in an unscoped snapshot the old entity stays alive but
    is no longer captured, so a restore leaves it alone.
- **Still open.** A confirmed spawn still changes `Entity` at the match: presentation follows
  `spawns_matched` until NETC-07's map rebind.
- **Tests**
  - `euc_ecs` `tests/rollback.rs`: `rebind_moves_captured_values_to_another_entity` (table and
    sparse scopes; to a new entity and over a captured one) and
    `rebind_in_an_unscoped_snapshot_leaves_the_old_entity_alone`.
  - `euc_netcode` `tests/prediction.rs`:
    - `matched_shots_are_adopted_without_rolling_back`: every match adopted, zero rollbacks, and
      the server's entity holds the history from the spawn tick to the newest.
    - `a_matched_shot_that_differs_still_resimulates`: the server's shot skewed by 1 m; one
      rollback a match, and the client then predicts the server's shot.
    - `what_presentation_attached_moves_to_the_server_entity`: run both adopted and skewed. A
      trail child of the copy is alive under the server's entity, and the server's entity's
      offset is the copy's, eased by one frame.
    - `a_component_the_server_did_not_send_blocks_adoption`: a second predicted component.
      - When it differs only in its first state, the match is corrected and the server's tag
        holds.
      - When the server never sends it, nothing is adopted.
  - `euc_gameplay_net` `tests/projectile.rs`:
    - `an_automatic_projectile_weapon_never_rolls_back` (600 rounds a minute: 10 spawns, 10
      adopted, zero rollbacks, every flight matching);
    - `predicted_projectiles_match_server_spawns` now asserts zero rollbacks.
  - **Mutation-checked:**
    - with no carry, three projectile tests fail;
    - with no ring rebind, the adoption test fails;
    - adopting a mismatch fails the mismatch test;
    - no re-parenting, or no offset moved, fails the attachment test;
    - adopting with a component unsent fails the second-component test.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch35-ruling-security.md` (MARK): `ColumnSnapshot::rebind` signed off as delegated architect (`reviews/netc16-pr368-review.md` :19, :158); record `reviews/done-sweep/NETC-16.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b35.log` (the standing rule, condition 2). Every dependency is `done`.

### NETC-23 Hand back from the interpolated drawn pose

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REND-17 | todo |

**Scope.** When a predicted entity is handed back to interpolation (`HandBack`), the blend to the remote
timeline starts from the pose the entity was last drawn at (`drawn_transform`, tick interpolation
included), not from its simulated pose, so the handover frame does not step by up to a tick of
motion. Test: the drawn position across a handover at a 60 Hz tick and 240 Hz frames has no step
larger than one frame of motion.

**Spec.** This module's spec, Implementation status (REND-17); physics spec `drawn_transform`.

### NETC-26 A discontinuity on an interpolated remote entity

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | NETC-05, REND-17, GAME-28 | done |

**Goal.** A remote entity that teleports (a respawn, a warp) is drawn at its new place at once,
and a camera that follows it cuts. Today remote entities carry `NoTickInterpolation` and are
drawn by snapshot interpolation, and `interp.rs` has no notion of a discontinuity: the two
states either side of a respawn are interpolated like any others, so the entity sweeps across
the map for an interpolation delay, and a rig following it (a spectator, a kill cam) sweeps
with it. GAME-28's cut reads `PreviousTransform::teleport`, which a remote pawn never carries.

**Scope (outline; a plan goes to expansion review first).**
- A replicated discontinuity marker on the entity's state (the server's
  `ServerMotion::discontinuity_tick` is the source for pawns), following replication's and
  transport's rules for any change to the wire. *Superseded by the plan ruling's O1
  (`reviews/pr973-netc41-repl25-plan-ruling.md`, Ruling 1, A12): the marker is NETC-41's
  `NetTeleport` stamp, bumped by a respawn and by `euc_netcode::mark_teleport` only; the other
  causes of `discontinuity_tick` (a carrying body, a mover's push, an impulse, `External`) are
  motion the client smooths and bump nothing.*
- Snapshot interpolation holds the old state up to the marked tick and shows the new one from
  it, never a blend across it.
- The marker is readable where the camera's cut reads `PreviousTransform::teleport`, so a rig
  following a remote entity cuts on the same frame.

**Tests.** A remote pawn respawns 30 m away on a lossy link: no drawn frame lies between the
two places, and a lagged rig following it cuts. Mutation: the marker ignored.

**Done when.** `cargo test -p euc_netcode -p euc_gameplay_net`; `cargo run -p xtask -- ci`.

**Review.** Filed by GAME-28's PR review (`reviews/game28-pr420-review.md`, F1), confirmed by
reading `interp.rs`. NETC-25 is the hit verdict latency WP filed by VER-05's ruling.

**Built.** On the same ruling as NETC-41, with its stamp.
- `InterpolationBuffer::note_teleport` reads the entity's `NetTeleport` each frame in the sampler (the first read is a baseline). On a change the stamp's tick, widened against the newest state, becomes the buffer's cut (`cut_tick()`), and any extrapolation blend is dropped. `sample` never blends across the cut: before it, the states before it are drawn, held at the last of them rather than run on; from it, the states from it.
- A new `euc_physics::DrawnCuts(u32)`, a wrapping count on an entity drawn outside tick interpolation, which the sampler bumps on each teleport. `drawn_snaps` reads it for an entity with no tracked `PreviousTransform`, so the camera's `note_followed` counts a cut on `CameraRig::cuts`, and a drawer keeping motion history resets it. ~~The cut is counted when the new state arrives~~ (changed by the done-sweep fix below: it is counted on the frame the drawn pose crosses the cut).
- `gameplay.camera`: when `note_followed` counts a cut, the rig snaps (`started = false`), as `CameraRig::cut` does. That also applies to a change of target, which already snapped while the world interpolates between ticks.
- Test: `tests/pawn.rs` `a_remote_teleport_is_drawn_as_a_cut`: at 50 ms and 1% loss, with four client frames a tick so render time falls between states, another player's pawn respawns about 20 m away. Client 1 draws it with one jump the whole way and no step over 1 m otherwise, and a rig with rotation lag following it counts one cut. With the stamp ignored it fails (no single jump; the pawn is drawn part way).
- Not done: `tests/interp_followups.rs` has no case of its own; the test above runs the whole client.

**Fix for the done sweep.** The sweep held this WP with NETC-41 (`reviews/done-sweep/sweep-all-c-ruling.md`, Q1) because ruling A11's cut-frame test and A12's Scope note were missing. Built with NETC-41's fix, in one PR:
- A11's test, `tests/pawn.rs` `a_remote_teleport_is_drawn_as_a_cut`, now with networked animation and per-frame camera presentation: on the cut frame the remote's `drawn_snaps` (what motion vectors read) and its `SkinningPalette::snaps` each move once, on the frame of the drawn jump, and the lagged rig cuts once. It found two defects, fixed here: the count moved when the stamp arrived, an interpolation delay before the drawn jump, so motion vectors and animation cut early and then blurred across 20 m on the jump frame; and every interpolated type of the entity bumped it, so an animated pawn counted 2. The sampler now moves it once, on the first frame drawn from the states at or after the cut, and only for the type that carries the pose (`InterpolationBuffer::take_cut_drawn`). Mutation: `drawn_snaps` ignoring `DrawnCuts` fails it (the rig counts no cut).
- A limit, for review: a rig frames at `LateLatch`, before that frame's `Extract` draws the remote and moves the count, from the transform the frame's tick left, which may already be the newest state. In the test it frames the jump on frame 21 and cuts on frame 22; the test allows that one frame. Filed as NETC-57 (P4m) by the #1038 review; the fix belongs to the remote's drawn transform between `Tick` and `Extract`, not to the stamp.
- The interpolation buffer compares the whole stamp (A3).
- The Scope bullet above is marked superseded by O1 (A12).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-a-ruling.md` row 8: MARK; built in #1004 (`cebbae27f`) and #1038 (`4086a286e`), on Ruling 1 of `reviews/pr973-netc41-repl25-plan-ruling.md`, reviewed in `reviews/netc41-pr1038-review.md` (its conditions met); the hold of `sweep-all-c-ruling.md` Q1 cleared; the rig's one-frame lag is NETC-57; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### NETC-27 A shot test whose outcome changed with how the test binary was built

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | — | done |

**Goal.** Find and fix why `a_shot_at_a_long_round_trip_is_confirmed_not_expired`
(`euc_netcode/tests/prediction.rs`) failed for some builds of `main` and passed for others with
the same source. Prove the cause with a test that fails without the fix. The P3b → P4 gate
depends on this WP: an outcome that depends on the build is a determinism defect, and if it
sits in replication or netcode, a client and a server built separately may disagree.

**What was seen** (2026-11-14, `main` at c6b08cd5, Rust 1.99, debug info off through
`CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0`, one shared target
directory, an Intel Xeon @ 2.10 GHz container host):
- `cargo test -p euc_netcode --test prediction a_shot_at_a_long` from a checkout at
  `/home/user/eucalyptus` failed 3 runs of 3. The second assertion
  (`spawns_confirmed >= 2`, line 1972) fired with client 0 at `predicted_ticks: 372, compared: 0`
  and every other counter 0. The first assertion (the lead past the window) held.
- The same command, the same commit and the same target directory, from a worktree at
  `/home/user/euc-repl33`, passed. So did the earlier commit 8d41571.
- From the failing checkout, `--features euc_replication/test-faults` passed, and so did
  `--features euc_replication/tools`. Neither feature changes behaviour when no fault is set.
  `cargo test -p euc_netcode -p euc_replication` passed too: that unifies the features, which
  is why the full `xtask ci` passes it (`ci-logs/repl33-ci.log`).
- It also failed with REPL-10's work-in-progress branch. In each run the failing binary failed
  every time, and a binary built with a different feature set or from another path passed
  every time.

**Not reproduced since.** After the container restarted (on the same CPU model), the same
commands pass, as do more than 100 further runs. Those runs covered: the failing checkout,
default features, a clean rebuild of `euc_netcode`, `euc_replication` and `euc_transport`, 40
concurrent copies, four busy cores, environment sizes from 0 to 4,000 bytes, and one run
under valgrind (no error outside mimalloc's start-up). Debug info was off throughout, as in
the failing runs.

**Ruled out so far.**
- **Wall-clock reads on the path.** The scene runs on simulated `NetInstant`s, and tokens are
  minted from `START`. `NetInstant::now`, `SystemTime::now` and `Instant::now` are not called
  in `euc_netcode`, `euc_replication` or `euc_transport` outside the IO edge and the tools.
- **Environment or file reads on the path.**
- **`TypeId` ordering.** `ReplicationRegistry` uses `TypeId` only for lookups, and its ids
  follow registration order. The ECS's `BTreeMap<TypeId, _>`s are not iterated on this path
  as far as read; this needs a check in the failing build, not by reading.
- **Address layout alone.** With ASLR on (`randomize_va_space` 2), a pointer-ordered cause
  would vary from run to run, but each binary gave the same result every time.

**Not ruled out: a stale build artefact** (the reviewer's hypothesis). The failing runs used one
target directory shared by the checkout and the worktrees, with branches (`main` and REPL-10's
work in progress) switched under it. Cargo judges a path crate fresh by file modification
time, so a test binary can link an rlib built from other source. That fits everything above:
- a binary that fails every time;
- a different path or feature set passing, because each forces a different artefact;
- a failure on REPL-10's branch too;
- `compared: 0` with every counter 0;
- a clean rebuild passing.

If this is the cause, the fault is in the evidence method, not the engine.

**Scope.**
- When a failing build is found, first rebuild the same command into an empty target
  directory and compare: a pass there points to a stale artefact.
- Get a failing build again. Build the test binary with each of the feature sets above, from
  several checkout paths, and on the hosts the container lands on. Keep each failing binary
  and its cargo command.
- In both a failing and a passing binary, dump the following and diff them to find the first
  difference:
  - the registry's component and class tables with their net ids;
  - the schedule's system order;
  - the order of the RPC and event tables;
  - per tick, the client's `PredictionStats`, its server tick, its map size and the bytes sent
    each way.
- Then check what that difference depends on: something ordered by `TypeId` or by a type name
  (`TypeId`s move with features and with a dependency's path, which matches what was seen),
  `HashMap` or `HashSet` iteration on a path that affects sends, an uninitialised read, or a
  wall-clock read.
- If the fix touches the wire, the registry's id assignment, a schema or layout hash, or any
  pin, report the cause for a ruling before fixing.

**Tests.** The reproduction as a test that fails without the fix. VER-14 adds the general check.

**Done when.** The cause is named and fixed or ruled on;
`cargo test -p euc_netcode -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Filed by REPL-10's thread on the reviewer's ruling of 2026-11-14 (the build of
`main` at c6b08cd5 above). It is on the P3b → P4 gate (verification build spec).

**From TRAN-21 (2026-11-14).**
- **What TRAN-21 explains.** The failure on REPL-10's branch: on a 320 ms round trip, past
  transport's first loss limit (266 ms), no ack was ever taken, so replication's `Hello` was never
  acked, REPL-10's join never started, and the client showed `compared: 0` with every counter 0.
  Also why the test's lead assertion held on main: the lead was inflated by a 100% loss reading.
  With the estimate right, the lead at 160 ms each way is 16, equal to the window, so the test
  rested on the bug. TRAN-21 derives its link from the window instead (one way
  `(ring + 3 − LEAD) × tick`, 216.7 ms), keeps the lead assertion at `ring + 2` or more, and
  asserts the transport premise (srtt within 10% of the route, no spurious loss after warm-up).
- **What it does not explain.** Why the result on main depended on the build. The scene is
  deterministic (simulated `NetInstant`, seeded conditioner), so a threshold gives the same
  outcome in every build of the same source; something in the binaries differed. The failing
  main binaries showed the branch's exact signature, and the target directory was shared with
  REPL-10's branch, which is what a test binary linking that branch's `euc_replication` rlib
  would show. The stale-artefact hypothesis fits better than before; it is not proven.
- **Before this WP closes** (reviewer's ruling, C14):
  1. TRAN-21 is merged and the derived test passes on its merits in a fresh target directory,
     with debug info off and on.
  2. The stale-artefact cause is reproduced on purpose (build REPL-10's branch into a shared
     target directory, switch back to main with source timestamps older than the artefacts, see
     the recorded signature, and a clean rebuild passes), or this WP records the cause as
     unproven with VER-14's fresh-target rule as the guard.
  3. This WP states which of the two holds, and VER-14's fresh-target and feature-set check is in
     `xtask ci` or on its board with an owner.

**Built (review).** The cause is a stale build artefact, reproduced on purpose and proven. It is in how the evidence was gathered, not in the engine. This is C14's first outcome.
- **The mechanism.** Cargo identifies a workspace crate by its path inside the workspace, not by the checkout's path, and judges it fresh by file modification times. So two checkouts of different commits built into one `CARGO_TARGET_DIR` produce the same artefact names, and a checkout whose files are older than the other's build reuses that build. A three-file workspace shows it: a worktree whose `lib` returns 2 printed 1, the other checkout's value, until its file was touched.
- **The reproduction** (`ci-logs/netc27-stale-repro.log`).
  - **Setup:** two checkouts of c6b08cd5, the commit of the failing runs. The first was written first. The second has REPL-10's `euc_replication` change applied (`git diff 181ac17f c002ea66`) and no TRAN-21. Debug info is off, as in the failing runs.
  - **Steps 1 to 3:** the shot test built from the REPL-10 checkout into a shared target fails, with `predicted_ticks: 372, compared: 0`, every other counter 0, at line 1972. That is the recorded signature. The same command from the c6b08cd5 checkout, into the same target, runs the same binary (`prediction-435924d0bb3df0c2`) and fails with the identical signature, twice.
  - **Steps 4 and 5:** into an empty target it passes. In the shared target it passes once `euc_replication`'s sources are touched.
  - **What else this explains:** a feature set or another checkout path that passed forced a different artefact. The failure on REPL-10's branch itself was TRAN-21's lost-`Hello` defect.
- **C14 item 1** (`ci-logs/netc27-fresh-main.log`): with TRAN-21 merged (done), the derived test passes on `main` a23930bc, three runs each into an empty target directory, with debug info off and on.
- **C14 item 3, the guard.**
  - **In `xtask ci`:** `xtask ci` now records the checkout that runs it in `<target>/.euc-checkout` (`xtask/src/target_guard.rs`). It refuses a target directory that another checkout last ran it in, naming both; `--shared-target` runs anyway and says so. The tests are `a_target_directory_another_checkout_built_is_refused` and `a_new_or_unmarked_target_directory_is_claimed`; the first fails with the check taken out.
  - **What it does not catch:** a plain `cargo test` in another checkout. `docs/agents.md` ("Several agents at once") and `CONTRIBUTING.md` now say to keep one target directory per checkout.
  - **VER-14:** its fresh-target and feature-set check (a second binary from another target directory with a neutral feature set) stays on the board at P4m, as filed.
- **No engine change.** Nothing in replication, netcode or transport changed, and no pin, wire, schema or registry id moved.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B7, on #570 (merged as dae05ad7) with `ci-logs/netc27-fresh-main.log`, `ci-logs/netc27-stale-repro.log` and `ci-logs/netc27-targeted.log`; its `cargo test -p euc_netcode -p euc_replication` passes in `ci-logs/done-sweep/main-ci-bb187e10.log` ("ci ok", no skips), and those crates have not changed since. Every dependency is `done`.

### NETC-46 Interpolation follow-ups from NETC-05

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | NETC-05 | done |

**Goal.** Off the P3b → P4 gate. Filed by the NETC-05 done ruling (`reviews/done-sweep/batch17-ruling-a.md` A5), for NETC-05's unfiled
Still open items: remote projectiles despawn at render time, not one interpolation delay early; the
spec's per-class delay multiplier; per-class extrapolation caps; a 150 ms blend-out of the
extrapolation error when data resumes; a swept check of extrapolation against static collision;
seeding a buffer from the reconciler's states when an entity leaves prediction; and reading
`netcode.interp_delay_*` and `extrapolate_cap_ms` from settings (then `live: true`). The
`#[interpolated]` derive stays with NETC-17.

**Tests.** One per item, on the NETC-05 fixtures.

**Spec.** [prediction-lag-compensation.md](../../modules/networking/prediction-lag-compensation.md) (interpolation).

**Built.** One PR, on the plan the delegated review ruled (`reviews/p4m/netc46-plan.md`, ruling of
2026-11-24: Q1 afterimage, Q2 code-only multiplier refused for hit-relevant types, Q3 shape cast).

- **Settings.** The four keys are read live and are `live: true`; a live delay ceiling is held
  where `delay × the largest multiplier` fits `max_rewind_ms`, as the plugin's construction
  requires of the configured one.
- **Classes and caps.** `InterpOptions { class, delay_multiplier }` through
  `Prediction::interpolation_options`; `InterpClass::{Pawn, Vehicle}` run on for their own caps.
- **Multiplier.** 1 to 4, code only. Refused for a type declared `Prediction::hit_relevant` in
  either order; any entity with a hit-relevant `Collider` is drawn at 1, decided every draw,
  counted once per entity (`multiplier_refused`) with one warning per type.
- **Buffer fit (PR review R2).** A multiplied type's buffer keeps 8 × ⌈m⌉ states (at most 32,
  allocated at the entity's first state; `(16 + size_of::<T>()) × states` bytes an entity). The
  client plugin refuses `delay_max × m` past `(states − 1)` ticks, the worst case of a state a
  tick, beside the `max_rewind_ms` check; a live ceiling past either is held and counted
  (`delay_max_clamped`), and a draw past a full buffer's oldest state is held there and counted
  (`multiplier_clamped`). The refused flag lives on the buffer and goes with it (R4).
- **Blend-out.** 150 ms linear, a constant (`EXTRAPOLATION_BLEND_S`), counted in `blend_outs`.
- **Sweep.** `SceneQuery::sweep_statics` with a `SweepShape` built once per entity from its
  collider, statics only, stopping 2 cm short (`blocked`); only run-ons are cast, at most
  `MAX_EXTRAPOLATION_SWEEPS` (32) a frame, the rest held (`sweeps_over_budget`). Visual only.
- **Seeding.** At most the last 8 server states, never predicted ones (`seeded_states`).
- **Afterimages.** `Prediction::linger::<T>()` and `linger_carry::<C>()`; `Lingering`,
  `Afterimages` (cap 64, the oldest ended early and counted), `RenderDespawn` (one per opted-in
  proxy despawn, at render time), `clear_afterimages` (resync, no connection, unload).
  `euc_gameplay_net` declares `NetPawn` hit-relevant and opts `NetProjectile` in.
- **Benches.** `bench_interp_450` is unchanged in steady state (nothing is cast);
  `bench_interp_extrapolating_450` reports every entity extrapolating at the sweep budget.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row NETC-46; record `reviews/done-sweep/NETC-46.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### NETC-52 A `degraded` counter for views taken while the rewind window holds dropped statics

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | PHYS-20, NETC-07 | done |

**Goal.** Filed by the NETC-18 done ruling (`reviews/done-sweep/batch29-ruling.md` Q5 and row 12; `reviews/phys20-pr378-review.md`
:72 to :75 and N1 :165). PHYS-20 keeps statics in the rewind window and counts the ones it drops
(`RewindStats::dropped_statics`), but netcode has no count of the views and cover checks taken
while the window holds dropped statics. Add a `degraded` counter beside `view_failures`, so that
ACHT-01 can discount verdicts taken then.

**Tests.** A view and a cover check taken while the window has dropped a static count in
`degraded`; with no dropped static it stays 0.

**Spec.** [prediction-lag-compensation.md](../../modules/networking/prediction-lag-compensation.md)
(lag compensation), NETC-07, NETC-18.

**Built (review).** The rewind buffer notes the latest tick at which a dropped static's removal or change took effect. `RewindBuffer::misses_dropped_static(at)` (`euc_physics`) is true while that tick is after `at`, and false while no static has been dropped. `LagCompensationStats::degraded` counts each rewound view built for which it is true: `view_at` and `view_back` through `view_rewound`, and each of `cover_views`. Tests:
- `views_taken_while_the_window_has_dropped_a_static_are_degraded` (`euc_netcode` tests/lagcomp.rs): with room for one removed static, two walls go. Before that, 8 views count no degraded. After it, the newest view is not degraded, a view 5 ticks back is, and 6 of the 7 cover views are.
- `euc_physics` tests/rewind.rs: `changed_statics_past_the_budget_are_counted_and_seen_live` gains the view-time checks, and `no_dropped_static_marks_no_view` is new.

The counter is server-wide, as `view_failures` is, so it is a health signal. A single verdict's check is `misses_dropped_static(view_time)`, and the policy for such hits is ACHT-17 (#896 review).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch34-ruling.md` row 11, reviewed in `reviews/p4m-b19-pr896-review.md` (ACHT-16 and ACHT-17 filed); record `reviews/done-sweep/NETC-52.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b34.log` (the standing rule, condition 2). Every dependency is `done`.

### NETC-53 Netcode calls `euc_math::det` for its transcendentals

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VER-41 | done |

**Goal.** Filed by VER-41. `xtask check-det-math` counts two platform transcendentals in
`euc_netcode` as pending in `engine/ci/det-math/allow.ron`: `powi(2)` in the server's
shot-origin tolerance (`src/lagcomp.rs`, on the tick) and `0.5f32.powf` in the client's error
decay (`src/smooth.rs`, render time, but in a shared crate). Make the first `x * x` (the same
bits) and the second `det::pow`, or move the decay behind an item allow with its reason if it
never feeds simulation state. Remove both entries.

**Tests.** `cargo run -p xtask -- check-det-math` passes with no `euc_netcode` entry;
`cargo test -p euc_netcode`.

**Spec.** [prediction-lag-compensation.md](../../modules/networking/prediction-lag-compensation.md);
VER-41 in [verification](../ai-tooling/verification.md).

**Built.** The shot-origin tolerance in `lagcomp.rs` squares each axis as `d * d` (the bits `powi(2)` gave), and the error decay in `smooth.rs` is `det::pow(0.5, dt / half_life)`, the platform `powf` with strict mode off and the soft `pow` with it on. `engine/ci/det-math/allow.ron` has no `euc_netcode` entry; `xtask check-det-math` and `cargo test -p euc_netcode` pass.

Provisional on: VER-41 (done).

Person checks carried from VER-41: settled by VER-41's marking (its Done line: the `det math check` step, `clippy.toml` and `allow.ron` signed off, qa-lead, delegated); no determinism golden moved (batch 46 ruling A2).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch46-ruling-a.md` A2: MARK; record `reviews/done-sweep/NETC-53.md`, built in #928 (`01d3b665`, commit `0eb64e0c`), merged tree = reviewed final head 31e2b4e3 (`ci-logs/p4m/batch4-31e2b4e3-ci.log`, "ci ok", with Miri), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`). Every dependency is `done`.

### NETC-54 Server ticks dropped past the catch-up shift the steady lag

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NETC-45 | done |

**Goal.** Filed by NETC-45 (`reviews/netc45-fix-ruling.md`, Addendum 1, A3). A server stalled
for more than `kernel.max_catchup_ticks` (8) ticks runs 8 when it wakes and drops the rest. Its
tick then falls behind the clients' estimate by the dropped ticks, so every state arrives that
many ticks older until clock sync's dilation takes the lead back down. In NETC-45's loopback
fixture with one long server frame after a 13-frame stall (6 ticks dropped), states stayed older
than the 16-tick ring for about 27 frames: each client's skip window expired and it snapped.

**Scope.** Tell clients about dropped server ticks so clock sync corrects at once. The likely
fix is a dropped-tick count in the timing report and an immediate clock-sync correction; the
choice goes to review before the code. If a gate snap follows a server frame with ticks dropped,
it counts against this WP and moves it to P3b.

**Tests.** `euc_verify_bots`' `a_host_stall_that_drops_server_ticks_does_not_snap` (ignored,
`NETC-54`) passes with its ignore removed.

**Done when.** That test passes; `cargo run -p xtask -- ci`.

**Review.** Networking code gets a person's review.

**Built.**
- The fix the scope proposed, put to review with the code: the timing report's layout moves to version 3 and ends with `server_ticks_dropped`, the server kernel's `TickClock::dropped_ticks` as a wrapping `u16` (varuint). `netcode.server.report` sets it from `ctx.clock` for every client. The worst report grows from 46 to 49 bytes of the 64-byte owner slot; a typical one by a byte.
- `ClockSync` takes the count as a difference from the previous report (the first is a baseline; `wrapping_sub`). When it moved it holds the predicted tick for the ticks dropped, at once, before the margin filter and the cool-down, but no further than the lead target (`predicted − server estimate − lead target`, floored), so a client whose own frames dropped the same ticks holds nothing. A pending hold is lengthened; a pending forward resync is brought back by the ticks, or becomes a hold. Counted in `holds()` and the new `server_drop_holds()`, not `resyncs()`; `server_ticks_dropped()` counts what was heard. The hold's end restarts the filter as any hold does.
- Tests: `euc_verify_bots`' `a_host_stall_that_drops_server_ticks_does_not_snap` runs without its ignore and passes; with the server's count forced to 0 it fails (the clients snap). `clock_sync.rs`'s `dropped_server_ticks_are_held_out_of_the_lead_at_once` (a 6-tick drop across the `u16` wrap holds 6 ticks, not a resync; a client whose lead never grew holds none). `report.rs` pins the new sizes (389 bits, 49 bytes) and the field's place and refusal; `channels.rs` and `input_pipeline.rs` pin version 3 and refuse versions 1 and 2.
- Not changed: the `netcode_clock` tool's output (it still shows `holds`; the new counters are not on it).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-c-ruling.md` row 9: MARK; built in #973 (`1ae7d2d21`); module rule person review given in the ruling; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"), and at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok"). Every dependency is `done`.

### NETC-55 A claim rides as many messages as its frame

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NETC-25 | done |

**Goal.** Filed by `reviews/done-sweep/batch46-ruling-b.md`'s NETC-43 addendum (G3 session at
6964c53d, seed 1: client 2, shot 5, tick 317; the same class as NETC-25's run 6-5, #506 review
M1). A message carries `redundancy()` frames (`netcode.input_redundancy` 6, plus one at 1% loss)
but puts hit claims only on its newest `CLAIM_REDUNDANCY` (3). A run of three lost messages from a
firing tick then delivers the frame in time, deep in the fourth message, without its claim: the
tick runs real, no late-claim path applies, and the shot gets no verdict (`fired_real_no_claim`,
claim `dropped_redundancy`, unexplained). Every frame a message carries keeps its claims, so a
claim has its frame's redundancy.

**Change.** `euc_netcode/src/input.rs`: in `encode_since`, every carried frame keeps its claims;
`write_within`'s byte guard (the oldest frame's claims given up first, counted) stays the only
bound; `CLAIM_REDUNDANCY` goes, or is restated as the message's frame count, with its comment.
The server ignores a claim for a frame it already took as the buffer's repeat, as today
(`duplicate` stays the buffer's repeats only; `unmatched` does not grow). In the first commit,
`KNOWN_RED_UNFIRED` (`euc_verify_bots/src/net_soak_udp.rs`) names NETC-55; it comes off when this
WP's G3 passes.

**Tests.** A scripted loss of the three messages after a firing tick (and of `redundancy() − 1`):
the claim arrives with its frame and the shot gets its verdict; red on main. The byte cap still
gives up the oldest claims first. Steady-state message bytes: say whether the input-message golden
moves (claims now on every carried frame); if it does, re-bless it with a note. On loopback at 0%,
`duplicate` and `unmatched` stay 0 and every row is unchanged.

**Done when.** The tests; `cargo test -p euc_netcode -p euc_gameplay_net -p euc_verify_bots`; a G3
session (the first three valid 10-minute UDP runs at 1%, VER-18's host rule) passes with the
`known_red` label off; `cargo run -p xtask -- ci`.

**Review.** Networking code and anti-cheat get a person's review: a claim is evidence anti-cheat
reads, and upstream bytes grow.

**Built.** Two commits in the group A PR. `encode_since` gives every carried frame its claims;
`CLAIM_REDUNDANCY` is restated as `MAX_REDUNDANT_FRAMES` (every place a message holds, so no
place carries none), its comments and the docs that cited "the newest three" with it. **One
change beyond the WP's text, for the review:** the byte guard's limit is now
`MAX_INPUT_SEND_BYTES` (958: one unreliable datagram at the lowest `net.mtu_floor`, 1000, less
the packet and block headers) instead of `MAX_INPUT_MESSAGE_BYTES` (1200). With claims on every
frame, twelve frames of the widest schema with four claims each come to 1,189 bytes, which a
connection at a 1000- or 1200-byte MTU refuses as `TooLarge`; before, claims on three frames kept
that case at 861. The guard is still the only bound and gives up the oldest claims first,
counted; a typical message is far below it. Tests: the scripted loss of three messages after a
firing tick (`a_frame_recovered_after_three_lost_messages_runs_real_with_its_claim`, red on main:
it replaces the test that pinned the old behaviour) and of `redundancy() − 1`
(`a_frame_recovered_at_the_last_place_its_message_holds_keeps_its_claim`), each claim taken once;
`every_carried_frame_keeps_its_claims`; the byte cap still gives up the oldest claims first, now
at the send limit (`the_byte_cap_drops_the_oldest_claims_first`,
`worst_case_message_fits_the_mtu_floor`). The input-message golden (`duel.mnetcap`) does not move
and `cargo test -p euc_netcode -p euc_gameplay_net` pass unchanged otherwise; steady-state bytes
grow only by the claims older frames now carry. G3 at 57ffcb75 with `known_red` naming NETC-55
(`ci-logs/netc55/`, `cargo run --release -p xtask -- soak net --transport udp --minutes 10
--clients 16 --seed N --loss 1`, seeds 1 to 3, one after another on a 4-core cloud host): all
three valid and PASSED, with 0 unexplained shots, 0 fired on a real frame with no claim and 0
claims dropped past the newest three (2 to 3 phantoms each, NETC-39's, reported). The second
commit takes the label off (`KNOWN_RED_UNFIRED` is `None`).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-c-ruling.md` row 10: MARK; built in #972 (`6c3c1d59f`); module rule person review given in the ruling; its security review `reviews/p4-batch957-965-security.md` §2 (C2.1 to C2.3 met); on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"), and at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok"). Every dependency is `done`.

### NETC-56 Netcode's prediction steps run on the world's physics pool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PHYS-47 | done |

**Goal.** Filed by the #986 review of PHYS-47 (`reviews/p4m-pr986-review.md`, C4a). PHYS-47's
backstop checks the world's `SimJobs` pool against the app's job mode, but netcode steps a
client's predicted bodies on pools of its own: the held-tick step uses `JobSystem::new(0)`
(`euc_netcode/src/plugin.rs`, the client state's `jobs`) and reconcile's re-simulation does the
same (`reconcile.rs`). Those are Normal pools whatever the app runs, so a Deterministic client's
prediction is not covered by the check. `step_subset` ignores its jobs today, so no result
differs yet.

**Scope.** The client's held-tick step and reconcile's re-simulation run on the world's
`SimJobs` pool, not a `JobSystem` netcode makes. The allocation tests stay green.

**Tests.** A Deterministic client's held-tick step and re-simulation run on the world's pool (by
pointer or mode); `cargo test -p euc_netcode`, the allocation tests included.

**Built.** `PredictionClient` holds no `JobSystem` of its own for stepping: its
re-simulated and first-time ticks (`run_tick`) and the client plugin's held tick (`step_held`,
which replaced the plugin's own `JobSystem::new(0)`) both take `step_pool`, the world's `SimJobs`
pool, or, for a world without one, one fallback pool made with the client (an `Arc`, so a tick
allocates nothing). `PredictionClient::held_pool_mode` and `predicted_pool_mode`, and
`NetcodeClient::physics_pool_modes`, report the mode of the pool each last ran on. Test:
`tests/plugins.rs` `a_deterministic_clients_prediction_steps_on_the_worlds_pool`. Its scene runs
every app in `JobMode::Deterministic` with physics installed through `install_in` (a
`DETERMINISTIC_APPS` flag beside `BOUNCY_WORLD`). It checks that each client's `SimJobs` is its
app's pool, then that, after holds, predicted steps and rollbacks, both modes are Deterministic.
With the old pool it reports `(Some(Normal), Some(Normal))`.

**Spec.** [prediction-lag-compensation.md](../../modules/networking/prediction-lag-compensation.md); PHYS-47.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep3-ruling.md` row 1: MARK; built in #1055 (`153f281da`), reviewed in `reviews/p4m-pr1055-review.md` (APPROVE WITH CONDITIONS; its conditions met: C1 by `ci-logs/p4m/b21-0f9ab37a-stamp.md`, with the squash tree `20dfc1e7` equal to the restamped head's, and C2 by KERN-49, filed in #1056 (`c4ddb964d`)); netcode rule 3's review given there and in that ruling; its test `a_deterministic_clients_prediction_steps_on_the_worlds_pool` and the allocation tests pass in the base; on the green base ci at main `c4ddb964d`, segmented (`ci-logs/dm/main-c4ddb964-full-ci.log`: one HEAD and tree, `7f7ecaa0`, with clean porcelain at each segment's ends, resumed three times at that stamp, after a time limit in "foliage forest_dense gate", a container ENOSPC in "web storage" and a missing `wasm-bindgen-cli` in "browser smoke", each of which then ran whole and passed; every step from lockfile through cargo deny passed, "ci ok", `CI EXIT: 0`; the test step with the Khronos validation layer 1.4.304 on; Miri skipped as not installed, which `xtask miri` allows when the change since `origin/main` touches none of its paths; step logs in `ci-logs/dm/main-c4ddb964-steps/`). Every dependency is `done`.

### NETC-57 A camera following a remote entity frames the pose that frame draws

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | NETC-26 | todo |

**Goal.** Filed by the #1038 networking review (`reviews/netc41-pr1038-review.md`, ruling 2). A
camera rig presents at `LateLatch` (GAME-24's `present_cameras`), but netcode draws remote
entities, and moves physics' `DrawnCuts`, at `Extract` order -100, after it. A rig following a
remote entity therefore frames it from the transform the frame's tick left, not from the pose
that frame draws, and reads its cut count one frame late. At a teleport the rig frames the new
place a frame before it counts the cut (`a_remote_teleport_is_drawn_as_a_cut`: framed on frame
21, cut on 22, with the drawn jump on 21), so for one frame its lag and the camera's motion
history run across the jump.

**Scope.**
- A remote entity's drawn pose (its `VisualOffset`) and its `DrawnCuts` are current between the
  frame's last `Tick` and `LateLatch`: netcode samples remote entities at the frame's render
  time before `LateLatch` (for example at the end of the client's tick work), and `Extract`
  keeps only the decay. If that cannot be done, netcode publishes the frame's drawn pose and cut
  count for the rig to read.
- The frame order is written in netcode's plugin docs and in `present.rs`.
- No change to `NetTeleport`, the wire, `schema_hash` or the interpolation buffer's cut rule.
- Interpolation stays allocation-free.

**Tests.**
- `a_remote_teleport_is_drawn_as_a_cut` drops its one-frame allowance: the rig frames the jump
  and cuts on the frame of the drawn jump.
- A rig following a remote pawn moving at constant speed, at four frames a tick, frames the
  drawn pose on every frame, tick frames included.
- `cargo test -p euc_netcode -p euc_gameplay_net -p euc_gameplay_camera`, the alloc binary
  included.

**Spec.** [prediction-lag-compensation.md](../../modules/networking/prediction-lag-compensation.md); NETC-26, GAME-24.

### NETC-58 Led proxies: the bars NETC-42 missed

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | NETC-42 | todo |

**Goal.** Filed by `reviews/netc42-bars-ruling-2026-12-18.md`. NETC-42 shipped option (a) of
the 2026-12-15 ruling on one gate-soak seed that missed two of its bars: the largest NETC-42
class correction was 1.375 m against at most 0.75 m, and class corrections of 0.25 m or more
fell 39% where the bar is halved. Corrections of 0.25 m or more outside the class rose from
1,012 to 2,466. This WP measures (a) properly, finds where those corrections come from, and
tunes (a) until it meets the bars or comes back with figures for a ruling.

**Scope.**
- Gate soak (600 s, 16 clients, 100 ms, 1% loss, release) on seeds 1, 2 and 3 for main
  (`Newest`), (a) `Led`, (c) `Out` and `LedStaticsOnly`. Logs go in `ci-logs/netc58/`.
- The real-socket (UDP) soak, carried from NETC-42's Done-when: 600 s on a build of main from
  before NETC-42, and on (a), on the same host. It needs no `test-net` comparator.
- Trace the largest class correction (seed 1: client 14, frame 106, in both the smoke run and
  the full run), and sort the corrections of 0.25 m or more outside the class by cause.
- Tune within the ruling. Options: the lead cap (try 100 ms and 150 ms against 200 ms), leading
  only proxies within reach of an owned pawn, or a change to the class's 5 cm and 10 cm
  thresholds if the trace shows they misclassify. A constant changed here stays a named
  constant, not a setting.
- No client-only soft contact: that belongs to PHYS-37, with parity.

**Done when.** On all three seeds and on the UDP soak, (a) as tuned meets every 2026-12-15 bar:
- the largest class correction is at most 0.75 m;
- class corrections of 0.25 m or more are halved against main;
- total corrections rise by at most 10%;
- no correction is over 2.0 m;
- movement findings are unchanged;
- parity is under 1 cm.

Corrections of 0.25 m or more overall must also not rise against main. If no tuning meets
these, the WP goes to review with the three-seed table for a ruling between (a) as built,
statics-only, a default of `Newest`, or PHYS-37. If (a) has more corrections of 0.25 m or more
overall than main on two seeds or more, the WP says so first. `cargo run -p xtask -- ci`.

**Review.** A prediction change: networking code gets a person's review.

## Module rules for implementers

1. The server decides every outcome; the client predicts and is corrected.
2. Re-simulation is deterministic and side-effect free.
3. Networking code gets a person's review.

### NETC-59 A client and a server on different physics steps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PHYS-11c | done |

**Goal.** Filed by PHYS-11c. A game chooses its physics step with `physics.backend`, and a client whose setting
differs from the server's is let in: the handshake compares the message layouts and not the
settings that prediction depends on. It drives and walks, and the server puts it right by up to
2 cm now and then (`a_client_on_the_other_step_is_let_in_and_corrected`), which looks like a bug
of the network. Heaps and ragdolls that a client predicts would differ by more.

**Scope.**
- Compare what decides a predicted tick before a client is let in: the physics step, the
  substeps in a tick, the tick rate and gravity, as one hash beside the layout's.
- Either refuse a client with a reason that names the setting, or have the server send its own and the
  client take them before its world starts. Choose with figures for both, and say why.

**Tests.** The test above turns round: such a client is refused with the setting's name, or runs
the server's step and is not corrected.

**Built.** A client that differs is refused, and so is a server by its client.
- Replication's `Hello` (wire version 8) carries up to 16 settings by name and value, as printable text of up to 48 bytes each. The resource `AgreedSettings` says where a world's come from; they are read when a
  `Hello` goes out or comes in, so what a game changed before it connects counts. A setting that only one end tells of is not compared.
- Netcode's plugins tell `PhysicsWorldDesc::deciding`: the step, gravity, the tick rate, both sleep settings, the sweep speed, and what only one step uses: rolling resistance on the engine's, the substeps on the backend's. A zero's sign is not told.
- They come before a game's own, so that a game with many settings, or one of the same name, cannot crowd them out.
- The refusal is `ReplicationError::SettingMismatch`: "the setting `physics.backend` is `rapier` here and `engine` at the other end". Both ends log it, and `ReplicationClient::setting_mismatch` has it for the game.

*Values and not a hash*, for a hash cannot say which setting it was. The channel layout has named schemas already, but only their combined hash goes over the wire.

*Refused and not taken over.* Both end the corrections: a client on the server's step has none on a clean link (`a_driver_is_not_corrected_on_a_clean_link`), one on the other had two or three in ten seconds, by up to 2 cm.
A world cannot change its step once it has bodies, and a game builds its world before it connects, so to take the server's settings is the game's to do: it reads both values, builds its world anew and connects again.

**Not here.** Materials, collision layers and which of them meet, regions and the world's `origin` are not compared, for they are content, though they can change a tick. Where packets are lost, the server's disconnect may come before its `Hello`: then the client is refused without a name, and the game needs a message for that. A client that lies is let in: this is against mistakes and not against cheats. A replay's header has no settings, and a replay predicts nothing. Recordings of wire version 7 are refused, as with each version.

**Tests.** `a_client_on_the_other_step_is_refused_by_name`, `a_setting_that_differs_is_refused_by_name` (both ends, and what is let in), and `src/agreed.rs`: there and back, cut at each byte, malformed, too many, and out of order. `a_game_does_not_crowd_the_engines_settings_out`, and `what_decides_a_tick_is_told_once_and_without_a_zeros_sign` in `euc_physics`.

**Reviewed.** `reviews/netc59-ruling.md` (Decision Maker, 2026-12-28): approved with five changes, all made, and the three rows in `ci/code-pins/allow.ron`.

**Done when.** `cargo test -p euc_replication -p euc_netcode -p euc_gameplay_net`; `cargo run -p xtask -- ci --affected`.

### NETC-60 A led body gives way as its own mass would

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-74 | todo |

**Goal.** Filed by PHYS-74's second ruling (`reviews/phys74-ruling.md`). A client leads another player's car as a
kinematic body, which is a wall: the first touch gives the client's own car 1.07 m/s sideways where the
server's shares the blow and gets 0.58. Two drivers who lean on each other are put right by up to 0.28 m
on the in-house step (`a_racer_who_leans_on_another_is_not_stopped`, 16 starts), and by up to 0.18 m on the
backend's, which finds the touch two ticks late.

**Scope.**
- A led body takes its share of a blow in the client's step by its own mass, as the server's does, and is
  still put where it is led to. Say how the client learns the mass.
- The second touch that only the client predicts: on the in-house step two cars part slowly after a blow
  from behind, and in 4 of 16 starts the client has them touch once more where the server does not
  (`a_driver_struck_from_behind_agrees_again`), up to 0.15 m and 0.77 degrees out.

**Tests.** Over 16 starts, 1 cm apart, leaning is put right by under 0.2 m on the in-house step. The in-house
exceptions in `vehicle_world.rs` (0.3 m, and 0.2 m and 1 degree half a second after the last touch) are taken
out, or the figures that keep one are given here.

**Done when.** `cargo test -p euc_physics -p euc_netcode -p euc_gameplay_net`; `cargo run -p xtask -- ci --affected`.

**Review.** A prediction change: networking code gets a person's review.

**Review.** Networking code gets a person's review.

### NETC-17 Interpolated components that are not predicted

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-05 | done |

**Goal.** Remote props, doors, NPCs and animation state (`AnimNetState`) are drawn between their
received states like remote pawns. NETC-05 interpolates only component types that are also
predicted, through the prediction sink's non-predicted branch. Add the `#[interpolated]` derive
(Hermite for a position with its velocity, slerp for rotations, step for discrete fields, chosen
per field by reflection) and an interpolation sink of netcode's own for interpolated types that
are not predicted, feeding the same `InterpolationBuffer` and sampler. From NETC-05's review
(PR #370).

**Tests.** A replicated door and an NPC with no predicted component are drawn on the server's path
at render time; the derive matches a hand-written impl; a type both predicted and interpolated
still goes through the prediction sink only.

**Done when.** `cargo test -p euc_netcode -p euc_netcode_macros`; `cargo run -p xtask -- ci`.

**Review.** One sink per component: no type is accepted by both sinks.

**Built.** Provisional on: NETC-05 (`review`). One PR, on the plan the Decision Maker ruled
(`reviews/netc17-plan-review.md`, with its six required changes).

- **Registration.** `Prediction::interpolate_only::<T: Interpolated>()` registers a type that
  remote entities are drawn with and nothing predicts; `interpolate_only_with::<T>(PoseApply)`
  says who puts its newest pose on the entity (`PoseApply::Netcode`, the default, or
  `PoseApply::Game` for a game that drives the transform itself). The interpolated-only list and
  the predicted list never share a name: `register` or `interpolate` of an interpolated-only type
  moves it to the predicted ones, and `interpolate_only` of a predicted type does nothing.
  `interpolates_only::<T>()` says which route.
- **The interpolation sink.** `PredictionClient::install` adds it after the prediction sink, built
  from the final lists whatever order the game registered in, so replication's first-accepting
  rule gives no component to both. On each value it writes the component as replication would (a
  changed value, or the first), pushes every state into the entity's `InterpolationBuffer<T>`
  changed or not (review N1), and, for a type with a pose and an entity the client does not
  predict, puts the buffer's newest pose on the `WorldTransform` and teleports the body if there
  is one, so the drawn pose (`VisualOffset`) is measured from the newest state (required change
  1). A server removal or a despawn drops the buffer and `Drawn<T>`; a reroute keeps both.
  `PredictionClient::interpolated_only_values()` counts what it took.
- **Drawing.** The same `TypedSampler` and the one `InterpolationClock`: one delay and one render
  tick for every interpolated type, which keeps the input frame's single view lag true for every
  drawn body. A per-class delay must never apply to a hit-relevant class, or the view lag would
  have to be per class (a wire change and a person check). A type with a pose is drawn through
  `VisualOffset` only; a type without one gets `Drawn<T>`, its value at render time, and
  `drawn_or::<T>(world, e)` gives `Drawn<T>` or else `T`. The non-pose fields of a type with a
  pose (an NPC's stance) are drawn at their newest value: a game that needs them on time puts
  them in a component of their own. An entity with no `WorldTransform` is still sampled into
  `Drawn<T>`.
- **`#[derive(Interpolated)]`** in `euc_netcode_macros` (`src/interp.rs`), re-exported from
  `euc_netcode`. Each field's rule comes from its written type (the last path segment): `f32`,
  `f64`, `Vec3`, `DVec3` and `WorldPos` linear and `Quat` slerped through the new `Blend` trait;
  `bool`, the integers and `char` step. Any other type is a compile error unless the field
  carries `#[interpolate(..)]`: `linear`, `step`, `angle` (`lerp_angle`), `hermite = <f32
  velocity field>` (run on by that velocity past the newest state; every other field holds) or
  `phase = <steps>` (`lerp_phase`, the short way round a ring, held when extrapolating, review
  N3). `#[interpolated(pose)]` takes `pose()` from `InterpolatedPose`. Deviation from the spec's
  "chosen per field by reflection": the derive reads the written type from the tokens; no
  `interpolate.*` reflect namespace until a tool needs it. The fixture's `Remote` uses the derive;
  `NetPawn` and `NetProjectile` keep their hand-written impls (follow-up: move them onto the
  derive). Compile-fail cases are doctests in `euc_netcode`.
- **Drawn bodies (required change 2).** `euc_gameplay_weapons::DrawnBodies::of` keeps only bodies
  with a hit-relevant collider, which the server rewinds. Any other interpolated body (a door, a
  prop) is drawn interpolated but traced at its simulated pose, the newest the client has, while
  the server traces it live. Remote pawns are hit-relevant, so NETC-06/07 behave as before.
- **Hit relevance for games.** Anything a player can shoot and that moves is hit-relevant
  (`euc_gameplay::hit_zone_collider`). Doors and props are hit-relevant only if they must stop
  shots exactly as drawn. A hit-relevant NPC is rewound on the server with no server change (the
  rewind buffer records every hit-relevant collider on a body that moves) and counts against
  `physics.rewind_max_colliders` (44 B a collider a tick).
- **Tests.**
  - `euc_netcode` `tests/plugins.rs`: `doors_and_npcs_nothing_predicts_are_drawn_on_the_servers_path`
    (on `cross_continent` for 30 s: a door, an NPC and an animated entity; each frame the NPC and
    door simulate at the buffer's newest pose and are drawn at the sample at render time, the NPC
    on the circle the server walks within 2 cm and about 4× smoother than its simulated path, its
    stance at the newest value; `Drawn<Gait>` equals the sample and its phase wraps 30 or more
    times, never back the long way) and
    `a_type_registered_both_ways_goes_only_through_the_prediction_sink` (both orders: predicted,
    interpolated, and the interpolation sink took nothing). With the sink not applying the pose,
    the first test fails (no `WorldTransform`).
  - `euc_netcode_macros` unit tests: the derive's output for every rule, and its errors (an
    unknown type, `hermite` naming a missing or non-`f32` field, rules on the wrong type, two
    rules, a rule on an enum).
  - `euc_gameplay_net` `tests/npc.rs`: a networked hitscan at a moving NPC registered with
    `interpolate_only`, aimed at its drawn chest and drawn up to 0.33 m from its simulated pose,
    is confirmed in the body zone 45 of 45 times, with no rewind collider dropped. The mutation,
    with the client's NPC box not hit-relevant so `DrawnBodies` leaves out its `VisualOffset`:
    23 of 45 confirmed, the rest the server's alone.
  - `euc_gameplay_weapons` `tests/weapons.rs`: a door that is not hit-relevant is traced at its
    simulated pose, a hit-relevant target at its drawn one.
  - `bench_interp_only_450`: the 450 entities registered interpolated-only, reported apart from
    `bench_interp_450` (review N4): 0.117 ms median in release, against 0.116 ms for
    `bench_interp_450` in the same run on the same machine (budget 0.15 ms).
  - `euc_gameplay_net` `tests/derive_interpolated.rs` (PR review): mirrors of `NetPawn` and
    `NetProjectile` with the derive (`hermite` on x, y, z, `angle` on yaw, `step` on the mode) give
    the hand-written `interpolate`, `extrapolate` and `pose` bit for bit over 2,240 and 2,240 cases;
    with `angle` left off yaw the pawn's fails.
- **Follow-ups from PR #375's review (non-blocking).** Teleport the body only when the pose
  changed; the sink and `Drawn<T>` paths in the allocation test; no `Vec` from `colliders_of` in
  `DrawnBodies::of`; `phase` limited to unsigned integers or its signed wrap documented; a game
  type named like a primitive (`f32`, `bool`) would take that primitive's rule, to be documented.
- **Still open.** Easing the drawn pose when an interpolated-only entity moves to prediction is
  NETC-05's path (the sampler drops the buffer and eases from the drawn pose) and is untested here
  (review N2). Moving `NetPawn` and `NetProjectile` onto the derive. Registering `AnimNetState`
  waits on ANIM-08; the test uses a stand-in with its state and wrapping phase.

**From REPL-07.** Under a saturated budget an entity is sent at least every `tick_rate / min_hz`
ticks, and lower priorities wait that long. With the default class `min_hz` of 1, a far prop can
go up to 1 s without a state (58 ticks at p99 in `bandwidth_golden`), longer than the
extrapolation cap, so it freezes. An interpolated class should set `min_hz` so that `1 / min_hz`
is within the extrapolation cap. Near pawns are covered: within 100 m they waited at most 2
ticks.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-a.md` A5, with `AnimNetState`'s registration carried to ANIM-08; record `reviews/done-sweep/NETC-17.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### NETC-18 View time at the trigger press

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | NETC-07, NETC-17 | done |

**Goal.** A shot's view time is the render tick the client drew when the trigger was pressed,
not when the frame was built. The client records the render tick at each press edge (not
reconstructed from the edge's sub-tick fraction) and sends it as the frame's view lag when the
frame has a fire press, and its drawn trace for that shot samples every interpolated pose at
that time, so the client and the server trace one moment. From NETC-07's plan review
(amendment): out of NETC-07, which keeps the per-frame view time.

**Tests.** A press late in a frame against a fast strafer is confirmed in the right zone, and
with the press time ignored it is adjusted or missed; the press's view time stays inside the
band and the ceiling.

**Done when.** `cargo test -p euc_netcode -p euc_gameplay_net`; `cargo run -p xtask -- ci`.

**Review.** Client and server trace the same moment; no wire change past input v3 unless the
person approves one.

> **From NETC-07's review (PR #374).** Also here, at the next touch of the lag compensator:
> - The cover rule's statics are the live ones: a destroyed static that is not hit-relevant is
>   forgotten, and a static built or teleported inside the grace counts as cover at every tick,
>   so the hit is refused wrongly. Keep statics added or moved in the window in the rewind
>   buffer, or check them against their own history.
> - Clear the cover cache each tick (it is keyed by the newest recorded tick and kept).
> - Make the `NetId` requirement on a projectile's cover target match hitscan's.
> - `bench_cover_rule_16` gives each target one collider; measure with real pawns and hit zones
>   (about 260 rays).
> - Mark `QueryFilter` `#[non_exhaustive]` with a constructor note.
> - `ShotImpact` names the target even when the cover rule refused the hit.
> - `hitreg.rs`'s formulas do not subtract `in_cover`.
> - At the minimum `physics.rewind_ticks`, a projectile at the window's edge flies live.

> **Note from the review of #408 (ACHT-11).** These numbers were measured with every server
> pawn's body, and so its rewind slot, a tick behind its step (two for a turning pawn's hit
> zones on alternate ticks). They stand as measured and are re-measured under NETC-20.
>
> **Re-measured under NETC-20.** The numbers here are the same with the server's pawns at their
> step's pose, and that says nothing for or against the fix: these checks cannot see a server
> pose that lags the view. The strafe suites aim at the centre of the chest or head, so an
> error under the volume's half-width (0.15 m for the head; main's worst was 0.134 m) still
> hits on both sides. The press scene aims 3 cm inside the head's trailing edge, and a lagging
> head moves onto that aim. The two press mutations are caught on the client's own trace.
> NETC-20's leading-edge control (`a_press_at_the_leading_edge_is_confirmed_in_the_head`) is
> the check that moves: 0 of 45 in the head on main, 45 of 45 after.

**Built.** Provisional on: NETC-07 and NETC-17 (both `done`). One PR, on the plan the Decision Maker
ruled (`PressViews::record` from the game's pump, the mask in `NetcodeConfig`, the review items
here with the statics limit as its own physics WP).
- **Press views.** `euc_netcode`'s `PressViews` (new `src/press.rs`), a client world resource: a
  fixed ring of `PRESS_VIEWS` (8) presses, each a button and the render tick on screen when the
  game handled it, and the drawn render tick, which `PredictionClient::interpolate` sets at each
  `Extract`. `record(button)` stamps a press (`false` and counted in `dropped` when the ring is full
  or nothing has been drawn); `stats()` gives `PressStats { recorded, used, unstamped_presses,
  dropped }`. There is no engine-owned input pump, so the game calls `record`; a game that does
  not keeps today's per-frame view and counts each masked press as unstamped (logged once, debug).
- **The frame's view.** `NetcodeConfig::view_press_buttons: u64` (default 0; game wiring, not a
  setting) names the buttons whose press takes its view; `NetcodeClientPlugin::new` refuses a bit
  past the input schema's buttons. A frame with a masked press (an edge, or the button down where
  the last built frame had it up) takes the first recorded press of a masked button as its view
  lag; the rest of the ring goes with the frame. Two masked buttons pressed in one frame share the
  first press's view. No wire change: input stays v3, and the server's band and ceiling apply.
  `euc_gameplay_net`'s `NetIntent::press_buttons()` gives the mask of the fire and melee buttons.
- **The client's trace at the press.** `PredictionClient::begin_press_view(world, render_tick)`
  poses each remote interpolated entity at the press render tick for the tick's prediction, by
  swapping its `VisualOffset` for the offset at that tick (`Sampler::offsets_at`, into reused
  buffers); `end_press_view` restores the offsets right after `advance`. Re-simulation runs in
  `reconcile`, never inside the press view, and the drawn trace runs only on the first prediction,
  so nothing else sees the press poses (`press_posed()` is 0 after). Deviation from the plan: the
  poses go through `VisualOffset`, so there is no `PressPoses` resource and `DrawnBodies` is
  unchanged.
- **From NETC-07's review**, item by item:
  - Statics in the window: built by physics' **PHYS-20** (review). Open, from its review, and filed as
    NETC-52: a `degraded` counter beside `view_failures` for views and cover checks taken while the window
    holds dropped statics (`RewindStats::dropped_statics`), so ACHT-01 can discount them.
  - Cover cache: `cover::end_tick` drops it after the server's projectile step, the tick's last
    user. Done.
  - `NetId` requirement: a projectile's cover check takes whatever it hit (a hit zone's owner or
    the entity), as hitscan's does; `projectile_hits` counts hits on an entity. Done.
  - `bench_cover_rule_16`: each target is a body collider and nine hit zones (ten hit-relevant
    colliders): 292 rays, 0.32 ms a tick median (release, this container; was 40 rays, 0.03 ms with
    one collider). Done; the bound is now 300 rays.
  - `QueryFilter` is `#[non_exhaustive]` with a constructor note; the five struct expressions
    outside `euc_physics` use the builder methods or a copy. Done.
  - `ShotImpact`: `projectile_impact` takes an `ImpactAuthority` (`Damage`, `Cosmetic`,
    `Refused`); a refused hit's impact names no target. Done.
  - `hitreg.rs` subtracts `in_cover` in both sums. Done.
  - The projectile at the minimum `physics.rewind_ticks` that flies live: left documented. Tracked
    here.
- **Tests.** `euc_gameplay_net/tests/hitreg.rs` (a client drawing 4 frames a tick, `Setup::
  frames_per_tick`; the shooter taps fire in the first frame after a tick, aiming 3 cm inside the
  trailing edge of a strafer's head): `a_press_between_frames_is_traced_at_the_frame_on_screen`
  gets 45 of 45 in the head at 60 and 150 ms round trips, with 45 presses used, none unstamped and
  no view clamped (no ceiling allowance needed); `ignoring_the_press_loses_the_head` gets 10 of 45,
  and so does skipping `begin_press_view` (a manual mutation). `tests/cover.rs`: the refused
  rocket's impacts name no target, and with the rule off one does (mutation: naming the target
  fails it). `euc_netcode/tests/alloc.rs`: a press every frame with 64 remote entities posed and
  restored allocates nothing. `tests/plugins.rs`: a mask past the schema is refused. Unit test:
  the first press of a masked button wins and the rest go.
- Still open: a game-side input pump that calls `record` (the 3D slice's), and NETC-17's
  follow-ups (its Built note); the `degraded` counter beside `view_failures` (NETC-52).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 12; not Provisional on PHYS-20 (Q5); filing: NETC-52, the `degraded` counter; record `reviews/done-sweep/NETC-18.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### NETC-19 Hit-registration scenarios as an agent tool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-08 | done |

**Goal.** `netcode_hitreg_scenario` (`{scenario, profile, tick_hz, players, phase?}`), the spec's
agent-surface command: run `euc_gameplay_net`'s hit-registration suite headless as a library
behind that crate's `tools` feature, and answer agreement, p99 rewind µs and disagreement
samples. It refuses `tick_hz: 128` with more than 48 players unless `phase: "P7"` is set. Needs
`session.manage` and `net.simulate`, plus `perf.measure` for its timings. Split out of NETC-08 by
its plan review, because the suite lives a layer above netcode.

**Tests.** Contract tests; a 4-player scenario answers the same agreement as `tests/hitreg.rs`; the
128 Hz refusal.

**Done when.** `cargo test -p euc_gameplay_net -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** The refusal keeps a P6 run off the 150-player 128 Hz bench.

> **Note from the review of #408 (ACHT-11).** These numbers were measured with every server
> pawn's body, and so its rewind slot, a tick behind its step (two for a turning pawn's hit
> zones on alternate ticks). They stand as measured and are re-measured under NETC-20.
>
> **Re-measured under NETC-20.** The numbers here are the same with the server's pawns at their
> step's pose, and that says nothing for or against the fix: these checks cannot see a server
> pose that lags the view. The strafe suites aim at the centre of the chest or head, so an
> error under the volume's half-width (0.15 m for the head; main's worst was 0.134 m) still
> hits on both sides. The press scene aims 3 cm inside the head's trailing edge, and a lagging
> head moves onto that aim. The two press mutations are caught on the client's own trace.
> NETC-20's leading-edge control (`a_press_at_the_leading_edge_is_confirmed_in_the_head`) is
> the check that moves: 0 of 45 in the head on main, 45 of 45 after.

**Built.** Provisional on: NETC-08 (`done`). One PR, on the plan the Decision Maker ruled
(`reviews/netc19-plan-review.md`: the trait in netcode with the runner from `euc_gameplay_net`,
`net.simulate` alone with a Resolution note and the multi-permission question Open, 128 Hz "not
supported yet" behind its own gate).
- **Netcode** (`src/surface.rs`, `tools`). `HitregRunner` (`scenarios`, `run`), `HitregRequest`,
  `HitregReport`, `HitregError` (`Invalid`, `UnknownScenario`, `Unsupported`, `Failed`) and
  `NetcodeSurface::with_hitreg`. `netcode_hitreg_scenario` checks the profile against transport's
  `PROFILES`, the gate (`HITREG_128HZ_PLAYERS`, 48, unless `phase: "P7"`), the tick rate (60 or
  128) and caps the ticks (`HITREG_DEFAULT_TICKS` 660, `HITREG_MAX_TICKS` 3,600) before a runner is
  called; no runner attached is `not_found`. The description says each run builds its own worlds.
- **Runner** (`euc_gameplay_net`, new `tools` feature: `dep:euc_kernel` and `euc_netcode/tools`).
  `src/harness.rs` is `tests/common/mod.rs` moved into the library (with `Scene::with_conditioners`
  and `try_connect_and_own`), and `tests/common/mod.rs` re-exports it; the tests turn `tools` on
  through a dev-dependency on the crate itself, and `extern crate self as euc_gameplay_net` keeps
  the harness's paths. `src/hitreg.rs` holds NETC-06's and NETC-18's scene pieces (rifle, heads,
  placing, scripts, aims, `setup`, `press_setup`, `run`, `verdicts`, moved out of
  `tests/hitreg.rs`), `run_bounded` (a tick cap and a deadline closure) and `HitregScenarios`: a
  scene of its own per call with each client on the profile's conditioner (seeded per client),
  2 to 16 players, 60 Hz only; a wall-clock budget from `Instant` under one `#[allow]`, deciding
  only when to stop.
- **Timing.** With `tools`, the server's hitscan view times the rewound view's build into a
  `RewindTimings` ring when the runner has inserted one (allocated once); nothing reads it but the
  report. The verdicts with the timing on and off are equal (tested).
- **Samples** are `HitResolved` rows that disagree (`ServerOnly`, `NoHit`, `OriginMismatch`), at
  most 16, reported as connection ids, entity bits, shot numbers, claims and verdicts.
- **Bounds.** A game build has none of this: the feature is off outside dev and test builds,
  `euc_kernel` is optional under it, and `cargo check -p euc_gameplay_net --lib` builds without
  it. `xtask check-deps` and `check-server` pass in `ci`.
- **Tests.** `euc_gameplay_net/tests/hitreg.rs`:
  `the_runner_answers_what_the_scene_does_with_timing_on_or_off`,
  `a_run_past_its_cap_or_budget_is_truncated`, `the_runner_refuses_what_it_cannot_run`; the
  existing six hit-registration tests (and the ignored 16-player suite) unchanged. `euc_netcode/tests/plugins.rs`:
  `hitreg_scenarios_keep_the_p7_gate_and_their_bounds` with a stub runner, and the contract test's
  list. `euc_engine_mcp/tests/contract.rs`: `the_hitreg_scenario_runs_on_a_scene_of_its_own`.
  `catalogue.json` regenerated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 16; record `reviews/done-sweep/NETC-19.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### NETC-20 A server pawn's body is at its step's pose

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | ACHT-11, NETC-18 | done |

**Goal.** On the server, a pawn that prediction steps is at its step's pose for tick N in its
body, its hit-zone colliders, the rewind slot for N and its `WorldTransform`. Today none of them
are. The server's schedule runs `physics.sync_in`, then `SERVER_BEFORE` (the step), then
`physics.step`, which records the rewind slot, then `SERVER_AFTER`, then `physics.sync_out`. So
`sync_in` gives the pawn's kinematic body tick N-1's pose, and the rewind slot for N holds the
pawn's capsule at N-1, on every tick. On every other tick of a turn, `sync_out` writes the N-1
pose back over the pawn's transform, because the re-normalised quaternion differs in its last
bits. The hit zones take their transforms from it, so they reach `sync_in` a tick later again:
a turning pawn's head is at N-2 on those ticks. A client's view of tick N is `NetPawn(N)`, so
the server judges a claim against a target a tick or two behind where the shooter saw it, about
5 cm at 128 Hz and 11 cm at 60 Hz at strafe speed. Readers:
- the lag-compensation rewind and the hitscan judge;
- projectile cover;
- ACHT-03's line of sight against live bodies;
- interest;
- gameplay systems after the step.

ACHT-11 found it in BEH-10's bot fill soak and moved the motion record to the `NetPawn` mirror,
which stays the right source. Nothing else is fixed.

**Scope.** The chosen order must give the step's pose to the body and the hit zones before
`physics.step` records the rewind slot. The options:
- the server steps pawns before `sync_in`;
- the stepped pawns' bodies, and their hit zones', are re-synced after `SERVER_BEFORE` and
  before `physics.step`;
- `sync_out` never writes a kinematic body's pose back. This one alone is not enough: the body
  and the rewind slot stay a tick behind.

ACHT-11 tried the last one. It turned `ignoring_the_press_loses_the_head` (`tests/hitreg.rs`)
green, which shows the suite's 3 cm aim margin is calibrated on the stale pose and not on the
view at the press alone. The view timing NETC-18 settled has to be re-checked in the same change.
This WP may be split in two: the order with the pose-equality tests, then a re-calibration of the
hit-registration suite.

**Tests.** First, before any re-tuning:
- on every tick, turning and not, a server pawn's rewound capsule pose and its head zone's pose
  for tick N equal the step's pose for N (`NetPawn(N)` and the rig);
- `ignoring_the_press_loses_the_head`, and the mutation that skips `begin_press_view`, still
  fail. An aim margin that has to change is derived from the target's motion per tick, not
  fixed at 3 cm.

Then the hit-registration suite passes, with any change to its numbers explained. NETC-06,
NETC-18 and NETC-19's recorded numbers are re-measured.

**Done when.** `cargo test -p euc_physics -p euc_netcode -p euc_gameplay_net`;
`cargo run -p xtask -- ci`.

**Built.** One PR, on the plan the Decision Maker ruled (`reviews/netc20-plan-review.md`, with
its addendum on T4): option A.
- **The order.** `euc_physics` adds an empty marker, `physics.pose_colliders`
  (`POSE_COLLIDERS`), before `physics.sync_in`, writing what the syncs write so the parallel
  executor keeps it in place. Netcode's server adds `netcode.server.before` before it, so the
  pawn and weapon step runs before `sync_in`, as a client's prediction runs before its world
  schedule. `gameplay.movement` runs before the marker; `gameplay.hit_zones`, `test.heads` and
  any game's collider posing run between it and `sync_in` on every side. `euc_gameplay_net` pins
  `gameplay_net.publish_rigs` between `gameplay.movement` and `netcode.server.before`, and on a
  client `gameplay_net.follow_pawns` before the marker. `sync_out`'s write-back is unchanged; it
  now carries the step's pose through physics' f32 frame and a re-normalised quaternion.
- **What the step spawns.** A body the step spawns is now created at this tick's `sync_in`.
  `PhysicsWorld::hold_first_step(entity)` leaves that dynamic body out of the step that follows
  (disabled for one step), so it is first stepped at the tick after its spawn, as before NETC-20
  and as on the client; the server step asks for it for every entity spawned under a key in
  `netcode.server.before`. Only dynamic bodies are held, each request is used once, one the next
  step finds unused is dropped, and the held set is sorted.
- **Measured on main first (red).** On the hit-registration pair, over 237 ticks of a strafing,
  turning target: rewind slot N held the capsule and the head at the step's pose for N on 7
  ticks, N-1 on 194 and N-2 on 36 (worst 0.134 m); the transform after `sync_out` was the step's
  on 165, N-1 on 36 and neither on 36 (worst 0.067 m). After: all 237 at N for all three, worst
  0.2 µm against a stated tolerance of 0.1 mm and 1e-4 rad.
- **A predicted spawn with a dynamic body (T4, for NETC-22).** A grenade under gravity thrown
  under a key on both sides (`tests/plugins.rs`): on main the client's prediction already ran
  two physics steps behind the server's; over 600 ticks all 435 compared states differed, 393
  server states came back `Corrected`, and each client rolled back about 185 times. A body is
  never adopted in place (`compare_spawn` skips bodies). Without the hold the move put the server
  one step further ahead; with it the server's first step is at the spawn's next tick, as on
  main.
  - **Correction (NETC-22, 2026-11-13). The figures in this bullet are superseded.** The
    grenade scene's `registry()` did not register `SpawnKey` with replication, so no server
    grenade ever matched its client's copy: every copy expired and the server's entity was
    predicted apart from it, with no body. "435 compared, 435 different, 393 `Corrected`, about
    185 rollbacks" and "two physics steps behind" measured that fault in the test scene, not
    the engine; `euc_gameplay_net` registers `SpawnKey`, so games were not affected. With
    `SpawnKey` registered, main (d608c2b) over the same 600 ticks: 587 first predictions
    compared and 25 different, 20 server states `Corrected`, 20 rollbacks a client (two a
    grenade), 0 of 10 adopted, 0 expired (`ci-logs/netc22-main-red.log`). The copy agreed with
    the server while it was a copy; the fault was at the hand-over (NETC-22's Built note). The
    hold itself and its step-count test stand.
- **Numbers.** The same before and after: the hit-registration suite (all 45 of 45 per shooter
  at agreement 1.0, the 16-player run 360 claims at 1.0000 on each link), the press scene (45 of
  45 in the head at 60 and 150 ms), the projectile, cover, visibility and fire suites, ACHT-02's
  two-minute and ten-minute soaks (0 at Review, 0 pushes, the same rollbacks per client:
  [147, 153, 146, 148, 76, 75, 77, 77] over ten minutes), and BEH-10's fill soak (0 at Review).
  BEH-10's pushes went from 0.162 m over 52 pawn-ticks (largest 0.0145 m) to 0.151 m over 48
  (largest 0.0149 m); one client's rollbacks went from 17 to 27 in the fill, the others 0.
  Those rollbacks come from one contact early in the run (the one-minute and the ten-minute
  runs both give 27, and 17 on main), where that client walks back into a bot. The direction
  is expected: a client predicts a contact against the remote pawn's body at its interpolated
  pose, about the interpolation delay in the past, and the server now resolves it against the
  other pawn at N-1 where main used N-2, further from the client's assumption. No recalibration
  was needed, so NETC-21 is not filed.
- **Why the hit numbers did not move, and the control that does.** The existing suites cannot
  see a server pose behind the view: centre aims tolerate up to the volume's half-width, the
  press scene's trailing-edge aim is moved onto by a lagging head, and the press mutations are
  caught on the client's trace. `a_press_at_the_leading_edge_is_confirmed_in_the_head` aims the
  same presses 3 cm inside the head's leading edge (`aim_leading_head`), where a head a tick
  behind is off the aim: 0 of 45 in the head on main (`netc20-leading-main.log`), 45 of 45 at a
  60 and a 150 ms round trip after (`netc20-leading-after.log`). With the trailing-edge test it
  bounds the view time's slot on both sides, end to end.
- **Where the logs were taken.** The before and after logs were taken on working trees over
  6fea899a, not on the head commit; full CI on the clean head covers every test that is not
  ignored, and the ignored ten-minute soaks exist only in those logs.
- **Keyed spawns only.** The hold covers entities spawned under a key. A prediction system that
  spawns a dynamic body without one has it stepped in its spawn tick, a tick earlier than on
  main; no engine system does, and the netcode plugin doc says to spawn bodied entities under a
  key. `gameplay_net.follow_sight_blockers` also moved before the marker on a client.
  - **Superseded (NETC-22, 2026-11-13).** The exception is gone: the hold covers every dynamic
    body the step adds, under a key or not. That is main's timing before NETC-20 for every
    such body (the step ran after `sync_in`, so a body it added was created by the next tick's
    sync and first stepped then); "a tick earlier than on main" for an unkeyed body was the
    only behaviour NETC-20 moved, and it moves back.
- **Mutations.** `ignoring_the_press_loses_the_head` still finds 10 of 45 in the head, and with
  `begin_press_view` skipped `a_press_between_frames_is_traced_at_the_frame_on_screen` fails
  at 10 of 45 (`netc20-press-mutation.log`). The pose test fails on main.
- **Tests.** `euc_gameplay_net/tests/server_pose.rs`:
  `a_server_pawn_and_its_head_are_recorded_at_the_steps_pose`,
  `a_live_trace_in_the_step_sees_the_last_steps_world`,
  `a_press_at_the_leading_edge_is_confirmed_in_the_head` (`tests/hitreg.rs`),
  `pawns_walking_into_each_other_move_the_same_in_either_order`,
  `the_server_steps_pawns_before_colliders_are_posed`; `euc_netcode/tests/plugins.rs`:
  `a_predicted_spawn_with_a_dynamic_body_is_first_stepped_the_tick_after` (fails without the
  hold) and the server order test; `euc_physics/tests/physics.rs`:
  `a_held_body_is_left_out_of_its_first_step_only`. The ACHT-02 and BEH-10 soaks print their
  pushes and each client's rollbacks.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 13; record `reviews/done-sweep/NETC-20.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### NETC-22 A predicted spawn with a dynamic body agrees with the server

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-20 | done |

**Goal.** A predicted spawn with a dynamic body (a grenade, a thrown prop), spawned under a key on
both sides, is simulated alike by the server and the client that predicts it, and its server
entity takes the client's copy's place. On main the copy agrees with the server while it is a
copy, but a body is never adopted in place: `compare_spawn` skips copies with a body, the
re-simulation puts the server's entity in with no body until the next sync, and the next server
state corrects it, two rollbacks a grenade. (NETC-20's Built note first gave a different
diagnosis, "two physics steps behind"; that measured a fault in the test scene and is corrected
there.)

**Scope.**
- One first-step rule for both sides, which keeps or replaces NETC-20's
  `PhysicsWorld::hold_first_step`. The hold covers only entities spawned under a key: a dynamic
  body a prediction system spawns without one is stepped in its spawn tick on the server. The
  rule covers both, and what `SERVER_AFTER` sees of a held body in its spawn tick.
- Find which steps the client misses: a body created at the world schedule's `sync_in` after the
  prediction callback, re-simulation from before the spawn, and the copy's body after the swap.
- Adoption with bodies: the ring's body history moved to the server's entity.

**Tests.** NETC-20's grenade scene, with `SpawnKey` registered and the agreement check: each
client's prediction of every grenade at the server's tick is what the server simulated, no
grenade's server state is `Corrected`, and the copy is adopted without a rollback. The baseline
is main with the scene fixed (`ci-logs/netc22-main-red.log`, d608c2b): over 600 ticks, 587 first
predictions compared and 25 different, 20 `Corrected`, 20 rollbacks a client, 0 of 10 adopted.

**Done when.** `cargo test -p euc_physics -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** The server stays authoritative throughout; this is the client's view. It does not
block ACHT-10.

**Built.** Planned in `reviews/netc22-plan.md`; ruled in `reviews/netc22-plan-review.md` (go,
with C1 to C11 and an addendum on C6). Provisional on: NETC-20 (`done`), NETC-16 (`done`). No
wire, codec, `Hello`, channel or schema change, and no protected area.

- **The baseline was partly a test fault (C1).** The grenade scene's `registry()`
  (`euc_netcode/tests/plugins.rs`) never registered `SpawnKey` with replication, so no server
  grenade matched its client's copy. It registers it now, and NETC-20's Built note carries a
  dated correction. The corrected main numbers are in Tests above.
- **It cannot happen silently again (C2).** Netcode's plugins put a `SpawnKeyCheck` resource in
  the world: whether `SpawnKey` is registered with replication on that side, and how many keyed
  spawns were made while it was not. The first logs an error.
- **One first-step rule.** A dynamic body the prediction step adds is made in that tick, held
  out of that tick's physics step and first stepped the tick after. In that tick the systems
  after the step see it at its spawn pose, at rest; nothing collides with it; no scene query
  hits it and no rewind slot records it, on either side, as if it were made a tick later
  (which is when main made it before NETC-20). Its pose and velocity can be read and set: a
  velocity set after the step in the spawn tick is the body's from its first step.
  - **Server (C3).** The hold covers every entity that had no `RigidBody` when
    `netcode.server.before` began, gained one during it, and has no body yet: spawned under a
    key, spawned with none, or an existing entity given a body. The two lists are sorted and
    reused, so there is no allocation per tick after warm-up; each hold is used once and an
    unused one is dropped. NETC-20's "keyed spawns only" exception is gone (noted there).
    Kinematic and static bodies are never held.
  - **Client (C4).** The world schedule runs after the prediction callback, so the predicted
    tick makes the body itself (`euc_physics::sync_in_entity`) and holds it
    (`PhysicsWorld::hold_body`), for every predicted entity that gained a `RigidBody` in the
    tick and every entity `PredictionContext::spawn` returned with one. The entity keeps the
    tick (`BodyAt`, private). A re-simulation that reaches the tick finds the body still here
    and puts it back at the entity's `WorldTransform`, at rest and awake, held. In the ticks
    before it, and while a rollback has the entity out of prediction (`Unspawned`), the body
    is held: disabled, in no step and no query.
  - **For games.** A system that gives an existing entity a body sets its `WorldTransform` in
    the same tick, each time the tick is simulated. In a re-simulation of earlier ticks the
    body is in the world, held; read whether the entity has a body yet from its predicted
    state, not from physics (the netcode plugin's doc says so).
- **Held means disabled (C5).** `hold_body` disables the body as `hold_first_step` does. A held
  body is in `PhysicsWorld::is_held` from the hold until the step after the held one starts;
  scene queries and the rewind slot leave it out for that time.
  - **What that means for lag compensation.** A remote client draws the server's state for
    tick N, which holds the new entity at its spawn pose, while rewind slot N does not have its
    body. For that one tick (16.7 ms at 60 Hz) a shot at view time N cannot hit a just-spawned
    dynamic body and is not blocked by it. Only dynamic bodies are held: kinematic and static
    ones (cover, doors, platforms) are in queries and the slot from their spawn tick. A game
    that wants a thrown prop shootable in its spawn tick makes it kinematic for that tick.
  - **Against main.** After NETC-20 a keyed held body was in queries after step N and in slot
    N; it is now first hit and first blocks a tick later. Before NETC-20 slot N had no body
    either. A grenade's first contact is in step N+1 on both sides, as on main.
- **Adoption with bodies (C6).** `PhysicsWorld::rebind_entity(from, to, rigid, shape)` gives the
  copy's body to the server's entity in place: the same handles, order, pose, velocity and
  contacts. It updates the sync's link, the body, each collider's entity, a pending hold and
  the rewind buffer's records of the body, so a live hit, a rewound hit and a contact event
  name `to`. `adopt` and `hand_over` call it after copying `RigidBody`, `Collider`,
  `WorldTransform` and the body's tick. The ring keeps body history by handle, so it carries
  over. `compare_spawn` now compares a copy with a body.
  - **Drawn between ticks (REND-17, review P1).** `hand_over` also gives the server's entity
    the copy's previous pose (`PreviousTransform::hand_over`, which lets it back into tick
    interpolation). Without it, on a frame with no tick the adopted entity was drawn at its
    current pose, up to a tick's motion ahead of where the copy was drawn (about 33 cm at
    20 m/s and 60 Hz). It covers both adoption paths and NETC-16's body-less adoption.
  - **Refused, with nothing changed:** the world does not allow it
    (`PhysicsError::RebindNotAllowed`); `from` is `to`; `from` has no synced body; `to` has a
    body or a link; `to`'s `RigidBody` or `Collider` is not what the body was made from.
  - **The server never rebinds, structurally.** `PhysicsWorld::set_allow_rebind` is off by
    default and only netcode's client plugin turns it on. The ruling first asked for a refusal
    on a world with a rewind buffer; every world has one by default
    (`physics.rewind_ticks` = 48), clients included, so the addendum replaced it with this
    opt-in and accepted updating the rewind records. A server's rewind records, which hit
    claims and the line-of-sight sampler are judged against, are never rewritten.
- **Numbers**, 600 ticks, 10 grenades a client, against main with the scene fixed:

  | Run | First predictions different | `Corrected` | Rollbacks a client | Adopted |
  |---|---|---|---|---|
  | main | 25 of 587 | 20 of 330 | 20, 20 | 0, 0 |
  | now | 0 of 587 | 0 of 350 | 0, 0 | 10, 10 |
  | main, thrown down at 6 m/s onto a bouncy platform | 213 of 587 | 20 | 20, 20 | 0, 0 |
  | now, the same | 0 of 587 | 0 of 350 | 0, 0 | 10, 10 |
  | main, body given 8 ticks after the spawn | 160 of 787 | 20 | 19, 20 | 1, 0 |
  | now, the same | 0 of 787 | 0 of 516 | 0, 0 | 10, 10 |
  | main, server 1 m higher (forced mismatch) | 213 of 587 | 20 | 20, 20 | 0, 0 |
  | now, the same | 188 of 587 | 20 | 10, 10 (one a grenade) | 0, 0 |
  | main, 20 % loss | 68 of 598 | 20 | 17, 23 | 0, 0 |
  | now, the same | 0 of 598 | 0 of 244 | 0, 1 | 8, 9 |

  In the forced mismatch the last ten ticks of every life agree on both. On the lossy link
  the history of every tick agrees now (82 of 600 differed on main).
- **Tests.** `euc_netcode/tests/plugins.rs`, with main's result in `netc22-main-red.log`:
  - `a_predicted_grenade_agrees_with_the_server` (red on main): the WP's test, and both sides'
    systems after the step see each new body at its spawn pose, at rest, not hit by a ray.
  - `a_thrown_grenade_that_bounces_agrees_with_the_server` (red, C8): a velocity set during
    the hold, and a bounce; 22 bounces seen.
  - `a_body_given_to_an_existing_entity_is_first_stepped_the_tick_after_on_both_sides` (red,
    C3 and C4): the server's step count is the body's age less one, and the client agrees for
    the 32 ticks it falls.
  - `a_wrong_predicted_grenade_is_corrected_with_one_body` (red: exactly one rollback a
    grenade, main has two).
  - `a_predicted_grenade_keeps_one_body_on_a_lossy_link` (red): one body a grenade, none
    without its entity, at most one rollback for each grenade not adopted.
  - `a_replay_from_before_a_grenades_spawn_is_identical` (red, C7a): as the copy and as the
    server's entity; the history, every predicted body's pose and velocity, and what the
    after-step system sees of the body put back are what they were with the new body.
  - `a_spawn_a_replay_does_not_repeat_leaves_no_body` (red, C7b and C7c): a copy the server
    never spawns, inside its thrower; the replay without it leaves its body where it was after
    every tick, the pawn goes where the server's went, the copy and its body go, and a second
    client's copy expires; both clients end with the bodies they had.
  - `a_held_grenade_does_not_touch_a_body_at_its_spawn_point` (C5; passes on main, where the
    client has no body in the spawn tick and the server holds a keyed one; it is the test that
    kills "held but not disabled"): the thrower's state in the spawn tick is exactly a run's
    with no throw, on the server and in the client's history, and differs from the tick after.
  - `a_body_the_server_step_spawns_with_no_key_is_first_stepped_the_tick_after` (red),
    `a_keyed_spawn_without_spawn_key_registered_is_counted` and
    `only_a_clients_world_lets_a_body_move_to_another_entity` (new calls). NETC-20's
    step-count test is unchanged.
  - `an_adopted_grenade_is_drawn_between_ticks_where_its_copy_was` (P1): clients at two frames
    a tick with tick interpolation; on every frame with no tick the grenade is drawn between
    its last two ticks' poses at the frame's `TickAlpha`, the frames on which the copy was
    replaced included. `euc_physics/tests/tick_interp.rs`:
    `a_previous_pose_is_handed_to_the_entity_that_takes_anothers_place`.
  - `euc_physics/tests/physics.rs` (new calls): `an_entitys_body_can_be_made_before_the_sync_and_held`
    (also: a held body is in no query and not in that tick's rewind slot),
    `a_rebind_that_would_break_the_sync_is_refused_with_nothing_changed` (the opt-in and seven
    refused calls, state hash unchanged), `a_synced_body_moves_to_another_entity_in_place`
    (live hit, rewound hit from before the rebind and `ContactBegin` name `to`; one body after
    `despawn(from)` and the next sync; a snapshot from before restores),
    `two_runs_with_a_rebind_have_the_same_state`.
- **Mutations** (`ci-logs/netc22-mutations.log`; none survives):

  | Mutation | Tests that fail |
  |---|---|
  | `move_body` does nothing | 5: agreement, bounce, given body, lossy, replay |
  | the client makes and holds no body in the predicted tick | 6 |
  | a body still here when a replay reaches its tick is not reset | replay |
  | C4: the client marks only what `spawn` returned | given body |
  | C7: an `Unspawned` copy's body is not held | unrepeated spawn |
  | C5: the client's held body is not disabled | spawn point, unrepeated spawn |
  | C5: the server's held body is not disabled | 8 |
  | C5: a scene query hits a held body | agreement, bounce, given body |
  | a rewind slot records a held body | the physics hold test |
  | C3: the server holds nothing | 8 |
  | C6: the colliders keep the old entity | the physics move test |
  | C6: the rewind records keep the old entity | the physics move test |
  | C6: the taker's components are not checked | the physics refusal test |
  | C6: a taker with a body is accepted | the physics refusal test |
  | C6: `rebind_entity` ignores the opt-in | the client-only test |
  | C6: the client plugin does not opt in | 6 |
  | C2: an unregistered keyed spawn is not counted | the count test |
  | C3: the server holds only entities with a `SpawnKey`, as on main | the no-key test |
  | P1: the hand-over does not carry `PreviousTransform` | the between-ticks test |
  | P1: `NoTickInterpolation` is left on the taker | the previous-pose unit test |
  | the client drops `BodyAt` a tick after it is set | unrepeated spawn |

  No mutation separates "the server holds an existing entity given a body" from "the server
  holds nothing": both go through one condition. The given-body test asserts the first
  directly (its step count); under "`SpawnKey` only" it still passes, because its grenade was
  spawned under a key.
- **Pinned numbers.** None moved, and no golden was regenerated (the capture golden passes as
  it is with `SpawnKey` in the scene's registry). ACHT-02's two-minute soak: rollbacks per
  client [37, 39, 36, 38, 23, 22, 22, 24], 0 at Review, as under NETC-20 and ACHT-10. BEH-10's
  fill: pushes 0.151 m over 48 pawn-ticks (largest 0.0149 m), rollbacks [0, 0, 27, 0], the
  same (`ci-logs/netc22-soaks.log`). The press, hit-registration, projectile, cover, visibility
  and fire suites pass with their pinned asserts unchanged in the full run on the head
  (`ci-logs/netc22-r3.log`).
- **Residuals.**
  - NETC-24 (filed below): a body-state restore fails whole when one of its bodies is gone.
  - The server's "no allocation per tick" is by construction (two reused lists), not measured.
    The client's list of entities with a body's tick is reused too, and an entity drops its
    `BodyAt` once the tick has left the history window.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch46-ruling-b.md` B6; record `reviews/done-sweep/NETC-22.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; reviewed in `netc22-pr413-review.md` (r3 approved); L7584, L7596, L8606). Every dependency is `done`.

### NETC-24 A body-state restore survives a body that is gone

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | NETC-22 | done |

**Goal.** A rollback restores the predicted bodies that still exist when one of the bodies in the
slot is gone. Today the restore fails whole (`PhysicsError::SnapshotMismatch`), so every
predicted body is left unrestored, not only the missing one. The trigger is a server despawn of
a predicted bodied entity inside the rollback window, followed by a rollback to a tick before
it. NETC-22 made adopted server entities keep a predicted body, so more entities can reach it.

**Scope.**
- Netcode's restore of a slot's body states restores the bodies that exist and drops the
  missing ones, counted in the prediction stats.
- Whether that is a new physics call or a filter in netcode is the implementer's plan to make.

**Tests.** The server despawns a predicted bodied entity inside the window; a rollback to a tick
before the despawn follows; every other predicted body is restored to its state at that tick,
and the re-simulation matches a run that never held the despawned body.

**Done when.** `cargo test -p euc_physics -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** Filed by NETC-22's ruling (C10, which called it NETC-23; that number went to
REND-17's follow-up). NETC-21 was named and deliberately not filed; the number is not reused.

**Built.** A new physics call, `PhysicsWorld::restore_present(snapshot, present)`, restores the bodies and joints of a body-state snapshot that still exist with the same kind, writing them to a caller-kept `present` snapshot first, and returns how many bodies it left out; a full snapshot restores as `restore` does. Netcode's history restore uses it with a `present` snapshot the client keeps, and counts the left-out bodies in `PredictionStats::bodies_gone`. Tests: `restore_present_leaves_out_a_body_that_is_gone` (physics: `restore` refuses the snapshot whole, `restore_present` puts the body still here back at its state then and returns 1) and `a_rollback_past_a_despawned_body_restores_the_bodies_still_here` (netcode's grenade scene: each time the server's despawn of a predicted grenade arrives, a rollback to the tick before its last prediction counts the gone body and ends with every predicted body's pose and velocity bit for bit where the prediction was; it ran 7 times). Mutations: netcode back on `restore` fails the count; `restore` with the failure counted fails the poses (from 268, newest 278).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch49-ruling-b.md` B3: MARK; record `reviews/done-sweep/NETC-24.md`, built in #559 (`96af1d93`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Reviewed in `reviews/p3b-batch1-pr559-review.md` (P6). Every dependency is `done`.

### NETC-25 Hit verdicts reach the shooter within RTT + input buffer + 1 tick

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-19, VER-05 | done |

**Goal.** The shooter hears the server's verdict on a shot within the transport's RTT, plus the
server's input-buffer target, plus 1 tick, for 99% of shots. The P3b to P4 gate depends on this
WP: VER-05's soak reports the spec's "Hit verdict latency" row without judging it until this
lands.

**Why.** The budget row (≤ RTT + 1 tick for 99%, hard limit RTT + 2 ticks) leaves out the
server's input buffer, so it was never reachable. A predicted shot at tick T reaches the server
just before the server simulates T, which is the client's lead later (`srtt/2` in ticks plus
`target_ticks`, `clock.rs`). The verdict then takes another `srtt/2` and a send interval to come
back. The floor is RTT + the input-buffer target + about 1 tick. The server's target is
`clamp(0.5 + 2·J + late_bump, 0.5, 3)` ticks (`buffer.rs`), so at 100 ms and 60 Hz the floor is
at most about 10 ticks. VER-05's 30 s development runs measured p50 11 to 12, p99 12 to 13 and
a largest of 13 ticks at 100 ms RTT with 2 ms jitter and 1% loss, 16 clients, so 1 to 3 ticks
are not accounted for. Its 10-minute run (`ci-logs/ver05-soak-final.txt`) measured p50 10, p99
12 and a largest of 13.

**Scope.**
- **A breakdown per shot.** Report-only fields in the hit stats: the client's lead at fire, the
  input's arrival margin at the server, the tick that judged, the verdict's send tick and the
  client's receive tick. Taken at 100 ms with 1% loss and at 100 ms with 0% loss.
- **The input lead at loss.** Measure `srtt_ms`, `target_ticks` and the late count at 1% loss.
  Inputs are sent with redundancy (default 6), so one lost datagram's frames arrive a tick later
  in the next one and should not count as late. If redundancy covers the losses and the late
  bump still grows, the bump is a defect: fix it here or file the fix.
- **A press in a late input frame is a lost shot.** VER-05's first 10 minute run: 43 of
  26,881 shots that clients predicted were never fired by the server (about 1 in 600), and
  every one had a synthesised server input frame for that client within 5 ticks of the shot's
  tick. The server ran the press's tick on a synthesised frame because the real one arrived a
  tick late, and the press edge was gone when it did arrive. Why frames are late at 1% loss:
  the server's late bump (at most 2.5 ticks, halving every 600 ticks) decays below one tick
  about 30 s after a client connects; from then on, a lost datagram's frame, which redundancy
  delivers in the next datagram one tick later, misses its tick. The soak counts about one
  late tick a client every 12 s, and one tick in 21 of its script holds a fire press. A lost
  fire press at 1% loss is a gameplay defect. Either the margin covers one lost datagram
  while the link is losing any (so redundancy does its job), or a press edge in a frame that
  arrives late is still applied, or both; the plan says which and what each costs in verdict
  latency. Repro: `cargo run --release -p xtask -- soak net --seconds 60 --clients 16 --seed 1`
  (2 unfired shots, on client 9, which connects with no late bump and loses its first press 2 s
  in); the report gives `shots_unfired`, `server_inputs_synthesized` and `server_inputs_late`
  per client.
- **One unfired shot nothing explains, to run down before the gate.** In NETC-28's sixth
  two-minute 16-client seed-1 UDP run (#465 at d92d2f04, `ci-logs/netc28-udp-seed1-2min-6.log`)
  client 2 had 1 shot the server never fired with no synthesised input frame beside it, its
  prediction healthy (its `prediction` row green, nothing snapped or skipped after the
  warm-up). The other nine NETC-28 runs had none, and three 10-minute gate runs at 99b09031 had
  none. Say what lost it, or show it is a late frame the 5-tick window misses.
- **The soak's unfired count is by verdict.** A shot counts as never fired when no
  `HitResolved` reaches the soak within two seconds, and `judge_claims` sends no event for a
  shot the server fired with no matching claim. So inside a spike's window "unfired" can mean
  "no verdict": in NETC-28's spike run the server fired client 0's seqs 28 to 32 (its weapon
  state says so) and sent no verdict for any of them (#465, `ci-logs/netc28-fix-evidence.md`).
- **Delivering the verdict.** `HitResolved` (or a compact hit confirm) goes to the shooter in
  the first snapshot or reliable message after the tick that judged it. Today the soak can only
  time when the client hears the server tick that judged. A change to the wire follows the
  replication and transport rules.
- **The criterion, amended as a Resolution under the module spec's budget table** (not marked
  Decided): hit verdict latency ≤ RTT + input-buffer target + 1 tick for 99% of shots; hard
  limit, that plus 1 tick. RTT is the transport's measured srtt and the target is the server's
  reported `target_ticks`, both read when the shot is fired. The same correction goes to the
  "≈ RTT + 1 tick" text in the module spec (Target outcome, the hit-marker note) and to the
  verification spec's Network soak paragraph.
- **VER-05's rows turn on.** `euc_verify_bots::net_soak` judges the new criterion and its
  interim fence (`INTERIM_VERDICT_P99_TICKS`, `INTERIM_VERDICT_MAX_TICKS`) is removed, here or
  in a follow-up of VER-05. "Every shot a client fired was fired by the server" is judged in
  the nightly form today and fails; the pre-merge form judges only that each unfired shot is
  explained by a late frame, and turns strict (`SoakConfig::strict_unfired`) with this WP.

**Tests.** A deterministic scenario at 100 ms and 1% loss that meets the new criterion, with
the breakdown asserted. The soak's 10 minutes at seed 1 with no unfired shot. NETC-19's hit-registration scenarios still pass.

**Done when.** `cargo test -p euc_netcode -p euc_gameplay_net -p euc_verify_bots`;
`cargo run -p xtask -- ci`; and, restated by the gate ruling on #509 (`reviews/netc25-pr509-review.md`, "Gate ruling (2026-11-20)", G6; a person
confirms it at review): every valid run at the final head has 0 unexplained shots of NETC-25's
classes; 0 unheard shots whose claim the late path could see within h; and its remainder within
`E + 3√E + 1`. Every other failing shot is listed with its cause and its owning WP (NETC-43,
NETC-44, NETC-45, NETC-39). The `unfired_shots` row of `gate.net_soak_udp` carried
`known_red: "NETC-25"` until NETC-25 PR 2 and now carries `known_red: "NETC-43"`, which names
only the first of its three owners (NETC-43 the trigger, NETC-44 no claim after re-simulation,
NETC-45 the prediction row).

**Review.** Filed by VER-05's ruling (`reviews/mcp10-ver05-plan-review.md`, section 8, delegated
review, 2026-11-13).

**Plan ruling** (`reviews/netc25-plan-review.md`, delegated review, 2026-11-19: approved with
conditions C1 to C14; plan revision 2 accepted). Three PRs become two:
- **PR 1 measures** (C2 to C5) and changes no behaviour. **PR 2** takes the fix, chosen by a
  person or the delegated review from PR 1's numbers (C6): a derived loss floor on the target
  (C9), a press counter, or verdict-only late claims. Option B (merging a late frame's edges) is
  dropped (C7): the soak's weapon fires on held state, not edges, and any late-input path needs
  its own anti-cheat review.
- **The mechanism is a hypothesis until PR 1's data** (C1). In the soak's held Auto fire, a
  synthesised frame still fires (buttons held, cooldown on the server) but carries no claim, so
  no verdict is sent; at a run's start the server fires a tick late on the next real frame. A
  lost release can fire a phantom shot. A truly lost press needs a tap one tick long.
- **The verdict on the wire leaves this WP** for NETC-32 (C10): its own WP, at the P3b
  milestone, off the P3b → P4 gate (ruled under "Revision 2 accepted" in
  `reviews/netc25-plan-review.md`, delegated review, 2026-11-19). The `unfired_shots` row closes with PR 2,
  graded from the server's weapon and claim records, the transport's loss counts and the
  client's shot log, none of which needs a new message to the shooter. The latency criterion is
  judged when NETC-32 lands; until then the heard-tick proxy stays, labelled as a proxy.
- **Resolution (delegated review, 2026-11-19): the latency criterion.** At most RTT +
  input-buffer target + 1 tick for 99% of shots, hard limit that plus 1 tick, RTT and the target
  read when the shot is fired; judged by rows only once NETC-32 gives a direct arrival time.
  Alongside it, absolute checks the target cannot pass by growing (C12): the target's p99 at 0%
  loss at most 1.0 tick with no loss floor, and any loss floor's added latency at 1% loss at most
  one send interval.
- **The unfired bar for PR 2** (C11): 0 unexplained in every run on every seed; every explained
  case has a cause class, none a single lost datagram, and burst cases at most
  `E + 3√E + 1`, where `E` sums over the server's shot ticks the measured chance that every
  message which could still bring the frame in time was lost; 0 of any kind at 0% loss;
  phantoms reported, 0 at 0% loss. `known_red: "NETC-25"` comes off `net_soak_udp` only when
  three UDP runs and the 10-minute UDP run meet it.
- **Follow-ups filed** (C8): NETC-33 (a press counter for one-tick taps) and NETC-34
  (verdict-only late claims), each "decide with data". Server re-simulation of past ticks for
  late input is rejected: its cost, determinism risk and authority surface are out of proportion
  to the gain.

**PR 1: each shot's path (measurement, reported, no behaviour change).**
- **Netcode.** The server's input buffer counts frames whose first copy came in a message
  where it was not the newest frame (`InputBufferStats::recovered`). That is not a loss measure:
  it was 8 924 at 0% loss on loopback, probably from client sends that carry two new ticks, and PR 2 must
  not use it as a trigger. After a take the buffer reports the frame's arrival margin and its
  first copy's place in its message (`taken_margin`, `taken_first_index`). `ServerInputs::timing`
  carries each client's take (real or synthesised, margin, place, target, jitter, late bump).
  With `ServerInputs::trace_arrivals` set (soaks only; off, nothing is recorded or allocated)
  `ServerInputs::arrivals` lists each client's arrivals since the previous take: each accepted
  message's newest tick, each message the per-tick cap discarded, and each late frame with its
  place and whether it carried claims. A client keeps a send record on request
  (`NetcodeClient::set_send_record`): each message's newest tick, frame count, clock sync's
  server-tick estimate and the claims it carried, by frame (its newest three frames).
- **The soaks.** Both soaks record, per client, the server's shots on the client's weapon with
  their ticks, the claims it took, its synthesised, deep and late frames and the gaps in the
  messages' newest ticks (`euc_verify_scenes::soak::shot_log`), and the client's sends.
  `euc_verify_bots::shot_path` grades each shot: the predicted and fired ticks, the frame kind
  there, the claim's fate (in time, late only, dropped past the newest three, never received,
  mismatched with both numbers), the split rows (never fired, fired late, fired on a synthesised
  frame, fired on a real frame with no claim, mismatched claim, verdict late, phantom,
  unexplained), and every synthesised or late frame's cause (single loss, burst, client late,
  margin drift, flood cap, unknown) with its distance from the shot, loss runs against the
  conditioner's own drop count, and C11's `E` and bound at `k = 1`. Each listed shot carries
  both sides' records within 16 ticks of it. All reported; the existing `unfired_shots` rule is
  unchanged until PR 2.
- **Tests.** Scripted-loss buffer tests (none, one loss inside and under a one-interval margin, a
  double burst, a triple burst recovered past the newest three with its claim dropped while the
  frame is real), the grader's cause and phantom tests (a lost release fires a phantom that
  offsets the next claim's shot number).
- **Measured** (head 0d55005e, one 4-core host; logs and the per-run table in
  `ci-logs/netc25-pr1/`, `summary-0d55005e.md`; the numbers here are read from the JSON).
  - **Loopback, 10 minutes, 16 clients, seeds 1 to 3.** At 0% loss every shot heard (26 874 a
    seed). At 1% loss 43, 37 and 28 unheard of about 26 880, 0 unexplained, 0 never fired:
    fired on a synthesised frame (32, 30, 20), fired late at a run's start (4, 5, 5) and
    phantoms (7, 2, 3). Beside them the causes are single loss (37, 28, 23), burst (5, 6, 5,
    under C11's bound of 8, 8, 9) and client late (1, 3, 0).
  - **UDP at 1% loss** (2 minutes at seeds 1 to 3, ten more at seed 1 for run 6, and 10 minutes
    at seed 1): 1 to 7 unheard a 2-minute run and 32 in the 10-minute run, 0 in the new
    `unexplained` row, single loss the largest cause, and margin drift beside a few (up to 9 in
    the 10-minute run) where the host stalled.
  - **Run 6 recurred** (run 6-5). The old rule failed it with "1 unexplained"; the new rows name
    it: client 8, shot 257, tick 5802, fired on a real frame with no claim, the claim dropped
    past the newest three. Messages for ticks 5801 to 5804 were missing (a gap on every client
    at once, more gaps than the conditioner dropped), so frame 5802 came real from place 3 or
    deeper of a later message and carried no claim. The same run failed the `prediction` row
    (client 11, two snaps from tick 5813) in that event. The old rule's line, which said "never
    fired by the server" for shots the server did fire, now says "no verdict".
  - **UDP at 0% loss.** Seeds 1 and 3 pass at 2 minutes; seed 2 has 1 unheard shot and the
    10-minute run 6, every one margin drift, in host stalls (probe overshoot max 23 and 45 ms).
    Neither the conditioner nor the kernel dropped a datagram, but the server saw gaps in the
    newest ticks (13 in the 10-minute run, one classed burst) and the flood cap discarded
    messages (2 synthesised ticks classed flood cap).
  - **The late bump.** Every late frame was a tick already run synthesised, and every one has a
    named cause (none unknown) in all 24 runs; none was an in-time copy, so the bump has no
    defect. The case of a single loss whose recovery still came in time did not occur: single
    losses were recovered late.
  - **The reading.** The data bears out the hypothesis (C1): a lost press is not seen; the claim
    is lost with the frame its message carried. The phantoms fit lost releases (read from the
    per-shot records and the script, not traced tick by tick): four of the script's fire runs
    end on a tick the weapon is ready again, so the server's synthesised frame holds fire there
    and fires; the client takes that shot only on correction, one tick later and with no claim,
    and the soak counts it among the client's shots. PR 2 has to answer margin drift over UDP at
    0% loss as well as single loss at 1%.

**PR 2: late claims, verdict only** (plan revision 3 and its ruling, L1 to L16, in
`reviews/netc25-plan-review.md`; "PR 2 interim" and P2-15 to P2-26 in
`reviews/netc25-pr506-review.md`, delegated review, 2026-11-19). NETC-34 is folded in.
- **The loss floor was measured and rejected.** Its first form raised the input-buffer target to
  cover one lost message while the link was losing any (head c12e79ab, kept as
  `ci-logs/netc25-pr2/kept-branches/`). Against the base at cb980f5c, at 1% loss on loopback over
  10 minutes at seeds 1 to 3, it cut the unheard shots from 43, 37 and 28 to 8, 12 and 11 and the
  late frames from 611, 612 and 594 to 133, 144 and 148, but it held the target up on 85% of
  ticks and raised the median input lead from 4.98 to 5.96 ticks, and it still left shots unheard
  that a single lost message cost. At 0% over UDP it brought a seed-1 prediction failure the base
  does not have (2 minutes). Late claims cost no latency and close the single-loss class, so the
  floor is removed and its numbers are kept (`summary-interim.md`).
- **What changes.** A frame that reaches the server after its tick ran synthesised is never
  applied, as before. The input buffer hands its hit claims over (`LateClaims`: one entry per
  synthesised tick; a repeat copy is handed over only when its claims differ, flagged `repeat`).
  The server keeps them for `h` ticks, the rewind window (`netcode.max_rewind_ms`, 16 at 60 Hz),
  and matches each by slot and shot number to a shot it fired with no claim on that synthesised
  run or the first real tick after it (`run_start ≤ T ≤ r.tick ≤ min(T + h, R)`, oldest first).
  The claim is judged against the values the server stored at the shot's tick: no re-trace, no
  new aim, and damage, health and every replicated component are never touched. The verdict goes
  out as `HitResolved` with `late_by_ticks` (from the claim's frame tick, 1 to `h`); `hit_json`
  and the MCP surface are unchanged. No verdict reaches a client before NETC-32 puts it on the
  wire; until then the soak's heard tick stays the proxy.
- **Anti-cheat.** A late verdict that agrees (Confirmed, Adjusted, Miss) never enters an
  agreement measure (`LateClaimCounts::agreed`); one that disagrees counts as on time. A late
  claim on an overdrawn shot is `Rejected(FireRate)`. A claim with no verdict is classified once,
  by a ring of the client's last `2h + 1` ticks of fired shots, as the amendment below says:
  `expired` only for a shot fired with no claim in the claim's own match window, once per shot;
  `duplicate` only for the buffer's repeat copies; every other claim `unmatched`, which also
  counts in ACHT-01's `unmatched`. Every clear classifies the queue first. The soak reports give
  the server's classes per run. Late rows the line-of-sight sampler cannot view are counted per
  connection. Filed: ACHT-14 (a selective-withholding signal) and ACHT-15 (line-of-sight sampling
  for shots with no claim).
- **Bounds and cost.** Per client `4h` queued claims, `4(h + 1)` records and `4(2h + 1)` fired
  shots, allocated when the client is first seen; a full queue lets its oldest go, counted
  `overflow`. A steady tick allocates nothing beyond each verdict's event (`tests/late_alloc.rs`).
  The queue is matched against each tick's new records only; a claim is tried against every
  record once, when it arrives. Release, one 4-core cloud host, 150 clients
  (`ci-logs/netc25-pr2/late-alloc-release-b94bf489.log`; this book's code is unchanged since):
  each firing every tick with 15% of frames synthesised and every claim late, the book costs 44 µs
  a tick on average; with every client hostile (every frame synthesised and two late frames of 4
  forged claims a tick, so every queue sits at its cap and lets 8 claims go a tick), 200 µs at one
  shot a tick and 554 µs at 5 shots a tick (records at their cap), with nothing allocated. The single worst ticks (531 µs to 3.4 ms) are not explained:
  nothing yet shows whether they are the host's or the book's (a follow-up, the #509 fix
  re-review's R3: rerun naming the worst ticks' indices, as VER-17 does).
- **Lifecycle.** A client's book is cleared when it leaves, when its pawn changes (respawn or a
  new owner), when a recorded weapon goes, on a resync-sized timing report and when late claims
  are switched off; each clear first classifies and counts the queued claims.
- **Resolution amendment (delegated review, 2026-11-20): late-claim classes**
  (`reviews/netc25-pr509-review.md`, Q1). This replaces (d) and (e) of the 2026-11-19 Resolution
  (`reviews/netc25-plan-review.md`); every other clause stands.
  - (d) **Expired** means: a claim with no verdict that names a shot fired with no claim in its
    own match window, [T, min(T+h, R)]. It is counted `expired` once per fired shot. Any other
    claim with no verdict is `unmatched`.
  - (e) **Duplicate** means only a second copy of a frame that the input buffer flags as a
    repeat. A claim for a shot already claimed or already accounted for is `unmatched`, as on
    time.
  - Claims dropped by any clear are classified first.
- **Resolution amendment (delegated review, 2026-11-25): the hard limit under loss**
  (`reviews/netc51-pr711-review.md`, Q2). Hit verdict latency at most RTT + input-buffer target + 1
  tick for 99% of shots, unchanged. Hard limit: that plus 1 tick, plus one tick for each tick the
  loss of the shot's input frame made the server fire it after its predicted tick, and one for
  each snapshot to the shooter lost in an unbroken run from the judging tick, each measured per
  shot. With no such loss, the hard limit is that plus 1 tick, as before. The soak also judges the
  return leg on its own: from the judging to the confirm's arrival, less the lost run, at most the
  link's one-way latency and jitter + 1 tick on loopback.
- **Unchanged** (L13, L16): the flood cap, the catch-up order, the window, the wire and its
  message versions, the handshake, crypto, `layers.ron`, `pre-merge.ron`, the capture format,
  and the `=` pins.
- **Tests.** The delay-equivalence property (`tests/late_claims.rs`): on the hit-registration
  scene with a target that takes damage, the shooter's uplink held back `k` ticks for every `k`
  to past `h`, every late verdict at delays 1 to 16 equals the same claim put in on time
  (verdict, trace, rewind, claim, weapon), and the damage events are identical with the claim on
  time and with late claims off. The cheat tests (Q2) count every claim's class with a model of
  the amended rules over what the server took (each tick's real or synthesised frame, on-time
  claims, late frames handed over, the resync count), its `WeaponFired` events and its on-time
  verdicts, never the book or its counters, and require the compensator's classes and ACHT-01's
  `unmatched` to equal the model's exactly: the withholding cheat (a client predicting fire at
  twice the weapon's rate, half its frames held back; every forged late claim is unmatched or
  judged, none `expired` or `duplicate`); a targeted cheat whose late frames name its own
  unclaimed shots four times past `h` and its claimed shots inside it (one `expired` per shot,
  nothing `duplicate`); and a resync inside `h` with forged claims queued. Against the book as
  first reviewed (1063f893) all three fail (`mutations/old-accounting-1063f893.log`). At 0% loss nothing is queued, matched or counted and every verdict and damage event is
  as with late claims off. Unit tests for the wrong shot, the shot byte's wrap, forged and
  replayed claims, expiry at and past `h`, the queue's cap, a claimed shot, a real tick inside a
  run and past the first real tick, an unclaimed shot taking one `expired`, each lifecycle clear
  (respawn, resync, leave, weapon despawn, a live pawn given to another connection, a
  reconnect) and its counting of the queue. In `euc_netcode`,
  `late_claims_are_handed_over_for_synthesised_ticks_only` covers the buffer's hand-over.
- **Mutations** (P2-20 and L12, each turning a named test red; logs in
  `ci-logs/netc25-pr2/mutations/`): `h` = 0; `h` unbounded; accepting a shot claimed on time;
  matching without the shot number; a late claim that applies damage; a queue with no cap; late
  unmatched claims counted nowhere; the window widened with no `R`; judging by re-trace; no
  FireRate path for late claims; `h` from the send interval. After the #509 review
  (`mut2.py`, at d4ece5ed): late unmatched claims counted nowhere again; `expired` not taking the
  shot; `duplicate` for a claimed shot; a clear without counting; the buffer handing over real
  ticks' claims; the buffer never flagging a repeat. Each turns a named test red.
- **The grader** (P2-26 (4)). Both soak forms are strict (`SoakConfig::strict_unfired`): a shot
  with no verdict fails the run unless the shot paths account for it
  (`ShotPaths::late_claim_failure`): a phantom (NETC-39's row, reported), or a claim that never
  reached the server within `h` (never received, only past the newest three, or expired by
  delay, judged on UDP by the IO receive times); no shot whose claim reached the server within
  `h` may stay unheard; on loopback at 0% loss nothing may. The report adds the late-claim bar,
  the late verdicts by delay, and the target's first 60 s, steady p99 and clamp runs (P2-23).
- **Measured** (head 5d275f05 against the base cb980f5c, one 4-core cloud host; logs, JSON and
  the table in `ci-logs/netc25-pr2/`, `summary-final.md`). The grader passes every run but one,
  and that one fails only on the base's own movement finding (ACHT-12, identical at base).
  - **Loopback, 10 minutes, 16 clients, seeds 1 to 3.** At 1% loss 7, 2 and 3 shots stay unheard
    (base 43, 37 and 28), every one a phantom; 36, 35 and 26 claims got late verdicts, all one
    tick after their frame; none unheard with its claim in the window, none in the remainder.
    At 0.1% none (base 12, 10 and 8), with 12, 10 and 8 late verdicts. At 0% none, as at base,
    and nothing late.
  - **UDP, 2 minutes at seeds 1 to 3 and 10 minutes at seed 1, at 1% and 0%.** All eight pass;
    `known_red: "NETC-25"` comes off the unfired row (C11), and goes back on as NETC-43 after
    the fix runs below. At 1% the 2-minute runs leave 0, 1
    and 0 unheard (base 4, 8 and 4) and the 10-minute run 1 (base 31), each a phantom. At 0%
    the 2-minute runs leave none (base 1, 0 and 0) and the 10-minute run one phantom (base 2,
    both margin drift); the seed-1 prediction failure the floor brought does not occur.
  - **P2-24.** At 0% over UDP no shot whose client fired it stayed unheard, so no IO receive time
    had to be set against a take. The 2-minute seed-3 run judged 6 claims late, one 11 ticks
    after its frame, beside 32 margin-drift and 19 flood-cap synthesised ticks with no loss
    (NETC-36's and NETC-37's ground). The base run had no flood-cap ticks; the cap and its logic
    are unchanged (the buffer's diff only bounds the trace of `Flooded` events), so this is
    taken to be the host, and the one late verdict's IO receive time against its take is named
    with the other UDP rows (the #509 review, Q9).
  - **Latency.** Verdict p50, p99 and largest equal to base in every loopback pair (10, 12 and
    12 or 13 ticks); over UDP p50 and p99 within a tick of base, and the largest within a tick
    but for the seed-3 0% run's 22 (base 14), in the run whose one claim came 11 ticks late in a
    host stall. The input lead's median is 4.96 to 4.98 ticks, as at base.
- **The target at connect** (P2-23). Every client's input-buffer target sits at the 3-tick clamp
  for its first 400 takes (6.7 s), then falls 1/8 tick a second; from 60 s after connect its p99
  is 0.66 at 0% loss and 1.47 at 1% on loopback. The window's p99 of 3.0, at base and head alike,
  is that warm-up's. Filed as NETC-40. Over UDP the steady-state p99 is 2.13 to 2.99 at 0%, as at
  base, so it is not only the warm-up there (Q8, in NETC-40's scope).
- **Follow-up** (Q10). The netcode side of the take (`ServerInputs::late_claims`' per-connection
  `Vec`, appended by `drain_late_claims`) grows once per connection and is in no allocation
  check; it joins one when the plugin has one.
- **The fix runs at 1% (the #509 fix re-review, R5 to R8).** At the fix head the three
  loopback 10-minute runs pass with the same anti-cheat rows as above and no late claim
  expired, unmatched or duplicate. Of three UDP 10-minute runs at seed 1, runs 2 and 3 pass
  and run 1 fails on a host that reads quiet (steal 0.52%, probe max 36.6 ms), so it counts
  (TRAN-23). In one window (ticks 11451 to 11472) clients 1 and 6 sent frames 36 to 43 ms
  late, 84 synthesised ticks were flood-capped, 9 clients snapped to states older than their
  history (predicted ticks 11465 to 11467), and 9 shots got no verdict, 3 of them with no
  synthesised frame within 5 ticks. None of these was touched by the late-claim book: their
  clients sent no claim-carrying late frame in the window, and the book writes no weapon
  state. Run 1 is a valid fail of `gate.net_soak_udp` (`reviews/netc25-pr509-review.md`, "Gate ruling (2026-11-20)", G3), and the gate stays red until
  a session's first three valid 10-minute runs at 1% all pass. The causes are routed: the
  stall's backlog under the flood cap, the trigger, to NETC-43 (P3b), which the UDP unfired
  row's `known_red` names, handed over from NETC-25; clients 6 and 7's shot 519 (no claim for a
  shot fired on a re-simulated tick) to NETC-44 (P3b); the 9 clients' snaps to NETC-45 (P3b);
  client 10's shot 523 (the fire offset, an on-time mismatch) to NETC-39 (P4) as its test case.
  The loopback row stays unlabelled.

Security sign-off (delegated, Decision Maker, 2026-11-28, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `euc_anticheat*` as changed by #509 (`src/los.rs`, `tests/los.rs`), approved, reviews/done-sweep/retro-NETC-25.md.

Person check (delegated, Decision Maker, 2026-11-28): G6 confirmed, reviews/done-sweep/batch29-ruling.md Q2 and P5.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 19, with the security retro-review `reviews/done-sweep/retro-NETC-25.md`; the flood cap confirmed unchanged since NETC-02 (Q1); record `reviews/done-sweep/NETC-25.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### NETC-28 A snap to a too-old server state never recovers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-03, MCP-23 | done |

MCP-23 (its PR 2b, #465) is a dependency for the soak's `prediction` row only; the netcode
change stands on NETC-03 alone.

**Goal.** A client whose reconciler snaps to a server state older than the history ring, or
whose history starts again at a resync or at its first predicted tick, compares server states
with its history again within two lags, instead of snapping on every state for the rest of the
session. The P3b to P4 gate depends on this WP: one latency spike over 250 ms ends
reconciliation for the rest of a session, and the honest player it hits then draws a FireRate
`Review` every window and an anti-cheat case.

**What was seen.** MCP-23's 16-client UDP soak at seed 1: client 9 began predicting with its
lead already built (about 8 ticks), so its first compared state was older than its first
predicted tick. That state had no slot and snapped; the snap dropped the ring and kept only the
newest tick; every later state, a lag (8 or 9 ticks) older than the newest, had no slot either
and snapped again. Client 9 then had 0 rollbacks and `too_old` equal to `compared` for the
session (7 of 11 two-minute seed-1 runs on 2026-11-16). A 400 ms spike in the loopback scene
gives the same loop deterministically (`ci-logs/netc28-loopback-repro.log`). A resync drops
the ring too, so a forward resync, the connect resync with the lead built and a reconnect loop
the same way.

**Scope (the A′ rule, `reviews/netc28-plan-review.md` N1 to N3).**
- `PredictionClient` keeps `history_from`, the first tick of the current unbroken history: the
  newest tick at a `too_old` or `ahead` snap, and the first tick predicted after a resync or at
  the start.
- Per entity: a state newer than the newest predicted tick snaps (`ahead`); one older than the
  ring snaps (`too_old`); one inside the window but before `history_from` is skipped and
  counted `before_history`, neither compared nor snapped; the rest compare with the slot as
  before, and a missing slot at or after `history_from` is still `too_old`. The skip region is
  inside the ring, so it empties `ring_ticks` after the mark.
- A skip has no side effects: it comes before `compared`, before the `ServerStateTick` label
  and before a predicted despawn's overrule, and writes nothing.
- A skipped state's values are kept and compared, whole, with the first state inside the
  history. Snapshot-stream states carry every component each time, so that state supersedes
  them; keeping was for an event-stream predicted component, sent only on a change, which
  NETC-31 refuses at registration.
- `before_history` and `snaps` in `ReconcileReport`/`PredictionStats` and `netcode_prediction`;
  one `warn` line a snap streak, at most one a second in predicted ticks. The capture record
  layout does not change.
- The soak's `prediction` row (UDP and loopback) and a loopback spike scenario apart from the
  default. The row counts entity states: a server state holding two predicted entities counts
  two. Its warm-up is 2 s at the client's `tick_hz`. After it the row fails a snap; more than
  100 states compared and none inside the history; fewer in-history compares than half the
  predicted ticks, or a client that never got past the warm-up; and a skip taken a whole ring
  after the history last began (`newest - history_from >= ring_ticks`, less the ticks predicted
  since the last observation), which a correct skip cannot be.
- The spike scenario (client 0 at 400 ms for 2 ticks, 10 s in) is judged whole. Its client's
  effects are excused only inside a window derived from the tick rate: the spike, a round trip
  at its latency, the ring, and clock sync's resync (a debounce of 3 reports, then a cool-down
  of 3 reports and a round trip). Inside it the client may snap, skip, resync once, and lose
  shots predicted between the spike and its first compare inside the history after it (left
  out of the strict, nightly `unfired_shots` rule too); the report lists those shots' ticks and
  the recovery tick.
- A kept value is compared, and a capture records the server states compared, so a capture
  repeats a kept value on each tick it is compared again until the first state inside the
  history releases it.

**Tests.** `tests/prediction.rs`, each failing before the change:
`prediction_that_starts_with_its_lead_built_skips_the_older_states`,
`a_latency_spike_snaps_once_and_the_client_compares_again`,
`a_resync_mid_session_skips_the_states_in_flight` (two resyncs, the second standing for a
reconnect), `two_latency_spikes_each_recover`,
`the_first_state_of_the_history_is_compared_and_the_one_before_is_skipped` (the boundary and
a skip's lack of side effects), `a_value_in_a_skipped_state_is_not_lost` (replaced by NETC-31
with `a_change_in_a_skipped_state_arrives_with_the_next_state`),
`kept_values_are_released` and
`a_despawn_overrule_from_before_the_history_waits_for_the_history`. The soak's row:
`the_prediction_row_judges_skips_against_the_history_start_and_a_floor` and
`the_prediction_row_records_the_recovery_from_an_excused_window` (`euc_verify_scenes`),
`a_snap_after_the_spikes_window_fails` and the cases in `every_judged_udp_row_can_fail` and
`sixteen_clients_pass_the_short_soak_and_a_second_run_is_the_same` (`euc_verify_bots`), and the
whole spike scenario `a_latency_spike_snaps_once_and_the_client_recovers`. The two 4-tick-ring
cases (`a_state_older_than_the_ring_snaps`, `reconcile_labels_each_server_state`) are
unchanged.

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- ci`; six two-minute
16-client seed-1 UDP runs with the `prediction` row green, no FireRate `Review` and
`before_history` above 0 at start on at least one client.

**Review.** Plan and conditions: `reviews/netc28-plan-review.md` (delegated review,
2026-11-16). Every pin in its Class A list is unchanged. The #465 review's P1, cross-checking
`compared` against replication's own routed count, is filed as VER-19.

**Follow-up (the #509 fix re-review, R8; P2-24).** A seed-1 UDP prediction failure on a host
that reads quiet, in NETC-25 PR 2's fix run 1, is NETC-45 (P3b); the missing claim after a snap
beside it is NETC-44 (P3b). Both are split out of this entry by the gate ruling on #509 (`reviews/netc25-pr509-review.md`, "Gate ruling (2026-11-20)",
G4).

Still open:
- Carried: the `prediction` row's independent cross-check against replication's routed count goes to VER-19 (filed 709dfc00).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 17 and Q5, with its security review `reviews/netc28-pr465-review.md`; carry: the cross-check against replication's routed count to VER-19 (P2); record `reviews/done-sweep/NETC-28.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.


### NETC-29 The history window against the lead bound

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NETC-28 | todo |

**Goal.** Nothing checks that the history ring covers the lag at which server states reach a
client. Filed by NETC-28's review (`reviews/netc28-plan-review.md`, N11 (i)); not fixed there.

**Numbers at filing (2026-11-16, `prediction-lag-compensation.settings.ron`).**
`netcode.max_rewind_ms` is Int 50 to 250, default 250, so `ring_ticks = ms·hz/1000 + 1` is 16
at 60 Hz and 33 at 128 Hz. `netcode.max_lead_ms` is Int 50 to 1000, default 300. A server state
reaches the client about RTT plus the server's input-buffer target behind its newest predicted
tick: 8 or 9 ticks at 100 ms and 60 Hz, 7 ticks inside the window. Above about 200 ms RTT the
lag passes 15 ticks, so every state is older than the window and snaps (NETC-28 counts and names
it in the soak's `prediction` row, and a client stays playable, but it never reconciles). The
lead bound allows 300 ms, more than the 250 ms window.

**Scope.** Either a check when the plugin is built (and on a settings change) that refuses or
warns when `max_lead_ms` is above `max_rewind_ms`, or a window derived from the lead bound; and
the module spec's statement of the round trip it supports. A setting that changes goes in
`prediction-lag-compensation.settings.ron`.

**Tests.** The check refuses or warns on the default pair as it stands, or the derived window
covers a 250 ms round trip in the loopback scene with no `too_old`.

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** Whether to refuse, warn or derive is a person's decision; the WP's plan says what
each costs.

**Since NETC-45 (2026-12-03).** A stall's states older than the ring are skipped inside a bounded
window after a compare inside the history (`reviews/netc45-fix-ruling.md`), so the ring now bounds
only the steady lag, not the stall budget. This is information for the decision above, not a
decision.

### NETC-30 Clock sync's connect start differs between clients

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NETC-28 | todo |

**Goal.** Explain, and make consistent, the lead a client has when its prediction starts at the
connect `Resync`. Filed by NETC-28's review (`reviews/netc28-plan-review.md`, N11 (ii)); not
fixed there. This must not land before NETC-28: without NETC-28, a client that starts with its
lead built snaps on every state for the session, so a consistent start would stick every client.

**What was seen.** MCP-23's 16-client UDP runs at seed 1 (2026-11-16): 15 clients began
predicting with a lead near 0, so their first states were at or ahead of their newest tick
(`ahead` snaps at start, then early late inputs); client 9 began at tick 64 with its lead
already about 8 ticks, so its first compared state (tick 63) was older than its first predicted
tick. NETC-45's loopback spike scenario (seed 1, client 0 at 400 ms for 2 ticks): after clock
sync's resync its client snaps to 54 states ahead of its newest tick, the same with and without
NETC-45's skip (`reviews/netc45-fix-ruling.md`, Addendum 1, A2).

**Scope.** Measure, per client at the connect `Resync`: `server_estimate`,
`lead_target_ticks`, whether `srtt` was known and how many timing reports had been taken. Say
why 15 of 16 start near 0 and why seed 1 picks client 9, then make the start consistent (the
lead built before the first predicted tick is the correct start).

**Tests.** A deterministic connect in which every client starts with its lead built, with
NETC-28's `before_history` above 0 and no `too_old` or `ahead` after the start.

**Done when.** `cargo test -p euc_netcode`; `cargo run -p xtask -- ci`; a 16-client UDP soak
with the `prediction` row green and no start-up `ahead` snaps.

**Review.** The measurements are recorded in the PR before any change.

### NETC-31 A predicted component on the event stream

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | NETC-28 | done |

**Goal.** Nothing stops a game from putting a predicted component on the event stream, and
reconciliation assumes it is not. Filed by NETC-28's review (#465, P5); not fixed there. Moved
from P4 to P3b, off the P3b → P4 gate, by the delegated ruling
(`reviews/wp-done-and-netc31-ruling.md`, E6): games' components live in their own repositories,
so the old trigger ("it moves up if a production one is") cannot be watched from here, the hole
is silent data loss in a public API, and a narrowing gets dearer with every game that adopts the
wrong shape.

**What can go wrong.** A snapshot-stream state carries every predicted component of the
entity at its tick. An event-stream component is sent only when it changes, so the newest
value the client holds can be from an older tick than the entity's newest state. The reconciler
compares an entity whole at one tick:
- **Lost.** A change the client drops, or one in a state it skips and does not keep, is never
  sent again. An event-stream value that lands with a newer snapshot state is cleared unread,
  and the sink owns a routed component, so the client keeps the stale value silently.
- **Wrongly corrected.** An older value compared with the history at a newer tick mismatches
  when the prediction changed it in between, and the rollback writes the old value back. A
  value NETC-28 keeps is compared, whole, with the first state inside the history, so it can be
  compared at a tick after its own.

**Options (Open; a person chooses).**
1. Refuse a predicted component on the event stream when the plugin registers it.
2. Compare each component at its own tick: keep the tick each value was sent at and look up
   that tick's slot for it.

**Resolution (delegated review, 2026-11-20): option 1, at compile time** (E1 to E5). Option 2 is not
built; a game that needs it files an engine improvement, and the new WP answers E7's three
points (confirmed values re-applied across a late rollback, the policy for an event older than
the ring, the capture's per-component tick) before code.

**Built (review).**
- `Prediction::register<T>` holds an inline `const` assertion that `T::DESC.stream` is
  `StreamKind::Snapshot`, naming NETC-31 and the fix; `interpolate` reaches it through
  `register`. The signature is unchanged (`-> &mut Self`): no `Result`, no runtime path.
- `#[derive(PredictedComponent)]` refuses `#[replicated(stream = event)]` with a spanned
  `compile_error!` on the `event` token, so a derived type fails at `cargo check` (the const
  assertion is post-monomorphisation and is the catch-all for a hand-written impl).
- No runtime change: `reconcile`, rollback, the sink, the capture layout and every pin are as
  they were. NETC-28's kept values stay; on the snapshot stream the first state inside the
  history supersedes them. The comment at the skip says so.
- What a game sees: for a derived type, "`X` derives `PredictedComponent` but is on the event
  stream; a predicted component must be on the snapshot stream (NETC-31): write
  `#[replicated(stream = snapshot)]`, or leave `stream` out"; for a hand-written impl, an
  E0080 const-evaluation error at `register` with the same rule and fix. The fix is one line:
  `stream = event` becomes `stream = snapshot` (or is removed).

**Tests.**
- `compile_fail` doctests: (a) a derived type on `stream = event` (`euc_netcode` crate docs);
  (b) a derived `Replicated` on `stream = event` with a hand-written `PredictedComponent`
  through `Prediction::register` and (c) the same through `Prediction::interpolate`, both
  `compile_fail,E0080`. The derive's message is checked word for word in
  `euc_netcode_macros`'s `a_predicted_component_on_the_event_stream_is_refused`, beside
  `the_snapshot_stream_and_the_default_are_accepted`.
- The event-stream `Badge` of `tests/prediction.rs` is gone: it is doctest (b). Its test
  `a_value_in_a_skipped_state_is_not_lost` needed an event-stream value and is replaced by
  `a_change_in_a_skipped_state_arrives_with_the_next_state`: a snapshot-stream `Rank` changed in a
  skipped state reaches the client with the first state inside the history, and once the client
  has the new value it never goes back to the old one. No other NETC-28 test changed.
- Every engine predicted component registers unchanged; `euc_gameplay_net`'s six are on the
  snapshot stream.
- Mutation: the assertion removed; doctest (b) then compiles and fails as a `compile_fail`
  test (logged in the PR).

**Done when.** `cargo test -p euc_netcode -p euc_netcode_macros -p euc_gameplay_net`;
`cargo run -p xtask -- ci`.

**Review.** The choice between the options is a person's decision.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch35-ruling-security.md` (MARK): N6 is cb41b833, N7 was in the PR, and N8 is covered by the full base ci; `a_value_in_a_skipped_state_is_not_lost` was replaced by `a_change_in_a_skipped_state_arrives_with_the_next_state`; record `reviews/done-sweep/NETC-31.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b35.log` (the standing rule, condition 2). Every dependency is `done`.

### NETC-32 The verdict reaches the shooter

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | NETC-19, VER-05 | done |

**Goal.** A compact hit confirm reaches the shooter in the first snapshot or reliable message
after the tick that judged it, so a soak times its arrival directly instead of the tick it
hears, and the latency criterion (NETC-25's Resolution) is judged by rows. Filed by NETC-25's
plan ruling (`reviews/netc25-plan-review.md`, delegated review, 2026-11-19, C10). Moved from P3b to
P4m on 2026-11-22 (follow-up policy); off the P3b → P4 gate: ruled under "Revision 2 accepted" in `reviews/netc25-plan-review.md`
(delegated review, 2026-11-19).

**Scope.** Either route moves a Class A pin, deliberately:
- **An owner-only replicated event**, or a new field on an existing one, changes `schema_hash`,
  which `Hello` carries and whose golden is pinned;
- **or the owner slot** beside `ServerTimingReport`: the confirm must fit the 64-byte slot, and
  the report's codec change needs `TIMING_REPORT_SCHEMA_VERSION` bumped, which moves the channel
  layout hash checked at connect.

The deliverable is that move under replication's and transport's rules: the version bump, a
test that a mixed build is refused, every moved pin named, the old values reproduced bit for bit
behind `test-faults` where a pin is Class B, and no edit to the protected handshake, `Hello`
construction or `DisconnectReason` code: only hashed schema content changes.

**The rows turn on.** `net_soak` and `net_soak_udp` judge the criterion per shot from the
direct arrival time, and `INTERIM_VERDICT_P99_TICKS` and `INTERIM_VERDICT_MAX_TICKS` go. The
criterion's wording goes to the module spec's Target outcome, its hit-marker note and the
verification spec's Network soak paragraph.

**Done when.** `cargo test -p euc_netcode -p euc_gameplay_net -p euc_replication -p
euc_verify_bots`; `cargo run -p xtask -- ci`; the mixed-build refusal test; every moved pin named
in the PR.

**Review.** Protected: its plan goes to the delegated review before any code. Networking code
gets a person's review.

**Built (review).** The plan was ruled with changes L1 to L6 (delegated review, 2026-11-24):
- **The owner slot route.** A confirm rides `ServerTimingReport` in the owner slot, so
  `schema_hash` and `Hello` do not move. `TIMING_REPORT_SCHEMA_VERSION` goes 1 → 2, which moves
  the channel layout hash checked at connect; a v1 peer is refused
  (`a_peer_without_hit_confirms_is_refused`, and a v1 case in `tests/input_pipeline.rs`). No
  `euc_transport` file, handshake, `Hello` construction or `DisconnectReason` code changes.
- **One confirm per fire event** (`HitConfirm`): the shooter's slot (3 bits), the shot (the low 8
  bits of the event's first input seq), the hits (6 bits, 0 to 32) and the best zone (3 bits, only
  when there is a hit). At most 8 per report (a 4-bit count): the worst-case report is 365 bits,
  46 bytes of the 64-byte slot (v1: 201 bits, 26 bytes).
- **A hit** is a server trace that hit a replicated target and was not covered: damage-based,
  from `HitscanTraces`, not the claim verdict. A pellet counts only if its target was relevant to
  the shooter as of the last send (`ReplicationServer::is_relevant`), so a confirm never names
  what the shooter could not see. The best zone is by gameplay rank (Head, Torso, Body, Arm,
  Leg), ties to the lower zone.
- **Delivery.** The server keeps a ring of 8 confirms per connection (`ConfirmRing`), repeated
  in every report until a snapshot sent at or after the confirm's tick is acked
  (`ReplicationServer::slot_acked_tick`, new), dropped after 127 ticks; overflow is counted
  (`ServerBufferStatus::confirms_overflowed`). The client deduplicates by (slot, shot) within a
  127-tick window (`ConfirmSeen`, at most 256) and puts each in the client's
  `HitConfirmInbox` (at most 64, the oldest dropped and counted), which games and the soaks
  drain once a frame, and sends a `HitConfirmed` event for that frame's tick systems. A frame
  that runs two ticks flips the event buffer past a confirm before a reader between frames sees
  it, which first showed as 2 judged shots unconfirmed (review M8:
  `a_confirm_on_a_frame_of_two_ticks_reaches_the_inbox_once`). The missing-confirm gate counts
  only shots the server judged as hitscan (`FireOutcome`); the soaks' arsenal is the hitscan
  rifle alone (`the_soak_arsenal_is_hitscan_only`).
- **The rows turn on.** `INTERIM_VERDICT_P99_TICKS` and `INTERIM_VERDICT_MAX_TICKS` are gone.
  `net_soak` judges each judged shot's fire-to-confirm ticks against the latency criterion
  (criterion `hit_confirms`: 99% within the limit, none over the hard bound, none missing or
  overflowed); the heard-tick proxy is reported only (L5). `net_soak_udp` reports the confirm
  ticks (C10) and fails a judged shot with no confirm (`hit_verdicts`).
- **The old bytes.** Under `test-net` (netcode's test seam, which `check-test-hooks` covers),
  `faults::set_hit_confirms_off` writes v1 reports, reproducing the v1 bytes bit for bit
  (`report::tests::the_switch_writes_version_one`). The WP named `test-faults`; netcode's seam is
  `test-net`.
- **Deviations.** Hitscan only: projectile and melee confirms are NETC-49. The proxy's removal
  is NETC-50.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 14, reviewed in `reviews/netc32-pr650-review.md` (its M8 built and tested); record `reviews/done-sweep/NETC-32.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### NETC-49 Hit confirms for projectiles and melee

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | NETC-32 | done |

**Goal.** NETC-32 confirms hitscan fire only. A projectile's impact and a melee swing reach the
shooter the same way: a `FireOutcome` from the system that judges them, under the same
visibility rule and ring. Filed by NETC-32 (delegated review, 2026-11-24).

**Done when.** A projectile and a melee hit each confirmed in a test, and `cargo run -p xtask --
ci`.

**Review.** Networking code gets a person's review.

**Built.** Provisional on: NETC-32 (`review`). `euc_gameplay_net` sends the same
`FireOutcome` for a client's projectile and melee fire events, once each is judged; netcode,
the confirm's wire form, the relevancy rule and the ring are NETC-32's, unchanged.
- **Projectiles.** At launch the server opens the fire event (`PendingOutcomes`, in the new
  `outcome.rs`) with its shot numbers and the projectiles launched (`launch_projectiles` now
  returns the count). Each projectile's fate closes one: an impact the cover rule let damage
  counts its target and zone when the target is replicated, as a hitscan trace does; a refused
  impact, a hit on anything not replicated and an expiry count none. The last one sends the
  outcome, so a multi-pellet shot is one confirm with every pellet that hit.
- **Melee.** A client's swing opens its event when it starts. Its damaging sweeps are read from
  the swing's `ShotImpact`s, which the world's events show the tick after they are sent, each
  target once, up to the confirm's 32 (`MAX_CONFIRM_HITS`); the outcome goes the tick after the
  swing ends. Reading them copies the tick's events (`World::read_events`, the ECS's only
  reader) once a tick for each melee weapon with an open swing.
- **Ticks.** `FireOutcome::tick` is now the tick the event was judged (the fire tick for
  hitscan), so the confirm's 127-tick age bound runs from the judging, not from a launch a
  projectile's flight earlier.
- **Bounds (PR #709 review S1).** At most `MAX_PENDING_PER_CLIENT` (64) events open for one
  client; past it that client's oldest is dropped, so one client's fire never evicts another's
  confirms. The fire bucket bounds how fast a client opens them; 64 covers a 600 rpm weapon whose
  projectiles live 6 s. An event never judged (its pawn lost its client mid-swing, its weapon or
  a projectile despawned another way) is aged out once its own length (the projectile's
  lifetime, the swing's length) plus the confirm's 127-tick age bound has run. Both drop it with
  no confirm, counted apart (`PendingOutcomes::evicted`, `aged_out`, and `dropped` for both).
- **Deviation.** A miss is confirmed with no hit, as a hitscan miss is; the soaks' arsenal stays
  hitscan only, so their rows do not move.
- Tests: `tests/hit_confirms.rs`: a rocket hit, a rocket miss, a three-pellet shot (one confirm,
  3 hits), a sword hit (one target once a swing) and a sword swung at air, each judged on the
  server and delivered once to the shooter's `HitConfirmInbox`. `outcome::tests`: a 4 s
  projectile confirmed with its landing tick, past the 127-tick bound (S2); one client's fire
  never evicting another's; an orphaned swing and projectile aged out, counted, never confirmed;
  a swing counting up to 32 targets.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row NETC-49; MARK WITH FILING, filed ECS-34 (the #709 review's N4, the per-tick event copy); record `reviews/done-sweep/NETC-49.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### NETC-50 Remove the heard-tick verdict proxy

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | NETC-32, NETC-51 | done |

**Goal.** Once NETC-32's confirm rows have run green over a batch of soaks, the heard-tick
proxy (`verdicts_heard`, `verdicts_unheard` and the shot-to-verdict ticks) goes from both soaks,
leaving the confirm rows. Filed by NETC-32 (L5: the proxy is reported only).

**Done when.** The proxy fields and their summary lines are gone, and `cargo run -p xtask --
ci`.

**Review.** Verification code: a person's review.

**Built.** Provisional on: NETC-32 (`review`) and NETC-51 (`review`). Merged after
NETC-51 by ruling (`reviews/netc50-merge-order-ruling.md`, R1, R4): NETC-51's per-shot judging to
confirm leg, split by downstream loss, takes over the proxy's diagnostic role (its judged-to-heard
split, `VerdictBreakdown::hear_*`, which goes here), and its batch (loopback seeds 1 to 3, 600 s)
is green.
- **The soaks on main** (087e3463, NETC-32 and NETC-49 merged; `--minutes 10 --clients 16
  --seed 1`). Over UDP the run passes: 26862 shots, every judged shot confirmed, fire to confirm
  p50 10 p99 12 max 14 ticks (`ci-logs/p4m/netc50-soak-udp-087e3463.log`). The in-process run
  fails `hit_confirms` alone: 26874 shots, none missing or overflowed, 99.24% within the limit
  (need 99%), but 2 confirms over the hard bound (clients 4 and 8, 12 ticks against a limit of
  10; `ci-logs/p4m/netc50-soak-loopback-087e3463.log` and `.json`). The proxy's own figures in
  that run were the same (p50 10 p99 12 max 13), so the removal changes no verdict. NETC-51
  explained the two shots by downstream drops.
- **In-process (`net_soak`).** `VerdictTicks` and `SoakReport::verdict_ticks`, the rows'
  `verdicts_in_time`, `verdicts_late` and `verdict_max_ticks`, the second rows' `verdicts_late`,
  the verdict breakdown's judged-to-heard ticks and the per-track `judged` list are gone. A row
  counts `verdicts`, the shots the server judged, from its own `HitResolved` events (not their
  arrival at the client, which the confirm rows measure), so the test's identity reads shots =
  verdicts + unfired. A shot still waiting for its verdict at the end is not a shot of
  the run, as before.
- **Over UDP (`net_soak_udp`).** A client child no longer records the tick it heard each server
  tick on. `records::ShotRow` has `judged` (the server sent a verdict) in place of `took` and
  `unheard`, and `pair_shots` pairs each shot with the verdict and its confirm: a judged shot
  confirmed by the end counts its ticks; one with no confirm counts as unconfirmed once fired
  `VERDICT_GIVE_UP` ticks before the end and is left out before that. The row has `judged` in
  place of `verdicts_heard`, `verdicts_unheard` and `verdict_max_ticks`; `UdpVerdictTicks`
  becomes `UdpConfirmTicks` (`SoakReport::confirm_ticks`), the confirm ticks alone. The shot
  paths take a confirmed shot as heard in time and a judged unconfirmed one as a late verdict.
  `hit_verdicts` checks judged + unfired = shots and fails a judged shot with no confirm, counted
  per client in `tally_shots` (`unconfirmed`), so the gate's count is the tested one.
- Tests: `records::tests` (a confirmed shot, a judged shot with no confirm, a shot in the last
  moments, the unfired shots); `net_soak_udp::tests::a_judged_shot_with_no_confirm_fails_hit_verdicts`;
  `tests/net_soak.rs` and `tests/net_soak_udp.rs` pass.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row NETC-50; record `reviews/done-sweep/NETC-50.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### NETC-51 Hit confirms over the hard bound at 1% loss

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | NETC-32 | done |

**Goal.** The first 10 minute in-process soak with the confirm rows judged (main 087e3463,
`--minutes 10 --clients 16 --seed 1`) failed `hit_confirms` alone: 2 of 26874 confirms took 12
ticks against a limit of 10 (clients 4 and 8), past the hard bound of the limit plus a tick.
Explain them from the conditioner's drop log, keep the limit, and split the return leg per shot
so the heard-tick proxy is no longer needed (NETC-50). Filed by NETC-50; ruled in
`reviews/netc50-merge-order-ruling.md` (R2, R3, R5).

**Done when.** The late confirms are attributed per shot, the soaks at seeds 1 to 3 (600 s) pass
`hit_confirms` with no unexplained late confirm, a UDP run leaves no judged shot unconfirmed,
and `cargo run -p xtask -- ci`.

**Review.** Verification code: a person's review. The loss-aware hard bound needs the
reviewer's ruling.

**Built (review).** Provisional on: NETC-32 (`review`). Review: `reviews/netc51-pr711-review.md`.
- **The cause.** A replay of seed 1 printed each confirm over the limit beside the conditioner's
  drops for that client (`ci-logs/p4m/netc51-diag-seed1.err`). For all 205, the leg from the
  judging to the arrival was 4 frames plus the snapshots to the shooter lost in an unbroken run
  from the judging frame. 204 were delayed by such a run; one (client 11, shot 245) by an
  upstream loss: its input frame was dropped, so the server fired it a tick after its predicted
  tick. The two over the hard bound each lost two snapshots in a row from the judging frame
  (client 8 frames 20914 and 20915, client 4 frames 26836 and 26837).
- **The bound (`confirm_lateness`),** as NETC-25's Resolution amendment of 2026-11-25 reads it.
  The limit stays round trip + buffer target + 1 tick. A confirm within the limit plus a tick is
  in the bound; past it, it is explained when the ticks it ran over the limit are at most its
  lost run plus its late fire, and unexplained otherwise; the free tick is not added on top of
  loss. The run counts frames, each once, from the judging frame up to the arrival, on which a
  datagram to that client was dropped, and stops at the first that got through (a later drop
  delayed nothing). The late fire is the server's judging tick (`FireOutcome::tick`, the fire
  tick for hitscan) less the shot's predicted tick, counted only when the server ran that client
  on a synthesised frame from the predicted tick up to the judging (its input frame was lost);
  a late fire for any other cause counts nothing (review S1). Only hitscan is judged this way;
  an arsenal with projectiles must keep flight time out of the late fire. Unexplained confirms are judged at 0;
  explained ones are reported (`over_hard_explained`). The 99% share is unchanged.
- **The return leg, judged.** Every confirm with a judging frame must take at most
  `confirm_leg_bound` (the link's one-way latency and jitter in ticks, rounded up, + 1: 5 at the
  gate's link) from the judging to its arrival, less its lost run: `residual_over`, judged at 0
  on loopback, with `residual_max` and the bound reported. This catches a fault in the confirm
  path on any confirm, lossy or not; the 99% row catches a one-tick fault on every shot. Over UDP
  the confirm ticks stay reported only (NETC-32 review M5), and this row is not computed there.
  Reported beside it: the leg's p50, p99 and max, the confirms a lost run delayed
  (`after_drops`), shots fired late (`fired_late`), the most frames a confirm with no lost run
  took (`leg_lossless_max`), and confirms whose judging the soak never saw (`unjudged`, expected
  0). Each client lists its first 16 late confirms (`late_confirms`) and its attributed confirms
  (`confirm_log`: the first 32, then those a loss delayed, up to 64). This is the per-shot split
  that replaces the heard-tick proxy's judged-to-heard leg (NETC-50).
- **Scripted downstream drops** (`SoakConfig::down_drops`, `DownDrop`): every datagram the server
  sends one client on one measured frame is lost as it reaches the client; none in the gate.
- Tests: `net_soak::tests::a_late_confirm_is_explained_only_by_enough_loss` (the truth table with
  late fire) and `only_the_run_from_the_judging_frame_counts`; `tests/net_soak.rs`
  `lost_snapshots_delay_a_confirm_only_from_the_judging_frame` (0% loss, no jitter: losing the
  judging frame's snapshot and the next delays a confirm 2 frames with a run of 2; losing only the
  next delays nothing and counts nothing) and `a_late_fire_counts_as_loss` (NETC-25's scripted
  upstream drops: the shot at 3540 is fired a tick late, `late_fire` 1, and losing its judging
  snapshot too makes it a tick later, run 1); the short soak judges the residual row and
  `fails_on` covers it.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 18, reviewed in `reviews/netc51-pr711-review.md` (RR1, M1 to M5 met); the 10-minute 16-client soak passed at the same engine code (`ci-logs/done-sweep/extra-b32.log` L1735 to L1853, L1821); record `reviews/done-sweep/NETC-51.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### NETC-33 A press counter for one-tick taps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NETC-25 | done |

**Goal.** Decide with data. A tap held for one tick on a Single-fire weapon is lost when its
frame runs synthesised: the next real frame no longer holds the button. The standard hardening
is a small "presses since the last acked frame" count in each frame, applied on the next real
frame. Filed by NETC-25's plan ruling (C8). Justified if, after NETC-25's PR 2, a one-tick-tap
scenario at 1% loss still loses presses; NETC-25's PR 1 numbers say how often a tick runs
synthesised (its `synthesized` cause counts).

**Done when.** A plan ruling first (a wire change). Then a one-tick-tap scenario at 1% loss
with no lost press, and `cargo run -p xtask -- ci`.

**Review.** An input-wire change: networking code gets a person's review.

**Data (2026-12-16, for the plan ruling).** `one_tick_taps_at_one_percent_loss` (ignored, in
`tests/input_pipeline.rs`) runs NETC-02's per-tick model for 200,000 ticks with a one-tick tap
of a button every 11 ticks, at 1% loss, and counts taps whose tick ran on a synthesised frame:

| lead, delay (ticks) | 1% independent loss | 1% in bursts (mean 4 packets) |
|---|---|---|
| 2, 1 | 2 of 18,172 lost | 141 of 18,172 lost (0.78%) |
| 3, 1 | 0 | 108 (0.59%) |
| 4, 2 | 0 | 109 (0.60%) |
| 6, 4 | 0 | 104 (0.57%) |

Independent loss almost never runs a tick synthesised (the redundant frames cover it); the same
1% in bursts loses about one tap in 170 whatever the lead. So the WP's condition holds for bursty
loss. Proposed plan for the ruling: each frame
carries a 4-bit "presses since the last acked frame" count for each button the schema marks
`tap` (none by default, so no frame grows), and the server, on the first real frame after a
synthesised run, applies a press for each tapped button whose count rose while its frame was
missing. Wire version bump; the anti-cheat input checks read the count as a press. For a person:
rule on the plan (or on leaving it: 0.6% of taps under bursty 1% loss).

**Ruling (delegated, Decision Maker, 2026-12-17).** Build it, as a wrapping counter rather than
"presses since the last acked frame" (a count against the ack breaks when the ack is lost or
late): 4 bits mod 16 per `tap` button, kept by the client with no ack state; on the first real
frame after a synthesised run the server applies `(count − last real frame's count) mod 16`
less that frame's own press, clamped to ⌈run/2⌉, with anything above counted for anti-cheat;
the presses go through the normal fire-rate, claim and favour-cap path as `recovered_taps`.

**Built (review).**
- `euc_input`: `InputSchema::with_taps(names)` marks up to `MAX_TAP_BUTTONS` (16) buttons;
  `InputFrame::tap_counts` (a nibble a tap button) is written after the buttons, one change bit
  and the nibbles only when changed, only for a schema with taps; `count_taps` and `tap_count`.
- `euc_netcode`: `InputHistory::set_tap_buttons` counts each pushed frame's presses from the
  frame before it (the client plugin sets it from the schema); `ServerInputBuffer` recovers the
  presses on the first real frame after a synthesised run (own press: down there and up in the
  last real frame, which the run repeated), clamps them to ⌈run/2⌉ (`tap_overflow` counts the
  rest) and puts each down on a real frame whose button is up after a tick it was up, so the game
  sees it go down; one a tick at most, and a real press right after a recovered one waits a
  tick so it is not read as a hold. Presses still waiting after 16 ticks are dropped.
  `InputBufferStats::recovered_taps` and `tap_overflow`.
- Deviations: no wire version bump. A schema without taps writes the same bytes and has the
  same hash as before, so no golden, replay or fuzz seed moves; marking taps changes the schema
  hash, which is how two ends that disagree are refused at connect. Recovered presses go into
  the frame the game reads, so they take the normal fire path; anti-cheat is given the
  `tap_overflow` count but no new finding yet.
- Tests: `tap_counts_recover_taps_lost_to_bursty_loss` (bursty 1%, 40,000 ticks: taps lost
  without counts, none with); `tap_counts_change_nothing_for_a_schema_without_taps`;
  `tap_counts_survive_the_wire_and_wrap`; `forged_tap_counts_are_held_to_the_run`. The ignored
  measurement now prints both: with counts, 0 taps lost in all eight runs of the table above.
- Not done: a soak row, and an anti-cheat finding on `tap_overflow`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-19): `reviews/done-sweep/sweep9-ruling.md` row 3: built in #1101. The ruled wrapping counter; `tap_counts_recover_taps_lost_to_bursty_loss` and `forged_tap_counts_are_held_to_the_run` pass; no wire bump accepted (the schema hash refuses ends that disagree). The finding on `tap_overflow` and the soak row are ACHT-24. Base: main `40dede62e`'s full `xtask ci` (`ci-logs/dm/main-40dede62-full-ci.log`: all 71 steps at that commit and tree, resumed after container restarts and once after a full disk, on the 1.3.275 validation layer, 0 SIGSEGV, 0 VUID, Miri and cargo-deny run; one timing flake in `euc_verify` passed on the test step's rerun and is VER-69; `ci ok`, exit 0). Every dependency is `done`.

### NETC-34 Verdict-only late claims

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NETC-25 | done |

**Superseded by NETC-25 PR 2** (delegated review, 2026-11-19: "PR 2 interim" in
`reviews/netc25-pr506-review.md`, P2-15 to P2-26, and the plan revision 3 ruling in
`reviews/netc25-plan-review.md`, L1 to L16). Its scope, its anti-cheat review of the window and
its done-when tests are carried by NETC-25 PR 2, which builds it; the window is the rewind
window, not the recovery window below.

**Goal.** Decide with data. Keep a late frame's claims for a bounded window (the recovery
window, a few ticks at most) and match them by slot and shot number to a shot the server already
fired, for the verdict only: damage stays the server's own trace, and the favour cap and the
rewind checks still apply. Filed by NETC-25's plan ruling (C8). Justified by the shots still
without a verdict after NETC-25's PR 2: its `late_only` claim fate and burst cause counts.

**Done when.** A plan ruling first, with anti-cheat's review of the window. Then a scenario at
1% loss where a claim arriving late within the window gets its verdict, one arriving after it
does not, and `cargo run -p xtask -- ci`.

**Review.** Touches hit validation: networking code and anti-cheat get a person's review.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch46-ruling-b.md` B7; built by NETC-25 PR 2 (#509, `3bafa28c`), whose record and rulings (batch29-ruling.md row 19, retro-NETC-25.md) cover its Done when; on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; the late-claim tests at L4179 to L4199). Every dependency is `done`.

### NETC-35 Claims on every frame a target can still use

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NETC-25 | todo |

**Goal.** Decide with data. A message carries hit claims only on its newest three frames
(`CLAIM_REDUNDANCY`), so a frame that comes real from place 3 or deeper of a later message
carries none, and its shot gets no verdict: run 6-5's path (client 8, shot 257, tick 5802, after
a gap on every client at once). Carry claims on every frame a target can still use. Filed by
NETC-25's PR 1 review (`reviews/netc25-pr506-review.md`, P2-12 (1)). PR 2's late claims leave
this path open (no copy carrying the claim reaches the server), and its grader lists these shots
as `claim_past_three`.

**Scope.** What "a frame a target can still use" is (the recovery window against the rewind
window); the bytes it costs in the worst-case message against the MTU floor; checked against the
input-message golden, which moves deliberately if the layout changes.

**Done when.** A plan ruling first (a wire change). Then a scripted deep recovery whose claim
reaches the server, and `cargo run -p xtask -- ci`.

**Review.** An input-wire change: networking code gets a person's review.

### NETC-36 Server catch-up order and the newest message under the flood cap

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | NETC-25, ACHT-04 | todo |

**Goal.** Decide with data. Two engine candidates for the late frames over UDP at 0% loss,
which are common-mode (many clients synthesised on the same server ticks) and come beside host
stalls: the server's catch-up after a stall runs several takes before it reads the inputs that
have already arrived; and the flood cap (`MAX_MESSAGES_PER_TICK`, 4) keeps the first four
messages of a poll and drops the newest, which hold the most information. A shipped server on a
cloud VM sees 20 to 50 ms stalls, so neither is harness noise. Filed by NETC-25's PR 1 review
(`reviews/netc25-pr506-review.md`, (g) and P2-12 (2)).

**Scope.** Attribute each 0% UDP late frame to one of the two, with NETC-25 PR 2's `FloodCap`,
`InHostBeforeTake` and `DuringTakeFrame` classes. Then either change the catch-up order (read
the inputs before each catch-up take) or keep the newest message under the cap, or both. The
flood cap is a security control: its change, and ACHT-04's counts against it, get their own
review before code.

**Done when.** A plan ruling, with anti-cheat's review of any cap change. Then a scripted stall
over UDP at 0% loss with no late frame from either cause, ACHT-04's counts unchanged on its
flood tests, and `cargo run -p xtask -- ci`.

**Review.** The flood cap is anti-cheat's: networking code and anti-cheat get a person's review.

### NETC-37 Run 6-5's common-mode event against the prediction ring

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NETC-25, NETC-28 | todo |

**Goal.** Decide with data, for NETC-28's owner. In NETC-25's run 6-5 (UDP, 1% loss) the
messages for ticks 5801 to 5804 were missing on every client at once, more gaps than the
conditioner dropped, and the same run failed the `prediction` row: client 11 snapped twice from
tick 5813. Say whether a common-mode stall of that length can push a client's states past the
depth of the prediction ring (`max_rewind_ms`), and whether the snap is the expected outcome
or a defect. Filed by NETC-25's PR 1 review (`reviews/netc25-pr506-review.md`, P2-12 (3)).

**Scope.** Reproduce the event in the loopback scene with a scripted all-client stall of four
ticks; record each client's lag against the ring at each state; say what depth (or what NETC-29
check) would have kept client 11 inside the history.

**Done when.** The reproduction with its numbers, the owner's ruling, and any change with
`cargo test -p euc_netcode` and `cargo run -p xtask -- ci`.

**Review.** The ruling is NETC-28's owner's.

### NETC-38 NETC-22 under heavy loss: stray predicted bodies, expired spawns and rollback attribution

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | NETC-22 | todo |

**Goal.** NETC-22's own invariants fail at some link seeds at one loss in five. Filed by the
delegated ruling on NETC-25 PR 2's design note (`reviews/netc25-pr506-review.md`, "PR 2 design
note: the NETC-22 grenade test", 2026-11-19).

**What was seen** (link seeds 3 to 81 odd, loss 0.2, with NETC-25 PR 2's withdrawn loss floor
and without it; logs `ci-logs/netc25-pr2/grenade-sweep-main-634bdde7.log` and
`grenade-sweep-head-167bd843.log`). The test code is kept as
`ci-logs/netc25-pr2/kept-branches/0003-*.patch`: `grenade_invariants_at_every_seed` (ignored,
naming this WP), a multi-seed test, and the attributed bound below. NETC-25 PR 2 leaves
`tests/plugins.rs` unchanged: without the floor the seed-7 test passes as on main.
- **An extra body** at seed 49 on main (634bdde7) and at seed 65 with NETC-25's floor: a body
  whose entity is no longer alive, with no spawn key and one collider, seen for exactly one
  frame (main: client 1, newest tick 823; with the floor: client 0, tick 698). It reads as a
  despawned entity whose body is removed a frame late. The grenade scene has no damage system.
- **Expired predicted spawns** at seeds 13, 27, 55, 61 and 75 on main (13, 23, 27, 55 and 61 with
  the floor): no server entity matched before the spawn's tick left the 16-tick window.
- **A predicted history that differs from the server's** at 13, 27 and 75 on main (13 and 27 with
  the floor), each beside an expired spawn.
- **Rollbacks are not attributed by cause.** `PredictionStats::rollbacks` counts every cause, so
  the lossy test's bound counts the pawn's rollbacks after a synthesised input too (at seed 7,
  client 1's two rollbacks follow the server's synthesis of ticks 368 and 775, each with only the
  pawn corrected). This WP takes over the attributed bound `(confirmed − adopted) + synthesised
  ticks`, looser than the grenade-only claim, which holds at all 40 seeds on main and with the
  floor (the delegated review's "PR 2 interim" ruling).

**Scope.**
- First, a scripted loss pattern that reproduces each defect independently of the seed.
- Classify the extra body and say whether its collider takes part in a physics step in the frame
  it lives.
- A rollback-cause counter in reconcile (the entity and component of the first mismatch), so the
  lossy test's bound returns to the grenade-only claim.
- A ruling on expiry against loss: acceptable behaviour or a defect.

**Gate.** Not on the P3b → P4 gate on this evidence (20% loss, 2 of 80 seed-runs, one frame). It
moves onto the gate, a person's decision, if the body lives more than one frame, has a gameplay
effect (collides, explodes or deals damage), or appears in a gate-profile soak.

**Done when.** The kept tests applied; the scripted repros; `grenade_invariants_at_every_seed`
passes and loses its `#[ignore]`; `cargo test -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** Networking code gets a person's review.

### NETC-39 Deferred fire resolution on synthesised ticks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | NETC-25 | todo |

**Goal.** When the server synthesises a client's tick, it repeats the last held input, so a
held trigger fires a shot the player may not have fired (a phantom), with the aim of the last
real frame (stale aim). NETC-25 PR 2 judges the late claim for such a shot, but the shot itself
is already resolved. Filed by the delegated ruling on NETC-25 PR 2's plan revision 3
(`reviews/netc25-plan-review.md`, 2026-11-19).

**What was seen.** The soak grader reports phantoms in their own row (`shot_path`, "phantom"):
a server shot on a synthesised tick for which the client's real frame, when it arrives, holds
no trigger. The scripted single-drop soak shows one phantom per dropped message with a held
trigger. Stale aim is reported beside it.

**Scope.**
- Decide with data whether a shot fired on a synthesised tick is resolved at once, held until
  the real frame arrives (bounded by the rewind window), or not fired.
- Whatever the choice, keep the server authoritative and deterministic, keep ACHT-01's rate
  check, and keep the wire and the capture format unchanged unless a reviewer agrees otherwise.

- A test case from NETC-25 PR 2's fix run 1 (the #509 fix re-review, R8): after a synthesised
  run the server's fire cooldown is anchored to its late shot, so a later shot fired on a real
  frame lands on another tick and its on-time claim is unmatched. Client 10's frames 11452 to
  11458 never arrived; the server fired shot 522 at 11456 (the client at 11452) and shot 523 at
  11468 (the client at 11464, its claim on time in real frame 11464). This is run-start
  lateness carried past R; it is not to be fixed by widening L3.

**Done when.** The phantom row is 0 in the scripted soak, or the decision records why it is not;
the fire-offset case above gets its verdict; `cargo test -p euc_netcode -p euc_gameplay_net`;
`cargo run -p xtask -- ci`.

**Review.** Networking code gets a person's review; the anti-cheat review covers fire timing.

### NETC-40 The input-buffer target starts at its clamp

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NETC-25 | todo |

**Goal.** A client's input-buffer target starts at the 3-tick clamp when it connects and stays
there for about 7 s, so its first shots carry the most input latency the server allows. Filed by
NETC-25 PR 2's P2-23 (`reviews/netc25-pr506-review.md`, delegated review, 2026-11-19), which asks
for one when the target sits at the clamp for more than a couple of seconds.

**What was seen** (NETC-25 PR 2's runs at its head, `ci-logs/netc25-pr2/final-loopback-*`, the
report's `target_first_seconds` and `target_clamp_longest_ticks`). On loopback at 0% loss every
client's target is 3.0 for its first 400 takes (6.7 s), then falls at the buffer's limit of
1/8 tick a second and is under 1 tick about 30 s after connect. Over the window the
target's p99 is 3.0 at base and head alike, so the overall p99 C12 named is the warm-up's; from
60 s after connect (C12's steady state) its p99 is 0.66 at 0% and 1.47 at 1%.

**Scope.**
- Say what holds the target at the clamp for those 400 takes (its starting value,
  `netcode.input_buffer_target_ticks`, late frames while clock sync settles, or jitter in the
  first margins), and what a client loses if it starts lower: late frames in its first seconds,
  each a synthesised tick.
- Decide with data: start from the first measured margins, or fall faster while nothing is late.
  Keep the 3-tick clamp unchanged.
- Over UDP at 0% loss the steady-state p99 (from 60 s after connect) is 2.13 to 2.99 ticks, at
  base and head alike, against 0.66 on loopback (the #509 review, Q8). Say what holds it there
  (the IO thread's receive times against the take, host stalls, or the margins' spread) and
  whether it should move.

**Done when.** The soak's `target_clamp_longest_ticks` is at most 120 (2 s) at 0% and 1% loss on
loopback, with no rise in late frames or unheard shots over the first 60 s;
`cargo test -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** Networking code gets a person's review.

### NETC-43 A stall's backlog against the flood cap

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | NETC-25 | done |

**Goal.** Decide with data. A client resuming after a stall sends one message a tick for every
tick it missed; the server decodes at most 4 messages a client a tick
(`MAX_MESSAGES_PER_TICK`) and drops the rest undecoded, and a message carries claims only in
its newest three frames (`CLAIM_REDUNDANCY`). So a stall's backlog loses frames and claims that
arrived in time, and their ticks run synthesised. Filed by the #509 fix re-review (R8,
`reviews/netc25-pr509-review.md`); on the P3b → P4 gate by its gate ruling (G4): it removes
the trigger of NETC-25 PR 2's fix run 1 (frames 11452 to 11458 would arrive, so no run is
synthesised and no shot is fired late). The UDP soak's `unfired_shots` row carries
`known_red: "NETC-43"` until this WP or a ruling takes it off; the row's other owners are NETC-44
and NETC-45.

**What was seen.** Flood-capped synthesised ticks over NETC-25 PR 2's runs: 84 in fix run 1
(UDP, 10 minutes, seed 1, 1%), 3 in fix run 3, 19 in the final 2-minute UDP run at seed 3 and
0%, and 0 in the other 20. One unheard shot with its claim inside h came beside a capped tick
(fix run 1, client 10's shot 523, whose cause is NETC-39's fire offset). NETC-45's gate run at seed 2 and 1%
(`ci-logs/netc45/fix-udp-seed2-loss1-ee87558d.json`, valid by VER-18, prediction row green) hit
the flood cap 13 times in a stall and failed only `unfired_shots`: 8 of 26872 shots got no
verdict, 1 with its claim inside h (fired late 1, phantom 7; claims never received 7, mismatched
1).**Why** (plan rulings I11 and I12, `reviews/netc25-pr509-review.md`, addendum 1). The burst comes
from drivers that step one frame per due tick back to back: the UDP session child
(`euc_engine_mcp/src/net_udp.rs`) and PIE's Simulate loop (`euc_kernel/src/pie/game.rs`). The
kernel's own frame loop runs up to `MAX_TICKS_PER_ADVANCE` (8) ticks in one frame, and netcode
sends once a frame, so a hitch gives one message; but that message carried only `redundancy`
frames, so a frame that ran more ticks lost the older ones and their claims. Frame-dt pacing and
a token bucket (I3, I4) are withdrawn; no clock is read in netcode.

**Scope** (I12).
- **The drivers batch.** The UDP child and PIE run a catch-up of k due ticks as one frame of
  k ticks, as the kernel's loop does, capped as each is today (the UDP child runs one frame per
  up to 8 ticks, the kernel's cap).
- **The sender** (`euc_netcode/src/input.rs`, `encode_since`) writes
  `max(redundancy, ticks since its last send)` frames, the newest 12 at most, with claims on
  every frame not sent before, and checks the 1200 B cap before writing, dropping the oldest
  frames' claims first and counting them (`SentInput::claims_dropped`). In steady state the
  message is byte-identical to before.
- The flood cap stays as it is: it is a security control (ACHT-04). If honest clients still hit
  it after this, anti-cheat's review opens on it.

**Tests** (I13).
- `euc_gameplay_net/tests/catch_up.rs`: a client frame of k ticks, for k from 4 to 8, sends one
  message with every frame and claim of those ticks; the server floods nothing and synthesises
  only late ticks. Red on main.
- The drivers: the UDP child's catch-up is one pass and one client frame per 8 ticks; PIE's pass
  owing k ticks runs them as one.
- The sender: byte-identical in steady state; a backlog in one message with every claim; the
  newest 12 past a long stall; the byte cap drops the oldest claims first.
- Mutations, each red with its log kept (`ci-logs/netc43/mutations/`): the count fixed at
  `redundancy`; claims only on the newest 3; the oldest 12 kept; a driver back to one frame per
  tick.
- Evidence: a scripted 40 ms stall over UDP, before and after (`ci-logs/netc43/stall40-*`). The
  stall signals the client processes, so its patch stays out of the tree: only the launcher
  starts processes (MCP-23 C4, L3); it is kept as `ci-logs/netc43/stall-scenario-8ec9b352.patch`.

**Done when.** The tests above; the UDP gate runs under G3, with the unfired row's label taken
off only there; loopback 10-minute runs at seeds 1 to 3 with every row unchanged;
`cargo run -p xtask -- ci`.

**Review.** Networking code and anti-cheat get a person's review.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch46-ruling-b.md` B8 and its NETC-43 addendum (MARK WITH FILING): record `reviews/done-sweep/NETC-43.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri); loopback runs in `ci-logs/netc43-44-gate/`; the G3 session `ci-logs/sweep2/extra-netc43-g3.log` (seeds 2 and 3 pass; seed 1's one unheard shot is claim redundancy, not a backlog: filed NETC-55, which takes the `known_red` label); the flood-cap review its Scope opens is filed as ACHT-19. Every dependency is `done`.

### NETC-44 Claims for shots fired on a re-simulated tick

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | NETC-25 | done |

**Goal** (plan rulings H1 to H11, `reviews/netc25-pr509-review.md`). A snap to an older weapon
state re-sends no claim for a shot number the client already fired and claimed, so an honest
client's `unmatched` stays 0 after a snap (G5). A shot first fired in re-simulation gets no claim,
by design (H1): the server already fired and traced it and the player never saw it; the client's
ledger flags it and the soak reports it as its own row (H4). Nothing changes on the wire or on the
server (H5, H6): no server count, no ACHT-01 threshold (H3). Filed by the gate ruling on #509
(G4 and G5); on the P3b → P4 gate.

**What was seen** (NETC-25 PR 2's fix run 1, `ci-logs/netc25-pr2/fix-udp-10min-seed1-loss1-b94bf489.json`,
`shot_paths.listed`; `fix-package-6a8d63c8.md`, R6). `predict_fire` (`euc_gameplay_net/src/weapon.rs`)
pushes a `ShotClaim` to `ClaimOutbox` only when `cx.first_time_predicted`, so a shot first fired
during re-simulation is never claimed, and a snap to an older weapon state replays the shot
counter. Client 6 (snap at 11465, 4 states back) re-sent byte 5 (shot 517) at 11466 and sent no
claim for shot 519 (fired at 11472 on both sides); client 7 (snap at 11467) sent no claim for its
shot 519; client 10 re-sent byte 10 (shot 522) at 11467. Both shots 519 got no verdict and made
the UDP `unfired_shots` row fail. The path is the same on main.

**Anti-cheat side (G5).** The bug charges honest clients. Re-sent old bytes arrive on time in real
frames where the server fired no shot with that byte, so `count_unmatched` counts each one
`unmatched` in ACHT-01's signal (not `duplicate`, which since NETC-25's amendment is only the
buffer's repeat copies). Shots that get no claim count `unclaimed` and escape line-of-sight
sampling (ACHT-15's gap). A snap's one or two `unmatched` claims stay under ACHT-01's threshold
(30 or more claims in its window, review only), and every run shows review 0, but a client on a
bad link that snaps often builds a false share. ACHT-01's threshold is not tuned on data from
before this fix.

**Scope** (H8 to H11; H2's watermark is withdrawn, since replication drops stale states and a
snap always goes to the newest state).
- **The ledger rule** (H9, `PredictedEffects::claim_allowed` in `euc_gameplay_net/src/weapon.rs`).
  No first-time claim when the ledger holds a key of the same weapon, not `Rejected`, on another
  tick, whose numbers (`shot_seq..shot_seq + shots`) cover the shot's. A rejected key leaves its
  numbers free, so a corrected misprediction claims again on the server's tick. Held-back claims
  count `claims_suppressed`.
- **A counter reset** (H9). A server state whose counter is below a number the server confirmed
  at or before its tick means the counter started again on that entity: those confirmed keys are
  dropped, so the new shots claim.
- **The window** (H11). Keys are kept `LEDGER_TICKS` (720, 12 s at 60 Hz), past the client's
  lead (`netcode.max_lead_ms`, at most 1 s) plus a state gap up to the default connection
  timeout (`net.timeout_s`, 10 s; #553 P3); a const assertion holds it. A game that raises the
  timeout past 11 s can see a replayed claim after a gap that long; a person confirms this bound.
- **`resim_first`** (H1, H4, H11) is read only from the ledger's flag: a key first pushed in a
  re-simulation, which plays no effect. Confirmed ones go into the soak's send record with the
  weapon's corrections and `claims_suppressed`, client side only (H3).
- **The grader** (`euc_verify_bots/src/shot_path.rs`). A `resim_first` shot within h ticks after
  a recorded correction of its weapon is the `resim_first` row, outside the late-claim bar like a
  phantom; one with no such correction is `unexplained` and fails the bar. Bar 0 on loopback at
  0% loss. A first-time shot whose claim names another number stays a mismatch with its cause,
  never `resim_first`. Claims re-sent for a number the server fired earlier are counted, bar 0.
- **A test seam** (H10). `euc_netcode`'s `test-net` feature lets a test force a state down
  reconcile's too-old branch; only `euc_gameplay_net`'s dev-dependencies enable it, and
  `xtask check-test-hooks` keeps it out of every session host.

**Tests** (H7, H10).
- `euc_gameplay_net/tests/resim_claims.rs`: a scripted too-old snap re-sends no claimed shot and
  the server counts 0 `unmatched` (red without the rule); a corrected misprediction still claims
  and is matched; a shot first fired in re-simulation gets no claim, is flagged, and counts
  `unclaimed`, with `unmatched` 0.
- Ledger unit tests (`weapon.rs`): pending and confirmed keys hold a number back, a rejected one
  does not; a multi-shot key covers its range; the claim's own tick is excluded; a reset counter
  frees the confirmed numbers.
- Grader tests (`shot_path.rs`): `resim_first` only after a correction; a first-time mismatched
  shot is never `resim_first`; a replayed claim is counted and a corrected one is not.
- Mutations, each red with its log kept: the rule removed; `Rejected` keys counted; only the
  key's first number checked; the current tick included; no reset handling.
- UDP: the gate session follows G3, and in every run claims re-sent for a number the server
  fired earlier are 0; `resim_first` is reported per run.

**Done when.** The tests above; `cargo test -p euc_netcode -p euc_gameplay_net`;
`cargo run -p xtask -- ci`; a person confirms this Goal and Tests and the unheard bar's change
(H4).

**Review.** Networking code and anti-cheat get a person's review.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch46-ruling-b.md` B9; record `reviews/done-sweep/NETC-44.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; reviewed in `netc43-44-pr553-review.md`; `resim_claims.rs` at L4494; UDP rows 0 in `ci-logs/netc45/`; H4 and the ledger bound confirmed). Every dependency is `done`.

### NETC-45 Many clients snap too old at once over UDP

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-28 | done |

**Goal.** Find and fix why many clients snapped to server states older than their history at the
same moment, on a host that reads quiet. The soak's `prediction` row is a gate row. Split out of
NETC-28's follow-up by the gate ruling on #509 (`reviews/netc25-pr509-review.md`, "Gate ruling (2026-11-20)", G4; P2-24 assigns a recurrence to NETC-28's
owner); on the P3b → P4 gate.

**What was seen.** NETC-25 PR 2's fix run 1 (`ci-logs/netc25-pr2/fix-udp-10min-seed1-loss1-b94bf489.log`,
UDP, 10 minutes, seed 1, 1%; steal 0.52%, probe max 36.6 ms): clients 4, 6, 7, 10, 11, 12, 13, 14
and 15 snapped to 2 or 4 states older than their history, first at predicted ticks 11465 to
11467, after a stall in which clients 1 and 6 sent frames 36 to 43 ms late (ticks 11451 to
11455) and 84 synthesised ticks were flood-capped. It first came with the physics floor and has
recurred without it. It recurred again at 0% loss in VER-18's run on the gate host
(`ci-logs/ver18/udp-seed1-loss0.log`, UDP, 10 minutes, seed 1, 0%, release build of e6fc627e):
clients 4 and 11 snapped to 2 states each older than their history at predicted ticks 34571
and 34572, after every client's inputs for server ticks 34555 to 34560 reached the server 60 to
143 ms late at once (`margin_drift`), a stall of the whole host of about 140 ms; the driver's
probe saw a worst overshoot of only 16 ms. So loss is not needed for it.

**Steps.**
1. **The cause, from a run's own records.** Rerun the 10-minute UDP soak at seed 1 and 1% loss
   with the soak's per-client prediction records on, until a run shows the snap, and read for
   each snapping client, tick by tick around the first snap: the newest predicted tick, the
   compared server tick, `history_from`, the ring's oldest tick, the client's lead (input delay
   plus the clock-sync offset) and when each state's datagram arrived and was read. Two causes
   are named: (a) downstream delay, a batch of states read late after a host stall, all older
   than the ring when they are compared; (b) a lead jump, the clock sync moving a client's lead
   forward by more than the ring's slack at once, after a stall in which frames went out late,
   so states already in flight land older than the newest history. The records say which, or
   name a third.
2. **The fix, at the cause.** Keep NETC-28's A′ rule and its pins (`history_from`, the skip
   region, `before_history`, the warm-up and the row's rules) unless a reviewer agrees to a
   change. Candidates by cause: for (a), read and compare states in arrival order before the
   tick that predicts past them, or size the ring from the measured stall budget; for (b),
   start a new history at a lead jump as at a resync, so the states in flight are skipped as
   `before_history` and not snapped, or limit how far one clock-sync step moves the lead. The
   choice and its numbers go to review before the code.
3. **The row.** The soak's `prediction` row is green in a session's first three valid 10-minute
   UDP runs at 1% (valid as the host rule of MCP-23 C8 reads it); each run's log and JSON are
   recorded under `ci-logs/`.

**Tests.** In `euc_netcode`'s `tests/prediction.rs`, a deterministic reproduction of the
cause, failing before the fix: for (a), several clients each read a batch of states delayed past
their ring in one frame; for (b), a lead that jumps by more than the ring's slack mid-session
with states in flight. Each then compares in history again within two lags and never snaps
after the warm-up. NETC-28's tests stay as they are. In `euc_verify_bots`, a fixture run with
the injected stall the records showed fails the row before the fix and passes after.

**Recurrence (NETC-51's UDP run, 2026-11-25).** `ci-logs/p4m/netc51-soak-udp-7d6537e0.log` (UDP,
10 minutes, seed 1, 1%; steal 1.3%, probe max 39.1 ms): clients 1 and 8 each snapped to 2 states
older than their history after the warm-up, first at predicted ticks 8154 and 8153. Ruled a real
recurrence, not host noise (`reviews/netc51-pr711-review.md`, re-review).

**Done when.** The cause is shown from a run's own records; the `prediction` row is green in a
session's first three valid 10-minute UDP runs at 1%; `cargo run -p xtask -- ci`.

**Review.** Networking code gets a person's review.

**Cause (step 1, 2026-12-03).** Cause (a), downstream delay, in a stall of the whole host,
including the client-side gaps. Run 4 (`ci-logs/netc45/udp-seed1-loss0-instrumented.log`, UDP, 10
minutes, seed 1, 0%, with temporary per-client prediction records since removed): the server's
states stopped for about 200 ms on every client (the last before the gap 6773 or 6774, then 12 to
13 frames with none), and the first state back was 16 to 20 ticks behind each client's newest
predicted tick, 1 to 5 past the ring's oldest, so it was `too_old` and the client snapped; six
clients at 6774 to 6779, and client 13 at 27556. Some clients' own frames stalled too: two had a
70 to 75 ms gap and then stepped 4 ticks at once, and client 13's frames stopped for 165 ms and
then stepped 8 ticks (27560 to 27568). Cause (b), a lead jump, is not it: clock sync moved the
lead about 1 ms a frame, with no resync or hold. The probe's worst overshoot was 54.9 ms and steal
1.04%, inside the VER-18 rule.

**Built (review).** The fix is the delegated ruling's option 3
(`reviews/netc45-fix-ruling.md`): a bounded skip of states older than the ring, armed only after
a compare inside the history. `PredictionClient` keeps `armed`, set by any compare inside the
history (matched or corrected) and cleared at every snap (`too_old` or `ahead`) and resync
(connect included), and an open skip window (`skip_window()`: its first skip's newest tick and
its deadline `newest + ring_ticks`). A state older than the ring that is not forced
(`force_too_old`) is skipped and counted in `too_old_skipped` when the client is armed and no
window is open or its deadline has not come; otherwise it snaps as before. The bound is also per
entity (`reviews/netc45-pr921-review.md`, C1): an entity whose states were skipped and that has
not itself been compared inside the history by `ring_ticks` after its own first skip snaps at its
next too-old state, even when another entity's compares closed the client's window, so a vehicle
whose states stay too old cannot skip for ever beside a pawn that compares. A skip comes before
the compare count, the `ServerStateTick` label and a predicted despawn's overrule, writes nothing,
is not kept (`carried`), drops no ring slot and leaves `history_from` alone; the first state
inside the ring supersedes it on the snapshot stream. A compare inside the history closes the
window as recovered (one `debug` line with its length in ticks); a window that finds none ends at
the next too-old state at or past its deadline, which snaps (the existing `warn`). A missing slot
inside the ring's window, a forced too-old and `ahead` still snap at once. No setting changes:
the deadline is the ring. `ReconcileReport` and `PredictionStats` gain `too_old_skipped`;
`PredictionStats` also counts `skip_windows`, `skip_windows_recovered` and
`longest_skip_window_ticks`, and `netcode_prediction` shows them. The soak's `prediction` row
(UDP and loopback) reports the skips (in all, after the warm-up, in an excused window), the
windows, the longest and each recovered window's recovery tick (the first 64), and judges a skip
at or past its window's deadline (`late_skips_past_deadline`), which the rule cannot take; a snap
after the warm-up still fails, which covers a window that expired. An excused window's
`recovered_tick` now also starts from a skip. Tests in `tests/prediction.rs`, each failing with
the skip disabled: a 200 ms server stall (both clients, first state back 20 ticks behind), a
whole-host stall with a client stepping 8 ticks at once, 500 ms and 1 s stalls, a window that
finds no state inside the ring and snaps once (then no skip until a compare re-arms), a skip's
lack of side effects with a change after it arriving on the first state inside the ring, a missing
slot and a forced too-old in an open window snapping at once, a spike held past the deadline,
and a pawn and a vehicle whose states alone stay older than the ring (`lag_states`, a `test-net`
seam), where the vehicle snaps within `ring_ticks` of its first skip while the pawn compares, a
test that fails with the per-entity bound disabled.
The scene runs the server's stall with catch-up and the client's frame stall. NETC-28's two spike
tests now assert no snap and `too_old_skipped > 0`, renamed; `euc_verify_bots`' spike scenario,
renamed, asserts no too-old snap and a skip (its client still snaps the states ahead of its newest
tick after clock sync's resync, 54 of the 56 excused snaps before, which the skip does not cover);
the two 4-tick-ring tests are unchanged. One pin outside that list moved, by the ruling's
Addendum 1 (A1): `tests/plugins.rs`' `a_nudged_client_predicts_what_the_server_simulates`, whose
forced nudge walks the lead past the ring, now counts the states taken (compared or skipped) and
asserts at least 50 compares inside the history and no window longer than the ring. A server that
drops ticks past its catch-up shifts the steady lag past a window: NETC-54.

**Gate runs (2026-12-03, release build of ee87558db, `ci-logs/netc45/`).** Rerun after the
per-entity bound, replacing the runs at 2b13e294. The session's first three valid 10-minute UDP
runs at 1% (seeds 1, 2 and 3) and one at seed 1 and 0% all have the `prediction` row green: no
snap after the warm-up in any. Each was valid by the VER-18 host rule (probe p99 1.51 to 2.15 ms,
max 30 to 83 ms, steal 1.00 to 1.39%, session share 0.36 to 0.39). Seeds 1 and 3 at 1% and seed 1
at 0% passed. Seed 2 failed only `unfired_shots` (8 shots, NETC-43's known red), after a stall
that hit the flood cap 13 times; in it three clients each skipped 2 states older than the ring in
one window, all three recovered, the longest 1 tick, with no snap. That is the skip on the gate
host; the loopback fixture of run 4's stall covers it too. `tests/alloc.rs` runs the stall scene and shows a
reconcile that only skips allocates no more than one that compares and corrects nothing.
`euc_verify_bots`' `a_whole_host_stall_skips_the_old_states_and_the_prediction_row_passes` runs
run 4's stall (the server silent 13 frames to 16 clients, then catching up 8 ticks a frame, and
client 0's frames paused 165 ms, then one long frame) in the loopback soak: the row fails with the skip disabled and passes with
it. With the skip the stall still fails two other rows of that run, neither NETC-45's, and the
test pinned exactly that set: `unfired_shots` (2, down from 10 with the skip disabled), which is
NETC-43's; and `hit_confirms`, one confirm over its hard limit during the unexcused stall, recorded
in the verification build spec's code-stands notes and not fixed here. The ring now bounds only
the steady lag (NETC-29), not the stall budget. Since TRAN-53 the test pins `unfired_shots` alone
(`reviews/crowd-ruling.md`, F).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-03):
`reviews/done-sweep/netc45-ruling.md`. The gate host is the cloud-container class Ollie
named (VER-18), and these runs on a 2.10 GHz container of it are valid by the host rule (Q1).
The Review line is met by `reviews/netc45-fix-ruling.md` and `reviews/netc45-pr921-review.md`.
ci at e36ab10fa (`ci-logs/ci-netc45-e36ab10fa.log`), engine identical to main 6cb8cd0b.

### NETC-48 A predicted spawn's key window covers a resend

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | NETC-07 | done |

**Goal.** A predicted spawn never expires because its server entity needed one reliable resend:
the player sees it pop. Filed by the P4m batch 3a review. NETC-07 keeps a predicted spawn until
the client has heard the server a key window past its tick, and the window is the history ring
(16 ticks at 60 Hz). On a 20% loss link one resend puts the server's entity 11 to 16 ticks after
its key, so `a_predicted_grenade_keeps_one_body_on_a_lossy_link` expires one grenade on each
client; the test now asserts `expired` equals the copies whose server entity was not on the
client a window past their key (`late_spawns`).

**Scope.** Size the wait from the connection's RTO, at least one resend past the round trip, not
the fixed ring; keep the bound on a spawn that never comes.

**Tests.** `a_predicted_grenade_keeps_one_body_on_a_lossy_link` with `expired == [0, 0]`.

**Done when.** `expired == [0, 0]` on that test; `cargo run -p xtask -- ci`.

**Review.** Networking code gets a person's review.

**Built.** `PredictionClient::note_link` sizes the wait from the server connection's
`TransportStats::rto_ms` (new): `rto + srtt` in ticks, never below the history ring, capped at
`SPAWN_WAIT_MAX_MS` (2 s); `spawn_wait_ticks` reads it. **Deviation (the test).** Measured at
main, the lossy test's two expired copies are not one-resend cases: on its 60 ms round trip (RTO
140 to 220 ms) one resend lands 9 to 14 ticks late, inside the ring's 16 already, and the two
that expire landed 31 and 49 ticks late (several resends, or behind a lost older message on the
ordered `events` channel; the second after its grenade's 30-tick life). No bounded wait sized
to one resend reaches `[0, 0]` there, so that test keeps its exact accounting against the new
wait (`expired == late_spawns`), and the new
`a_predicted_spawn_outwaits_one_resend_on_a_long_route` (100 ms each way, 10% loss) asserts
`expired == [0, 0]` where the ring's window would expire 2 (`ring_late`); with the wait held to
the ring it fails `[0, 2]`. The lossy test still expires `[1, 1]`. The PR #691 review accepted
the deviation on two conditions (`reviews/p4m-b8a-pr691-review.md`, ruling (b)), both met:
`reconcile.rs`'s `the_spawn_wait_is_at_least_the_ring_and_at_most_the_cap` pins both bounds
(the ring with no sample and with a small round trip, `rto + srtt` in ticks rounded up between,
and the larger of the ring and the cap far over it, at 30, 60 and 128 Hz), and the prediction
spec records `[1, 1]` and why.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m3-ruling.md` row NETC-48; record `reviews/done-sweep/NETC-48.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### NETC-41 Server teleports a client accepts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | — | done |

**Goal.** A server that moves a predicted pawn outside its movement step (a respawn, a
teleport, a scripted placement) tells its client, so the client takes the new pose as a
discontinuity and not as a misprediction. Today netcode cannot tell the two apart: the client
reconciles to the new pose as a correction, and a move past `netcode.snap_distance_m` is
judged a snap by VER-05's soak, so a respawn in the gate soak would fail it. Filed by PHYS-25
PR B's measurement review (R110 of `reviews/phys25-prb-measurement-plan-review.md`), after
the soak's script found it. Options to rule on: a teleport stamp in the predicted pawn's
replicated state that reconcile reads (a sequence number, so a lost packet cannot hide it), or
a reliable event; and whether the drawn pose snaps or fades. A soak excuse keyed to such a
stamp is the fallback, not the plan: R108 ruled out excusing corrections by time window.

**Done when.** A plan ruling first (a replicated-state change). Then a scenario where the server
respawns and teleports a predicted pawn under 1% loss, with no correction or snap counted for
it and the next misprediction still counted, and `cargo run -p xtask -- ci`.

**Review.** A replication and prediction change: networking code gets a person's review.

**Built.** On the plan ruled in `reviews/netc41-netc26-plan.md` (approved by Ollie on 2026-12-10, options O1 and O2 as recommended).
- `euc_netcode::NetTeleport { seq: u8, tick: u16 }`, a replicated snapshot-stream component (condition `All`), registered by `GameplayNetPlugin::register_replication` beside `SpawnKey`, so the replication schema hash moves once. `bumped(tick)` and `tick_at_or_before(state_tick)` (the low 16 bits widened back).
- Server (`euc_gameplay_net`'s `record_motion`): every networked pawn gets the stamp at its first record, so a client's first state holds the baseline. A respawn (feet changed across `gameplay.respawn`) and the new `mark_teleport(world, pawn)` (marker `MotionTeleport`) bump it and also stamp `ServerMotion::discontinuity_tick`, as before. The other discontinuity causes (carried, a mover's push, an impulse, `External`) bump nothing (O1).
- Client (`PredictionClient::reconcile`): a compared state whose `seq` differs from the one last reconciled for the entity is a teleport (`ReconcileReport::teleports`, `PredictionStats::teleports`). Inside the history it is written and re-simulated as a correction, but a rollback for teleports alone counts no rollback; outside it (ahead or too old) it is written in place without counting `ahead`, `too_old` or a snap. Its drawn pose cuts (O2): the `NetVisualOffset` and `VisualOffset` are zeroed and `PreviousTransform::snap` runs; it adds nothing to `max_position_error_m` or `max_drawn_snap_m`. The soaks' correction count (`rollbacks + too_old + ahead`) therefore leaves teleports out; the soaks do not teleport anything today, so no row counts them yet.
- Test: `euc_gameplay_net`'s `tests/pawn.rs` `server_teleports_are_accepted_not_corrected`: at 50 ms and 1% loss the server respawns the predicted pawn about 20 m away and then warps it 30 m with `mark_teleport`; the client counts 2 teleports and no rollback or snap, draws the pawn at the server's place with no offset left, and an unmarked 0.5 m push afterwards still counts a rollback. With the stamp ignored it fails (2 rollbacks, 0 teleports).

**Fix for the done sweep.** The sweep held this WP (`reviews/done-sweep/sweep-all-c-ruling.md`, Q1): #1004 did not meet Ruling 1's must-pass conditions A1 to A6 and A12 of `reviews/pr973-netc41-repl25-plan-ruling.md`. Built as written, with no amendment:
- A1: `mark_teleport(world, entity)` and `mark_teleport_at(world, entity, tick)` live in `euc_netcode` (`teleport.rs`). Server-only: with an `InterpolationClock` and no `ServerInputs` in the world it does nothing and asserts in a debug build. It bumps an entity at most once a tick (a server resource lists the tick's bumps, so no component moves an archetype), and on an entity with a `ServerMotion` (a pawn) it inserts `MotionDiscontinuity`, which moved from `euc_gameplay_net` to netcode's `record` module (gameplay re-exports it). Any networked entity can carry the stamp. `euc_gameplay_net`'s `mark_teleport` and `MotionTeleport` are gone; `mark_discontinuity` keeps its anti-cheat meaning and call sites. `record_motion` bumps a respawn where it detects it, through `mark_teleport_at`. The module spec says which to call for a warp and which for a launch pad.
- A2: `NetTeleport` is not a `PredictedComponent`. Two `compile_fail` doctests on it show the refusal: `Prediction::register::<NetTeleport>()` (E0277), and a game's `impl PredictedComponent for NetTeleport` (E0117, the orphan rule). It is never in the rollback set; nothing reads it on the server's verdict path.
- A3: reconcile and the interpolation buffer compare the whole stamp. The alias bound and its fail-safe are in `teleport.rs` and the module spec.
- A4: netcode's prediction sink takes `NetTeleport` too. For an entity the reconciler holds it keeps the newest stamp with its state's tick beside the predicted values, and writes the world value as replication would. `note_teleport` judges the kept stamp of the state it compares (same tick), never `world.get::<NetTeleport>`, and is called only for a state that is applied, so `before_history` and `too_old_skipped` states never move the accepted stamp. The kept stamps go with the values: consumed by the reconcile, kept with a carried state, cleared on a resync. Tests in `euc_netcode`'s `tests/prediction.rs` (the scene now registers the stamp and spawns its entities with one): `two_states_between_reconciles_with_the_teleport_in_the_older_one` and `a_skipped_too_old_teleport_is_taken_from_the_first_state_inside_the_ring`. Mutations: the sink keeping the oldest stamp fails both; skipped states moving the accepted stamp fails the second. For the #1038 review's C1, `the_stamp_judged_is_the_states_not_the_worlds` writes a stamp no state carried into the client world after each receive, before the reconcile, then teleports the pawn: no teleport while the states carry the old stamp, one teleport and no correction over 5 m for the bump. It fails with `note_teleport` reading `world.get::<NetTeleport>`. A unit test in `reconcile.rs`, `a_kept_stamp_of_another_tick_judges_nothing`, fails with the stamp judged regardless of its tick (the scene test cannot: see below).
  - The old world read and the new code agree on every path at this head, so #1004's read was a latent hole, not a live lossy-link bug. The reconciler compares an entity's newest pending values (`pending_tick` is the newest over its components, each kept newest by tick), replication hands every applied state's every value to the sink, changed or not, and every predicted component is on the snapshot stream (NETC-31): the values compared and the world's stamp always came from the same newest applied state, through loss, nacks, full-state resends, carried values and the too-old skip. A4 keeps it right if a later change breaks that (a value sent only on a change, a per-component staleness drop, one entity's state split by priority).
- A5: `make_networked` inserts the stamp, so it is in every pawn's `Spawn`. A resync clears the accepted stamps. Test: `tests/pawn.rs` `first_stamps_are_baselines_at_a_late_join_and_a_re_entry`: client 1 joins after both pawns respawned three times and counts 0 teleports and 0 cuts, then 1 of each for the next; pawn 0 leaves its relevancy, respawns three times out of it and re-enters with 0 cuts, then the next teleport cuts once. Mutation: a first stamp read as a teleport fails it.
- A6: `ticks_resimulated` still counts a teleport's re-simulation (asserted in `server_teleports_are_accepted_not_corrected`). A teleport that lands too old or ahead is counted in `ReconcileReport::teleport_snaps` and `PredictionStats::teleport_snaps` as well as `teleports`. Test: `tests/prediction.rs` `a_teleport_that_lands_too_old_is_counted_apart`.
- A1's tick rule: `tests/pawn.rs` `mark_teleport_bumps_once_a_tick_and_marks_the_discontinuity`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-a-ruling.md` row 7: MARK; built in #1004 (`cebbae27f`) and #1038 (`4086a286e`), on Ruling 1 of `reviews/pr973-netc41-repl25-plan-ruling.md`, reviewed in `reviews/netc41-pr1038-review.md` (the person networking review, netcode rule 3 and A10; its conditions met); the hold of `reviews/done-sweep/sweep-all-c-ruling.md` Q1 cleared; its gate `ci-logs/netc41-26-fix-392b5e4d3-targeted.log`; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). It has no dependency.

### NETC-42 Predicting against remote pawns

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | — | done |

**Goal.** A client's prediction stops treating another player's newest received pose as where
that player is now. Each client predicts its own pawn against the other pawns' kinematic
proxies at their newest server pose (NETC-03, NETC-05), which is about half a round trip plus
the snapshot interval behind the server's present. When two pawns meet, the client's pawn
stops at, or slides along, a pose the other pawn has already left, and the server, which has
both in the present, moves it differently: the correction that follows can be large. In
VER-05's gate soak (100 ms round trip, 1% loss) every client's largest correction has this
signature on today's controller: no push and no synthesised input frame near it, and the client
drawing its pawn at the skin (0.003 to 0.02 m) from a pawn the server had up to 0.54 m away;
the largest is 0.888 m with the soak's old script and 1.522 m with its head-on pairs (PHYS-25
PR B's measurement review, R111; `ci-logs/phys25-prb/script-old-mover-off-a68a28ac.log` and
`script-new-mover-off-2bdb3700.log`, the push trace's correction lines). The real-socket
soak's largest corrections, 1.29 to 1.48 m with the old script and 1.27 and 1.71 m in two runs
with the head-on pairs (`script-udp-new-c8526fc1.log`, `script-udp-new-2bdb3700.log`), are
within 0.75 m of `netcode.snap_distance_m`. Options to measure: extrapolating the proxies to the predicted tick,
softening pawn-pawn contact on the client, or leaving remote pawns out of the owned pawn's
prediction; each against prediction parity and anti-cheat's attribution (the per-pair pawn
policy WP filed with PHYS-25 PR B).
Whether PHYS-25 PR B's mover changes the figures is reported with PR B.

**Done when.** A plan ruling first. Then the gate soak and the real-socket soak with the largest
correction from this cause measured before and after, anti-cheat's movement findings unchanged,
and `cargo run -p xtask -- ci`.

**Review.** A prediction change: networking code gets a person's review.

**Ruling (2026-12-15, `reviews/p4-architect-questions-2026-12-15-ruling.md`).** Ship (a):
extrapolate remote proxies to the predicted tick, as the collision proxy in the predicted step
and in re-simulation only, never for the drawn pose or for hit-reg. Pose each tick through
`extrapolate`, capped at 200 ms (a named constant), and sweep it against statics. Measure (c),
out of prediction, alongside as a test-faults comparator. No client-only soft contact (PHYS-37,
with parity). Add a NETC-42 trace class, and run the soaks on main, (a) and (c). Bars for (a):
the largest NETC-42 correction is at most 0.75 m in every run; corrections of 0.25 m or more are
halved; total corrections rise by at most 10%; no correction is over 2.0 m; anti-cheat movement
findings are unchanged; a parity test passes under 1 cm. If (a) fails and (c) passes, come back.

**Built.** `euc_netcode::lead` (`src/lead.rs`):
- `PROXY_LEAD_CAP_S` (0.2 s). For the predicted physics step of every predicted and
  re-simulated tick, each remote entity with a pose, a collider and a kinematic body is posed
  at that tick: its interpolation buffer sampled there (between states in a re-simulated tick,
  run on past the newest through `extrapolate` by at most the cap), swept against statics from
  its newest server pose (NETC-46's sweep, now shared as `sweep_pose`), and put back afterwards
  with the kinematic target sync in gave it. `Prediction::lead_proxies_for(name)` leads them
  for a named prediction system too; `euc_gameplay_net` names its pawn step, never the weapon
  step. Nothing drawn moves: `VisualOffset` and interpolation read the buffers as before.
- A led proxy stops where it meets the client's own character, short by its skin
  (`Prediction::lead_stops_at`, which `euc_gameplay_net` gives each predicted pawn's capsule and
  skin; physics' new `SweepShape::cast_against`). Without it the run-on walks into the client's
  pawn and pushes it back by most of 200 ms of motion (the head-on test below: 0.80 m). This is
  beyond the ruling's statics-only sweep, so the comparator below keeps the ruling's form.
- `ProxyLeadMode` (`Led`, the default; `LedStaticsOnly`, `Newest` and `Out` only through
  `faults::set_proxy_lead`, `test-net`), `ProxyLeadStats` and `last_leads()` on
  `PredictionClient`. Physics gains `PhysicsWorld::kinematic_target`.
- The soak's NETC-42 trace class (`euc_verify_bots::netc42`, on every report as `netc42`): a
  correction with no synthesised input frame and no server push for that client in the 30
  frames before it, and a frame in them where the client had its pawn within 5 cm of another
  pawn's collision proxy (its led pose when led) while the server had them at least 10 cm
  further apart. `tests/netc42_soaks.rs` (ignored) runs the gate soak in any mode.

Tests: `euc_gameplay_net/tests/led_proxies.rs`. Two pawns passing at a 100 ms round trip: the
led pose of the other is within 0.5 mm of the server's at the predicted tick over 102 steady
ticks (the parity bar, under 1 cm). Head-on: largest correction 0.066 m led, 0.133 m at the
newest pose, 0.803 m led against statics only, 0.162 m out of prediction.

Soaks (deterministic gate soak, 16 clients, 600 s, seed 1, 100 ms round trip, 1% loss, release;
`ci-logs/netc42/`):

| | main (newest pose) | (a) led | (c) out of prediction | led, statics only |
|---|---|---|---|---|
| corrections | 56,725 | 37,036 (−35%) | 60,039 (+6%) | 38,316 (−32%) |
| of 0.25 m or more | 2,155 | 3,160 (+47%) | 1,250 (−42%) | 2,568 (+19%) |
| largest | 1.496 m | 1.538 m | 1.349 m | 1.287 m |
| NETC-42 class | 17,970 | 4,425 | 19,938 | 3,963 |
| class, 0.25 m or more | 1,143 | 694 (−39%) | 778 (−32%) | 609 (−47%) |
| class, largest | 1.496 m | 1.375 m | 1.349 m | 1.287 m |
| over 2 m | 0 | 0 | 0 | 0 |
| movement findings (Review+) | 0 | 0 | 0 | 0 |
| p50 / p99 correction | 0.047 / 0.485 m | 0.037 / 0.496 m | 0.061 / 0.444 m | 0.033 / 0.506 m |

Against the bars, (a) passes parity (0.5 mm), total corrections (−35%), none over 2 m and
movement findings (0, unchanged); it misses the largest class correction (1.375 m against
0.75 m) and the halving of class corrections of 0.25 m or more (−39%). Its corrections of
0.25 m or more outside the class rise (1,012 to 2,466). The ruling's own form, swept against
statics only, does a little better on the soak than the stop at the client's pawn (class
corrections of 0.25 m or more −47%, largest 1.287 m) though it is far worse head-on (0.80 m);
it misses the same two bars. (c) misses them too (1.349 m, −32%). None passes, so this comes
back for a ruling. The real-socket soak was not run: (c)
and the statics-only form exist only under `test-net`, which no session host may link.

**Ruling (Ollie, 2026-12-16; recorded in reviews/netc42-bars-ruling-2026-12-18.md).** Ship (a) as built, with the stop at the client's own characters, on the figures above. The class-largest and halving bars are not met and move to NETC-58, with the real-socket soak.

**For a person.** A prediction change: networking code gets a person's review. The Decision Maker approved the code pins' pending_max raise (195 to 197) in the same ruling. Corrections of 0.25 m or more outside the class rise on seed 1 (1,012 to 2,466); NETC-58 looks into this first.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-19): `reviews/done-sweep/sweep9-ruling.md` row 2: built in #1098. Ships (a) on Ollie's ruling of 2026-12-16; parity 0.5 mm; movement findings unchanged at 0. The two missed bars and the real-socket soak are NETC-58. Base: main `40dede62e`'s full `xtask ci` (`ci-logs/dm/main-40dede62-full-ci.log`: all 71 steps at that commit and tree, resumed after container restarts and once after a full disk, on the 1.3.275 validation layer, 0 SIGSEGV, 0 VUID, Miri and cargo-deny run; one timing flake in `euc_verify` passed on the test step's rerun and is VER-69; `ci ok`, exit 0). Every dependency is `done`.

### NETC-62 Leading a hundred proxies builds no tree of bodies

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | NETC-42, PHYS-88 | review |


**Goal.** A client's predicted tick costs about the same with a hundred players near it as with ten.

**Found** by the crowd scene (VER-81). `ProxyLead` moves each remote player's proxy and sweeps it against the level.
`PhysicsWorld::query` was asked after each move, and each time built the tree of every body: 127 trees a tick with 64
players, and the same again for every tick simulated again.

**Change.** The lead and the draw-time sweep of an extrapolated pawn ask `query_statics` (PHYS-88), once before the
loop. They only ever wanted the level, so no result changes.

**Tests.** The crowd test (VER-81) holds a client to two trees a simulated tick; the lead's own tests
(`led_proxies.rs`, `netc42_soaks.rs`) are unchanged. Measured in release on a four-core cloud machine with 64 players
in one place, 100 ms round trip, 1% loss, over the same ticks:

| A client's frame | Before | After |
|---|---|---|
| Median | 3.30 ms | 1.53 ms |
| p99 | 24.4 ms | 4.7 ms |
| Longest | 36.5 ms | 6.5 ms |
| Trees of bodies a tick | 127 | 1.24 |

Ticks predicted and simulated again, bytes, shots and hits were the same to the last one.

**Settings.** None.

**Done when.** The crowd test passes and the two sides' counts are unchanged.

**Built.** As above.

**Review.** `reviews/crowd-ruling.md`.

### NETC-63 A client's own pawn in a crush

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | NETC-42, VER-81 | todo |

**Scope.** Filed with GAME-86. In the crowd scene at 64 players, 100 ms round trip, players who press against each other
keep being put right: during a swing the attacker's pawn on its own client is 21 cm from the server's at the
median and 50 cm at the 90th percentile, and a client simulates three to four ticks again for each new one. Swings whose
shown hits the server did not give all had such an error (median 34 cm); with no error none did. The likely cause is
that each side moves the others' proxies by what was last heard, while on the server they are pushed in turn.

To find out: what part comes from a led proxy that the server's pawn was pushed off, and whether proxies should give way
on a client as pawns do on the server (`contact_group`, PHYS-37). Whether a shot or a swing may start from the eye its
client claims, within a tolerance, is a question of trust for the review. Measure with `crowd_by_hand`; the target is
nineteen in twenty shown hits given.

### NETC-64 A server at 30 ticks a second

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | NETC-59, TRAN-54 | review |

**Goal.** A mode with a large crowd can run its server at 30 Hz, and everything that works at 60 works there.

**Asked for** by a game with a hundred players: clock sync and the input buffer refused every rate but 60 "until the tick-rate
handshake exists". The handshake was there already: the server's `Hello` carries its rate, and since NETC-59 both ends
compare `physics.tick_hz` and refuse each other by name, while the plugins hold the kernel's, physics' and netcode's rates
together. What was left was to check everything that is counted in ticks.

**Change.**

- `TICK_RATES` (30, 60) and `check_tick_rate`; `NetcodeConfig::at_tick_hz` and `with_tick_hz` set all five rates. 128 Hz stays refused.
- Worked out from the rate: the input buffer's late bump (halves every 10 s) and fall (1/8 tick a second), the wait of a
  recovered tap (267 ms), the resync count's tick length, and the clamp rate's second. The same at 60 as before.
- Right in ticks as they are: clock sync's gain (the loop's delay is fewer ticks, so it rings less), its dead band, and the
  buffer's target, which is in ticks because jitter is measured so.
- **The windows.** A state or a view is older than the round trip by about six ticks: the buffer's target, the interpolation
  interval and the rounding at each end. At 60 Hz that is 100 ms, at 30 it is 200. With the windows' plain milliseconds every state was
  older than the client's history at a round trip of 150 ms, so it snapped on each, and every shot was too old to judge.
  `window_ticks` adds `6 - 6 * hz / 60` ticks below 60 Hz: 10 ticks of history for 250 ms and 13 of rewind for 350.
  A target can so be hit up to 433 ms back instead of 350. The measured ceiling of each connection still bounds its own view
  time, so an honest player gets what their link needs; a client that delays its acks raises its own ceiling, and for that one
  the window is the last bound. The settings' help and the spec say how much longer it is.
- **The fire bucket.** A held trigger carries a tick into its next shot, which at 30 Hz is two shots of a 3,600 rpm weapon, and the
  bucket had room for one: 45 honest findings in two minutes with eight players. It has room for a tick's shots now. At
  60 Hz nothing changes for weapons up to 3,600 rpm.
- **A swing's window** (`euc_gameplay_weapons`) that falls between two ticks gets the first tick after it opens, also where an
  animation opens and closes it in one tick. Before, it never hit: any window under 33 ms could do that at 30 Hz, and under 17 at 60.
  A window whose two times are equal is allowed; it never hit, and now hits for one tick.
- **Anti-cheat's own rate.** `AntiCheatServerConfig::tick_rate` is the host's number. Left at 60 on a 30 Hz server it measures
  honest players at twice their speed, so `AntiCheatServerPlugin::install` refuses one that is not the kernel's.
- **Lost input.** A synthesised frame's axes fall by 0.75 for each 60th of a second, so a player coasts as far at 30 Hz as at 60.
- `ReplicationClient::server_tick_rate` is kept after a refusal, so that a game can come back at the server's rate.

**Not built.** A change of rate in a running match (the spec's P7 switch), 128 Hz, and a client that rebuilds its world by itself: a
game's world is the game's to make.

**Tests.** `euc_gameplay_net/tests/tick_rate.rs`: the course on a clean link with no correction; 150 ms and 2% loss with no
snap and no jump; a client at 60 on a server at 30 and the other way round, refused and told; the hit-registration scenario on
`good_wifi` and `cross_continent` with at least 99% agreement and at most one claim in twenty too old.
`tests/anticheat.rs`: eight bots for two minutes at 30 Hz with no finding. `euc_verify_bots/tests/crowd.rs`: the
12-player crowd at 30 Hz, held to what it is held to at 60. Unit tests for the bucket, the windows and the swing. The
`netcode_hitreg_scenario` tool takes `tick_hz: 30`.

**Settings.** `netcode.tick_hz` offers 30.

**Done when.** The tests pass and the guide says how to choose a rate.

**Built.** As above; guide page [The server's tick rate](../../../guide/tick-rate.md). `crowd_by_hand` with 100 players in one
place, 100 ms round trip, 1% loss, two workers, release, one four-core cloud machine, 180 ticks each:

| | 60 Hz | 30 Hz |
|---|---|---|
| Server's frame, median and p99 | 6.40 and 8.50 ms | 7.03 and 9.11 ms |
| Server's work in a second | 384 ms | 211 ms |
| A client's frame, median and p99 | 1.61 and 5.82 ms | 2.05 and 5.06 ms |
| Down and up, each player | 68.0 and 4.4 KB/s | 67.9 and 2.2 KB/s |
| Updates put off, each player and tick | 120 | 8.6 |
| Shown swing hits given | 498 of 582 | 486 of 576 |

Over the last four seconds of fourteen with two pawns, a client led the server by 69 ms at 60 Hz and 102 at 30 at 25 ms each way, and by 89 and
120 at 40 ms with 1% loss; it drew the other pawn 57 and 83 ms, and 70 and 117 ms, behind the server.

**Known limit.** In the soak on `cross_continent` (150 ms, burst loss) 164 of 7,000 claims (2.3%) were too old at 30 Hz and none at 60.
A client that only stands there on that link has all its too-old views in its first ten seconds, while the input buffer's target is
still near three ticks. Bots count a move as blocked after 45 ticks, which is 1.5 s at 30 Hz and 0.75 at 60. Cars have not been driven at 30.

**Review.** `reviews/tick-rate-ruling.md`, accepted with changes, all made.

### NETC-61 Prediction at a round trip of 200 ms

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NETC-28, NETC-45 | todo |

**Scope.** Found while testing GAME-73, on a plain pawn with no vehicle (`Scene::new`, no loss, 60 Hz). At 100 ms each way the lead settles at 166 ms and every state that arrives is `too_old` (429 of 429 ticks), so the client snaps to each and never reconciles; at 50 ms each way none is. The client's clock also resyncs once more after the harness's 180 settling ticks, and the inputs of the ticks it jumps over are lost: at 100 ms and three frames a tick, about the first second of them. It still works at 85 ms each way. The lead and the 100 ms back together pass `netcode.max_rewind_ms`, 250, which is also that setting's maximum; changing it needs a person's review.
Find whether the history should be longer than the lead plus the way back, or whether this is past what is supported; then say so in the spec, and have the harness wait for the last resync.
