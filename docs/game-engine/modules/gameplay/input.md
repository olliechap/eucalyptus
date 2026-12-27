# Input (`euc_input`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | gameplay |
| Layer | L2 Engine services |
| Crate(s) | `euc_input` |
| Depends on | [platform](../core/platform.md), [ecs](../core/ecs.md), [runtime-kernel](../core/runtime-kernel.md), [math](../core/math.md), [reflection](../core/reflection.md), [memory](../core/memory.md), [diagnostics](../core/diagnostics.md), [asset-database](../assets/asset-database.md) (`AssetRef` for context and haptic assets) |
| Used by | [gameplay-framework](gameplay-framework.md), [ui-runtime](ui-runtime.md), [player-settings](player-settings.md), [scripting](scripting.md), [narrative-cinematics](narrative-cinematics.md), [prediction-lag-compensation](../networking/prediction-lag-compensation.md), [anti-cheat](../networking/anti-cheat.md), [verification](../ai-tooling/verification.md), editor-shell (studio) |
| Phase first needed | P1 (v1), v2 by P6, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** Actions with button, 1D and 2D values, triggers (down, pressed, released, hold, tap, double tap, pulse, and key repeat with a delay from INPUT-15, done) and modifiers. Contexts with priorities and consumption (`ConsumePolicy`), from code or RON (`ContextDef`): a menu context over climbing takes the stick and the buttons. Radial and axial dead zones and response curves as data, read from the `input.pad.*` settings (`InputTuning`), with `preview` for the dead-zone view. Rebinding of keys, mouse buttons, gamepad buttons, sticks, axes and triggers with conflicts and cancel, two keyboard slots, presets, and `BindingProfile` documents; `binding_in_slot` reads one slot for a controls page. Haptics (`HapticsPlayer`): a `HapticEffect` is two motor strengths, a duration and an attack and release envelope, and reads from RON as data. Effects play by priority: those at the top priority mix (the stronger per motor) and a higher one plays alone. The player's `input.haptics.vibration` scale applies to all of them, and turning it to 0 stops the pads at once. `HapticCue` is an effect with its intensity and priority, so a game lists what its events play as data, and `LowWarning` fires once when a value such as grip or health falls under a line, then re-arms above a higher one. The result goes to platform rumble. `DeviceManager` assigns devices to players and reports the last device kind. Recording and replay of raw events are bit-identical (`InputRecording`, `ActionMap::digest`). `InputPlugin` samples devices in the kernel's input phase each frame. The `input_*` surface lives in `euc_input` behind its `tools` feature and reaches a session through `euc_agent_surface`'s session access; `euc_engine_mcp` registers it (INPUT-14).

**Done (phase 3 frames).** `InputFrame`: tick, a bit per net button, up to three press and release edges with `SubTick` times (1/255 of a tick, from event and tick timestamps), quantised axes (2 to 16 bits each, zero exact), absolute view angles (yaw 16 bits wrapping, pitch 15 bits), `AimAssistDelta` (two 10-bit angles within ±0.05 rad and the held target, by its net id since ACHT-21), device kind and four flag bits (`RECORDED`, `BOT`, `ACCESSIBILITY_TOGGLE`, `SYNTHESIZED`); a fifth, `GYRO_LOOK` (ACHT-04), marks a gamepad frame whose view came from the gyro and travels as device kind 3, so `INPUT_FRAME_VERSION` was 2 and frames without it kept their bytes. Version 3 (ACHT-21) names the aim-assist target by its net id, a varint, or one bit when it is the previous frame's target, instead of an 8-bit index into the client's candidate list, so the server matches it in its own list in any order; the pinned schema hash moved with it (`schema_hash_is_pinned`), and `the_aim_target_travels_as_a_net_id` covers the encoding and its malformed forms, a varint padded with an empty group among them: the reader takes only a value's shortest form, so a net id is at most 42 bits. `LookSource::mark` sets it and `LookSource::of_frame` reads it. `InputSchema` lists the net buttons and axes and hashes them with the wire version for netcode's handshake. `InputFrame::write` and `read` follow the wire table, delta-coded against the previous frame (the tick in 2 bits when it moves by 1 to 3, changed flags for buttons and each axis), so a typical frame is about 7 bytes and the worst stays under 25; `write_redundant` and `read_redundant` pack up to 15 frames, each against the one before, for netcode's redundancy. The codec writes through the `InputBitWriter` and `InputBitReader` traits, which `euc_math`'s `BitWriter` and `BitReader` implement, so transport messages need no adapter; malformed input is an error, never a panic. `decode(encode(f)) == f.quantized(schema)` holds for 20,000 random frames. `InputFrameRecorder` records frame streams per player into `.mrec` version 2 files (the raw header with the frames flag and the schema hash, then each player's frames in the wire encoding); decoding refuses another schema's recording, `InputFrameRecording::diff` finds the first differing tick and field, and `replay_source` plays it back through the new `InputSource` trait. Raw `.mrec` version 1 recordings still read; raw recordings are written as version 3 since PLAT-10 (below).

**Done (frames each tick).** `InputFrameAssembler::from_map` lays out a schema from the map's net actions in name order (buttons, 1D axes, and 2D actions as `<name>.x` and `<name>.y`). `observe` runs after every sample (`InputRuntime::feed` calls it when `InputRuntime::frames` is set) and queues each net button's press and release edges with their control timestamps, so a tap inside one sample is two edges; a change with no timestamp follows the action at the sample time. `assemble` (and `InputRuntime::assemble_frames` for every player) takes the edges before the tick's end, oldest first, up to three, and leaves the rest for the next frame, where they count from its start; the frame's button bits are the state after the edges it carries, so a receiver that applies each frame's edges agrees with its bits. `InputFrameComponent` holds the frame on a player's entity, and `euc_gameplay::intent_from_frame` turns it into a `MoveIntent` without the device feature. Tests: spilling, taps, a property test over 40 random event streams (frames agree with the keys once every edge is out, and with the actions except on a sample that held a whole tap, which an action keeps down for that sample) and raw recordings replaying to the same frames (INPUT-01, done). View angles stay as the game sets them until late latch (INPUT-02).

**Done (late latch and latency markers, INPUT-02).** `LookLatch` holds the local player's view from the last tick and the mouse motion since, read as raw counts at `radians_per_count` (the game sets it from its sensitivity) with `input.look.invert_y`. `InputRuntime::look` feeds it from every sample, and `assemble_frames` gives the look player's `InputFrame` its absolute view from `LookLatch::cut`, so simulation gets what the camera showed, once. The kernel's new `FramePhase::LateLatch` runs last before `Extract`; `InputPlugin` runs `InputRuntime::late_latch` there, which adds the motion still in the platform ring (`RawInput::peek_until`, which leaves it for the next sample) and returns a `LatchedView` for the camera with the time of its oldest unticked motion. It changes no action, edge or frame. `input.late_latch` (live) turns the ring motion off, so the camera waits for the sample. The app marks the kernel's new `LatencyPoint::LateLatch` as the phase starts, with the `euc.kernel.latency.input_to_latch_us` span. Gamepad look still runs at tick rate.

**Done (agent surface and debug overlay, INPUT-03).** `InputFrameAssembler::synthesize` makes a frame for a tick from action values: every other net action at rest, an edge at the tick's start for each button that changed since the previous frame (more than three changes in one tick are refused), axes clamped, and always the `SYNTHESIZED` flag. `InjectedFrames` queues such frames by player and tick and hands each out once as an `InputSource`, the same path as bots and replays. `InputOverlay` is the debug overlay's page: the player, tick, synthesized flag, context stack and every action's live value as text lines (`input.debug.overlay` is session scope, so it arrives with Play). The engine MCP server's `input` surface keeps a session's input in a `SessionInput` resource (a game inserts its own map; a session without one gets the sandbox actions) and has `input_list_actions`, `input_list_contexts`, `input_schema`, `input_action_state`, `input_overlay` and `input_diff_recordings` (`world.read`), and `input_inject`, `input_record_start` and `input_record_stop` (`world.write`). Recordings stay in the server's memory with the size and hash of their `.mrec` encoding.

**Done (mouse cm/360 and DPI, INPUT-04).** `MouseSensitivity` holds the player's centimetres of travel for one full turn and the mouse's DPI, read from `input.mouse.cm_per_360` and `input.mouse.dpi` (both live, clamped to 0.5 to 200 cm and 100 to 32,000 DPI). `counts_per_turn`, `degrees_per_count` and `radians_per_count` convert them, and `LookLatch::set_sensitivity` sets the latch's rate. Look reads raw counts (`MouseMove`, without the operating system's acceleration) at one fixed rate, so the same counts give the same turn however fast they come; there is no acceleration curve. Player settings' `LookUnits` (aim ratio, zoom monitor matching, and `cm_from_degrees_per_count` for carrying a sensitivity over from another game) uses the same conversion. Test: `cm360_turns_exactly_once` (one turn's counts in steps of 1 to 100, sampled over many ticks or few, come back to the start within 1e-4 rad, and half of them turn half way).

**Done (aim ratio and monitor match, SET-03).** `MouseSensitivity` also holds the aim ratio (`input.mouse.aim_ratio`, 0.1 to 4) and monitor match (`input.mouse.monitor_match`, 0 to 100%), both live. While aiming, look turns at the hip rate times `aim_scale`: the aim ratio, blended towards the ratio of the zoomed and hip fields of view (`AimZoom`) by the monitor-match share. `InputRuntime::apply_cvars` reads the four look rows and sets the look latch's rate; a registry without them leaves the rate the game set. `InputRuntime::set_aim` switches the latch between the hip and aim rates. Test: `aim_ratio_and_monitor_match_scale_the_hip_rate`.

