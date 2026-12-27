# Input build spec (`euc_input`)

| | |
|---|---|
| Module spec | [gameplay/input.md](../../modules/gameplay/input.md) |
| Crates | `euc_input` (L2) |
| Level now | v1 with the P3 `InputFrame` codec and recorder |
| Next level | frames each tick and late latch (M1), aim, gyro and glyphs for the 3D slice (P3a), the netcode handshake (P3b), vehicle controls (P4), accessibility (P5), v2 (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 6,571 lines, 39 tests: actions, triggers, modifiers, contexts, dead zones and curves, rebinding,
  haptics, `DeviceManager`, raw recording and replay, `InputFrame` with a delta codec and
  redundancy, `InputSchema` hash, `.mrec` v2 recorder and diff, `InputPlugin`.
- PLAT-01 adds the `devices` feature so servers build `euc_input` without winit or gilrs.
- `InputFrameAssembler` builds one `InputFrame` per player per tick from the action map, with
  edges past three spilling into the next frame; `InputFrameComponent` and gameplay's
  `intent_from_frame` read it without devices (INPUT-01, done).
- `inject.rs`: `InputFrameAssembler::synthesize` makes a `SYNTHESIZED` frame from action values,
  `InjectedFrames` hands queued frames to their ticks as an `InputSource`, and `InputOverlay` is
  the debug overlay's page. The engine MCP server's `input` surface lists actions, contexts and
  the schema, reads action values, injects, records, diffs recordings and shows the overlay page
  (INPUT-03, done).
- `latch.rs`: `LookLatch` and `LatchedView`; `InputRuntime::look` and `late_latch`, run by
  `InputPlugin` in the kernel's new `LateLatch` phase, which marks `LatencyPoint::LateLatch`;
  `input.late_latch` live (INPUT-02, done).
- `mouse.rs`: `MouseSensitivity` from `input.mouse.cm_per_360` and `input.mouse.dpi` (live),
  and `LookLatch::set_sensitivity` (INPUT-04, done).
- `glyphs.rs`: `InputGlyphs` (glyphs by the player's last device family), `GlyphSet` art as data
  with a required licence, and `glyph_label` (INPUT-08, done).
- `haptic_asset.rs`: `HapticAsset` with a track per motor, trigger effects and a two-motor
  fallback; `HapticsPlayer::play_asset` and `HapticCaps` per pad (INPUT-07, done).
- `gyro.rs`: `GyroLook` with stationary calibration, local, player and world space and flick
  stick, off by default, fed by platform's `RawInputKind::PadMotion` (INPUT-06, done).
- `access.rs`: hold assists (toggle or repeated presses per holdable action, a latch between
  consumption and triggers in `ActionMap::evaluate`'s passes) and timing leniency, with
  `ACCESSIBILITY_TOGGLE` on assisted frames and the choices in `BindingProfile` version 2
  (INPUT-11, done).
- `remap.rs`: `ControlRemap` as data (pairs, and a layer under a shift control), stick swap and
  one-handed layouts, applied where `PlayerControls` reads a binding's control; prompts,
  rebinding and the flick stick follow it (INPUT-21, review).
- `device.rs`: a copilot device per player, merged with their own in `PlayerControls`, which
  holds pad controls per device (INPUT-22, review).
- **Missing:** the `input_rebind`, `input_replay`, `input_latency_stats` and `input_aim_assist_trace` tools, saving a recording as an `.mrec` asset, the overlay drawn over a viewport, a kernel phase that writes frames onto entities, look into view angles, aim assist, haptic assets through the asset
  database, late latch for gamepad look and gyro still in the ring, a pad motion backend, per-event
  latency stats.
  Settings: 50 keys, 42 live.

## Work packages

### INPUT-01 Build an `InputFrame` every tick

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** The action map produces one `InputFrame` per fixed tick per player, stored on an
`InputFrameComponent`, with press and release edges past three spilling into the next frame, so
gameplay, recordings and netcode read one source.

**Read first.** `src/frame.rs`, `src/map.rs`, `src/runtime.rs`; module spec "InputFrame" section.

**Tests.** `edges_past_three_spill_to_next_frame`, `frame_matches_actions` (property test over random
event streams), recording of frames equals recording of raw events replayed.

**Done when.** `cargo test -p euc_input -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** Gameplay can read the frame without the device feature.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-a.md` A11; record `reviews/done-sweep/INPUT-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### INPUT-02 Late latch and latency markers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | KERN-06, INPUT-01 | done |

**Goal.** View angles are re-sampled in the kernel's late-latch slot just before render, and input
events carry the latency markers KERN-06 measures.

**Tests.** The late-latch test (angle sampled after the sim tick reaches the view); markers in order.

**Done when.** `cargo test -p euc_input -p euc_kernel`; `cargo run -p xtask -- ci`.

**Review.** Late latch changes only the view, never simulation input.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-b.md` B3; record `reviews/done-sweep/INPUT-02.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### INPUT-03 Agent surface and debug overlay

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | INPUT-01 | done |

**Goal.** `input.*` tools (list actions and bindings, inject actions, start and diff recordings) and a
debug overlay page with live action values.

**Tests.** Contract tests.

**Done when.** `cargo test -p euc_input -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Injected input carries the `SYNTHESIZED` flag.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-b.md` B6, with INPUT-18 filed; record `reviews/done-sweep/INPUT-03.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### INPUT-04 Mouse sensitivity in cm/360

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | done |

**Goal.** Look sensitivity in cm/360 with a DPI setting, raw mouse deltas, and the conversion player
settings already has (`cm_from_degrees_per_count`).

**Tests.** `cm360_turns_exactly_once` (counts per turn).

**Done when.** `cargo test -p euc_input -p euc_settings`; `cargo run -p xtask -- ci`.

**Review.** No acceleration unless the player turns it on.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-a.md` A10; record `reviews/done-sweep/INPUT-04.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### INPUT-05 Aim assist framework

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | INPUT-01 | done |

**Goal.** A controller aim assist pipeline (slowdown, magnetism, target selection through a game
callback) whose output is the frame's `AimAssistDelta`, with audit hooks for the server.

**Tests.** `assist_off_gives_zero_delta`, `assist_bounded_by_limits`, audit record matches delta.

**Done when.** `cargo test -p euc_input -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** Assist never applies to mouse input; bounds match the codec's ±0.05 rad.

**Built.** `euc_input::assist`: the `AimAssist` callback (up to 16 `AimTarget`s, eye-relative,
used in callback order), `AimAssistSettings::from_settings` over the nine `input.aim_assist.*`
rows, and the pure `aim_assist` pipeline (pick and hold a target with the switch margin, slowdown
ramping from the inner to the outer radius, rotation following the target's angular velocity
while the player moves, rotation clamped to `max_deg_per_s`, each axis clamped to ±0.05 rad).
Mouse frames get none; gyro only with `input.aim_assist.gyro`. Tier strengths are Off 0, Low 0.5,
Standard 1, High 1.25, and the tier in force is never above `max_tier`. `AimAssistAudit` records
the tick's inputs, settings, held and chosen target net ids and the delta; `audit_check`
recomputes it from the server's own targets with the server's `max_tier`, within one 10-bit codec
step. These choices came from the decision agent while the owner was away; the tier strengths are
fairness defaults for a person to review. Not yet: calling the pipeline from a kernel phase, the
`input_aim_assist_trace` tool and the benchmark (INPUT-17).

Still open:
- Carried to INPUT-17 (delegated review, Decision Maker, 2026-11-20): the tier strengths (Off 0, Low 0.5, Standard 1, High 1.25) are fairness defaults for a person to review.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-a.md` A10, with INPUT-17 filed and the tier-strength review carried to it; record `reviews/done-sweep/INPUT-05.md`, on `main` 022822a3 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### INPUT-06 Gyro and flick stick

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | PLAT-05 | done |

**Goal.** Gyro aiming with calibration and a flick-stick mode for pads that report motion.

**Tests.** Calibration unit tests; flick-stick turns to the stick angle.

**Done when.** `cargo test -p euc_input -p euc_platform`; `cargo run -p xtask -- ci`.

**Review.** Off by default.

**Built.** `RawInputKind::PadMotion` in platform (no backend reports it yet; gilrs has no motion
sensors) and `gyro.rs`: `GyroCalibration` (bias from a still second, restarted by movement, or by
hand), `space_rates` (local, player with GyroWiki's relax bound, world), `FlickStick` (0.9 to
flick, 0.8 to let go, eased over `input.gyro.flick_time_ms`) and `GyroLook`, which
`InputRuntime::feed` runs for the look player and adds to the view through
`LookLatch::add_turn`. The two flick-stick rows are live; the five motion rows are read and go
live with the first motion backend. Mode automatic waits for handheld detection, so gyro and
flick stick are off by default. Not yet: a motion backend (PLAT-10, with handheld detection,
the ring policy and the five rows going live), late latch of gyro still in the ring, IMU
goldens, sensor-fused gravity, the ratcheting button.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch38-ruling-b.md` R1, #221 approved at its second recheck (`reviews/input06-pr221-review.md`, 31e335c), "Off by default" read on main (handhelds' automatic gyro is PLAT-10's decision 7); record `reviews/done-sweep/INPUT-06.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Every dependency is `done`.

### INPUT-07 Haptic assets and adaptive triggers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** `HapticEffect` as an asset with an envelope per motor and platform fallbacks, and adaptive
trigger effects where platforms expose them.

**Tests.** Asset round trip; fallback from four motors to two.

**Done when.** `cargo test -p euc_input`; `cargo run -p xtask -- ci`.

**Review.** The vibration scale still stops everything at 0.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-a.md` A5; record `reviews/done-sweep/INPUT-07.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### INPUT-08 Input glyphs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | done |

**Goal.** A glyph lookup from action to the current device's button image, updating when the last
device kind changes, for HUD prompts.

**Tests.** `glyph_follows_last_device`.

**Done when.** `cargo test -p euc_input -p euc_ui`; `cargo run -p xtask -- ci`.

**Review.** Glyph art is game or engine content with a licence recorded.

- Person check (delegated, Decision Maker, 2026-11-20): glyph art is game or engine content with a
  licence recorded: met. The engine ships no glyph art, and `GlyphSet` refuses a set without a
  licence (`euc_input/src/glyphs.rs`, `validate`; `glyph_sets_need_a_licence_and_their_own_family`,
  r2 L2995).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-a.md` A6; record `reviews/done-sweep/INPUT-08.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### INPUT-09 Netcode handshake and codec adapters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | INPUT-01 | done |

**Goal.** The `InputSchema` hash goes into the transport handshake's layout hash as a named
schema, and a mismatch refuses the connection with `DisconnectReason::LayoutMismatch` before
anything connects. Rules and tests: reviews/input09-expansion-review.md.

**Read first.** That review; reviews/tran13-expansion-review.md (where `Denied` may be sent);
the input spec, item 9 and the `InputSchema` row; the transport spec's handshake section and
Data formats; `channel.rs` (`ChannelLayoutBuilder::build`); `connection.rs`
(`DisconnectReason`); `endpoint.rs` (`on_response`, `on_connected`, `on_denied`,
`publish_metrics`); `euc_input` `frame.rs` (`InputSchema`).

**Change.**

- `euc_transport`: `channel.rs`, `connection.rs`, `endpoint.rs`, `metrics.rs`,
  `agent_surface.rs`, `tests/transport.rs` and `tests/loopback_demo.rs`.
- `euc_input`: `frame.rs` and `lib.rs`.
- Docs:
  - the transport spec (Implementation status, API sketch, Data formats, agent-surface table);
  - the input spec (Implementation status);
  - the replication spec ("Connect handshake payload" note);
  - the netcode spec (Data formats, dependency row);
  - NETC-02's Read first;
  - `progress.md`.

**API.**

- `ChannelLayoutBuilder::schema(name, hash)`.
- `ChannelLayout::schemas()`.
- `MAX_SCHEMAS` (16).
- `DisconnectReason::LayoutMismatch` (code 7), with the enum `#[non_exhaustive]`.
- `EndpointCounters::layout_mismatch` and the metric `euc.net.transport.layout_mismatch`.
- `euc_input::INPUT_SCHEMA_NAME` (`"euc.input"`).
- `net_channel_layout` gains `schemas`.

Nothing else public changes.

**Steps.**

1. Schemas in the layout, as R2 of the review:
   - sorted by name;
   - names `[a-z][a-z0-9_.]*`, 1 to 64 bytes, unique, at most 16;
   - with no schemas, the v1 hash byte for byte;
   - with schemas, the `euc.transport.layout.v2` encoding.
2. `DisconnectReason::LayoutMismatch` = 7. The server's layout check in `on_response` stays
   where it is (after the cookie and the response open, before the existing-connection check),
   and then:
   - sends `Denied([7])`;
   - counts `handshakes_denied` and `layout_mismatch`;
   - logs both hashes at debug.

   `on_connected` ends a hash mismatch with `LayoutMismatch`; a `wire_id` mismatch stays
   `ProtocolError`. `WIRE_REVISION` stays 1.
3. `euc_input` gains `INPUT_SCHEMA_NAME`, with no transport dependency.
4. The loopback demo builds its own layout with the input schema; `tests/common::layout()` is
   unchanged.
5. Docs as R4 and R7 of the review.

**Tests.** As R6 of the review:

- `no_schemas_keeps_the_v1_hash`;
- `schema_layout_hash_is_pinned`;
- `schema_order_does_not_change_the_hash`;
- `schema_name_or_value_changes_the_hash`;
- `bad_schema_names_are_refused`;
- `disconnect_reason_codes_are_pinned`;
- `layout_mismatch_denied_carries_code_7`;
- `an_unknown_denied_code_reads_as_protocol_error`;
- `schema_mismatch_refuses_connect`;
- `same_schema_connects`;
- `layout_mismatch` updated;
- `schema_hash_is_pinned` in `euc_input`;
- the agent surface's contract and call tests.

The packet-log golden, the wire goldens and the determinism double run pass untouched.

**Settings.** None.

**Done when.** `cargo test -p euc_input -p euc_transport`, then `cargo test -p euc_transport
--features tools`; `cargo run -p xtask -- ci`.

**Review.** A handshake and wire change (transport spec, "Human review required"). No transport
dependency in `euc_input`; netcode joins the two (NETC-02). "Codec adapters" is met by
INPUT-01's `InputBitWriter`/`InputBitReader` impls; say so in the Built paragraph, with
`Provisional on: INPUT-01` while it is at `review`.
- Person check (delegated, Decision Maker, 2026-11-20): the handshake change against the review's sign-off conditions and the R6 tests: met, `reviews/input09-pr318-review.md`:24 to :36 (signed off at 9edf1cc) and :90 to :92 (recheck at b366f55, the head merged as eb5352c7).

**Built (2026-11-06).** As the steps say. The v1 hash a layout with no schemas keeps,
`0x24f0_6995_8125_c2e3` in `no_schemas_keeps_the_v1_hash`, was taken from main's code before the
change; the packet-log golden (header `0xb3e0e172d99dcedf`) and the demo pass untouched.
`layout_mismatch_denied_carries_code_7` opens the server's `Denied` with the token's key: body
`[7]`, 25 bytes. `an_unknown_denied_code_reads_as_protocol_error` reseals that `Denied` with code
`0xFF`. "Codec adapters" is met by INPUT-01's `InputBitWriter`/`InputBitReader` impls for
`euc_math`'s `BitWriter`/`BitReader`, which the loopback demo already sends frames through.

**Still open.**
- Per-schema hashes in the handshake, so a refusal can name the schema that differs (a wire and handshake change for a person).
- Whether replication folds its `schema_hash` and `class_table_hash` into the layout as schemas (REPL's call).
- `InputSchema::new` accepts empty, duplicate and NUL-containing names; NUL lets two schemas share a hash (INPUT-16).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-a.md` A4, with INPUT-16 filed; record `reviews/done-sweep/INPUT-09.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### INPUT-10 Vehicle and mount controls

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-02, VEH-05, VEH-17 | done |

**Goal.** A game puts a player behind a wheel with one call, and has a car that keys and a pad drive well: throttle and brake by how far the
trigger is, steering by how far the stick is, each bent by the player's own curve, and a brake pedal that backs once the car stands. Before,
each game wrote the actions, the bindings and the swap itself, a trigger had no more than its threshold, a stick that steers got the look curve,
and an automatic only backed if the player asked for a gear twice.

**Ruling.** Plan approved with changes by the Decision Maker (delegated), 2026-12-27: `reviews/input10-ruling.md`.

**Change.**

1. **Ready-made controls** (`euc_input`, `src/driving.rs`). `driving_actions()`: `throttle`, `brake`, `clutch` and `steer` (`axis1d`),
   `steer_left`, `steer_right`, `handbrake`, `gear_up`, `gear_down` and `horn` (buttons). `driving_context()`, at priority 50 under a menu's 100,
   hides the controls it uses from what is under it, and leaves the look and the usual `use` controls alone. `euc_input` learns no vehicle type.

   | | Keys | Pad |
   |---|---|---|
   | Throttle, brake | W, S or the arrows | Right trigger, left trigger |
   | Steer | A, D or the arrows | Left stick |
   | Handbrake | Space | South |
   | Gear up, down | Left Shift, left Ctrl | Right shoulder, left shoulder |
   | Clutch | C | none |
   | Horn | H | Left stick pressed |
2. **Enter and exit.** `ControlMode { OnFoot, Driving, Passenger, Riding }`, and `ControlModes::set(&mut ActionMap, PlayerSlot, ControlMode)`, which a
   game may call every tick with what its pawn does: it swaps the context when that changes, and only then. `Passenger` and `Riding` push nothing
   unless the game gives them a context (`ControlModes::with`): a mount reads its rider's own `PawnInput`.
3. **Curves.** Modifiers `PlayerPedal` and `PlayerSteer`, from three new live rows: `input.drive.pedal_curve`, `input.drive.steer_curve` (0.5 to 3,
   the power of the travel; 1 is linear) and `input.drive.pedal_inner`. A stick that steers keeps its own dead zones, and the look curve does not touch
   it. They act on the client, before `InputFrame`, so a server and a replay need nothing new.
4. **Frame to vehicle** (`euc_gameplay`, `src/vehicles.rs`, behind the new feature `vehicles`, off by default). `VehicleBindings` and its reader,
   `VehicleIntent`, moved from `euc_gameplay_net`, which turns the feature on and keeps the old names (`NetVehicleIntent`). The default
   bindings also read `throttle`, `brake`, `clutch` and `steer` as axes, so they fit (1) with nothing to set, and buttons of those names still work.
5. **The brake backs.** `VehicleIntent::read_for(world, vehicle, frame)`, with `VehicleIntent::backs`. It acts for an automatic with a reverse gear
   and no hull. Slower than 0.5 m/s, the brake alone asks for reverse; in reverse, once the shift is over, the pedals change places; standing in
   reverse, or while it still shifts to it, the throttle or neither pedal asks for first. The player's own gear request comes first in its tick. It reads
   the gear from `Wheels` and the speed from the chassis, which prediction puts back, and never telemetry. The server and the predicting client
   both call it; the vehicles' step and computer drivers know nothing of it.
6. **Guide.** The page [Driving](../../../guide/driving.md).

**Tests.** `euc_input` `tests/driving.rs`, `euc_gameplay` `tests/vehicles.rs`, `euc_gameplay_net` `tests/vehicle.rs`.

| What | Bound |
|---|---|
| Get in with `use` held, let go, press again; get out the same way | in once, out once; 0 extra edges in the frames |
| `W` and the jump key held through getting in and out | throttle and handbrake from the next sample; walks on after; what the new mode lacks is `Canceled` |
| One local player drives while another walks | each has only their own |
| Left Shift or left Ctrl held while getting in | no gear is asked for until it is pressed again |
| A menu over driving | throttle, brake and steer read 0 and are `Canceled` |
| `ControlModes::set` 1,000 times with the same mode | one change, one context |
| A trigger and a stick at 0, at the dead zone, between and full, with powers 0.5, 1 and 3 | 0, 0, the curve within 1e-5, exactly 1; never falls as the travel grows |
| Left and right keys together | 0 |
| Every action has a control, a label, and a physical control in the plain, swapped and both one-handed layouts; one is rebound | all |
| Each automatic among the example cars on `brake` from 8 m/s for 10 s, then `throttle` | enters reverse once, within 0.5 s of standing, backs at over 2 m/s, leaves reverse once and drives on |
| The example car: a tap on the brake shorter than its shift, on a slope of 6 degrees, nose down and nose up | in first within 0.5 s of its release; goes no further than with `backs` off |
| Both pedals held at a stand for 10 s | at most two gear changes, then none |
| A manual, no reverse gear, a hull, and `backs: false` | the input of `read`, unchanged |
| Forwards, back and forwards over the network, 100 ms there and back | no corrections on a clean link; with 2 % lost, no more than the same drive by gear button, and at most 5 cm |

**Not in it.** Seats, who sits where and the animation (GAME-15, which calls (2)); aircraft controls; force-feedback wheels; easing in a key's
steering; touch bindings, which a game adds for its own layout; a setting for the player to turn backing off (the game chooses).

**Built (done).** As above. Approved with five fixes by the Decision Maker (delegated), 2026-12-27; all are in. Known limits:

- `backs` is not on the wire. A server and a client that differ in it correct each other all the time.
- "Stands" is by the chassis' own speed, so on a deck that moves faster than 0.5 m/s the brake does not back; the gear button does.
- With `backs` on, an automatic put in reverse by the gear button goes back to first when it stands with neither pedal down.
- A `Trigger::Down` action whose control is held through the swap is a press in the frame: Space held while getting out jumps.
- The brake let go for a moment while the box shifts into reverse sends it to first, and then back to reverse.
- Nobody has felt it yet: the three defaults are the ruling's judgement, and GAME-76's feel test may move them.

**Spec.** Evolution path v1 (P4).

### INPUT-11 Accessibility layer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | INPUT-08 | done |

**Scope.** Hold assists and timing leniency (`reviews/input11-ruling.md`). A holdable button action can be toggled or held by repeated presses, per action, with a player default. Tap, double-tap and buffer windows stretch by a leniency factor. Assisted frames carry `ACCESSIBILITY_TOGGLE`. One-handed layouts and stick swap are INPUT-21; copilot is INPUT-22.

**Spec.** Task slicing step 12; What to build item 15.

**Ruling.** `reviews/input11-ruling.md` (Decision Maker, delegated, 2026-12-18): the split (point 1), per-action assists on holdable actions (2), evaluate in passes with the latch between consumption and triggers (3), toggle (4), repeated presses (5), the clearing rules (6), leniency with the tap cap and no `Hold` scaling (7), slow-down left to the game (8), recording and frames unchanged (9), the frame flag (10), nothing on servers and no anti-cheat change (11), the settings (12, 13), the binding profile (14).

**Change.** `euc_input`: new `src/access.rs` (`HoldAssist`, the latch, `AccessTuning`, the key constants); `map.rs` (evaluate in passes, the API); `action.rs` (`holdable`); `trigger.rs` (`Trigger::lenient(l, hold_cap)`); `rebind.rs` (profile); `modifier.rs` (`InputTuning.access`); `assemble.rs` (flag); `frame.rs` (doc comment). `input.settings.ron`; the docs in the ruling's point 17.

**API.**
```rust
pub enum HoldAssist { Off, Toggle, RepeatedPress }            // Default Off; serde snake_case
impl InputAction { pub const fn holdable(self) -> Self; }     // field `pub holdable: bool`
pub struct AccessTuning { pub hold_assist: HoldAssist, pub repeat_press_secs: f32, pub timing_leniency: f32 }
impl ActionMap {
    pub fn set_hold_assist(&mut self, player: PlayerSlot, action: ActionId, assist: Option<HoldAssist>) -> bool; // None: the player's default; false if unknown or not holdable
    pub fn hold_assist(&self, player: PlayerSlot, action: ActionId) -> HoldAssist;  // in force
    pub fn assisted(&self, player: PlayerSlot, action: ActionId) -> bool;           // value held by a latch now
    pub fn release_assists(&mut self, player: PlayerSlot);                          // clears at the next sample
}
pub struct AccessibilityProfile { pub actions: Vec<ActionAssist> }
pub struct ActionAssist { pub action: String, pub assist: HoldAssist }
pub const HOLD_ASSIST_KEY: &str; pub const REPEAT_PRESS_SECS_KEY: &str; pub const TIMING_LENIENCY_KEY: &str;
```

**Tests.**
- `access.rs` units: `toggle_latches_on_one_press_and_clears_on_the_next`, `repeated_presses_hold_until_the_window_after_the_last_release`, `the_repeated_press_release_is_stamped_at_release_plus_window`, `leniency_scales_tap_double_tap_and_buffer_windows`, `a_lenient_tap_never_reaches_a_hold_on_the_same_control`.
- `tests/access.rs`: `assists_fire_at_the_same_real_time_at_any_rate` (toggle, repeated presses and `Hold { secs: 0.4 }` under repeated presses, sampled at 30, 60 and 128 Hz), `two_bindings_share_one_toggle`, `only_holdable_button_actions_take_an_assist`, `a_consuming_context_cancels_a_toggle`, `focus_loss_releases_do_not_clear_a_toggle`, `release_assists_clears_at_the_next_sample`, `a_charge_grows_under_a_toggle`, `assisted_frames_carry_the_accessibility_flag` (and unassisted frames do not; codec round trip), `raw_replay_with_assists_is_bit_identical` (digest equal every sample over two replays), `frame_recording_of_assisted_play_replays_exactly` (encode, decode, `diff` is none).
- `rebind.rs`: `binding_profile_round_trips_hold_assists` (RON and JSON; a version 1 document reads; an unknown action is skipped).
- `modifier.rs`: `access_rows_read_from_settings`.

The existing mapper, replay and `schema_hash_is_pinned` tests pass unchanged.

**Done when.**
- `cargo test -p euc_input -p euc_gameplay -p euc_settings`
- clippy, native and wasm32
- `cargo run -p xtask -- check-settings` and `check-server`
- `cargo run -p xtask -- ci`

No new crate.

**Review.**
- With no assist in force, the states match today's bit for bit.
- No assist adds an edge.
- Nothing runs on a server.
- The evaluate passes allocate no more per sample than today.

**Built.** `access.rs` holds `HoldAssist` (`off`, `toggle`, `repeated_press` in RON and JSON), `AccessTuning` (`from_settings`; out-of-range values keep the defaults, and `leniency()` clamps to 1 to 3), `AccessibilityProfile`, `ActionAssist`, the three key constants, and the per-action `Latch`. `InputAction::holdable()` sets the new `holdable` field; only a holdable `Button` action takes an assist. `ActionMap::evaluate` runs in three passes over buffers kept in each player's runtime: pass 1 finds the live bindings and their readings with today's blocking and claim rules; pass 2 steps each assisted action's latch with the physical presses and releases of its live `Down` and `Hold` bindings, in timestamp order (every binding of the action shares the latch); pass 3 steps the triggers as before, with those bindings fed the latch's virtual edges. With no assist in force no latch exists and the states are as before; every existing test passes unchanged. A toggle flips on each press. A repeated-press hold lasts while a feeding binding is down and until the last release plus `input.access.repeat_press_secs`; its virtual release is stamped at that instant and delivered at the first sample at or after it. A latch clears, with a virtual release at the sample's time and the action `Canceled`, when the context that latched it no longer provides a live binding of the action, when the assist in force changes, or at the sample after `release_assists`; presses in a clearing sample do not latch it again. Leniency multiplies `Tap` and `DoubleTap` windows at step time (a lenient `Tap` stops 1 ms under the shortest `Hold` on a control it shares in its context, and never under the game's own window) and `consume_buffered`'s default window. `InputTuning.access` reads the rows. `InputFrameAssembler::observe` notes `ActionMap::assisted` for each net button, and `assemble` sets `ACCESSIBILITY_TOGGLE` on the next frame. `BindingProfile` gains `accessibility` (`#[serde(default)]`); `BINDING_PROFILE_VERSION` is 2; `profile()` writes the choices sorted by action name and `apply_profile` applies them, naming an unknown or non-holdable action among the skipped. Settings: `input.access.repeat_press_hold` is replaced by `input.access.hold_assist` (live), `input.access.repeat_press_secs` is new (live), and `input.access.timing_leniency` is live with the new help. No `.mrec` version, `INPUT_FRAME_VERSION` or schema hash moved; `euc_settings` needed no change.

Deviations from the ruling: the `InputAction` literals in `euc_gameplay/tests/framework.rs` use `..InputAction::button(..)`, so they needed no `holdable: false`. Beyond the named tests, `tests/access.rs` adds `a_lenient_tap_stops_under_the_hold_on_its_key` and `leniency_stretches_the_default_buffer_window_only`, which run the cap and the buffer window through the map.

**Still open.**
- Person check: toggle and repeated presses on a pad and a keyboard (aim, sprint, a 1 s hold), and the defaults of the two new rows.
- A digital control's reading keeps one press time a sample, so a press, release and press of the same key inside one sample reaches the latch as one press (as it reaches every trigger today).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/done-sweep/sweep11-ruling.md`. Both defaults approved (`off`, 0.5 s). The pad and keyboard trial is carried to VER-23. Base: main `b7a0eda19`, gated as `73a1cd775` (same tree, `7a5468ad`). Every dependency is `done`.

### INPUT-12 Split-screen and audit at 150

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | INPUT-05 | todo |

**Scope.** Split-screen players, late latch everywhere, aim-assist audit at 150 participants. A waiting copilot row (INPUT-22) takes a free pad before join-on-press does.

**Spec.** Evolution path v2.

### INPUT-13 v3: batch decode and calibration

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | INPUT-12 | todo |

**Scope.** SIMD batch decode on servers, audit with detection models, latency rig in local gates,
per-player calibration.

**Spec.** Evolution path v3.

### INPUT-14 Move the `input_*` agent surface into `euc_input`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | MCP-15 | done |

**Scope.** The `input_*` tools live in `euc_engine_mcp/src/input.rs` today. Move them into `euc_input`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_engine_mcp --test input`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-b.md` B6, with the Done when line added; record `reviews/done-sweep/INPUT-14.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### INPUT-15 Key repeat trigger

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | XS | — | done |

**Scope.** Menus step a selection on press, then repeat after a delay while the key or stick is
held. `Trigger::Pulse` repeats at one interval from the press; add `Trigger::Repeat { delay_secs,
interval_secs }`, timed from event timestamps like the other triggers. Tests: the press, nothing
before the delay, then one fire per interval, then release.

**Spec.** The input spec's triggers; `trigger.rs`.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_input`; `cargo run -p xtask -- ci`.

**Built (review).** `Trigger::Repeat { delay_secs, interval_secs }` in `trigger.rs`: `Triggered`
on the press, again once held for `delay_secs`, then every `interval_secs`, `Ongoing` between,
`Completed` on release. It serialises in RON like the other triggers. A `ui` context with
navigate, confirm and back bound to it is the game's data; the menu widget the feedback also
asked for is not added, since `euc_ui` draws menus.

Test (`trigger.rs`): the key-repeat case in `tap_double_tap_and_pulse`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B5, with the Done when line added; record `reviews/done-sweep/INPUT-15.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### INPUT-16 `InputSchema` name checks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | INPUT-01 | done |

**Goal.** `InputSchema::new` refuses empty, duplicate and NUL-containing button and axis names. With
NUL, buttons `["a\0", "b"]` and `["a", "\0b"]` hash alike while their indices mean different
actions, so the handshake would let them connect. Only a game's own names can do this. The pinned
hash for valid names does not move. Off the P3b → P4 gate. Filed by the INPUT-09 done ruling
(`reviews/done-sweep/batch4-ruling-a.md` A4).

**Tests.** Empty, duplicate and NUL-containing names are refused; the pinned hash test still passes.

**Spec.** [input.md](../../modules/gameplay/input.md) (schemas).

**Built.** `InputSchema::new` checks its button names and its axis names: an empty name, a name holding NUL, or a name used twice within buttons or within axes is an `InputError` naming it. Test: `frame::name_tests::empty_duplicate_and_nul_names_are_refused`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row INPUT-16; record `reviews/done-sweep/INPUT-16.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### INPUT-17 Run aim assist each tick

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | INPUT-05 | done |

**Goal.** Off the P3b → P4 gate. Filed by the INPUT-05 done ruling (`reviews/done-sweep/batch7-ruling-a.md` A10): the pipeline and audit
hooks are built and tested, but nothing calls `aim_assist` or `audit_check` outside `assist.rs`.
- A kernel phase that fills `InputFrame::aim_assist` from `aim_assist` with the frame's look.
- The `input_aim_assist_trace` tool.
- `bench_aim_assist` against the module spec's 8 µs / 20 µs row.

Still open:
- Carried to ACHT-18 (delegated review, Decision Maker, 2026-12-08): the tier strengths (Off 0, Low 0.5, Standard 1, High 1.25) are fairness defaults for a person to review.
- Taken by ACHT-18 (todo): the server still trusts the device kind a client claims on its frames until ACHT-18's server audit lands (#937 re-review N1).

**Spec.** [input.md](../../modules/gameplay/input.md) (aim assist).

**Built (review).** `AimAssistRunner` (the game's `AimAssist`, the settings, each player's held target and last view, and a 600-tick trace per player) runs on every frame `InputRuntime::assemble_frames` builds, when `InputRuntime::assist` is set: that is the tick's frame step, so assist runs once a tick with the frame's own look rather than in a phase of its own. `aim_assist_step` gives the pipeline's parts for the trace; `aim_assist` is unchanged. `input_aim_assist_trace {session, player?, ticks?}` reads `SessionInput::assist`'s trace (`active: false` and no rows when the game set none).

After the Decision Maker's review (`reviews/p4-pr937-review.md`):
- C2: the player moves only when their look turned the view or an axis of the move and look actions is non-zero. The game names those actions with `AimAssistRunner::with_motion_actions` (or `set_motion_axes`); any other axis, such as a trigger or aim-down-sights, never counts. `assist_moving` is the rule, documented on `AssistInput::moving`, for the server audit to share.
- C3: a headless session now runs `SessionInput::assist` on every player's frame (injected, or the held one) each tick it steps (`SessionInput::run_assist`, called by the session before its systems), so the trace tool reads what the session played. The engine sets no runner itself; a game's plugin sets `SessionInput::assist` for sessions and `InputRuntime::assist` on its client, and the tool's description says so.
- C4: `assemble_frames` now gives each frame the device kind the player last used (it was always keyboard, so assist never ran on a pad through it). `a_gamepad_frame_gets_assist_only_while_moving_or_looking` drives a pad through `assemble_frames`: an aim trigger alone holds the target with no rotation, the move stick gives a non-zero delta with the target held, and tier Off gives zero.
- F1: the server-side audit is filed as ACHT-18 (P4m). Assist is client-side until it lands.

The gyro flag (`LookSource::mark`) is still the game's to set when it fills a frame's view from the gyro; `assemble_frames` does not set it. `tests/bench.rs` `bench_aim_assist` (16 candidates, a held target, stick look while moving; one tick a sample) measured a 0.5 µs median in a release build on a cloud host, against the 8 µs target. Tests: `assembled_frames_run_aim_assist_each_tick` (mouse frames get none, a trace row a tick), `a_gamepad_frame_gets_assist_only_while_moving_or_looking`, `the_aim_assist_trace_reads_each_tick`, `euc_engine_mcp` `a_session_runs_the_games_aim_assist_each_tick`. The tier strengths stay a person check.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch36-ruling-b.md` B1, the #937 review's conditions met (`reviews/p4-pr937-review.md`, addendum) and #937 (`d4950a0ce`) read on main, the tier-strength check and N1 carried to ACHT-18; record `reviews/done-sweep/INPUT-17.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Every dependency is `done`.

### INPUT-18 Bound an input recording

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | INPUT-03 | done |

**Goal.** Off the P3b → P4 gate. Filed by the INPUT-03 done ruling (`reviews/done-sweep/batch16-ruling-b.md` B6).
`InputFrameRecorder::record` appends without a limit (`frame_record.rs`:83), so an agent with
`world.write` can call `input_inject` in a loop during a recording and grow memory by up to 3,600
frames a call. Cap a recording (a setting, not live until read) and say so when it stops. Also fix
the `input_diff_recordings` example (`agent_surface.rs`:527), which names files where the ids are
`r1`, `r2`.

**Tests.** A recording past the cap stops and reports it; memory stays bounded.

**Spec.** [input.md](../../modules/gameplay/input.md) (agent surface).

**Built.** `InputFrameRecorder` keeps at most `max_frames` frames a recording (`DEFAULT_MAX_RECORDED_FRAMES`, 216,000, an hour of one player at 60 Hz; `with_max_frames` sets another), `record` returns whether it kept the frame, and `is_capped` says the limit was hit. `input_inject` reports `recording_capped` when a frame was dropped, `input_record_stop` reports `capped`, and `SessionInput::set_recording_limit` sets the limit. New setting `input.record.max_frames` (Session, not live). The `input_diff_recordings` example now names `r1` and `r2`. Test: `frame_record::tests::a_recording_past_the_cap_stops_and_reports_it`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row INPUT-18; record `reviews/done-sweep/INPUT-18.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### INPUT-19 Touch controls for phones

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | PLAT-37 | done |

**Goal.** A game played in a phone's browser gets a floating virtual stick (speed from how far it
is pushed, facing kept on release) and on-screen buttons (tap, hold to charge, drag to aim) as
ordinary bound controls, with several fingers at once, and a prompt to turn the phone when the
page is upright. Asked for by a game that treats phone browsers as a main target and needs direct
facing for combat.

**Read first.** The input module spec (controls, actions, triggers); `euc_input`'s `control.rs`
and `trigger.rs` (`held_secs`); PLAT-37.

**Change.** `euc_platform` (all touches with ids, not only the first), `euc_input`
(`touch.rs`), `euc_client/src/web.rs` (orientation), `euc_ui` (drawing the stick and buttons as
widgets).

**API.**

```rust
pub enum Control { /* as now */ TouchStick(TouchStickId), TouchButton(TouchButtonId), TouchAim(TouchButtonId) }
pub struct TouchStickId(pub u8);  // index in TouchLayout::sticks
pub struct TouchButtonId(pub u8); // index in TouchLayout::buttons
pub struct TouchRect { pub min: Vec2, pub max: Vec2 }
pub struct TouchStick { pub region: TouchRect, pub radius_px: f32, pub dead_zone: f32 }
pub struct TouchButton { pub center: Vec2, pub radius_px: f32, pub dead_zone: f32 }
pub struct TouchLayout { pub sticks: Vec<TouchStick>, pub buttons: Vec<TouchButton> }
pub enum TouchControls { Auto, On, Off } // input.touch_controls
impl ActionMap {
    pub fn set_touch_layout(&mut self, layout: TouchLayout);
    pub fn set_touch_controls(&mut self, mode: TouchControls);
    pub fn touch_view(&self, player: PlayerSlot) -> TouchView; // what to draw
}
pub fn stick_value(base: Vec2, finger: Vec2, radius_px: f32, dead_zone: f32) -> Vec2;
pub fn turn_to_landscape(width: u32, height: u32) -> bool;
```

**Steps.** A touch that starts in a stick's region centres the stick there and drives a 2D value
by its offset over the radius; a touch on a button presses it, and its drag offset is the button's
aim value while held. Each touch belongs to the control it started on until it lifts. Actions bind
these like any control, so hold-to-charge is the trigger's `held_secs`. The client draws the
layout with `euc_ui` and shows a "turn your phone" screen while `landscape_wanted` is true and
the game asked for landscape.

**Tests.** `a_stick_follows_its_finger_and_centres_where_it_starts`; `two_fingers_drive_a_stick_and_a_button`;
`a_held_button_charges`; `a_finger_keeps_its_control_when_it_leaves_the_region`.

**Settings.** `input.touch_controls` (Auto, On, Off; Auto shows them after the first touch).

**Done when.** `cargo test -p euc_input -p euc_platform`, clippy (native and wasm32), fmt and
`xtask web --smoke`.

**Review.** Mouse and pad play is unchanged; the layout is the game's.

**Built.** In `euc_input/src/touch.rs`, with these changes to the API above, which the
WP text now shows: the aim is its own control, `Control::TouchAim(id)`, so a button stays digital
(its hold is `held_secs`) and an `Axis2D` action reads its aim, both through `InputFrame`;
`TouchButton` has a `dead_zone` so a tap aims nowhere; `TouchRect` is the region (euc_input has no
rect type and sits below `euc_ui_core`); the landscape helper is `turn_to_landscape` (true when the
window is upright), since `landscape_wanted` read as its opposite; and `TouchControls` and
`touch_view` were added. Platform already reported every finger with its id since PLAT-37, so
`euc_platform` did not change. Behaviour: a finger that starts within a free button presses the
nearest; else one that starts in a free stick's region centres the stick there; the stick reads
its offset over the radius, up and right positive, zero in the dead zone and rescaled past it, at
most 1 (`stick_value`), and past the radius its base follows the finger; released, it reads zero
and `TouchStickView::facing` keeps the last direction. A button's drag from where it touched, over
its radius, is its aim, kept through the sample it is released in (a cast on release reads where it
aimed) and zero after; a cancel aims nowhere. A finger keeps its control until it lifts. When the
pointer's finger (PLAT-37's `primary`) starts on a control, the cursor and left-button events it
makes are dropped until it lifts, so a stick does not also tap-to-move or click the UI; a finger on
no control is the pointer's as before. `input.touch_controls` is new (Automatic, On, Off; `live`,
read by the client in `apply_settings`); Automatic takes fingers once the last pointer was a finger
and stops when a mouse is used with no finger down, so the first touch on a phone shows them and is
itself the pointer's. `euc_client::Input` has `set_touch_layout` and `touch_view`. Glyph labels:
`Touch Stick 0`, `Touch Button 1`, `Touch Aim 1`; the controls are in the keyboard-and-mouse family,
with the pointer. Tests (`tests/touch.rs`): `a_stick_follows_its_finger_and_centres_where_it_starts`,
`two_fingers_drive_a_stick_and_a_button` (and a third finger, and Off), `a_held_button_charges`
(held time and aim kept through the release sample), `a_finger_keeps_its_control_when_it_leaves_the_region`,
`auto_shows_the_controls_after_a_touch_and_hides_them_for_a_mouse`; unit tests for the stick math,
the landscape helper, the setting and the control's text form.

Still open:
- Drawing. `euc_ui` has no immediate circle or knob widget that fits cleanly, so the client does
  not draw the layout or a "turn your phone" screen: a game draws `Input::touch_view()` (bases,
  knobs, buttons, presses, aim) and its own prompt while `turn_to_landscape(client.size())` holds.
  Widgets for both are a later WP if more than one game wants the same look.
  Filed and built as UI-23 (done): `euc_ui::TouchUi`, `TouchOverlay` and `thumb_layout`.
- Locking the screen's orientation (`screen.orientation.lock`, which browsers allow only in
  fullscreen) was not added to `euc_client/src/web.rs`. Filed as PLAT-39 (sweep2-b-ruling row 4), done.
- `xtask web --smoke` passed in the done sweep's base; a check on a real phone is carried to VER-23 (sweep2-b-ruling row 4).
- A game's HUD widgets that take taps should win over a floating stick region (an input-level exclusion, or a hit test that asks the UI first). INPUT owns it; the VER-60 touch page instead keeps its tap rows out of `thumb_layout`'s regions. A WP when a game needs it (`reviews/p4w-pr1060-review.md` decision 1; `reviews/done-sweep/sweep5-ruling.md` row 3).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-b-ruling.md` row 4: MARK WITH CARRY (VER-23: two thumbs on a real phone) AND FILING (PLAT-39, the landscape lock); built in #1045 (`e7c870d2f`); no PR review: retro read in the ruling; its code-pin row signed off (qa-lead, delegated); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### INPUT-20 Hidden touch buttons and taps on a stick

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | INPUT-19 | done |

**Goal.** A game that moved to the engine's touch controls had to swap whole layouts to hide one
button (a build mode, a button shown only by state), and had to time a quick touch in the stick's
region itself to tell a tap-to-walk from a push. A game hides a button by id, and a quick still
touch on a stick is a bindable tap.

**Read first.** INPUT-19; `euc_input/src/touch.rs`, `control.rs` and `map.rs`.

**Change.** `euc_input` (`touch.rs`, `control.rs`, `map.rs`, `glyphs.rs`); `euc_client`
(`Input::set_touch_button_hidden`, reading `input.touch_tap_secs` in `apply_settings`);
`input.settings.ron`.

**API.**

```rust
pub enum Control { /* as now */ TouchTap(TouchStickId) } // text `TouchTap:0`, digital
impl ActionMap {
    pub fn set_touch_button_hidden(&mut self, button: TouchButtonId, hidden: bool);
    pub fn touch_button_hidden(&self, button: TouchButtonId) -> bool;
    pub fn set_touch_tap_secs(&mut self, secs: f32);
    pub fn touch_tap_secs(&self) -> f32;
}
pub struct TouchButtonView { /* as now */ pub hidden: bool }
pub struct TouchStickView { /* as now */ pub tap: Option<Vec2> }
pub fn touch_tap_secs(get: impl Fn(&str) -> Option<SettingValue>) -> f32;
pub const TOUCH_TAP_SECS_KEY: &str; pub const TOUCH_TAP_SECS_DEFAULT: f32;
```

**Tests.** `tests/touch.rs`: `a_hidden_button_takes_no_finger_and_lets_its_finger_go`,
`a_quick_still_touch_on_the_stick_is_a_tap`; unit `the_tap_time_reads_from_settings`.

**Settings.** `input.touch_tap_secs` (0.25 s; live, read by the client).

**Done when.** `cargo test -p euc_input`, clippy native and wasm32, `check-settings`,
`check-code-pins`.

**Review.** Mouse and pad play is unchanged; a layout with nothing hidden and no `TouchTap`
binding behaves as before.

**Built.** A hidden button is skipped when a finger claims a control, so the finger
falls to a stick's region or the pointer; a button hidden under a finger is released at the start
of the next sample (or the next touch), and its finger goes to no control until it lifts. Hidden
ids live on the `ActionMap` and outlive a new layout. A stick's finger that lifts (`Ended`, not
`Cancelled`) within the tap time, never having read past the dead zone, is a tap: `TouchTap(id)`
is pressed and released at the lift's time (bind it `Trigger::Pressed`) and the stick's view has
`tap: Some(where it lifted)` for that sample. The stick read zero throughout, as before. Adding
`hidden` and `tap` to the view structs breaks a struct literal that names every field; both
views now derive `Default` for `..Default::default()`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-d-ruling.md` row 2: MARK WITH CARRY (VER-23: taps and a hidden button on a real phone); built in #1052 (`15e8fcc03`); no PR review on record: retro read in that ruling; its code-pin row signed off (qa-lead, delegated); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### INPUT-21 Control remaps: stick swap and one-handed layouts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | INPUT-11, INPUT-08 | review |

**Goal.** A player swaps the sticks, or plays with one hand, in any game built on the engine: the
remap names controls, not actions, so the game does nothing for it and its prompts follow.

**Read first.** `reviews/input11-ruling.md` points 9, 13, 18 and 20; module spec, What to build item 15 and Task slicing step 12; `euc_input/src/control.rs` (`PlayerControls`), `map.rs` (`process`, `evaluate`), `rebind.rs` (`try_capture`), `glyphs.rs`, `gyro.rs` (`FlickStick`).

**Change.** `euc_input`: new `src/remap.rs` (`ControlRemap`, the checked `Routes`, the key constants); `control.rs` (buttons tracked by the control they read as, the shift, merged axis reads); `map.rs` (the API, the player's dead zone from the physical stick); `rebind.rs` (capture); `glyphs.rs`; `access.rs` (`AccessTuning`); `runtime.rs` (the flick stick). `euc_client` (`Input::label`). `euc_settings/tests/settings.rs` (the option test). `input.settings.ron`; the docs.

**API.**
```rust
pub enum Hand { Left, Right }                                          // serde snake_case
pub struct ControlPair { pub from: Control, pub to: Control }          // the physical `from` reads as `to`
pub struct RemapLayer { pub shift: Control, pub pairs: Vec<ControlPair> }
pub struct ControlRemap { pub pairs: Vec<ControlPair>, pub layer: Option<RemapLayer> }
impl ControlRemap {
    pub fn stick_swap() -> Self;
    pub fn one_handed(hand: Hand) -> Self;
    pub fn from_ron(text: &str) -> Result<Self, InputError>;
    pub fn to_ron(&self) -> Result<String, InputError>;
    pub fn validate(&self) -> Result<(), InputError>;
}
impl ActionMap {
    pub fn set_control_remap(&mut self, player: PlayerSlot, remap: Option<ControlRemap>) -> Result<(), InputError>; // None: the rows
    pub fn control_remap(&self, player: PlayerSlot) -> Option<ControlRemap>;       // in force
    pub fn reached_by(&self, player: PlayerSlot, bound: &Control) -> ReachedBy;    // for prompts
}
pub struct ReachedBy { pub shift: Option<Control>, pub control: Control, pub hold: bool }
impl ReachedBy { pub fn label(&self) -> String; }
pub struct Glyph { /* as now */ pub chord: Vec<Glyph> }
pub struct AccessTuning { /* as now */ pub stick_swap: bool, pub one_handed: Option<Hand> }
pub const STICK_SWAP_KEY: &str; pub const ONE_HANDED_KEY: &str; pub const SHIFT_TAP_SECS: f32;  // 0.25
```

**Steps.**
1. `ControlRemap` as RON, checked on use: a pair joins two buttons or keys of one device family, two sticks, two stick axes or two triggers; no control is remapped twice; the shift is a button or key.
2. A button or trigger keeps the control it read as when it went down until it is let go, so neither the shift nor a change of remap makes a press the player did not make (ruling, point 20). A stick follows the shift at once. Two physical controls that read as one: it is down while either is, and an axis or stick takes the one pushed further.
3. The shift alone: released within 0.25 s with nothing else pressed or pushed since, it is its own press and release at the times they were made. Held alone past that, with nothing else in use, it reads as its own pair in the layer (LB as RB) from the instant the 0.25 s ran out, at any sample rate. Under the shift, Select reads as Start for the left hand and Start as Select for the right, so neither needs the other hand (point 2 of `reviews/p5/batch1-questions-ruling.md`, which extends point 18).
4. The player's own remap wins over the rows. With both rows on, the swap applies to what the one-handed layout gives.
5. Rebinding captures the control the remap reads the pressed one as; prompts show the physical control that reaches the bound one, through the layer first; the flick stick turns by the right stick as bindings read it.

**Tests.** `tests/remap.rs`: `stick_swap_moves_and_looks_with_the_other_stick` (and the axes, clicks and dead zones), `the_one_handed_layer_applies_only_while_shift_is_held` (both hands; what is down keeps its reading), `a_lone_shift_tap_is_its_own_press` (and the lone hold, at 30, 60, 128 and 1000 Hz), `glyphs_follow_the_remap`, `a_captured_control_drives_the_action_under_a_remap`, `a_change_of_remap_makes_no_press`, `raw_replay_under_a_remap_is_bit_identical_and_frames_carry_the_result`, `the_flick_stick_follows_the_look_stick`. `remap.rs` units: `a_remap_round_trips_as_ron_and_names_only_controls`, `a_bad_remap_is_an_error`, `swap_and_one_handed_compose`. `modifier.rs`: `access_rows_read_from_settings` gains the two rows. Every existing mapper, replay, access and `schema_hash_is_pinned` test passes unchanged.

**Settings.** `input.access.stick_swap` live. New `input.access.one_handed` (Choice `off`, `left`, `right`; default `off`; live). `input.bindings.preset` loses its `one_handed` option.

**Done when.**
- `cargo test -p euc_input -p euc_settings -p euc_client`
- clippy, native and wasm32
- `cargo run -p xtask -- check-settings` and `check-server`
- `cargo run -p xtask -- ci`

**Review.**
- Without a remap, the states are today's.
- No remap adds a press.
- A remap names no action, and nothing runs on a server.
- `Glyph::image` is never the wrong picture for a chord.

**Built (review).** Provisional on: INPUT-11 (review). `remap.rs` holds `ControlRemap`, the two built-ins and `Routes`, the checked form `PlayerControls` reads. `PlayerControls` now tracks each button by the control it reads as and notes, for every physical button that is down, which control that is; axes stay as the device sends them (so `raw_stick` and the dead-zone view are physical) and are routed when read, with the physical stick's side carried in the reading so `Modifier::PlayerStick` uses its dead zone. With no remap every control reads as itself through the same path, and every existing test passes unchanged. `ActionMap::process` hands a player's controls their remap when its source changes, builds it only then, and settles the shift at the end of the sample. `BindingProfile`, the `.mrec` versions, `INPUT_FRAME_VERSION` and the schema hash did not move. `Glyph` gains `chord` (the shift and the control, each with its own label and image) and leaves `image` empty when a control takes a shift or a hold, so a HUD that knows nothing of chords falls back to the label (`LeftShoulder + DPadDown`, `Hold LeftShoulder`). `InputRuntime::feed` evaluates the map before the look latch, which reads neither from the other. `euc_client`'s `Input::label` shows the physical control too.

Decisions made here, for the reviewer:
- The ruling's layer has LB, the shift, read as RB. A shift cannot be both at once without pressing RB each time the layer is used, so it is a lone hold (step 3). A remap whose layer has no pair for the shift has no lone hold.
- `set_control_remap` returns a `Result`, since a remap is data a game may load.

**Still open.**
- Question: is holding the shift alone past 0.25 s the wanted way to reach the other shoulder button? The other reading, no way to reach it with one hand, drops a pair the ruling lists.
- Question: Start and Select are not in the ruling's layer, so a left hand reaches Start (and a right hand Select) only across the pad.
- The Controls page lists the bound control, not the physical one, under a remap (`euc_settings::controls`); a capture there still binds the control just used.
- Person check: stick swap and both one-handed layouts on a real pad (the 0.25 s tap, looking with the shift held, reaching the other shoulder and Start or Select, and whether hesitating over 0.25 s on the shift before the first other input presses the other shoulder too often), and the wording of the two rows.

### INPUT-22 Copilot: two devices, one player

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | INPUT-11 | review |

**Goal.** Two people share one player's controls: a helper's pad presses the same buttons and pushes the same sticks as the player's own, in any game, with nothing for the game to do.

**Read first.** `reviews/input11-ruling.md` points 9, 13 and 19; `reviews/p5/parallel-batching-ruling.md` Q2 (what the toggle does); module spec, What to build items 6 and 15; `euc_input/src/device.rs`, `control.rs` (`PlayerControls`), `runtime.rs` (`feed`), `haptics.rs` (`update`); INPUT-12's scope (join-on-press).

**Change.** `euc_input`: `device.rs` (the copilot and its setting); `control.rs` (pad buttons and axes held per device); `map.rs` (`process` passes the device; letting go of a device); `rebind.rs` (a capture mutes the pad it came from); `runtime.rs` (`feed`, `apply_tuning`, `apply_cvars`); `haptics.rs` (a pad that stops driving a player stops); `access.rs` (`AccessTuning.copilot`, the key constant). `input.settings.ron`; the docs.

**API.**
```rust
impl DeviceManager {
    pub fn set_copilot(&mut self, player: PlayerSlot, device: Option<DeviceId>);
    pub fn copilot(&self, player: PlayerSlot) -> Option<DeviceId>;
    pub fn seek_copilot(&mut self, player: PlayerSlot, on: bool);   // what the row does
}
pub struct AccessTuning { /* as now */ pub copilot: bool }
pub const COPILOT_KEY: &str;
```

**Steps.**
1. A button is down while either device holds it: the first press is the press, the last release the release. A stick or axis is the one pushed further, a stick whole and not axis by axis.
2. A copilot is over the device's own assignment: `player_for`, `pads_for` and `players` answer for the player it helps, and it goes back when it stops. INPUT-12 offers a slot only to a device `player_for` answers `None` for, so never to a copilot.
3. The row (batching ruling): on, the next free pad whose button is pressed becomes the copilot, with that press; off, it stops. A pad is free when it has no player, or, where every pad is the default player's, when it is not the pad they play on. An unplugged copilot keeps its place until another free pad is pressed.
4. A device that stops driving a player, or is unplugged, lets go of what it held, at the next sample.
5. Haptics go to every pad in `pads_for`; the last device kind already follows the most recent input.

**Tests.** `tests/copilot.rs`: `copilot_merges_buttons_and_the_larger_stick`, `a_copilot_device_does_not_join_as_a_player` (and the row on and off), `haptics_reach_both_pads` (and the freed pad stops), `a_one_player_game_takes_its_other_pad_as_the_copilot`, `an_unplugged_copilot_lets_go_and_can_be_replaced`, `a_players_own_pad_goes_back_to_them`, `glyphs_and_frames_follow_the_most_recent_input`, `each_pad_has_its_own_one_handed_shift`, `the_flick_stick_takes_the_stick_pushed_further`, `raw_replay_with_a_copilot_is_bit_identical`. `modifier.rs`: `access_rows_read_from_settings` gains the row. Every existing test passes unchanged.

**Settings.** `input.access.copilot` live; its help says to press a button on the second controller.

**Done when.**
- `cargo test -p euc_input -p euc_settings`
- clippy, native and wasm32
- `cargo run -p xtask -- check-settings` and `check-server`
- `cargo run -p xtask -- ci`

**Review.**
- With one pad, the states are today's.
- Merging adds no press.
- Nothing stays held when a device goes.

**Built (review).** Provisional on: INPUT-11 (review); it also builds on INPUT-21 (review). `DeviceManager` keeps a copilot per player over the assignments, the players whose row is on, which pads the game assigned itself, and the pad the default player last played on. `InputRuntime::apply_tuning` turns the row on or off for its player and `apply_cvars` for the first player only: the row is one profile's, and with several local players it must not take several joining pads. Only a change of the row ends a copilot, so one the game set with `set_copilot` stays while the row is off. `PlayerControls` holds pad buttons, axes, pulled triggers, rebind-muted controls and INPUT-21's shift per device, and merges when read; keyboards, mice and touch stay one device, since the platform may report a release under another id than its press. `HapticsPlayer::update` sends `Stop` to a connected pad that rumbled for a player and drives none now. The flick stick turns by the merged right stick once a second pad has sent an axis. No `.mrec` version, `INPUT_FRAME_VERSION` or schema hash moved; which pad becomes the copilot follows from the recorded events, and the row is configuration the replayer sets.

Change of behaviour without a copilot: two pads that both drive one player (every pad does in a one-player game) used to overwrite each other, so one pad's release let go of the other's button; they now merge by the same rule. A pad that is unplugged now lets go of its buttons and sticks even if the backend sent no releases.

**Still open.**
- In a one-player game every pad drives player 0 already, so turning the row off leaves the second pad working there, as before this WP. Question: should the default player ignore a second pad unless the row is on?
- INPUT-12 builds join-on-press; its test should cover a waiting row (a free pad pressed becomes the copilot, not a new player).
- Person check: two real pads on one player (buttons, sticks, rumble on both, unplugging either), and the row's wording.

### INPUT-23 Rumble on a phone

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | INPUT-07, PLAT-37 | review |

**Goal.** Filed from game feedback (round 2, entry 28). The rumble a game already plays through
`HapticsPlayer` also buzzes a phone in a browser that allows it.

**Read first.** `euc_input/src/haptics.rs`; `euc_platform/src/pad_web.rs` and `input.rs`
(`send_haptics`, `pointer_kind`).

**Change.** `euc_platform` (`src/vibrate.rs`, `RawInput::vibrate`), `euc_input`
(`src/phone_haptics.rs`, `HapticsPlayer`).

**API.**

```rust
impl RawInput { pub fn vibrate(&mut self, pattern_ms: &[u32]); pub fn sent_vibrations(&self) -> &[Vec<u32>]; }
pub trait HapticsSink { fn touch_in_use(&self) -> bool { false } fn vibrate(&mut self, pattern_ms: &[u32]) {} }
```

**Tests.** Strength becomes the on share of a pattern; a flat full rumble is one buzz; a new, stopped
or finished effect replaces, stops or ends it; nothing is sent for a mouse or pad player, or at 0%
vibration; the page call on a stand-in `navigator` in node, one without `vibrate` included.

**Settings.** `input.haptics.vibration` covers the phone too.

**Done when.** `cargo test -p euc_platform -p euc_input`; `xtask wasm-test`; `xtask ci`.

**Review.** Pads get exactly the commands they got before.

**Built (review).** As specified. A pattern is cut to what Chromium plays (99 entries, 10 s) and sent
again as it runs out. `sent_vibrations` keeps the last 64.

Person check:

- How it feels on an Android phone: a short hit, a weak long rumble, and automatic fire. No test
  here has a motor.

### INPUT-24 Look right turns right

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | INPUT-02, INPUT-06 | review |

**Goal.** Found building KERN-53's example. `LookLatch` added a turn to the right to
`ViewAngles::yaw`, while gameplay (`look_dir`, `MoveIntent::forward`, the camera), aim assist
(`angles_of`) and `InputFrame`'s readers take yaw as a turn about +Y, which grows to the left. So a 3D
game wired as documented looked left when the mouse, the gyro or the flick stick went right.

**Change.** `euc_input/src/latch.rs` (`turned_by`), and the convention written on `ViewAngles`
(`src/frame.rs`). `add_turn` and `GyroLook` still take and give a turn to the right as positive; only
its sign on the view changes. The frame's format is unchanged.

**Tests.** `right_turns_right` in `latch.rs`; `tests/latch.rs` with the convention's signs; and the
example's `a_key_walks_the_player_and_the_mouse_turns_the_camera`, which reads the drawn camera.

**Settings.** None.

**Done when.** `cargo test -p euc_input -p euc_gameplay -p euc_settings`; `xtask ci`.

**Review.** A game that turned the yaw's sign round itself, to work round this, must stop. Recorded
input frames replay as they were: a frame carries the angle, not the motion. A raw `.mrec` replays its
motion, so its looks turn the other way from when it was made.

**Built.** As above.

## Module rules for implementers

1. Every input that reaches simulation goes through `InputFrame`, so replays and netcode match.
2. Malformed input is an error, never a panic.
3. Servers build without device code.

### INPUT-25 Button letters and pictures by the pad's make

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | INPUT-08, PLAT-45 | review |

**Goal.** From a game's feedback list, entry 15. A prompt could say South, not A, Cross or B, because nothing told a game who made the pad.

**Built (review).** `DeviceManager::last_make(player)` and `InputGlyphs::make(player)` give the make of the
pad a player used last, and going from one make to another is a change like going from keys to a pad.
`glyph_label_for(control, make)` gives the letter the pad carries. A `GlyphSet` may name a `make`; a set
that names none serves every other pad. `InputGlyphs::set_make` is for a "button pictures" option. The
settings screen's Controls page follows the pad. `Input::pad_make()` is the client's short way.

**Tests.** `a_pads_make_chooses_its_letters_and_pictures` in `euc_input`'s `tests/glyphs.rs`.

**Spec.** [input.md](../../modules/gameplay/input.md).
