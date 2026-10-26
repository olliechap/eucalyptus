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
  `intent_from_frame` read it without devices (INPUT-01, review).
- `inject.rs`: `InputFrameAssembler::synthesize` makes a `SYNTHESIZED` frame from action values,
  `InjectedFrames` hands queued frames to their ticks as an `InputSource`, and `InputOverlay` is
  the debug overlay's page. The engine MCP server's `input` surface lists actions, contexts and
  the schema, reads action values, injects, records, diffs recordings and shows the overlay page
  (INPUT-03, review).
- `latch.rs`: `LookLatch` and `LatchedView`; `InputRuntime::look` and `late_latch`, run by
  `InputPlugin` in the kernel's new `LateLatch` phase, which marks `LatencyPoint::LateLatch`;
  `input.late_latch` live (INPUT-02, review).
- `mouse.rs`: `MouseSensitivity` from `input.mouse.cm_per_360` and `input.mouse.dpi` (live),
  and `LookLatch::set_sensitivity` (INPUT-04, review).
- `glyphs.rs`: `InputGlyphs` (glyphs by the player's last device family), `GlyphSet` art as data
  with a required licence, and `glyph_label` (INPUT-08, review).
- `haptic_asset.rs`: `HapticAsset` with a track per motor, trigger effects and a two-motor
  fallback; `HapticsPlayer::play_asset` and `HapticCaps` per pad (INPUT-07, review).
- `gyro.rs`: `GyroLook` with stationary calibration, local, player and world space and flick
  stick, off by default, fed by platform's `RawInputKind::PadMotion` (INPUT-06, review).
- **Missing:** the `input_rebind`, `input_replay`, `input_latency_stats` and `input_aim_assist_trace` tools, saving a recording as an `.mrec` asset, the overlay drawn over a viewport, a kernel phase that writes frames onto entities, look into view angles, aim assist, haptic assets through the asset
  database, accessibility, late latch for gamepad look and gyro still in the ring, a pad motion backend, per-event
  latency stats.
  Settings: 45 keys, 29 live.

## Work packages

### INPUT-01 Build an `InputFrame` every tick

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** The action map produces one `InputFrame` per fixed tick per player, stored on an
`InputFrameComponent`, with press and release edges past three spilling into the next frame, so
gameplay, recordings and netcode read one source.

**Read first.** `src/frame.rs`, `src/map.rs`, `src/runtime.rs`; module spec "InputFrame" section.

**Tests.** `edges_past_three_spill_to_next_frame`, `frame_matches_actions` (property test over random
event streams), recording of frames equals recording of raw events replayed.

**Done when.** `cargo test -p euc_input -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** Gameplay can read the frame without the device feature.

### INPUT-02 Late latch and latency markers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | KERN-06, INPUT-01 | review |

**Goal.** View angles are re-sampled in the kernel's late-latch slot just before render, and input
events carry the latency markers KERN-06 measures.

**Tests.** The late-latch test (angle sampled after the sim tick reaches the view); markers in order.

**Done when.** `cargo test -p euc_input -p euc_kernel`; `cargo run -p xtask -- ci`.

**Review.** Late latch changes only the view, never simulation input.

### INPUT-03 Agent surface and debug overlay

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | INPUT-01 | review |

**Goal.** `input.*` tools (list actions and bindings, inject actions, start and diff recordings) and a
debug overlay page with live action values.

**Tests.** Contract tests.

**Done when.** `cargo test -p euc_input -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Injected input carries the `SYNTHESIZED` flag.

### INPUT-04 Mouse sensitivity in cm/360

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | review |

**Goal.** Look sensitivity in cm/360 with a DPI setting, raw mouse deltas, and the conversion player
settings already has (`cm_from_degrees_per_count`).

**Tests.** `cm360_turns_exactly_once` (counts per turn).

**Done when.** `cargo test -p euc_input -p euc_settings`; `cargo run -p xtask -- ci`.

**Review.** No acceleration unless the player turns it on.

### INPUT-05 Aim assist framework

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | INPUT-01 | review |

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
`input_aim_assist_trace` tool and the benchmark.

### INPUT-06 Gyro and flick stick

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | PLAT-05 | review |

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
flick stick are off by default. Not yet: a motion backend (with handheld detection and a ring
policy that drops old motion before presses), late latch of gyro still in the ring, IMU
goldens, sensor-fused gravity, the ratcheting button.

### INPUT-07 Haptic assets and adaptive triggers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** `HapticEffect` as an asset with an envelope per motor and platform fallbacks, and adaptive
trigger effects where platforms expose them.

**Tests.** Asset round trip; fallback from four motors to two.

**Done when.** `cargo test -p euc_input`; `cargo run -p xtask -- ci`.

**Review.** The vibration scale still stops everything at 0.

### INPUT-08 Input glyphs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | review |

**Goal.** A glyph lookup from action to the current device's button image, updating when the last
device kind changes, for HUD prompts.

**Tests.** `glyph_follows_last_device`.

**Done when.** `cargo test -p euc_input -p euc_ui`; `cargo run -p xtask -- ci`.

**Review.** Glyph art is game or engine content with a licence recorded.

### INPUT-09 Netcode handshake and codec adapters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | INPUT-01 | todo |

**Goal.** The `InputSchema` hash goes into the transport handshake's layout hash, and a mismatch
refuses the connection with a clear reason.

**Tests.** `schema_mismatch_refuses_connect` over loopback.

**Done when.** `cargo test -p euc_input -p euc_transport`; `cargo run -p xtask -- ci`.

**Review.** No transport dependency in `euc_input`; the game client joins the two.

### INPUT-10 Vehicle and mount controls

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-02 | todo |

**Scope.** Vehicle and mount contexts, analogue throttle and brake curves, enter and exit.

**Spec.** Evolution path v1 (P4).

### INPUT-11 Accessibility layer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | INPUT-08 | todo |

**Scope.** Hold-to-toggle, repeated-press alternatives, one-handed presets, timing assists.

**Spec.** Task slicing step 12.

### INPUT-12 Split-screen and audit at 150

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | INPUT-05 | todo |

**Scope.** Split-screen players, late latch everywhere, aim-assist audit at 150 participants.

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
| P3a | S | MCP-15 | review |

**Scope.** The `input_*` tools live in `euc_engine_mcp/src/input.rs` today. Move them into `euc_input`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

## Module rules for implementers

1. Every input that reaches simulation goes through `InputFrame`, so replays and netcode match.
2. Malformed input is an error, never a panic.
3. Servers build without device code.