**Done (aim assist framework, INPUT-05).** `AimAssist` is the game's target callback: up to 16 `AimTarget`s per tick (aim point and velocity relative to the eye in world axes, net id, visibility, priority), used in callback order. `AimAssistSettings::from_settings` reads the nine `input.aim_assist.*` rows (all live); `AssistTier` strengths are Off 0, Low 0.5, Standard 1 and High 1.25, and the tier in force is the lower of `tier` and `max_tier`. `aim_assist` is a pure function of the tick's `AssistInput` (view, the player's own look, whether they move, `LookSource`, tick length), the settings, the held target (`AimAssistState`) and the candidates: it keeps the held target unless another scores better by the switch margin, scales the player's look by a slowdown that ramps from `slowdown` at the inner radius to 1 at the outer, adds rotation following the target's angular velocity while the player moves (clamped to `max_deg_per_s`), and clamps each axis to the codec's ±0.05 rad. The result is only the assist's change, as `AimAssistDelta`. Mouse look never gets assist and gyro only with `input.aim_assist.gyro`. `AimAssistAudit` records one tick (inputs, settings, previous and chosen target net ids, delta) and `audit_check` recomputes it from the server's own rewound targets with the server's `max_tier`, agreeing within one 10-bit codec step, and flags assist on a mouse frame or past the limit. Tests: `assist_off_gives_zero_delta`, `assist_bounded_by_limits`, `mouse_look_never_gets_assist`, `the_audit_record_matches_the_delta`, the radius ramp, switching and strafing. Calling it from a kernel phase with the frame's look is still to do.

**Done (aim assist each tick, INPUT-17).** `InputRuntime::assist` holds an `AimAssistRunner` (the game's `AimAssist` callback, the settings in force, each player's held target and last view), and `assemble_frames` runs it on every frame it builds: the tick's look is the frame's view less the player's previous frame's, and the source is the frame's, whose device kind `assemble_frames` sets to the one the player last used. The player moves only when their own look turned the view or an axis of the move and look actions the game names (`AimAssistRunner::with_motion_actions`) is non-zero; a trigger or aim-down-sights axis never counts, so holding one while still earns no rotation. `assist_moving` is that rule, which a server recomputing a client's assist for the audit must use too. `aim_assist_step` returns the pipeline's parts (held target, slowdown, rotation, delta), which the runner keeps as a trace of the last 600 ticks per player. A headless session runs its own runner, `SessionInput::assist`, on every player's injected frame each tick it steps, and `input_aim_assist_trace` reads that one; the engine sets neither runner, a game's plugin does, so a session whose game set none answers `active: false`. Assist is computed on the client: nothing on a server calls `audit_check` yet (ACHT-18). `bench_aim_assist` (16 candidates, one tick a sample) measured 0.5 µs in a release build on a cloud host, inside the 8 µs target. Tests: `assembled_frames_run_aim_assist_each_tick`, `a_gamepad_frame_gets_assist_only_while_moving_or_looking`, `the_aim_assist_trace_reads_each_tick`, and `euc_engine_mcp`'s `a_session_runs_the_games_aim_assist_each_tick`.

**Done (gyro and flick stick, INPUT-06).** Platform's new `RawInputKind::PadMotion` carries one motion sample (rate in rad/s and acceleration in m/s² on the pad's axes, never coalesced, recorded as `.mrec` event kind 10); at INPUT-06 no backend reported it (gilrs has no motion sensors) and tools and tests injected it; the SDL backend reports it since PLAT-10. `GyroLook` (`InputRuntime::gyro`) turns the look player's samples into view turn through `LookLatch::add_turn`, so it reaches the tick's frame and the latched camera. Each pad's `GyroCalibration` learns the bias as the mean rate over a still second (rate within 0.03 rad/s of its 50 ms average, acceleration within 0.3 m/s², rate under 0.2 rad/s) when `input.gyro.auto_calibrate` is on; once calibrated, a still stretch moves the bias only within 0.02 rad/s of the bias it began with, so a slow steady pan is never learned, and five seconds of stillness take the mean outright, so a wrong calibration does not last. Any movement restarts the second, and `begin_manual` and `finish_manual` calibrate by hand. `space_rates` converts to local, player (yaw about gravity from the pad's yaw and roll, with GyroWiki's 1.41 relax bound) or world space (yaw about gravity from all three axes, pitch about the horizontal right axis with GyroWiki's side reduction), with gravity low-passed over 0.1 s rather than fused with the gyro. `input.gyro.sensitivity` is degrees of view per degree of pad with no acceleration curve; gyro ignores `input.look.invert_y`. `input.gyro.aim_only` turns only while the game aims (`InputRuntime::set_aim`). `FlickStick` judges the right stick once a report's axis events are in, turns to face it once it passes 0.9 of its travel, eased out over `input.gyro.flick_time_ms`, and then turns with the stick's rotation until it falls under 0.8. `input.gyro.mode` automatic means on for a handheld (`GyroLook::handheld`), which nothing detects yet, so gyro and flick stick are off by default. `input.gyro.flick_stick` and `input.gyro.flick_time_ms` are live; the five motion rows are read and go live with the first backend that reports motion (PLAT-10). Tests: calibration after a still second, movement, shaking and slow pans not being learned as bias, hand calibration with auto off, the 50 ms gap limit, sensitivity and direction, player and world space under tilt and roll, aim-only, defaults and misconfigured modes off, the flick's angle and ease, a diagonal push, the release radius, stick rotation, and the runtime turning the tick's view and the camera. Not yet: a backend that reports motion, late latch of gyro samples still in the ring, recorded IMU goldens, and the ratcheting button.

**Done (gyro rows live, PLAT-11).** `input.gyro.mode`, `sensitivity`, `aim_only`, `space` and `auto_calibrate` are live. No motion backend has been checked on a real pad: Ollie decided on 2026-11-13 to go ahead without the manual check.

**Done (motion from a platform backend, PLAT-10, done).** Platform's SDL3 backend reports `PadMotion` for pads with a gyro (DualSense and DS4, Switch Pro and Joy-Con, Steam Deck), with per-sample device times mapped onto `now_ns`, and marks each device's `motion` and `handheld` (the Steam Deck's built-in controls) on `DeviceInfo`. `GyroLook` keeps the handheld flag per pad from device events (`device_event`, which `InputRuntime` calls for each hot-plug event), so `input.gyro.mode` automatic turns the view only with samples from a handheld's own controls: a docked Deck's controls do not turn gyro on for an external pad. `GyroLook::handheld` stays as an override a game may set for every pad. Raw `.mrec` recordings are version 3: a device record keeps one flags byte (bit 0 virtual, bit 1 rumble, bit 2 motion, bit 3 handheld; other bits are malformed) where versions 1 and 2 had a byte each for virtual and rumble, and those still read with both new flags false. The five motion rows stay without `live: true` until the person check on a real pad passes; PLAT-11 makes them live. Tests: `automatic_gyro_follows_the_pad_that_moves`, `version_3_round_trips_the_device_flags` and `old_recordings_read_without_the_flags` (version 1 and version 2 files built byte by byte).

**Done (input glyphs, INPUT-08).** `InputGlyphs` follows each local player's last device family from `DeviceManager`'s `DeviceKindChanged` (`observe` returns the players whose family changed, so a HUD redraws only their prompts; keyboard and mouse until they use something else) and answers `glyphs(map, player, action)`: a `Glyph` per control bound to the action in the player's resolved contexts and current family, with a text label (`glyph_label`: `E`, `Mouse Left`, `South`, `Left Stick`, `W/A/S/D`) and an image path when a `GlyphSet` names one. A `GlyphSet` is data (RON): a family, control text forms to image asset paths, and a required licence, so the art is a game's or a content pack's with its licence recorded; the engine ships none. `euc_ui::control_label` uses the same labels. Tests: `glyph_follows_last_device` (a resting stick does not flip the glyphs, a pad press does, a key press flips back) and sets without a licence or with another family's controls are refused.

**Done (haptic assets and adaptive triggers, INPUT-07).** `HapticAsset` is a haptic effect as data (RON, `from_ron` and `to_ron`): a duration and up to four motors, the two in the pad's body (`low`, `high`) and one in each trigger, each a `MotorTrack` with its own strength and envelope, plus an adaptive `TriggerEffect` per trigger (`Feedback`, `Weapon` or `Vibration`) and an optional hand-tuned `TwoMotorFallback`. `HapticsPlayer::play_asset` plays it with the same priorities and mix as before (a `HapticEffect` is a two-motor asset). Each pad gets what its `HapticCaps` say it can play (`set_caps`; a pad without caps has two motors): trigger motors go out as platform `TriggerRumble` and trigger effects as `TriggerEffect`, scaled by intensity and vibration; on a pad without trigger motors the asset's fallback plays, or else each trigger motor folds into the high motor, and without adaptive triggers a trigger vibration does too (resistance has no stand-in). Each part is sent only when it changes. The vibration scale reaches every motor and trigger, and at 0 one `Stop` releases them all and nothing more is sent. The desktop gamepad backend drives only the body motors, so no pad reports trigger caps yet. Registering `HapticAsset` with the asset database (`AssetRef<HapticAsset>`) is still to do. Tests: `haptic_asset_round_trips`, `four_motors_fall_back_to_two` and `vibration_scale_reaches_triggers_and_stops_everything_at_zero`.

**Done (handshake schema check, INPUT-09, done).** `INPUT_SCHEMA_NAME` (`"euc.input"`) is the name the input schema takes in a transport channel layout: netcode adds `ChannelLayoutBuilder::schema(INPUT_SCHEMA_NAME, schema.hash())` to both ends, and a client whose net actions differ from the server's is refused in the handshake with `DisconnectReason::LayoutMismatch` before it connects. `euc_input` has no transport dependency. `schema_hash_is_pinned` pins a schema's hash, which `.mrec` headers and the handshake carry.

**Done (bounded recordings, INPUT-18, done).** An input frame recording keeps at most 216,000 frames (`input.record.max_frames`, not live yet); past it frames are dropped and the stop and inject tools say so. Decoding a recording reserves no more frames than its stream's bytes would hold, growing as frames decode (TERR-30, done).

**Done (input schema names, INPUT-16, done).** An input schema refuses empty, NUL-holding and duplicate button or axis names.

**Built (touch controls, INPUT-19, done).** `TouchLayout` (floating `TouchStick`s with a region, radius and dead zone; round `TouchButton`s with a radius and an aim dead zone) is set on the `ActionMap` (`set_touch_layout`), in window pixels, and bound as `Control::TouchStick(id)`, `TouchButton(id)` and `TouchAim(id)` (text `TouchStick:0`, `TouchButton:1`, `TouchAim:1`). Every finger from platform's `RawInputKind::Touch` (PLAT-37) belongs to the control it started on until it lifts, so several work at once. A stick centres where its finger lands, reads the push over its radius (`stick_value`), its base follows past the radius, and its view keeps the last facing; a button is digital (hold to charge is the trigger's `held_secs`) and its drag is its aim, kept through the sample it is released in. The pointer's finger on a control does not also move the cursor or click. `input.touch_controls` (`TouchControls`: automatic, on, off; live, read by the client) says whether they take fingers; automatic does once the last pointer was a finger. `touch_view` gives what to draw; `turn_to_landscape(width, height)` says when to ask for the phone to be turned. Recordings carry touches. Drawing them is `euc_ui`'s (`TouchOverlay`, `TouchUi`, `thumb_layout`; UI-23, done).

**Built (hidden touch buttons and stick taps, INPUT-20, done).** `ActionMap::set_touch_button_hidden(id, hidden)` hides a button: it takes no fingers, a finger holding it lets go at the next sample, and `TouchButtonView::hidden` tells the drawing to skip it. `Control::TouchTap(stick)` (text `TouchTap:0`, digital) is pressed and released when a finger lifts from a stick within `input.touch_tap_secs` (0.25 s, live) of touching without leaving the dead zone; `TouchStickView::tap` holds where, for that sample.

**Done (hold and timing assists, INPUT-11, done).** Ruling: `reviews/input11-ruling.md`. A game marks the button actions a player may hold another way with `InputAction::holdable()`; for each, the player picks a `HoldAssist` (`Off`, `Toggle` or `RepeatedPress`) with `ActionMap::set_hold_assist`, over their default from `input.access.hold_assist` (`InputTuning.access`, an `AccessTuning` that also reads `input.access.repeat_press_secs` and `input.access.timing_leniency`; all three live). `ActionMap::evaluate` runs in three passes: the live bindings and their readings (blocking and claims as before), then one latch per assisted action fed by the physical edges of its live `Down` and `Hold` bindings in timestamp order, then the triggers, where those bindings see the latch's virtual edges and every other trigger the physical ones; so `Hold { secs }` fires and a charge grows under an assist, and with no assist the states are as before. A toggle flips on each press; a repeated-press hold lasts while a binding is down and until `release + window`, a virtual release stamped exactly there and delivered at the first sample at or after it. A latch clears, with a virtual release now and the action `Canceled`, when the context that latched it stops providing a live binding (popped, or consumed by a context above), when the assist in force changes, or at the sample after `ActionMap::release_assists`; focus loss clears nothing (platform's releases are releases). Timing leniency multiplies `Tap` and `DoubleTap` windows at step time, a lenient tap stopping 1 ms under the shortest `Hold` on the same control in its context, and the input buffer's default window; `Hold`, `Pulse`, `Repeat` and modifiers are unchanged. `InputFrameAssembler` sets `ACCESSIBILITY_TOGGLE` on a frame when a latch held a net button at any sample since the previous frame (`ActionMap::assisted`). `BindingProfile` version 2 carries the per-action choices (`accessibility`, sorted by action name; version 1 reads with none). Frames carry the transformed buttons, so `.mrec` versions, `INPUT_FRAME_VERSION` and the schema hash are unchanged and servers never run the assists (INPUT-D9).

**Built (stick swap and one-handed layouts, INPUT-21, review).** A `ControlRemap` is data (RON) that names only controls: `ControlPair`s (the physical `from` reads as `to`) and an optional `RemapLayer` of pairs that apply while its shift control is held. `input.access.stick_swap` (live) asks for `ControlRemap::stick_swap()` (sticks, their axes, L3 and R3) and `input.access.one_handed` (`off`, `left`, `right`; live) for `ControlRemap::one_handed(Hand)`: with that hand's shoulder held, its stick, stick click, trigger, D-pad or face buttons, and Select or Start read as the other side's. Both together compose. `ActionMap::set_control_remap` sets a player's own remap over the rows; a malformed one is an error. It applies where `PlayerControls` reads a binding's control, on the client before `InputFrame`, so contexts, consumption, triggers, hold assists, frames and raw replays need nothing new, and servers never run it (INPUT-D10). A button or trigger keeps the control it read as when it went down until it is let go, so neither the shift nor a change of remap makes a press; sticks follow the shift at once, and each keeps its own dead zone. The shift tapped alone (within 0.25 s, nothing else pressed) is its own press and release; held alone past that it reads as its own pair (LB as RB), from that instant at any sample rate. `ActionMap::reached_by` names the physical control that reaches a bound one, which `InputGlyphs` shows (`Glyph::chord` when the shift is needed) and `euc_client`'s `Input::label` prints; a rebind captures the control the remap reads the pressed one as; the flick stick turns by the right stick as bindings read it. `input.bindings.preset` no longer offers `one_handed`: a preset names actions, so a game's own one-handed preset has its own name.

**Built (copilot, INPUT-22, review).** `DeviceManager::set_copilot(player, Some(device))` makes a second device drive a player beside their own: `player_for`, `pads_for` and `players` answer for that player, over the device's own assignment, until it stops. `PlayerControls` holds pad buttons and axes per device and merges them when read: a button is down while any of the player's pads holds it (one press, one release), and a stick or axis is the one pushed further, a stick whole. The same rule covers any two pads one player has, copilot or not. `input.access.copilot` (live) is `DeviceManager::seek_copilot`: on, the next free pad whose button is pressed becomes the copilot (one with no player or, where every pad is the default player's, one they do not play on); off, it stops. `apply_cvars` turns it on for the first player only. Join-on-press may offer a slot only to a device `player_for` answers `None` for, so never to a copilot. A device that stops driving a player, or is unplugged, lets go of what it held at the next sample, and a pad that rumbled for a player it no longer drives stops. Rumble plays on both pads, the last device kind follows the most recent input, each pad has its own one-handed shift, and the flick stick turns by the merged stick. Frames and raw recordings are unchanged.

**Built (look right turns right, INPUT-24, review).** `ViewAngles::yaw` is a turn about +Y, as gameplay, the camera and aim assist read it: 0 looks along -Z and it grows to the left. `LookLatch` takes mouse motion, and `add_turn`'s turns, to the right from it; before, it added them, so the view turned the wrong way in a 3D game.

**Still to do.** The `input_rebind`, `input_replay` and `input_latency_stats` tools, saving a recording as an `.mrec` asset, and drawing the overlay over a viewport. Writing frames into an `Events<InputFrame>` and onto entities from a kernel phase, look feeding the frame's view angles, `HapticAsset` through the asset database, adaptive triggers in a platform backend (PLAT-12; trigger motors run on SDL since PLAT-10). Late latch for gamepad look and for gyro samples still in the ring, a person check of pad motion on real pads (PLAT-10), and per-event latency stats (`input_latency_stats`, `input.latency_markers`).

**Built (rumble on a phone, INPUT-23, review).** `HapticsPlayer::update` also drives a phone's vibration for the player whose last pointer was a finger and whose last device is not a pad: the mix of the two body motors becomes a pattern of milliseconds on and off (40 ms slots, strength as the share a slot is on, at most the 99 entries and 10 s a browser plays), scaled by `input.haptics.vibration`. It is sent through `HapticsSink::vibrate` when the effects playing or the setting change, and again when a cut pattern runs out; an ended or stopped effect sends an empty one. Pads get exactly what they got.

**Built (a free mouse's edge look, PLAT-43, review).** `EdgeLook::turn` gives the degrees a second a free cursor turns the view: 0 in the middle half, rising to `input.mouse.edge_look_speed` at the edge. The client pushes it as `MouseMove` counts at the player's sensitivity, so `Control::MouseDelta`, the late latch and recordings take it as mouse motion.

**Built (letters and pictures by the pad's make, INPUT-25, review).** `glyph_label_for`, `GlyphSet::make`, `DeviceManager::last_make` and `InputGlyphs::set_make`.

**Built (vehicle controls, INPUT-10, done).** Ruling: `reviews/input10-ruling.md`. `driving_actions()` and `driving_context()` are a driver's ready-made actions and bindings for keys and a pad, and `ControlModes::set(map, player, mode)` swaps a player's context as they get in and out (`ControlMode`: on foot, driving, passenger, riding), only when the mode changes. `Modifier::PlayerPedal` and `Modifier::PlayerSteer` bend a trigger and a steering stick by `input.drive.pedal_curve`, `input.drive.pedal_inner` and `input.drive.steer_curve`; the look curve does not touch them. Making a vehicle's input of the frame is `euc_gameplay::VehicleIntent`'s.

## Purpose and scope

`euc_input` turns raw device events from [platform](../core/platform.md) into the game-level
vocabulary every other module uses: named **actions** ("Jump", "Fire", "Look", "Throttle") with
typed values, grouped into **contexts** ("OnFoot", "InVehicle", "Menu") that can be pushed and
popped. Its second job is just as important: every input that affects simulation is packed into a
timestamped, network-serialisable `InputFrame` per tick, which is what client prediction sends to
the server, what tests and repro recordings store, and what bots inject. Competitive responsiveness starts here:
inputs are sampled as late as possible, carry sub-tick timestamps, and the camera look path is
late-latched just before render extraction.

**In scope**

- Action/axis mapping over `RawInputEvent`s: bindings, modifiers (dead zones, response curves, sensitivity, invert), triggers (press, release, hold, tap, double tap, chord, combo).
- Input contexts with priorities and consumption rules; per-local-player context stacks.
- Device assignment for local multiplayer and split-screen; hot-plug; "last used device" tracking for UI glyphs.
- Runtime rebinding with conflict detection, persisted per player profile.
- Sub-tick timestamps and `InputFrame` assembly per tick; input buffering windows for gameplay.
- Late-latched look input for the camera (applied after the tick, before `Extract`).
- Aim assist framework: the `AimAssist` trait, slowdown/magnetism pipeline, auditable output.
- Gyro aiming (including flick stick), mouse raw input at high polling rates, gamepad curves.
- Haptics and adaptive-trigger effect authoring and playback (output through platform `HapticsCommand`).
- Accessibility remapping: hold-to-toggle, one-handed presets, repeat-press-to-hold, merged "copilot" devices, timing leniency (v1, by P5).
- Input recording and replay (`InputRecorder`) for tests, bots and repro bundles.

**Out of scope (owned elsewhere)**

- Reading OS devices, raw mouse/HID, gamepad drivers, haptics hardware: [platform](../core/platform.md).
- Sending inputs over the network, input redundancy on the wire, server input queues: [prediction-lag-compensation](../networking/prediction-lag-compensation.md) (this crate only defines and serialises `InputFrame`).
- What an action does (movement, firing, abilities): [gameplay-framework](gameplay-framework.md).
- Target selection data for aim assist (who is aimable, rewound positions): implemented by [gameplay-framework](gameplay-framework.md) behind the `AimAssist` trait.
- UI focus navigation and button-glyph rendering: [ui-runtime](ui-runtime.md) (consumes actions and device-kind events).
- Server-side validation of impossible inputs: [anti-cheat](../networking/anti-cheat.md).
- Player-facing replays and kill-cams: [replication](../networking/replication.md) records them (`ReplayLog`) and [gameplay-framework](gameplay-framework.md) views them.
- Text entry and IME composition: [platform](../core/platform.md) delivers text events; [ui-runtime](ui-runtime.md) consumes them directly.

## What to build

1. **Action registry**: `InputAction` definitions (name, `ActionValueKind`: `Button`, `Axis1D`, `Axis2D`, `Axis3D`), declared in code via `#[derive(InputActions)]` enums or as data assets; each gets a stable `ActionId` hashed from its name.
2. **Binding model**: `Binding` = device control (key, mouse button/axis, gamepad button/stick/trigger, gyro, touch region) + modifier chain + trigger; multiple bindings per action; composite bindings (WASD → `Axis2D`).
3. **Modifier library**: radial and axial dead zones (inner/outer), response curves (linear, power, custom spline from `euc_math::Spline`), sensitivity, invert, swizzle, smoothing (optional, disabled in competitive presets), per-axis scale for DPI normalisation.
4. **Trigger library**: `Pressed`, `Released`, `Down`, `Hold { secs }`, `Tap { max_secs }`, `DoubleTap`, `Chord { with: ActionId }`, `Combo { sequence, window }`, `Pulse { interval }`; each a small state machine with explicit tick-independent timing.
5. **Context stack**: per local player, ordered by priority; each context has `consume` policy per action (block lower contexts or pass through); push/pop via ECS commands; contexts declared as data.
6. **Device manager**: maps `DeviceId` → local player slot; join-on-press for split-screen; hot-plug reassignment; tracks `LastUsedDeviceKind` per player and emits `DeviceKindChanged` events.
7. **Rebinding service**: listen-for-next-input capture, conflict detection within and across contexts, reset to defaults, preset profiles (default, southpaw, legacy; one-handed layouts are control remaps, INPUT-21), persisted to the player profile as a RON/JSON `BindingProfile`.
8. **Sub-tick timestamping**: every raw event carries a platform high-resolution timestamp; the mapper converts it to `(tick, sub_tick_fraction: u8 or u16)` against `TickClock` so gameplay and the server know when within a tick a shot was fired.
9. **`InputFrame` assembler**: per local player per tick, a compact struct of button bits, edge events with sub-tick times, quantised axes, absolute view angles and aim-assist contribution; bit-packed serialiser with schema version.
10. **Input buffer**: ring of recent edge events with timestamps per action (default window 0.15 s, `input.buffer_secs_default`); gameplay queries "was Jump pressed within the last 120 ms and not consumed"; consumption is explicit so one press fires one ability.
11. **Late-latch look path**: accumulate high-rate mouse/gyro deltas after the last tick; just before `Extract`, apply them to the local camera's view rotation (cosmetic, not simulation) and feed the same deltas into the next tick's `InputFrame`, so photon latency of look is ≈ one frame regardless of tick rate.
12. **Aim assist framework**: `AimAssist` trait plus the built-in pipeline (target scoring → slowdown/friction → magnetism/rotation assist → clamping); outputs are a separate `AimAssistDelta` in `InputFrame` so the server can audit them; all parameters are cvars with per-mode presets.
13. **Gyro**: calibration (stationary bias, auto-recalibration), local/player/world space conversion, flick stick, ratcheting button, gyro-only-when-aiming toggle; sensitivity in real-world units (in-game degrees per real degree).
14. **Haptics and adaptive triggers**: `HapticEffect` assets (rumble envelopes, trigger resistance/vibration profiles), playback API with priorities and per-player intensity scaling, mapped to platform `HapticsCommand`.
15. **Accessibility layer**: hold-to-toggle per action, repeated-press-as-hold, copilot (merge two devices into one player), timing leniency multiplier for `Hold`/`Combo`, stick-swap, all exposed in the binding profile. The INPUT-11 ruling (`reviews/input11-ruling.md`) scales `Tap`, `DoubleTap` and buffer windows, and `Combo` once built, but not `Hold`; hold assists are per holdable action; stick swap and one-handed layouts are INPUT-21, copilot INPUT-22. The assists, remaps and copilot are settings rows; the binding profile holds the per-action hold assists.
16. **`InputRecorder`**: record `InputFrame` streams (and optionally raw events) with tick numbers and seed; replay into a world headlessly; diff two recordings; used by [verification](../ai-tooling/verification.md) bots, tests and repro bundles. It is not the player-facing replay format.
17. **Bot injection**: `InputSource` trait so bots, scripts and agents can produce `InputFrame`s in place of devices (same path into simulation).
18. **Diagnostics**: input latency markers (raw event time → tick consumption → late-latch → present) via the kernel's latency hooks; debug overlay of action states and stick traces.
19. **Editor panels and assets**: input-context editor (bindings table, live test pane), binding conflict viewer, haptic effect editor with live preview on a connected controller.
20. **Agent surface**: query actions/contexts/bindings, inject inputs, record/replay, read latency stats (see Agent surface).

## How it works

### Pipeline

```mermaid
flowchart LR
    P[euc_platform<br/>RawInputEvent ring<br/>timestamps, DeviceId] --> D[Device manager<br/>device to player slot]
    D --> M[Mapper per player<br/>context stack, bindings]
    M --> MOD[Modifiers<br/>dead zone, curve, scale]
    MOD --> TR[Triggers<br/>press, hold, tap, chord]
    TR --> AS[ActionState<br/>per player, per tick]
    AS --> BUF[Input buffer<br/>timestamped edges]
    AS --> AA[AimAssist pipeline<br/>impl from gameplay]
    AS --> IF[InputFrame assembler]
    AA --> IF
    IF --> SIM[Tick: gameplay, prediction]
    IF --> REC[InputRecorder]
    IF --> NET[euc_netcode<br/>send with redundancy]
    M --> LL[Late-latch look<br/>deltas after last tick]
    LL --> CAM[Camera view rotation<br/>just before Extract]
```

1. **Raw events.** [platform](../core/platform.md) collects `RawInputEvent`s on its input thread
   (high-poll mice can deliver 1–8 kHz) into a lock-free SPSC ring per device class, each stamped
   with a monotonic high-resolution timestamp. `euc_input` never touches OS APIs.
2. **Drain in `PreTick`.** The `input.drain` system (priority `Critical`) drains rings once per
   frame, routes each event by `DeviceId` to a local player slot, and buckets events by the tick
   whose time window contains the timestamp. Events newer than the last tick boundary stay pending
   for the next tick, so a tick only sees inputs that happened before its end.
3. **Mapping.** For each player, the context stack is walked from highest priority down. A raw
   control matches a `Binding`; the value runs through the binding's modifier chain, then its
   trigger state machine. If the context `consume`s the action, lower contexts never see the
   control. The result is an `ActionState` per action: value, phase (`Started`, `Ongoing`,
   `Triggered`, `Completed`, `Canceled`), and edge times.
4. **Sub-tick time.** Edge events record `sub_tick = ((t_event - t_tick_start) / tick_dt * 255)`
   as a `u8` (≈ 0.03 ms resolution at 128 Hz, ≈ 0.065 ms at 60 Hz). Gameplay uses this to place a
   shot's origin and the server to choose the lag-compensation rewind time precisely
   (Overwatch/Valorant-style sub-tick firing; CS2 "sub-tick" is the same idea).
5. **Aim assist** (gamepad/gyro only by default) runs after mapping on the `Look` action. It is a
   pure function of the current look input, the camera, and a target list supplied by the game's
   `AimAssist` implementation; its output is kept separate (`AimAssistDelta`) and added to the
   view angles, so raw intent and assist can be audited independently.
6. **`InputFrame`.** At the end of `input.assemble` the per-player frame for this tick is written
   into an ECS component (`InputFrameComponent` on the player entity) and into an `Events<InputFrame>`
   channel. Prediction ([prediction-lag-compensation](../networking/prediction-lag-compensation.md))
   stores it in `InputHistory` and sends it; gameplay reads it to drive the pawn. The local
   simulation reads exactly the same `InputFrame` the server will receive.

### Late-latch look

The camera must react to the mouse within one display frame even when the simulation tick is
slower than the display (60 Hz tick, 240 Hz display) or when the frame has to wait for a tick.

```text
 time ───────────────────────────────────────────────────────────────►
 tick k        |====== tick k (sim uses view angles A_k) =====|
 raw mouse     .  .  .  .  .  .  .  .  .  .  .  .  .  .  .  .  .  .  (1-8 kHz)
 late latch                                        ^ sum deltas since tick k input cut-off
 camera                                            view = A_k + Σδ (cosmetic only)
 extract/render                                     |--- frame ---|
 tick k+1      next InputFrame view angles = A_k + Σδ (same deltas, now authoritative)
```

- Deltas between tick input cut-off and render extraction are applied to the **local camera only**.
  The next `InputFrame` carries the absolute view angles including those deltas, so simulation and
  camera converge without double-counting.
- Hit-scan uses the tick's authoritative view angles, never the late-latched ones. Because the
  late-latched view becomes the next tick's view, the crosshair the player saw is what the server
  evaluates, offset only by sub-tick timing.
- Late latch is disabled for gamepad aim assist magnetism (assist runs only at tick rate) to keep
  assist auditable; the stick look itself is still late-latched.

### Absolute view angles, not deltas, on the wire

`InputFrame` stores absolute yaw and pitch (quantised: yaw 16 bits over 2π, pitch 15 bits over
±π/2, ≈ 0.0055° resolution) plus a compact delta for interpolation. Absolute angles make packet
loss harmless (a lost frame does not drift the view) and let the server validate turn rates.

### Contexts and consumption

```text
Player 0 context stack (priority high → low)
  [100] Menu         consume: all          (pushed by ui-runtime when a menu opens)
  [ 50] driving      consume: its own controls (not the look, not "use")
  [ 10] OnFoot       consume: none
  [  0] Global       consume: none         (Pause, Screenshot, PushToTalk)
```

Contexts are ECS data (`InputContext` assets referenced by a `ContextStack` component), so pushing
`driving` is a call of `ControlModes::set` from [gameplay-framework](gameplay-framework.md) when the pawn enters a
car. A context change mid-hold cancels the held action (`Canceled` phase) so abilities clean up.

### Triggers and timing

Trigger state machines are driven by event timestamps, not by tick counts, so `Hold { secs: 0.4 }`
fires at the same real time at 30, 60 or 128 Hz. Each trigger is `Copy` data plus a small state
struct stored in a per-player SoA array; there is no allocation per event.

Timing leniency (`input.access.timing_leniency`, INPUT-11) multiplies `Tap` and `DoubleTap`
windows at step time and the input buffer's default window; `Hold`, `Pulse` and `Repeat` are
unchanged. `Combo` and `Chord` take the multiplier on their windows when they are built.

### Aim assist pipeline

1. **Target query**: the game's `AimAssist` implementation returns up to 16 candidate targets
   (aim points, velocities, team, visibility flag) from a cached per-tick list; the input crate
   cannot see physics or ECS gameplay types (it is L2), so this is a trait call.
2. **Scoring**: angular distance from crosshair, distance, visibility; best target chosen with
   hysteresis (switch only if 20% better) to avoid flicking between targets.
3. **Slowdown (friction)**: scale look sensitivity down inside an inner angular radius around the
   target (e.g. to 0.6×), falling off to 1× at the outer radius.
4. **Rotation/magnetism**: when the player is moving or strafing, add rotation that partially
   tracks the target's angular velocity (≤ 40% of it), never more than `max_assist_deg_per_s`.
5. **Clamp and record**: total assist per tick is clamped and written as `AimAssistDelta`.

The server re-runs step 1 on its rewound state (through [prediction-lag-compensation](../networking/prediction-lag-compensation.md))
for a sampled subset of frames; [anti-cheat](../networking/anti-cheat.md) flags frames whose
`AimAssistDelta` exceeds what the server-side pipeline allows. Mouse input receives no assist.

### Gyro

Gyro samples (typically 200–1000 Hz) are bias-corrected (stationary detection: low variance for
1 s triggers recalibration), converted to "player space" (yaw around gravity-aligned up, robust to
controller tilt, per Jibb Smart's GyroWiki technique), scaled by real-world sensitivity, and fed
into the same late-latch path as the mouse. Flick stick maps right-stick direction to an absolute
yaw flick (smoothed over 100 ms) followed by stick rotation.

### Touch controls

A game played on a phone or tablet lays out on-screen controls as a `TouchLayout` (INPUT-19):
floating sticks, each centred where a finger first touches inside its region, and round buttons.
They are bound like any control: `TouchStick(id)` (2D, from how far it is pushed over its radius,
with a dead zone), `TouchButton(id)` (digital, so hold to charge is the trigger's `held_secs`) and
`TouchAim(id)` (a held button's drag, kept through the sample it is released in). Platform reports
every finger with its id (PLAT-37); a finger belongs to the control it started on until it lifts,
and the pointer's finger on a control does not also move the cursor. `input.touch_controls`
(automatic, on, off) says whether they take fingers; automatic does once the last pointer used
was a finger. `ActionMap::touch_view` gives what to draw; the game draws it, or hands it to `euc_ui::TouchUi`,
which draws the sticks, buttons and aim and a "turn your phone" prompt (UI-23).

### Recording and replay

`InputRecorder` stores `{schema_version, seed, start_tick, world_snapshot_ref?, frames: [InputFrame]}`
per player. Replaying injects frames through `InputSource` instead of the device manager; in
deterministic mode ([ecs](../core/ecs.md)) the resulting world state hashes must match the
original run. Raw-event recording is optional and used to test the mapper itself.

### Threading and memory

- All mapping runs in one `Critical` job per local player in `PreTick` (≤ 4 local players, so this
  is tiny); the late-latch step runs on the main thread right before `Extract`.
- No allocation on the hot path: per-player SoA arrays sized at context-load time; the input buffer
  is a fixed ring; events use the frame allocator (`MemTag::Input`).
- Dedicated server builds (feature `server`) compile without the device manager, haptics and
  late latch; they only deserialise `InputFrame`s and run the input buffer.

## Public API sketch

Signatures only. Canonical names: `InputAction`, `InputContext`, `ActionState`,
`InputFrame`, `AimAssist`, `InputRecorder`.

```rust
// ---------- Actions ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct ActionId(u32); // stable hash of the action's qualified name

#[derive(Clone, Copy, Debug, Reflect)]
pub enum ActionValueKind { Button, Axis1D, Axis2D, Axis3D }

/// Declared in code (derive) or as a data asset. `net` = included in InputFrame.
#[derive(Clone, Debug, Reflect)]
pub struct InputAction {
    pub id: ActionId,
    pub name: &'static str,        // qualified name; ui-runtime maps it to a LocKey for display
    pub kind: ActionValueKind,
    pub net: bool,                 // false for cosmetic/UI-only actions
    pub required: bool,            // a connected device family must keep one binding
    pub buffer_secs: f32,          // 0 = no buffering
}

/// Typed action set for a game: `#[derive(InputActions)] enum ShooterActions { Fire, Aim, Jump, Look, Move }`
pub trait InputActions: Copy + Eq + 'static {
    fn id(self) -> ActionId;
    fn all() -> &'static [InputAction];
}

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
pub enum ActionValue { Button(bool), Axis1D(f32), Axis2D(Vec2), Axis3D(Vec3) }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum ActionPhase { Idle, Started, Ongoing, Triggered, Completed, Canceled }

/// Per-player, per-tick state of one action.
#[derive(Clone, Copy, Debug, Reflect)]
pub struct ActionState {
    pub value: ActionValue,
    pub phase: ActionPhase,
    pub pressed_sub_tick: Option<SubTick>,
    pub released_sub_tick: Option<SubTick>,
    pub held_secs: f32,
}

/// Fraction of a tick, 0..=255.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Reflect)]
pub struct SubTick(pub u8);

// ---------- Bindings and contexts ----------
#[derive(Clone, Debug, Reflect)]
pub enum Control {
    Key(KeyCode), MouseButton(u8), MouseDelta, MouseWheel,
    PadButton(PadButton), PadStick(Stick), PadTrigger(Side),
    Gyro, Touch(TouchRegion), Composite2D { up: Box<Control>, down: Box<Control>, left: Box<Control>, right: Box<Control> },
}

#[derive(Clone, Debug, Reflect)]
pub struct Binding {
    pub action: ActionId,
    pub control: Control,
    pub modifiers: SmallVec<[Modifier; 4]>,
    pub trigger: Trigger,
}

#[derive(Clone, Debug, Reflect)]
pub enum Modifier {
    DeadZone { kind: DeadZoneKind, inner: f32, outer: f32 },
    Curve(ResponseCurve),
    Scale(Vec3),
    Invert { x: bool, y: bool },
    Swizzle(SwizzleOrder),
    Smooth { half_life_secs: f32 },
}

#[derive(Clone, Debug, Reflect)]
pub enum Trigger {
    Down, Pressed, Released,
    Hold { secs: f32 }, Tap { max_secs: f32 }, DoubleTap { window_secs: f32 },
    Chord { with: ActionId }, Combo { sequence: SmallVec<[ActionId; 4]>, window_secs: f32 },
    Pulse { interval_secs: f32 },
}

/// A named group of bindings with a priority and consumption policy (asset or code).
#[derive(Clone, Debug, Reflect)]
pub struct InputContext {
    pub name: &'static str,
    pub priority: i16,
    pub bindings: Vec<Binding>,
    pub consume: ConsumePolicy, // None, Listed(Vec<ActionId>), All
}

/// ECS component on each local player entity.
#[derive(Component, Reflect, Default)]
pub struct ContextStack { /* ordered context handles */ }

impl ContextStack {
    pub fn push(&mut self, ctx: AssetRef<InputContext>);
    pub fn pop(&mut self, ctx: AssetRef<InputContext>) -> bool;
    pub fn top(&self) -> Option<&AssetRef<InputContext>>;
}

// ---------- Reading input from gameplay systems ----------
/// System param: read actions for a local player (client) or from a received InputFrame (server).
pub struct Actions<'w, A: InputActions> { /* ... */ }

impl<A: InputActions> Actions<'_, A> {
    pub fn state(&self, player: PlayerSlot, a: A) -> ActionState;
    pub fn pressed(&self, player: PlayerSlot, a: A) -> bool;
    pub fn axis2d(&self, player: PlayerSlot, a: A) -> Vec2;
    /// Returns the buffered press and marks it consumed, so it fires once.
    pub fn consume_buffered(&mut self, player: PlayerSlot, a: A, within_secs: f32) -> Option<SubTick>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub struct PlayerSlot(pub u8); // local player index; network identity is owned by gameplay/netcode

// ---------- InputFrame ----------
/// Everything simulation needs from one player for one tick. Network-serialisable.
#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct InputFrame {
    pub tick: u64,
    pub buttons: u64,                       // bit per net Button action, in registry order
    pub edges: SmallVec<[ActionEdge; 4]>,   // press/release with sub-tick time
    pub axes: SmallVec<[QuantAxis; 4]>,     // quantised net axes (move, throttle, ...)
    pub view: ViewAngles,                   // absolute, quantised on the wire
    pub aim_assist: AimAssistDelta,
    pub device_kind: DeviceKind,            // mouse vs pad affects server validation
    pub flags: InputFrameFlags,             // e.g. RECORDED, BOT, ACCESSIBILITY_TOGGLE
}

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
pub struct ActionEdge { pub action: ActionId, pub pressed: bool, pub sub_tick: SubTick }

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
pub struct ViewAngles { pub yaw: f32, pub pitch: f32 }

#[derive(Clone, Copy, Debug, Default, PartialEq, Reflect)]
pub struct AimAssistDelta { pub yaw: f32, pub pitch: f32, pub target: Option<u32> /* opaque net id */ }

impl InputFrame {
    /// Bit-packed encode; `prev` enables delta coding against the previous frame.
    pub fn write(&self, prev: Option<&InputFrame>, w: &mut impl InputBitWriter, schema: &InputSchema);
    pub fn read(prev: Option<&InputFrame>, r: &mut impl InputBitReader, schema: &InputSchema) -> Result<InputFrame, InputError>;
}

/// Implemented by euc_math's BitWriter/BitReader, which transport re-exports.
pub trait InputBitWriter { fn write_bits(&mut self, value: u64, bits: u32); }
pub trait InputBitReader { fn read_bits(&mut self, bits: u32) -> Result<u64, InputError>; }

// ---------- Input sources (devices, bots, replays, agents) ----------
pub trait InputSource: Send + Sync + 'static {
    /// Produce this tick's frame for `player`. Devices, bots and replays implement this.
    fn frame(&mut self, player: PlayerSlot, tick: u64) -> Option<InputFrame>;
}

// ---------- Aim assist ----------
#[derive(Clone, Copy, Debug, Reflect)]
/// Aim point minus the eye and velocity relative to the player, in world axes.
pub struct AimTarget { pub offset: Vec3, pub velocity: Vec3, pub net_id: u32, pub visible: bool, pub priority: f32 }

/// Implemented by gameplay (L4) and registered at startup; input stays ignorant of ECS gameplay types.
/// The first 16 candidates are used, in callback order. Settings come from the cvars.
pub trait AimAssist: Send + Sync {
    fn targets(&self, player: PlayerSlot, view: ViewAngles, out: &mut Vec<AimTarget>);
}

pub enum AssistTier { Off, Low, Standard, High }   // strengths 0, 0.5, 1, 1.25

pub struct AimAssistSettings {
    pub tier: AssistTier,
    pub max_tier: AssistTier,          // the tier in force is min(tier, max_tier)
    pub gyro: bool,                    // mouse never gets assist
    pub inner_radius_deg: f32,
    pub outer_radius_deg: f32,
    pub slowdown: f32,                 // 0.0..=1.0 sensitivity multiplier at inner radius
    pub rotation_strength: f32,        // fraction of target angular velocity tracked, ≤ 0.4
    pub max_deg_per_s: f32,
    pub switch_margin: f32,
}

pub fn aim_assist(s: &AimAssistSettings, state: &mut AimAssistState, input: &AssistInput, targets: &[AimTarget]) -> AimAssistDelta;
/// The server recomputes from its own rewound targets and its own max tier.
pub fn audit_check(record: &AimAssistAudit, targets: &[AimTarget], max_tier: AssistTier) -> AuditVerdict;

// ---------- Recording ----------
pub struct InputRecorder { /* per-player frame streams */ }

impl InputRecorder {
    pub fn start(&mut self, players: &[PlayerSlot], seed: u64, start_tick: u64, raw: bool);
    pub fn stop(&mut self) -> InputRecording;
    pub fn replay_source(rec: &InputRecording) -> impl InputSource;
    pub fn diff(a: &InputRecording, b: &InputRecording) -> RecordingDiff;
}

// ---------- Haptics ----------
pub struct Haptics<'w> { /* system param */ }
impl Haptics<'_> {
    pub fn play(&mut self, player: PlayerSlot, effect: AssetRef<HapticEffect>, intensity: f32, priority: u8) -> HapticHandle;
    pub fn stop(&mut self, handle: HapticHandle);
}

// ---------- Rebinding ----------
pub struct Rebinder<'w> { /* system param */ }
impl Rebinder<'_> {
    pub fn listen(&mut self, player: PlayerSlot, action: ActionId, slot: u8) -> RebindTicket;
    pub fn poll(&mut self, ticket: RebindTicket) -> RebindStatus; // Waiting, Captured(Control), Conflict{..}, Canceled
    pub fn profile(&self, player: PlayerSlot) -> &BindingProfile;
    /// Horizontal FOV is the 16:9 value. Scale is counts to degrees for raw mouse.
    pub fn look_scale_from_cm(yaw_cm_per_360: f32, dpi: u32, fov_deg: f32) -> f32;
}

// ---------- Events ----------
pub struct DeviceKindChanged { pub player: PlayerSlot, pub kind: DeviceKind }
pub struct DeviceConnected { pub device: DeviceId, pub player: Option<PlayerSlot> }

#[derive(thiserror::Error, Debug)]
pub enum InputError {
    #[error("input frame truncated or malformed")]
    Malformed,
    #[error("input schema mismatch: expected {expected:016x}, got {got:016x}")]
    SchemaMismatch { expected: u64, got: u64 },
    #[error("binding conflict: {0}")]
    BindingConflict(String),
    #[error("unknown action {0:?}")]
    UnknownAction(ActionId),
}
```

Example gameplay usage:

```rust
fn fire_weapon(mut actions: Actions<ShooterActions>, q: Query<(&PlayerSlotRef, &mut WeaponState)>) {
    for (slot, mut w) in q.iter_mut() {
        if let Some(sub_tick) = actions.consume_buffered(slot.0, ShooterActions::Fire, 0.0) {
            w.queue_shot(sub_tick); // gameplay converts sub-tick into exact fire time
        }
    }
}
```

## Data formats and schemas

- **`InputContext` asset (RON)**: `{name, priority, consume, bindings: [{action, control, modifiers, trigger}]}`; cooked to a compact binary with `ActionId`s resolved.
- **`BindingProfile` (JSON, per player)**: `{schema_version, preset, overrides: [{action, slot, control, modifiers?}], accessibility: {...}}`; keyboard and gamepad overrides are stored apart. P1 writes this file from the ring's settings screen. From P2, [player settings](player-settings.md) owns the file and imports it once. When an account exists, the profile document roams; the machine graphics file does not.
- **`InputSchema`**: generated at build from the game's net actions (ordered list of buttons and axes with quantisation bits); `schema_hash: u64` sent in the connection handshake by [prediction-lag-compensation](../networking/prediction-lag-compensation.md); mismatch rejects the connection.
- **`InputFrame` wire format** (bit-packed, typical sizes):

| Field | Bits | Notes |
|---|---|---|
| tick delta vs previous frame | 2 (+ 32 escape) | Usually +1 |
| buttons | 1 changed-flag + N (only if changed) | N = number of net buttons, ≤ 64 |
| edges count + edges | 2 + count × (action index 6 + pressed 1 + sub_tick 8) | Max 3 per tick on wire; extra edges spill into next frame with original sub-tick |
| axes | per axis 1 changed-flag + 8–12 bits | Move is 2 × 8 bits with dead-zone remap |
| view yaw / pitch | 16 / 15 | Absolute |
| aim assist | 1 flag + 2 × 10 bits + 1 target flag; with a target, 1 bit "the reference frame's" (the frame this one is coded against, the newer one in netcode's newest-first message) or 0 then the target's net id as a varint (7-bit groups, shortest form only) | Only when non-zero. The target is a net id since wire version 3 (ACHT-21), an 8-bit index into the client's candidates before; a held target costs 2 bits |
| device kind + flags | 2 + 4 | Kind 3 is a gamepad with gyro look (`InputFrameFlags::GYRO_LOOK`, wire version 2) |

  Typical frame: 50–90 bits; worst case ≤ 200 bits, plus up to 33 for a target net id past 127 (version 3).
- **`InputRecording` (`.mrec`)**: header `{magic "MREC", version u16, input_schema_hash u64, seed u64, start_tick u64, players u8}`, then per player zstd-compressed frame streams using the wire encoding; optional raw-event stream (version 3: each device record carries a flags byte, virtual, rumble, motion and handheld; versions 1 and 2 still read). Text export (RON) for golden tests.
- **`HapticEffect` asset**: envelopes per motor (low/high frequency), trigger effect (`Off`, `Feedback {start, strength}`, `Weapon {start, end, strength}`, `Vibration {freq, amplitude}`), duration; platform fallbacks.
- **CVars owned**: `input.buffer_secs_default` (0.15), `input.late_latch` (true), `input.mouse_raw` (true, needs the platform's `plat.mouse_raw`), `input.gyro.auto_calibrate` (true), `input.aim_assist.*` (per-mode presets), `input.smoothing_allowed` (false in competitive playlists), `input.max_edges_per_frame` (3), `input.latency_markers` (true in dev).

## Integration points

| Module | Input consumes | Input provides |
|---|---|---|
| [platform](../core/platform.md) | `RawInputEvent`, `DeviceId`, `HapticsCommand`, `Window` focus events | Haptics playback requests; device-to-player assignment queries |
| [runtime-kernel](../core/runtime-kernel.md) | `TickClock`, `FramePhase`, `TaskPriority::Critical`, latency-marker hooks | `input.drain` / `input.assemble` registered in `PreTick`, `input.late_latch` before `Extract` |
| [ecs](../core/ecs.md) | `World`, `Query`, `Events<T>`, `Commands` | `ContextStack`, `InputFrameComponent`, `Events<InputFrame>`, `DeviceKindChanged` |
| [math](../core/math.md) | `Vec2`, `Vec3`, `Quat`, `Spline`, quantisation helpers | — |
| [reflection](../core/reflection.md) | `Reflect`, `CVar<T>`, `SchemaExport` | Schemas for `InputContext`, `BindingProfile`, `InputFrame` |
| [asset-database](../assets/asset-database.md) | `AssetRef<T>` | `InputContext`, `HapticEffect` asset types |
| [gameplay-framework](gameplay-framework.md) | `AimAssist` implementation; context push/pop commands | `Actions<A>`, `InputFrame`, input buffer, `SubTick` for shot timing |
| [prediction-lag-compensation](../networking/prediction-lag-compensation.md) | `InputBitWriter`/`InputBitReader` adapters over `BitWriter`/`BitReader` | `InputFrame` and `InputSchema` (schema hash for handshake); netcode owns `InputHistory` and redundancy |
| [anti-cheat](../networking/anti-cheat.md) | — | `InputFrame` fields for validation (view-rate limits, `AimAssistDelta`, device kind, edge counts) |
| [ui-runtime](ui-runtime.md) | Menu context pushes | Action states for focus navigation, `DeviceKindChanged` for glyph switching, `BindingProfile` (read-only) for glyphs |
| [player settings](player-settings.md) | — (no crate edge upward; settings writes the saved look and dead-zone numbers into input's cvars and `BindingProfile`) | Rebinding API for settings screens (`Rebinder`), `BindingProfile`, `required` on `InputAction`, `look_scale_from_cm` (cm/360, DPI and FOV to a look scale). The menu does not sample devices |
| [scripting](scripting.md), [narrative-cinematics](narrative-cinematics.md) | — | `Actions<A>` through generated `ScriptApi` bindings; context push for cinematics ("SkipCinematic") |
| [verification](../ai-tooling/verification.md) | — | `InputRecorder`, `InputSource` for `PlaytestBot` injection |
| editor-shell (studio) | Editor viewport context | Context editor and haptics editor panels (implemented in editor crates using the agent surface) |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` trait | `input.*` commands |

**Interface requests**

- [runtime-kernel](../core/runtime-kernel.md): a named `FramePhase` slot "LateLatch" that runs on the main thread after the last tick of the frame and immediately before `Extract`, plus a latency marker API (`mark(LatencyMarker::InputSample | SimStart | RenderSubmit | Present)`). If the kernel prefers, the late-latch slot can be the last system set of `PostTick` with a main-thread pin.
- [platform](../core/platform.md): `RawInputEvent` must carry a monotonic timestamp from the same clock as `TickClock` (or a documented conversion), and gyro/accelerometer samples as first-class events.
- [prediction-lag-compensation](../networking/prediction-lag-compensation.md): send each `InputFrame` with redundancy of the last 3 frames by default (configurable 2–8) and use `InputSchema` hash in the connection handshake.

## Performance budgets

Measured on the console-baseline reference machine (README §2.1).

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Drain + map + assemble, 1 local player, 40 bindings, 1 kHz mouse | ≤ 20 µs per tick | 50 µs | `bench_map_player` |
| Same, 4 local players (split-screen) | ≤ 60 µs per tick | 150 µs | `bench_map_4p` |
| Late-latch step (sum deltas, apply to camera) | ≤ 5 µs | 15 µs | `bench_late_latch` |
| Raw event timestamp → available to tick (when inside the tick window) | ≤ 0.5 ms | 1 ms | latency markers |
| Look input → camera update applied (late latch) | ≤ 1 display frame + 0.5 ms | 1.5 frames | marker test with synthetic mouse |
| Contribution to input-to-photon (README: ≤ 25 ms competitive) | ≤ 1 ms | 2 ms | end-to-end latency rig (LDAT-class photodiode) |
| Sub-tick timestamp error | ≤ 0.1 ms | 0.25 ms | synthetic events at known times |
| `InputFrame` encoded size, typical / worst | ≤ 12 B / ≤ 25 B | 32 B | `bench_inputframe_encode` over recorded matches |
| Upstream input payload at 128 Hz with 3× redundancy | ≤ 6 KB/s | 8 KB/s (half of README's 16 KB/s upstream) | netcode bandwidth metrics |
| Encode / decode one frame | ≤ 150 ns / ≤ 200 ns | 400 ns | `bench_inputframe_codec` |
| Server decode, 150 players × 128 Hz × 3 frames | ≤ 0.1 ms per tick | 0.25 ms | server bench |
| Allocations on hot path | 0 | 0 | allocation-counting test allocator |
| Aim assist pipeline, 16 candidates | ≤ 8 µs per player per tick | 20 µs | `bench_aim_assist` |

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `leafwing-input-manager` | latest stable (Bevy-coupled; verify at implementation time) | Reference | Design reference for action maps, chords, virtual axes and input mocking | Tied to Bevy types; no sub-tick timestamps, no network frame, no late latch | Do not depend on it; borrow the action/binding model ideas. In-house mapper from v1 because the `InputFrame` and timing model is the core of this crate |
| `gilrs` (used inside [platform](../core/platform.md)) | latest stable | 0 (via platform) | Gamepad events on desktop | Limited gyro/adaptive trigger support; polling model | Platform's concern; input only requires timestamps and gyro events (Interface request) |
| SDL3 gamepad mapping database (`SDL_GameControllerDB`, zlib) | current | 0 | Default mappings for thousands of controllers | Data only; quality varies | Import at build time into our `PadMapping` table; add our own test-verified overrides |
| `JoyShockLibrary` / GyroWiki (MIT, study) | current | Reference | Gyro calibration, player-space gyro, flick stick algorithms | C++ library; we only need the maths | Reimplement in Rust from the documented techniques, with golden tests on recorded IMU data |
| `bitvec` or hand-rolled bit packing | latest stable | 0 | Prototype `InputFrame` codec in P1 | Generic; slower than specialised code | Switch to `euc_transport` `BitWriter`/`BitReader` adapters in P3; keep codec tests |
| `smallvec`, `arrayvec` | latest stable | 0 | Edges, modifiers, candidates without allocation | None | Keep |
| `serde` + `ron` / `serde_json` (via `euc_reflect`) | latest stable | 0 | Binding profiles and context assets | None at this size | Keep behind `euc_reflect` adapters |
| `proptest`, `criterion`/`divan` | latest stable | 0 | Property tests and benches | Test-only | Keep |

Nothing off the shelf provides sub-tick timestamped, network-serialisable input frames with
late-latched look and auditable aim assist, so the mapper and frame model are in-house from P1.
The crate stays small (estimated 6–9k lines at v2), which is well within agent-sized work.

## Everything needed to be fully operational

- **Platform prerequisites**: timestamped `RawInputEvent`s, raw mouse, gyro events, haptics and adaptive-trigger output on each target platform (PC, Steam Deck-class handhelds, consoles via private backends).
- **Kernel prerequisites**: `Critical` priority jobs in `PreTick`, the late-latch slot, latency markers.
- **Default content**: engine-default contexts (`Global`, `Menu`, `EditorViewport`), default binding presets for keyboard/mouse, Xbox-layout, PlayStation-layout, Switch-layout and generic pads, a default haptic effect library (impact, footstep, weapon recoil, engine rumble).
- **Controller lab**: a rack of real devices in CI (at least: one 8 kHz mouse, Xbox pad, DualSense, Switch Pro, Steam Deck) driven by a USB HID emulator for latency and mapping tests; recorded IMU traces for gyro goldens.
- **Latency rig**: photodiode or high-speed camera measurement (LDAT-class) for end-to-end input-to-photon tests, run nightly on the reference machine.
- **Editor**: input-context editor with live action monitor, rebinding preview, conflict viewer, haptic effect editor with live preview, recording browser (play back a `.mrec` in PIE).
- **Game-facing UI** is [player settings](player-settings.md), built on widgets from [ui-runtime](ui-runtime.md). This crate stays the device path: rebinding, sensitivity, dead zones, aim assist, gyro, accessibility toggles.
- **Docs**: rustdoc with examples; `AGENT.md` with the invariants below; a designer guide "how to add an action".
- **CI gates**: unit, property, codec fuzz, determinism replay, perf benches.

### Definition of done (v1, P1)

- [ ] Items 1–11, 16, 17 and 20 of "What to build" implemented behind the API above.
- [ ] The P1 game uses only `Actions<A>` and contexts; no direct use of `RawInputEvent` in game code.
- [ ] Keyboard, mouse and two gamepad families mapped with default presets; rebinding persists.
- [ ] `InputRecorder` replays a 10-minute P1 session bit-identically (state hash match).
- [ ] All hard-limit budgets met; latency markers visible in the debug overlay.
- [ ] Agent surface registered and contract-tested.

v1 at P3 adds: wire codec on transport bit-packers, sub-tick shot timing used by netcode, aim assist
framework with server audit, gyro and flick stick, haptics/adaptive triggers. v1 at P5 adds the
accessibility layer (item 15).
v2 (P6) adds: competitive tuning, split-screen device manager, 150-participant server decode budget,
aim-assist audit at scale with anti-cheat, latency rig gates in CI, all target budgets.
v3 (P7) adds: ML-assisted per-player dead-zone/curve calibration (opt-in; on-device inference only
through `euc_inference`, if a person approves it, and never in competitive modes).

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Each modifier and trigger state machine; context consumption; rebinding conflicts; device assignment and hot-plug | 100% of trigger/modifier variants covered; line coverage ≥ 90% for mapper |
| Property (`proptest`) | Random event streams through triggers at tick rates 30/60/128 Hz: `Hold`/`Tap`/`DoubleTap`/`Combo` fire at the same real time (± 1 sub-tick) regardless of tick rate | Zero divergences in 10k cases per CI run |
| Property | `InputFrame` encode/decode round trip for random frames, with and without delta baseline | Exact equality after quantisation; 100k cases |
| Fuzz | `cargo fuzz` on `InputFrame::read` and `.mrec` parsing | 1 CPU-hour nightly, zero crashes or panics |
| Timing | Synthetic events at known timestamps produce correct `(tick, SubTick)` | Error ≤ 0.1 ms at 60 and 128 Hz |
| Late latch | Synthetic mouse at 8 kHz with 60 Hz tick and 240 Hz present: camera yaw at extraction equals sum of all deltas up to the cut-off; next tick's view angles equal the latched view | Exact (within quantisation); no double counting over 100k frames |
| Determinism | Record 10 minutes of bot play, replay twice with 1 and 14 workers | World snapshot hashes identical every tick |
| Aim assist | Golden scenarios (strafing target, crossing targets, target behind cover): assist output vs approved curves | Within 0.01° per tick of golden; never exceeds `max_assist_deg_per_s` |
| Aim assist audit | Server recomputation on rewound state agrees with client delta | ≥ 99.9% agreement on honest clients in soak; tampered clients flagged ≥ 99% |
| Gyro golden | Recorded IMU traces through calibration and player-space conversion | Matches approved output within 0.05°/s |
| Perf | Bench suite in Performance budgets | Hard limits block merge; > 5% regression blocks unless approved |
| End-to-end latency (nightly) | Latency rig, competitive preset, 240 Hz display | Input-to-photon ≤ 25 ms median, ≤ 30 ms p99 (whole engine); input's share ≤ 1 ms |
| Soak | 1-hour run with hot-plugging devices every 30 s and context churn | No leaks, no stuck actions, zero panics |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton** with all public types from this doc as stubs. Context: this doc, platform `RawInputEvent`, kernel `TickClock`. Gate: compiles.
2. **Mapper core**: bindings, modifiers, triggers, context stack, `ActionState`. Gate: unit + trigger property tests.
3. **Sub-tick timing and input buffer**. Gate: timing tests.
4. **`InputFrame` and codec (prototype bit packer)**. Gate: round-trip property tests and fuzz harness.
5. **`InputRecorder` and `InputSource`**. Gate: deterministic replay test on the P1 sample game.
6. **Device manager, rebinding, presets**. Gate: hot-plug soak, conflict tests.
7. **Agent surface** and debug overlay. Gate: contract tests.
8. **Late latch** with kernel slot. Gate: late-latch test.
9. **(P3) Transport codec adapters and netcode handshake schema hash**, coordinated with the netcode task owner.
10. **(P3) Aim assist pipeline and audit hooks**; separate task for gameplay's `AimAssist` implementation.
11. **(P3) Gyro, flick stick, haptics, adaptive triggers**, one task each.
12. **(P5) Accessibility layer** (v1; P5 launch needs it).
13. **Editor panels** (editor crates, via agent surface data).

### Context to give agents

- This doc; platform's `RawInputEvent` and haptics API; kernel `TickClock`/`FramePhase`; ECS
  system parameter conventions; for codec tasks, transport's `BitWriter`/`BitReader` docs and the
  wire-format table above; for aim assist, the netcode spec's lag-compensation section.

### Invariants to put in every prompt

1. Simulation reads input only through `InputFrame`/`Actions<A>`; never raw events.
2. A tick only contains events whose timestamps fall before that tick's input cut-off.
3. Late-latched look is cosmetic until it appears in the next `InputFrame`; hit-scan never uses it.
4. View angles on the wire are absolute; losing any single frame cannot drift the view.
5. Aim assist output is always separate from raw look (`AimAssistDelta`) and clamped by settings.
6. Trigger timing uses timestamps, never tick counts.
7. No allocation in `drain`, `map`, `assemble` or `late_latch`.
8. Server builds compile without device, haptics and late-latch code (feature `server`).

### Known traps for agents

- Using frame delta time instead of event timestamps in trigger logic (breaks at different tick rates).
- Applying mouse smoothing or acceleration by default (competitive players reject it).
- Adding late-latched deltas twice (camera and next tick both add them).
- Sending view deltas instead of absolute angles to save bits.
- Clamping sub-tick to tick start "for simplicity", which destroys hit-registration fidelity.
- Letting the menu context leak through to gameplay because consumption was not set.
- Reordering net actions, which silently changes the wire schema; the schema hash test must catch it.

### Human review required

- Wire format and `InputSchema` changes (network protocol area, README §4.3).
- Aim assist defaults and per-mode presets (competitive fairness).
- Any change to timestamping or late-latch semantics.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under `input.`. Commands that
inject input or change contexts, bindings or recordings require `world.write`; `input.record_stop`
saves a `.mrec` asset and also needs `asset.write`. All are audited.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `input.list_actions` | — | `[{id, name, kind, net, buffer_secs}]` | None |
| `input.list_contexts` | `{player?}` | `[{name, priority, consume, bindings}]` plus active stack | None |
| `input.action_state` | `{world, player, actions?: [name]}` | `{name: ActionState}` | None |
| `input.inject` | `{world, player, frames: [InputFrame json] \| actions: {name: value}, ticks}` | `{applied_ticks}` | Replaces device input for the given ticks (headless or PIE) |
| `input.push_context` / `input.pop_context` | `{world, player, context}` | `{stack}` | Changes active contexts |
| `input.rebind` | `{player, action, slot, control}` | `{ok, conflicts}` | Updates binding profile |
| `input.record_start` | `{world, players, raw?: bool}` | `{recording_id}` | Starts recorder |
| `input.record_stop` | `{recording_id}` | `{asset_id, frames, hash}` | Saves `.mrec` |
| `input.replay` | `{world, recording_id, from_tick?}` | `{ticks, final_state_hash}` | Drives world from recording |
| `input.diff_recordings` | `{a, b}` | First divergent tick and field | None |
| `input.latency_stats` | `{frames: n}` | `{sample_to_tick_ms, tick_to_present_ms, p50, p99}` | None |
| `input.schema` | — | `InputSchema` JSON + hash | None |
| `input.aim_assist_trace` | `{world, player, ticks}` | Per-tick target, slowdown, rotation, delta | None |

Invariants exposed (`surface.invariants {namespace: "input"}`): the eight invariants from "Implementing with AI".

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1–P5 | P1: in-house mapper, contexts, triggers, rebinding, `InputFrame` with prototype codec, recorder, agent surface. P2: gamepad contexts. P3: transport-backed codec, sub-tick timing in hit registration, aim assist with server audit, gyro, haptics. P4: vehicle and mount controls. P5: the accessibility layer | P6 competitive tuning: 150-participant decode budget or aim-assist audit cost exceeds the server budget |
| v2 | P6 | Competitive tuning, split-screen, late latch everywhere, audit at 150 participants | Audit at scale needs detection models, or the latency rig shows a regression |
| v3 | P7 | Server batch decode (SIMD), audit at scale with [anti-cheat](../networking/anti-cheat.md) detection models, latency rig in CI, adaptive per-player calibration, predictive input (model-based display of likely next input for cloud streaming) | — (10-year target) |

10-year notes: cloud streaming and very high refresh displays (500 Hz+) make the late-latch path
and timestamps even more central; neural input devices or eye tracking become new `Control`
variants and must flow through the same `InputFrame` model so netcode and replays keep working.

## Risks and open questions

- **Clock mismatch between platform timestamps and `TickClock`.** Mitigation: Interface request to platform; conversion tested on every platform with synthetic events.
- **Aim assist controversy (pad vs mouse in crossplay).** Mitigation: all parameters as data with per-playlist presets, audited deltas, telemetry on assist share of kills via [telemetry-liveops](../build-ops/telemetry-liveops.md).
- **Sub-tick firing exploited** (client lies about sub-tick to pick a favourable rewind). Mitigation: server clamps sub-tick into the received packet's plausible window and [anti-cheat](../networking/anti-cheat.md) tracks distribution of sub-tick values (should be uniform).
- **Late latch confusing players when the server disagrees** (view snaps). Mitigation: only rotation is late-latched, never position; correction is impossible because view is client-authoritative and validated for rate only.
- **Platform haptics divergence** (DualSense vs others). Mitigation: `HapticEffect` has per-platform fallbacks; tests per device class.
- **Edge overflow per tick** (very fast clickers or macros). Mitigation: spill into next frame keeping original sub-tick; anti-cheat flags rates above human limits.
- **Decided (delegated review, 2026-10-23):** `InputFrame` carries no camera position. The server works out the aim line from replicated pawn state and `AimRig` (see [gameplay framework](gameplay-framework.md)), so a client cannot place its eye. Shoulder swap and aiming are game net buttons that set replicated pawn state, not new frame fields. View angles stay the only aim input. `HitClaim.origin` is only a check value against the server's own result (`OriginMismatch`) (project review file `reviews/open-questions-aim-cover.md`).

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| INPUT-D1 | In-house mapper from P1 | `InputFrame`, sub-tick timing and late latch are the crate's reason to exist and cannot be bolted onto existing crates | Wrap a Bevy input crate (wrong types, no timing model) |
| INPUT-D2 | Absolute quantised view angles in every frame | Loss-tolerant, server can validate turn rate | Deltas (drift on loss) |
| INPUT-D3 | `u8` sub-tick fraction | ≤ 0.065 ms resolution at 60 Hz is below human and network precision; one byte per edge | `u16` (doubles edge size with no benefit); no sub-tick (worse hit-reg) |
| INPUT-D4 | Late-latch rotation only, cosmetic until next frame | Sub-frame look response without breaking server authority | Late-latch position (desync); no late latch (one tick of extra look latency) |
| INPUT-D5 | Aim assist via trait implemented in gameplay, output kept separate | Keeps L2 crate free of gameplay types; auditable | Assist inside gameplay only (not auditable at input level); assist merged into look (unauditable) |
| INPUT-D6 | Timestamp-driven triggers | Same feel at every tick rate | Tick-count triggers |
| INPUT-D7 | One `InputSource` path for devices, bots, replays and agents | Bots and replays exercise the exact production path | Separate injection hooks |
| INPUT-D8 | Netcode owns redundancy and history; input owns the frame and codec | Clean split between "what an input is" and "how it travels" | Input crate sending packets |
| INPUT-D9 | Hold assists and leniency run in the client's mapper before `InputFrame`; frames carry the result and `ACCESSIBILITY_TOGGLE`; servers never run them | One input reaches simulation, so prediction, rollback and replays need nothing new (`reviews/input11-ruling.md`) | A server-side transform (the server would need the player's settings, and replays would need two inputs) |
| INPUT-D10 | Stick swap and one-handed layouts are remaps of controls (`ControlRemap`), under the bindings, from settings rows | They work in every game without naming its actions, and the player's bindings stay as saved (`reviews/input11-ruling.md`, point 18) | An engine binding preset (names actions only a game knows); rewriting the player's bindings (loses them when turned off) |
