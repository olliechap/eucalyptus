# Prediction and lag compensation (`euc_netcode`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Drafted by | Claude Opus 5.5 (high) |
| Last updated | 2026-11-09 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | networking |
| Layer | L3 World and systems |
| Crate(s) | `euc_netcode`, `euc_netcode_macros` (`#[predicted]`, `#[interpolated]` attributes). `euc_netcode::limits` holds the server's bounds on predicted actions (GAME-14): movement envelopes and fire limits, later vehicle limits, and nothing else, so no gameplay types, settings, detection logic or RPC limits; anything outside that fence moves the module to an L3 contracts crate, a `layers.ron` change for a person (`reviews/game14-plan-review.md`). `euc_netcode::record` holds the server's per-tick record of what its own simulation did for predicted actions (ACHT-02): a pawn's `ServerMotion` and a weapon's `FireBucket`, server-only, never replicated, never written from a client value, with no gameplay types, thresholds or detection logic; anything else is the same contracts-crate trigger (`reviews/acht02-plan-review.md`) |
| Depends on | [replication](replication.md), [transport](transport.md), [physics](../simulation/physics.md) (`RewindBuffer::view_at`, `SceneQuery`, `step_subset`), [input](../gameplay/input.md) (`InputFrame`), [ecs](../core/ecs.md), [runtime-kernel](../core/runtime-kernel.md), [math](../core/math.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md) |
| Used by | [gameplay-framework](../gameplay/gameplay-framework.md), [vehicles](../simulation/vehicles.md) (via gameplay registration), [animation](../simulation/animation.md) (via data, registered by gameplay), [anti-cheat](anti-cheat.md), [verification](../ai-tooling/verification.md) (bots), editor-shell (studio) (PIE net debugging), [telemetry-liveops](../build-ops/telemetry-liveops.md) (via metrics) |
| Phase first needed | P3 (v1), v2 by P6, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** Clock sync (NETC-01, done) and the input pipeline (NETC-02, done: the `input` channel, `InputHistory`, `InputSender` and the server's `ServerInputBuffer`, in the next paragraph). `euc_netcode` exists at layer 3 (`crates/networking/euc_netcode`), shared by client and server. `ClockSync` is the client's clock controller. `on_server_report` takes a `ServerTimingReport` and transport's `TransportStats` and returns `Applied` or `Ignored` (a report not newer than the newest one seen). `advance`, once per client kernel tick, returns a `PredictedStep`: `Step { tick }` (exactly the previous tick plus 1), `Resync { tick }` (forward only, at connect and on a hard resync), or `Hold` (predict nothing). `apply` nudges `TickClock::nudge_time_scale` and keeps the scale the clock took, so `time_dilation` reports what the kernel ran. It steers the server-measured arrival margin to the server's reported jitter-buffer target: a median of 3, an EWMA (α 0.25), and `scale = 1 + clamp(0.03 · error, ±max_nudge)`, 1.0 inside ±0.25 ticks. The lead estimate (`srtt/2 + target`, with no rttvar term: the server's adaptive target carries the jitter margin) is used only at connect and when margins go missing or clamp. A hard resync fires on an error past 250 ms on 3 reports in a row; past `max_lead_ticks` the correction is always a hold, and within a tick of the bound the scale never goes above 1.0, so the lead never passes it (at an RTT the mode does not support, inputs arrive late instead). Backwards it holds the predicted tick instead of jumping, so no tick repeats or goes back. After a correction, the filter restarts and nothing is decided for one srtt of server ticks. Only 60 Hz is accepted (`NetcodeError::UnsupportedTickRate`) until the tick-rate handshake. `ServerTimingReport` (server tick, last input tick applied, an optional signed margin, the target, cumulative late and dropped counts) has a bit-packed codec (`to_bytes`, `from_bytes`, `NetCodec`) that refuses malformed input without panicking; see Data formats. `max_lead_ticks(ms, hz)` is the lead bound the server's input window will share. Tests: `tests/clock_sync.rs` over a deterministic link model (connect at 50 to 250 ms, the lead bound at 650 and 700 ms, 100 ms RTT steps at nudges 0.02 and 0.05, client and server stalls, jitter, a late spike, target changes, bounds under hostile stats, determinism). Connect settles at once from 50 to 250 ms at both nudges, and a 100 ms RTT step settles in about 1.1 s at 0.05 and 2.3 s at 0.02. `ServerTimingReport` is not `Reflect`: reflection has no `u64`.

**Done (tap counts, NETC-33, done).** A schema may mark up to 16 buttons as taps (`InputSchema::with_taps`); each frame then carries a 4-bit wrapping press count per tap button, which `InputHistory` keeps from the frames pushed. On the first real frame after a synthesised run, `ServerInputBuffer` applies the presses the run hid, at most one every two ticks of the run (`recovered_taps`; more is `tap_overflow`). A schema with no taps writes the same bytes and hash as before.

**Done (physics on the app's job mode, PHYS-47, done).** `NetcodeServerPlugin::install` and `NetcodeClientPlugin::install` refuse a world whose `SimJobs` pool does not run in the app's job mode (a world with none counts as Normal), before adding the plugin, with an error naming `PhysicsPlugin::install_in` and `with_jobs` (`check_physics_jobs`; test `tests/plugins.rs` `netcode_refuses_physics_on_a_pool_outside_the_apps_job_mode`). A client's held ticks and predicted ticks, first time and re-simulated, step physics on the world's `SimJobs` pool, the one that check passed; a world without one steps on a pool netcode makes once (NETC-56, done; `NetcodeClient::physics_pool_modes`, test `tests/plugins.rs` `a_deterministic_clients_prediction_steps_on_the_worlds_pool`).

**Done (input pipeline, NETC-02, done).** `netcode_channels(builder, &schema)` adds the `input` channel (Unreliable, priority 4, `MAX_MESSAGE_BYTES`) with the `euc.input`, `euc.netcode.input` (v1) and `euc.netcode.timing` (v1) schemas, so a build whose input schema or message layout differs fails at connect with `LayoutMismatch`; `NetcodeChannels::from_layout` finds the channel and refuses a layout without them, and `describe_layout` gives the one-line log for a mismatch. The client keeps an `InputHistory` ring (push refuses a tick not above the newest, `ack_through` never moves back) and an `InputSender` that repeats `base + ceil(loss × 20)` frames, clamped to the base and 12, from the frames above the acked tick, always with the newest. The message is newest first (see Data formats), so the server's `ServerInputBuffer::receive` decodes only down to the oldest tick a frame can still change and stops; a malformed part counts `malformed` and changes nothing else, a message past 4 a tick counts `flooded`, frames outside `last_taken + 1 ..= server_tick + max_lead` count out of window, a client-set `SYNTHESIZED` flag is cleared and counted, and repeats count as duplicates. `take(tick)` (consecutive ticks only) returns `TakenInput::Real` or `Synthesized`: the last real frame with edges cleared, aim assist zeroed and axes decayed by 0.75 a tick and flushed to zero once quantisation stops them moving (zero after 16 ticks from full scale), flagged and quantised. The target depth adapts: `0.5 + 2 · J` from the margin's jitter (gain 1/16) plus a late bump of 0.25 a late tick (at most 2.5, halving every 600 takes), held in 0.5 to 3 ticks, rising at once and falling 1/480 tick a tick. `timing_report` builds NETC-01's report. Tests: `tests/input_pipeline.rs` (19 tests: loss, out-of-window and hostile input, dedupe, late frames, synthesis, the adaptive target at σ = 4 ms, the sender's redundancy and acks, the worst-case MTU message of 699 bytes, the layout, and the clock and buffer closing the loop at 80 ms, where 94% of frames run at a scale of 1.0 with no late tick). `bench_input_buffer_150` measures 0.039 ms for 150 clients a tick in release (budget 0.05).

**Done (prediction and reconciliation, NETC-03, done).** A game declares its predicted components (`PredictedComponent: Replicated + Copy`, derived by NETC-12's `#[derive(PredictedComponent)]` or written by hand: `matches` with tolerances at least the codec's step, and optional `visual_error` and `body_pose`) and its systems once, in a `Prediction` (`add_system` before the physics step, `add_after_physics` after it), and the same lists run on the client and the server. Systems act on entities carrying `Predicted` and read input through `PredictionContext::input(world, entity)`. The client's `PredictionClient` installs a replication sink for the predicted components (both routes: values for entities it predicts go to the reconciler, the rest into the world), moves `Predicted` on the predicted timeline (at the change's `at_tick`; a late change starts at once and counts `late_ownership`), and each predicted tick runs the systems around `step_subset` over the predicted dynamic bodies and captures the ECS columns and a filtered physics snapshot into a ring sized to `netcode.max_rewind_ms` (16 slots at 60 Hz). `reconcile` compares each predicted entity's newest server state with the history at its tick; on a mismatch it restores that tick, writes the server values and `body_pose`, and re-simulates to the newest tick, and a state older than the ring (or ahead of it) snaps and drops the ring; a state inside the ring's window but from before the current history began is skipped, not snapped (NETC-28, next paragraph). `ReconcileReport` counts compares, rollbacks, ticks re-simulated, the largest visual error, mismatched components, `too_old`, `ahead`, `before_history` and `late_ownership`. It also gives `max_drawn_snap_m` (VER-05, done): the largest jump a correction made in a drawn pose, which is the correction less what the entity's `NetVisualOffset` took up; nothing in the engine reads it but the net soak, and it is not on the agent surface. `advance` takes clock sync's `PredictedStep` (a `Resync` drops the ring and requests full owned state). On the server, `PredictionServer` keeps `Predicted` on entities with `Owner` or `HostOwned` (the listen-server host's pawn, which takes the host's input and does not predict) and runs the lists around the server's physics step with each owner's input; `send_timing_report` and `take_timing_report` carry `ServerTimingReport` in the owner slot. Tests (`tests/prediction.rs`, one server and two clients on the loopback link, sphere pawns, a wall, the other pawn a kinematic proxy on each client, and an awake ball nothing predicts): re-simulation with no server change is bit-identical and leaves the ball alone; zero rollbacks on a clean link; 32 generated input scripts at 0% and 5% loss with jitter re-simulate bit-identically and settle to the server at wire precision; a scheduled vehicle entry and exit start and stop prediction at `at_tick`; late changes and late notices count; an old state snaps to the server; entities not predicted follow the server without being rewritten when unchanged; states from before an entry leave the prediction alone. The misprediction rows are reported: with a remote pawn pushing the owned one into a wall, the pushed client's 99th-percentile raw simulation correction is 6.6 cm, accepted by delegated review; the 5 cm bound is on visible snaps after smoothing (NETC-04, NETC-10's soak). Quantisation's long-term answer is an owner-lossless codec: REPL-25 (done) sends a `#[replicated(owner_exact)]` type to its owner bit-exact. `bench_resim_window` exists, ignored, not yet measured in release.

**Done (smoothing and first-time events, NETC-04, done).** The simulation snaps to each correction; only the drawn pose eases. `reconcile` sums each corrected entity's `visual_error` (translation and rotation) and adds it, reversed, to the render-only `NetVisualOffset`, so the drawn pose does not jump; `decay_visual_offsets(world, dt_s)` halves the offset every `half_life_ms` (50) on the render clock. Corrections under 1 mm are not drawn, and over `snap_distance_m` (2 m) the offset clears and the drawn pose snaps; `NoVisualSmoothing` entities (camera-attached weapons) never smooth. `PredictionContext::first_time_predicted` is false in re-simulation, so one-shot effects play once. In NETC-03's push scene, simulation corrections up to 6.7 cm move the drawn pawn by nothing at the correction and ease at most 3.7 cm a frame; with smoothing off the simulation is bit-identical. Nothing draws the offset yet: NETC-13 runs the decay on the render clock and has the transform extraction draw `NetVisualOffset::render`.

**Done (`#[predicted]` derive, NETC-12, done).** `#[derive(PredictedComponent)]` lives in `euc_netcode_macros` (L3, peer edge from `euc_netcode`, which re-exports it) and declares the `predicted` and `predict` attributes. A type carries one `#[predicted]` (`#[predicted(pose)]` takes `visual_error` and `body_pose` from the type's `PredictedPose` impl, `pose_error` and `pose_body`), and a field `#[predict(tolerance = t)]`. The derive writes `matches`: a field with a tolerance matches within it (`(p - s).abs() <= t`), every other field by `==`, and `#[reflect(skip)]` fields are not compared; an enum compares by `==`. The codec step comes from the field's `#[net]` keys through transport's key table (`(max - min) / (2^bits - 1)` for an `f32` sent with `range` and `precision` or `bits`; no other field has one). A tolerance on a field without a step, a quantised field without a tolerance, and a non-`Copy` type are compile errors; since REPL-25 (done) a quantised field also needs `#[replicated(owner_exact)]` on its type, and a tolerance may be below the step, since the owner gets the field exact (a game that predicts entities it does not own keeps tolerances at least the step for them). `derive(Reflect)` stores `predicted`, `predicted.<k>` and `predict.<k>` as foreign attributes, which REPL-25 reads. Tests: the derive matches the hand-written `tests/prediction.rs` impl on 20,000 generated pairs at the tolerance edges (`tests/derive.rs`), the macro's own errors (`euc_netcode_macros`), and `compile_fail` doctests for a tolerance below the step, a field without a step and a non-`Copy` type. NETC-03's scene (`tests/prediction.rs`) runs on the derived pawn; `tests/derive.rs` keeps the hand-written impl as the reference. A field whose own type quantises inside its `NetCodec` has no step the derive can see, so it compares by `==`; with `owner_exact` its owner gets it exact (REPL-25), so it no longer rolls back every tick.

**Done (kernel plugins, NETC-13, done).** `NetcodeClientPlugin` and `NetcodeServerPlugin` (`src/plugin.rs`) run netcode in the frame beside transport's and replication's plugins. The client's `NetReceive` callback (order 20) feeds the timing report to `ClockSync`, reconciles and asks the kernel for `wanted_scale()` through `PhaseContext::request_time_scale_nudge`; its `Tick` callback at `NETCODE_TICK_ORDER` (-10, before the world schedule) advances the predicted tick, asks the game's `InputSource` for one frame per predicted tick (never on `Hold`, when only kinematic proxies step) and predicts; `NetSend` (-20) sends the input message; `Extract` (-100) decays the offsets. The client's physics runs in `StepMode::External`, prediction `dt` is the unscaled `1 / rate`, and install refuses `Full` and rates that differ. The server buffers each input message with its arrival tick from `Packet.received_at`, takes each tick's inputs into `ServerInputs`, runs the prediction systems in `netcode.server.before` and `netcode.server.after` around `physics.step`, and writes the timing report before `NetSend`. Corrections are drawn through physics' render-only `VisualOffset`, kept on predicted entities beside `NetVisualOffset` and settled to zero by an allocation-free `VisualDecay`; `euc_char_render` extracts the drawn pose. Reconcile warns once (debug) when two components of one entity carry its pose.

**Done (drawn-pose readers, NETC-15, done).** Presentation reads `euc_physics::drawn_transform`: the camera rig moves its shoulder and eye by the followed pawn's drawn offset (`euc_gameplay`'s `frame_rig`, so tick and per-frame presentation both), shots still leave from the simulated eye; `euc_audio_world` places the listener and every emitter at its drawn pose; `euc_vfx` moves cosmetic effects with their target's drawn pose, while an occluding effect keeps the simulated pose its gameplay volume has (VFX-11); `euc_lighting` extracts point, spot, area and directional lights at theirs. `drawn_transform` now takes the offset of the nearest of the entity and its `ChildOf` ancestors (up to 16 links), moving a child rigidly with the ancestor, the offset's turn about the ancestor's position, so a socket, a light or an emitter on a smoothed pawn is drawn with it; only an entity whose own pose is smoothed has an offset (`PredictedComponent::CARRIES_POSE`, `#[predicted(pose)]`), so an owned weapon and a `NoVisualSmoothing` camera-attached one are drawn with their pawn. Audio's Doppler takes its speed from the simulated pose. The rule: cosmetic presentation reads `drawn_transform`; movement, AI, physics, hit registration and anything that shows gameplay state (occluding smoke, hit volumes) read `WorldTransform`.

**Done (predicted spawns and despawns, NETC-14, done).** A prediction system spawns with `PredictionContext::spawn(world, by, key)` under a key gameplay derives (unique per owner within the rewind window; GAME-13 packs the input tick and a slot). On the server that spawns an entity carrying the replicated `SpawnKey` (games register it with replication on both sides) and `by`'s `Owner` or `HostOwned`; a second live spawn with the same owner and key is refused with a warning. On a client it spawns a local entity with `Predicted` and `PredictedSpawn { key, tick }`. When the server's entity with that key arrives owned by this client it waits out of prediction until the next `reconcile`, which adopts the server's entity in the copy's place (NETC-16, below), so the two are never predicted or drawn together; the local entity goes, and `ReconcileReport::spawns_matched` names both so presentation can move what it attached (long term replication keeps the local entity; NETC-07). Without that history the server's entity takes the copy's predicted components. A predicted spawn is matched only by its key, never its `Entity`: a rollback past it takes it out of prediction and re-simulation's spawn under its key brings the same entity back, so handles, children and effects survive corrections; one the server never spawns is despawned when its tick leaves the window. `PredictionContext::despawn` despawns at once on the server; on a client it swaps `Predicted` for `PredictedDespawn { tick }`, so the entity leaves prediction queries (and ownership updates leave it alone), and the server confirms by despawning it. A server state at or after the despawn tick overrules it: the entity is predicted again and re-simulated from that state. A rollback to before the despawn tick undoes it, and a local spawn despawned this way goes when the tick leaves the window. The entity stays in the world meanwhile, so presentation filters `Without<PredictedDespawn>`. `PredictionStats` counts `spawns_confirmed`, `spawns_expired` and `despawns_overruled`. Netcode gives spawned entities no body. Tests in `tests/prediction.rs`: `a_predicted_shot_is_confirmed_by_its_key`, `one_own_shot_per_key_on_every_step`, `a_shot_the_server_never_spawns_is_removed_after_the_window`, `a_rollback_past_a_predicted_spawn_keeps_its_entity`, `a_predicted_despawn_the_server_overrules` and `the_server_refuses_a_second_spawn_under_one_key`.

**Done (spawn key packing and server state ticks, GAME-38, done).** `SpawnKey::pack(tick, slot)` puts the input tick's low 24 bits above an 8-bit slot (about 77 hours at 60 Hz before it wraps, far past the rewind window) and `SpawnKey::unpack` splits a key again; gameplay packs the slot (GAME-38: `weapon_slot << 5 | pellet`). `reconcile` gives each predicted entity it compares a `ServerStateTick` with the tick of that server state and its outcome (`Matched`, `Corrected` or `Snapped`), so gameplay can decide what it predicted up to it (GAME-38's prediction keys); it is not predicted state. Tests: `spawn_key_pack_round_trips` (in `spawn.rs`), and `reconcile_labels_each_server_state` (in `tests/prediction.rs`: a clean link labels every state `Matched`, late input gives `Corrected` states only on steps that rolled back, and a 50 ms window labels every state `Snapped`).

**Done (a predicted spawn's wait covers a resend, NETC-48, done).** A predicted spawn waits for its server entity until the server has been heard `PredictionClient::spawn_wait_ticks` past its key: the history ring, or one resend past the round trip (`rto + srtt`, in ticks) when that is longer, capped at `SPAWN_WAIT_MAX_MS` (2 s) so a spawn that never comes still goes. The client plugin sets it each receive from the server connection's stats (`note_link`); transport's `TransportStats::rto_ms` (new) is the reliable unit's resend timeout. Tests: `tests/plugins.rs` `a_predicted_spawn_outwaits_one_resend_on_a_long_route` (100 ms each way, 10% loss: the ring's window would expire 2 copies, the wait none) and `a_predicted_grenade_keeps_one_body_on_a_lossy_link` (a copy expires exactly when its server entity was not on the client the wait past its key: on its 60 ms route one resend lands within the ring, and the 2 that expire needed several resends or waited behind a lost older message, 31 and 49 ticks late). That second test's Done-when was `expired == [0, 0]`; it still expires `[1, 1]`, one copy a client, for that reason: no wait sized from one resend covers several, and a longer one would keep a copy whose spawn never comes. The review accepted the deviation (`reviews/p4m-b8a-pr691-review.md`, ruling (b)). The wait's bounds are pinned by `reconcile.rs`'s `the_spawn_wait_is_at_least_the_ring_and_at_most_the_cap`: the ring with no sample, never below it, and the larger of the ring and `SPAWN_WAIT_MAX_MS` in ticks far over the cap. The client's own RTO and round trip toward the server stand in for the server's resend of the `Spawn`, since both ends share the path.

**Done (adopting matched spawns, NETC-16, done).** When the server's entity for a predicted spawn arrives, `reconcile` compares its newest state with the copy's history at that state's tick. If they match, it adopts the server's entity in place with no rollback: the entity takes the copy's predicted components, the local components the game names with `Prediction::carry::<T>()`, and the copy's values in every history slot (`euc_ecs`'s `ColumnSnapshot::rebind`). Before the copy goes, on adoption and on the rollback path, its children are re-parented to the server's entity and its visual offsets move there, so attached effects survive and the drawn pose does not jump. Adoption needs every predicted component the copy holds compared at that tick. The copy goes, and no handle to it stays in the ring. A state that differs re-simulates from the tick before the spawn and writes the server's state at its tick. So does a spawn with nothing to compare: a body, or a state outside the ring. The sink also keeps the values of a server entity waiting on its copy (`Unspawned`) with their tick, and a match waits for such a state while the copy stays in the window. `PredictionStats::spawns_adopted` counts adoptions. The server's `spawn` makes an owned spawn `Predicted` at once, as the client's copy is, so both sides step it from its spawn tick. The `Entity` still changes at a match, until NETC-07's map rebind. Tests: on a clean link every shot is adopted with zero rollbacks and the history is the server entity's; a skewed server shot rolls back once per match. In `euc_gameplay_net`, an automatic projectile weapon at 600 rounds a minute never rolls back.

**Done (interpolation of remote entities, NETC-05, done).** A game registers each component remote entities are drawn with through `Prediction::interpolate::<T>()` (a `PredictedComponent` that also implements `Interpolated`: `interpolate`, `extrapolate`, and `pose`, written by hand with `hermite` and `lerp_angle`, or with `#[derive(Interpolated)]` since NETC-17). The prediction sink's non-predicted branch pushes every value it gets for such a component, changed or not, into the entity's `InterpolationBuffer<T>`: a ring of 8 states with tick and arrival, in tick order, which never allocates. The client plugin keeps an `InterpolationClock` world resource: render time advances on the real frame time (`NetReceive` order 5, before replication's receive), never on the dilated tick clock, and server time is the newest server tick heard, averaged against its arrival. In delta mode replication sends an entity only when it changed, so a still entity's buffer stops advancing and the sampler holds it at its newest state (counted as `held`); taking a pawn back from the client eases its drawn pose from its last predicted draw. The delay targets 1.5 send intervals plus 2σ of arrival jitter within `interp_delay_min_ms`..`max_ms` (16..100); it grows to the ceiling within 100 ms while starving and shrinks by 2 ms a second when healthy, and render time never goes back. A frame starves when render time passes the newest server tick heard; an entity past its own newest state (replication sends only changes, so a still entity's state stays put) is extrapolated by its velocity, capped at `extrapolate_cap_ms.pawn`, and counted in `extrapolated`, not as starvation. `InterpolationStats` counts frames, starved frames, samples, extrapolated and capped samples, and `render_tick()` is the fractional server tick being drawn (NETC-06's view time). The simulation keeps the newest server state (the proxy's `WorldTransform`); at `Extract`, after the decay, `PredictionClient::interpolate` draws each remote entity at render time through physics' `VisualOffset`, with any `NetVisualOffset` on top, so presentation's `drawn_transform` shows the interpolated pose and movement, physics and hit registration read the newest. An entity the client starts to predict loses its buffer and eases from where it was drawn; one it stops predicting eases from its last predicted draw; a server entity waiting to replace a predicted spawn is not drawn. `euc_gameplay_net` interpolates `NetPawn` and `NetProjectile`, and gives other players' projectiles a `WorldTransform`. Tests: on `cross_continent` for a minute, 0.14% and 0.03% of frames starve (budget 1%), and the drawn path is about 10× smoother than the newest-state path; a 300 ms outage starves 16 frames and takes the delay to 100 ms within 5 frames; taking over a remote pawn does not move its drawn pose; in `euc_gameplay_net` remote pawns and projectiles are drawn on the server's path at render time; steady interpolation allocates nothing; `bench_interp_450` measures 0.094 ms for 450 entities in release (budget 0.15 ms). Still open: per-class delay multipliers and caps, blending out extrapolation error over 150 ms, and a swept check of extrapolation against static collision. The input message carries each frame's view lag, which holds the interp delay (NETC-06).

**Done (lag compensation and hit verdicts, NETC-06, done).** The input message is `euc.netcode.input` v3. Part A: each frame carries its view lag, how far its tick is ahead of the render tick it was made at, in 1/16 ticks (see Data formats), so a build at v1 is refused at connect. The server's `ServerInputBuffer` keeps the lag with each frame, and `taken_view_time(tick)` gives the view time. `LagCompensator`, a server resource, checks each connection's view time once a take and puts a `ShotView` in `ServerInputs::views`, which prediction systems read through `PredictionContext::shot_view`. The lag is clamped to a ceiling from what the server measures, `(srtt + 2·rttvar + interp_delay_max) · hz + arrival lead + slack`, with the lead held within the server's buffer target plus a tick; after 16 samples it is also kept within a band around the connection's average, `± (k · deviation + slack)` (`netcode.view_time_deviation_k` 2, `netcode.view_time_slack_ticks` 1). Both clamps are counted, overall and per connection (`ConnectionViewStats`, for anti-cheat), never rejected. A lag past `netcode.server_rewind_ms` (350 ms, the server's window and the favour cap; `netcode.max_rewind_ms` now sizes only the client's prediction history) rewinds to the window's oldest tick, so the shooter must lead. A frame with no view time traces the live world before the warm-up and uses the connection's average lag after it. `view_at(physics, tick, view)` maps the server tick onto physics' step count and returns the owned `RewoundView`, or `NoRewind` or `OutsideRewindWindow` (which carries the view's whole tick). The server plugin refuses physics with less rewind history than the window. Gameplay's pawn capsule is hit-relevant, and `euc_gameplay_net` traces each client's hitscan shots in its rewound view through `euc_gameplay_weapons::HitscanView`, counting a live fallback when none can be built. Tests: `tests/lagcomp.rs` (a strafing target, a backtracked view, the window, destroyed cover), the ceiling and drift unit tests, and `euc_gameplay_net`'s `the_server_traces_client_shots_where_the_client_saw_them` and `a_client_that_stops_sending_view_times_is_still_rewound`. Part B: each frame also carries its hit claims (`ShotClaim`: weapon slot, shot number, target `NetEntity`, hit zone, origin offset in centimetres; at most 4 a frame, on the newest 3 frames of a message), which the client's prediction pushes into `ClaimOutbox` and the server reads through `PredictionContext::hit_claims`. The client traces each shot at the drawn poses (`trace_hitscan_drawn`, `DrawnBodies`: bodies with a `VisualOffset` and their `ChildOf` descendants, such as hit-zone colliders; others at their live pose); hit-zone colliders are hit-relevant (`hit_zone_collider`, `gameplay.hit_zones`), so the server rewinds them, and the aim solve's target point is traced where the shooter saw the world (`solve_aim_with`: drawn poses on the client, the `HitscanView` on the server). The server traces every shot itself; `HitVerdict::judge` compares the claim with that trace (`Confirmed`, `Adjusted`, `Miss`, `ServerOnly`, `Rejected(TooOld | OriginMismatch | NoHit)`, the origin within `netcode.claim_origin_tolerance_cm`, 50, not read yet), each shot judged once, and `HitResolved` carries the verdict with the rewind; `VerdictCounts` are kept overall and per connection, with shots that came without a claim, claims that matched no shot (`unmatched`, a disagreement) and claims judged before the warm-up (`warmup`, apart). Damage always comes from the server's trace. Where this differs from the API sketch below: a claim carries no view time, fire time, direction or seed (the frame and the server's own step give them), and `ServerOnly` is its own verdict. Physics keeps 48 ticks of rewind history by default. Tests: `tests/hitreg.rs` in `euc_gameplay_net` (a 4-player CI cut with strafing, turning targets at 100% agreement, a strafing head confirmed in the head zone, a claim judged once under 10% loss, and the ignored 16-player suite at 60, 100 and 150 ms round trips at the default window).

**Done (the server's hit trace for anti-cheat, ACHT-05, done).** `HitResolved` carries `trace: Option<HitTrace>`, server-local and never sent: for a `Confirmed` or `Adjusted` hitscan hit with a target, the time the shot's rewound view stood at after the clamps (`LagCompensator::rewound_time`, the time `view_at` rewound to, so a clamped view is the one used), the shot's origin, where it hit, the shooter's pawn, the entity hit and the weapon's bullet layers; `None` for every other verdict. Projectiles send no `HitResolved`. The agent surface's hit rows show it as `trace`. Anti-cheat's line-of-sight sampler reads it. Test: `the_rewound_time_of_a_clamped_shot_is_the_view_it_used` in `tests/lagcomp.rs`.

**Done (projectiles, favour cap and cover rule, NETC-07, done).** The favour cap is `netcode.server_rewind_ms` for hitscan and projectiles alike. A client's projectile aims in the shooter's view and keeps its shot's rewind for its whole flight (`ProjectileRewind`, server only): each server step sweeps the live world without the hit-relevant movers (physics' `QueryFilter::skip_rewound`) plus a view that far behind the newest recorded tick (`LagCompensator::view_back`), the nearer hit winning; the client sweeps its drawn poses, the same distance behind. Movers that are not hit-relevant are swept live (and, since NETC-17, traced at their newest pose on the client). Each drawn body is cast alone (`QueryFilter::only`). The cover rule (`netcode.cover_grace_ms`, 0 = off, at most `server_rewind_ms`, refused at install past it) refuses a hit with no damage, as `Rejected(TargetInCover)`, when the shot was rewound further than the grace and the target was in full cover at every tick of the last grace: every ray from the eye (the shooter's at the input tick; for a projectile, where it started its impact step) to the target's collider centres blocked by fixed geometry, including hit-relevant cover destroyed since; movers never count (known limits: NETC-18's note). Its views are built once a tick and shared (`CoverViews`); each shot and target is checked once. `TargetInCover` is counted per connection and left out of agreement; projectile hits are counted apart (`projectile_hits`, `projectile_in_cover`). A predicted spawn expires once the server is heard a window past its tick, so a long round trip no longer expires a genuine spawn. Tests: `tests/cover.rs` in `euc_gameplay_net` (a hitscan shot and a rocket at a target moved behind a wall, refused with no damage, and hitting with the rule off), the cover unit tests and `bench_cover_rule_16` (40 rays, 0.03 ms a tick), three projectile sweep tests in `euc_gameplay_weapons`, a view time between ticks kept in the band and confirmed in its zone, and a spawn at a 320 ms round trip confirmed. The view time at the trigger press and the review's follow-ups are NETC-18's (below).

**Done (interpolated components nothing predicts, NETC-17, done).** `Prediction::interpolate_only::<T>()` registers a replicated `Interpolated` type that remote entities are drawn with and nothing predicts (doors, props, NPCs, animation state); netcode's interpolation sink, installed after the prediction sink from the final, disjoint name lists, writes it as replication would, pushes every state into the entity's `InterpolationBuffer<T>`, and for a type with a pose puts the newest pose on the `WorldTransform` and body (`PoseApply::Netcode`, or `PoseApply::Game` when the game does it). The same sampler and `InterpolationClock` draw it: one delay for every interpolated type (a future per-class delay never applies to a hit-relevant class), a pose through `VisualOffset`, and a type without a pose as `Drawn<T>` (`drawn_or::<T>` gives it or `T`); a type with a pose draws its other fields at their newest value. `#[derive(Interpolated)]` blends each field by its written type (linear for floats, vectors and positions, slerp for `Quat`, step for `bool`, integers and `char`) or its `#[interpolate(linear | step | angle | hermite = v | phase = N)]`, and refuses any other type without one; `#[interpolated(pose)]` takes the pose from `InterpolatedPose`. The client traces at the drawn pose only bodies with a hit-relevant collider, which the server rewinds; others at their newest pose. A hit-relevant NPC is rewound with no server change. Tests: a door, an NPC and animation state on `cross_continent` drawn on the server's path at render time; a type registered both ways in either order goes only through the prediction sink; the derive's output and errors; a hitscan at a moving NPC's drawn pose confirmed 45 of 45 times, and 23 of 45 when the client ignores its drawn pose. Still open: moving `NetPawn` and `NetProjectile` onto the derive, and `AnimNetState` (ANIM-08).

**Done (interpolation follow-ups, NETC-46, done).** On the plan the delegated review ruled (`reviews/p4m/netc46-plan.md`). *Settings:* the client plugin reads `netcode.interp_delay_min_ms`, `netcode.interp_delay_max_ms`, `netcode.extrapolate_cap_ms.pawn` and `.vehicle` live (`NetcodeConfig::apply_settings`, `NetcodeClient::apply_settings` onto the world's `InterpolationClock`), each clamped to its declared range and the ceiling raised to the floor. *Classes:* `Prediction::interpolation_options::<T>(InterpOptions { class, delay_multiplier })` puts a type on `InterpClass::Pawn` (the default) or `Vehicle`, each running on past its newest state for its own cap. *The multiplier* is set in code only, 1 to `MAX_DELAY_MULTIPLIER` (4): the type is drawn `delay × multiplier` behind the server. Lag compensation rewinds every hit-relevant entity to the shooter's one view time, so the multiplier is refused for a type declared `Prediction::hit_relevant::<T>()`, in either order, and the sampler draws any entity whose own `Collider` is hit-relevant at 1, decided on every draw (the collider flag is the authority), counting each such entity once in `multiplier_refused` and warning once per type. A multiplied type's buffer keeps `buffer_states(m)` = 8 × ⌈m⌉ states (at most `MAX_INTERPOLATION_STATES`, 32), allocated once at the entity's first state, so the multiplied delay spans as many states as the plain one: its memory per entity is `(16 + size_of::<T>()) × states` bytes (32 states of a 16-byte state, 1 KiB), against 8 states for every other type. The client plugin refuses `interp_delay_max_ms × the largest multiplier` past `max_rewind_ms`, and past any multiplied type's buffer at the worst case of a state every tick, `(states − 1)` ticks (review R2); a live ceiling is held below both bounds, each hold counted in `delay_max_clamped`, and a draw whose full buffer's oldest state is still newer than its multiplied render time is held at that state and counted in `multiplier_clamped`, never silently. Whether an entity's multiplier was refused is kept on its buffer and goes with it. *Blend-out:* when data resumes after a run-on, the gap between the last drawn pose and the new sample is blended out linearly over `EXTRAPOLATION_BLEND_S` (150 ms, a constant), counted in `blend_outs`. *Sweep:* a run-on is swept from the newest state to the extrapolated pose against static colliders only (`SceneQuery::sweep_statics`), with the entity's collider shape built once (a sphere, capsule or box as it is; a box bounding a cylinder or hull; a mesh, or an entity with no collider, is not swept), and stops 2 cm short of a hit (`blocked`). A shape resting on a surface slides along it. Steady interpolation casts nothing; a frame casts at most `MAX_EXTRAPOLATION_SWEEPS` (32), and an entity past that holds its newest state (`sweeps_over_budget`). The sweep is visual only. *Seeding:* the reconciler keeps the last 8 server states of each interpolated predicted entity (never predicted ones), and an entity that leaves prediction starts its buffer from them (`seeded_states`), so its first draw interpolates along the server's path. *Afterimages:* `Prediction::linger::<T>()` opts a type in; a remote proxy of it that despawns, through either sink, leaves a local entity with `Lingering { until_tick }`, its buffer, `WorldTransform` and `VisualOffset` and only the draw components `Prediction::linger_carry::<C>()` names, never a gameplay, replicated or physics component and never a `NetEntity` mapping. It is drawn until render time reaches the despawn tick (at most the largest class delay past spawn), at most `MAX_AFTERIMAGES` (64) exist (the oldest ends early, counted), and all are removed on a resync, while the client has no connection, and by `clear_afterimages` on a level unload. Each opted-in proxy's despawn yields exactly one `RenderDespawn` in the `Afterimages` inbox, at render time, which a game plays its impact cue from. `euc_gameplay_net` declares `NetPawn` hit-relevant and opts `NetProjectile` in. Tests: `tests/interp_followups.rs` (one per item, both refusal orders, the sweep budget, the afterimage's components, cap and clear), `tests/plugins.rs` (live settings, the seeded hand-back, afterimages through both sinks end to end), `tests/alloc.rs` (extrapolation and its sweeps allocate nothing); `bench_interp_extrapolating_450` reports the all-extrapolating cost beside `bench_interp_450`.

**Done (view time at the trigger press, NETC-18, done).** A shot's view time is the render tick on screen when the player pressed, not when the tick's frame was built: with several frames drawn a tick, the frame on screen at the press can be most of a tick older. The client plugin inserts `PressViews`, a fixed ring of 8 presses (`PRESS_VIEWS`) that never allocates; `PredictionClient::interpolate` sets its drawn render tick at each `Extract`, and the game's input pump stamps each press as it handles it with `PressViews::record(button)`. Netcode has no engine-owned input pump, so a game that never calls `record` keeps the per-frame view and counts each fire press in `PressStats::unstamped_presses` (with one debug log). `NetcodeConfig::view_press_buttons` is the mask of buttons whose press takes its own view (game wiring, not a setting; `euc_gameplay_net`'s `NetIntent::press_buttons()` gives the fire and melee buttons, and a bit past the input schema's buttons is refused at install). When the tick's frame has a press of a masked button (a rising edge, or the button down where the last frame had it up), the first recorded press of one gives the frame's view lag, so two masked buttons pressed in one frame share it; the view lag still goes through the server's band and ceiling, and the wire is unchanged (input v3). For that tick's prediction, `PredictionClient::begin_press_view` poses each remote interpolated entity at the press render tick by swapping its `VisualOffset` for its offset at that tick (`Sampler::offsets_at`), and `end_press_view` restores it right after the advance, so the client's drawn trace and the server's rewound view are one moment; re-simulation runs in `reconcile`, outside the press view, and the drawn trace runs only on the first prediction. Deviation from the plan: the press poses go through `VisualOffset` rather than a `PressPoses` resource read by `DrawnBodies`, so `DrawnBodies` is unchanged. From NETC-07's review: the cover views are dropped at the end of each server tick; a projectile's cover check takes whatever it hit (a hit zone's owner or the entity) as hitscan's does, without a `NetId` requirement; a refused projectile hit's `ShotImpact` names no target (`ImpactAuthority::Refused`); physics' `QueryFilter` is `#[non_exhaustive]`; `hitreg.rs` leaves `in_cover` out of its sums; the statics limit is physics' PHYS-20; the projectile that flies live at the minimum `physics.rewind_ticks` stays a documented limit. Tests: in `euc_gameplay_net`'s `tests/hitreg.rs`, a client drawing 4 frames a tick taps fire in the first frame after a tick while aiming 3 cm inside the trailing edge of a strafer's head, and 45 of 45 shots are confirmed in the head at 60 and 150 ms round trips with every press used, none unstamped and no view clamped; ignoring the press (or skipping `begin_press_view`) gets 10 of 45; `tests/cover.rs` checks the refused rocket's impact names no target; `tests/alloc.rs` takes a press every frame with 64 remote entities posed and allocates nothing; the install refuses a mask past the schema; `bench_cover_rule_16` with ten hit-relevant colliders a pawn casts 292 rays in 0.32 ms a tick (release, this container).

**Done (agent surface and net captures, NETC-08, done).** Captures: the client plugin keeps a `NetCapture`, a ring of fixed 4 KiB slots (`CAPTURE_TICK_BYTES`) sized by `netcode.capture_seconds` (10 s by default, 0 = off, at most 30, read live through `NetcodeClient::apply_settings`; a change reallocates the ring once and the same length never does; at 0 there is no ring and nothing is recorded). Each predicted tick records, without allocating: the tick; the clock-sync sample (lead, lead target, dilation scale, server-tick estimate); the input frame as the wire encodes it; the last `ReconcileReport`'s counts and largest position error; the client's predicted components at that tick, as replication's codec writes them, keyed by net id and component name hash (`name_hash`, FNV-1a); and the server states the reconciler compared since the last record, kept at reconcile time. A tick whose states do not fit its slot keeps whole entries and is flagged truncated. A record is flagged `RECORD_SNAP` when the reconcile before it corrected more than `netcode.snap_distance_m`, and `NetcodeClient::snap_seen(clear)` reports whether any such tick happened, for a game's bug-report flow to read; nothing attaches a capture automatically. `NetcodeClient::capture(seconds)` returns the file: the magic `MNETCAP\0`, version 1, then one zstd frame (level 3, through `euc_compress`) of a header (tick rate, input schema hash, build version of at most 64 bytes, the component name table, first and last tick) and the records, oldest first. `read_capture` decodes it to a `CaptureFile`, and `CaptureFile::dump` gives one text line a record. A capture holds no connect token, session or derived key, user or account id, address, port, connection id or packet header, and the engine never sends one anywhere: uploading one, and asking the player first, is the game's bug-report flow. Recording costs 3.2 µs a tick in release for the two-pawn duel (this container). Agent surface: `NetcodeSurface` (`src/surface.rs`, behind the new `tools` feature, which `euc_engine_mcp` enables and registers with nothing attached) takes the clients, servers (`NetcodeServerPlugin::handle()` gives a `NetcodeServer`) and endpoints a host runs by name, and answers `netcode_clock`, `netcode_buffers`, `netcode_prediction`, `netcode_hit`, `netcode_inject_latency` and `netcode_capture` (table under Agent surface); each refuses with `not_found` when nothing of its kind is attached. `netcode_hit` reads a hit log the server keeps only in a `tools` build (`HIT_LOG_TICKS` 120 ticks of up to `HIT_LOG_ROWS` 32 `HitResolved` rows, dropped rows counted), so a shipping server has neither the log nor the surface. `netcode_inject_latency` needs agent surface's new `net.simulate` permission and exists only in a `tools` build; it sets an attached endpoint's conditioner to a transport profile and answers `applied: false` when the endpoint has none. `netcode.hitreg_scenario` is NETC-19. Tests: `tests/plugins.rs`: the scripted duel's capture matches its decoded golden (`tests/golden/duel.mnetcap.txt`, `EUC_BLESS=1` rewrites it), a second duel gives the same, its predicted states equal the client's history, and neither the file nor the decoded body holds the duel's keys, sealed token, join data, addresses (both byte orders and as text) or connection ids; `capture_seconds_is_read_live`; with `tools`, the surface's contract, refusals with nothing attached and without a permission, and every tool read from a running duel; without `tools`, `a_build_without_tools_keeps_no_hit_log`. Unit tests: a compressed round trip that keeps the last seconds, a tick past its slot, a resize, and bad files refused. `tests/alloc.rs`: 1200 records allocate nothing, and at length 0 nothing is recorded. `euc_engine_mcp`'s contract test lists the six tools and each refuses with `not_found`.

**Done (hit-registration scenarios as an agent tool, NETC-19, done).** `netcode_hitreg_scenario` (`{scenario, profile?, tick_hz?, players?, phase?, max_ticks?, budget_s?}`, `net.simulate`) runs a hit-registration scenario headless. Netcode owns the tool and the `HitregRunner` trait (`HitregRequest`, `HitregReport`, `HitregError`); the suite lives a layer up, in `euc_gameplay_net`'s `hitreg::HitregScenarios` behind its new `tools` feature, which `euc_engine_mcp` attaches with `NetcodeSurface::with_hitreg`. The surface checks the call before a runner sees it: a transport profile by name (default `good_wifi`), 60 or 128 Hz, and the spec's gate, 128 Hz with more than 48 players refused unless `phase` is `"P7"`; `max_ticks` (default 660, at most 3,600 server ticks) and `budget_s` (default 120 s of wall time) bound each run, and a run stopped by either reports `truncated`. Each run builds its own server, clients and loopback network (`euc_gameplay_net::harness::Scene`, the scene the crate's tests share, moved from `tests/common` into the library under `tools`), and never touches a session the host has open. Scenarios: `strafe_chest` and `strafe_head` (pairs of shooters and strafing, turning targets, as `tests/hitreg.rs`) and `press_between_frames` (NETC-18's four frames a tick); 2 to 16 players, even. The scenarios run at 60 Hz: 128 Hz past the gate answers "not supported yet" until the tick-rate handshake. The report gives the agreement, the verdict counts summed and per shooter, the 99th percentile of the server's rewound-view build per client shot in µs (wall time on the host's shared cores, from a `RewindTimings` ring the runner inserts; the simulation never reads it), and up to 16 disagreement samples carrying connection ids, entity bits, shot numbers and verdicts only. Tests: in `euc_gameplay_net/tests/hitreg.rs`, the runner's verdicts equal the same scene run directly, with the timing on and off, and its timing is reported; a run capped at 90 ticks or with no budget is truncated; unknown scenarios, odd or too many players and 128 Hz are refused. In `euc_netcode/tests/plugins.rs`, the surface keeps the P7 gate (the runner never sees a refused call), the profile, tick-rate and tick-cap checks, and the permission. `euc_engine_mcp`'s contract test runs a capped scenario and the gate. The existing hit-registration, cover, NPC, fire, pawn and projectile tests run unchanged on the moved harness.

**Done (input counters for anti-cheat, ACHT-04, done).** `ServerInputs::stats` holds each
connected client's cumulative `InputBufferStats` after the tick's take. It is updated in place and
an entry goes when its client leaves. `InputBufferStats::resync_reports` counts timing reports
whose margin was at least `RESYNC_ERROR_MS` off the target, the server's view of a client resync;
anti-cheat restarts its warm-up when it grows.

**Done (validation limits, GAME-14, done).** `euc_netcode::limits` holds the server's bounds on predicted actions, inside the fence in Crate(s): `MovementEnvelope` (horizontal, up and down speed, horizontal acceleration) per movement-mode code, and `FireLimits` (rounds a second, `min_interval_ticks` rounded down, burst, pellets, spread range, reload ticks) per wire weapon id, in the `ValidationLimits` resource with a `generation` that bumps on any change and `check_coverage`, which names missing modes and weapons for a match start to fail closed on. `NetValidation` on a pawn holds its own envelopes; a decrease keeps the previous ones in force for a hold the filler gives (the movement's stop time). Both are server-only, never replicated, in ordered containers. `euc_gameplay_net` fills them; a game with its own movement fills them itself (the module docs show how). The ticks `NetValidation` takes and answers in (`new`, `update`, `holding`, `changed_tick`) are server ticks, `ServerInputs::tick`, the tick the host passes to anti-cheat (ACHT-02, C1).

**Done (server record, ACHT-02, done).** `euc_netcode::record` holds the server's record of its own simulation for predicted actions, inside its own fence (Crate(s)). `ServerMotion { tick, feet, mode, discontinuity_tick }` on each networked pawn is written by `euc_gameplay_net` after the step and gameplay's respawns, on `ServerInputs::tick`; `discontinuity_tick` is a stamp, not a per-tick flag, so a reader with a cadence above 1 cannot miss an outside move (`discontinuity_since(after)`). `FireBucket` on each server weapon is spent once per server shot (pellets count as one): capacity `burst.unwrap_or(1) + 1`, the first spend fills it, it refills at `rounds_per_s` by server tick, and a shot passes with `FIRE_SLACK_S` (1 ms) of refill in hand, so the weapon step's carried cooldown never overdraws it; it counts `spent`, `overdrawn` and the last overdraw's tick. `ServerRecord` (a resource) lists the pawns and weapons with a record, sorted. `HitRejectReason::FireRate` rejects a claim on a shot that overdrew its bucket; `VerdictCounts::fire_rate` counts it, in `claims()` but not in the agreement share. `MovementEnvelope` gains `step_up_m` and `snap_down_m`, per-tick displacement bounds for grounded modes (0 otherwise), so a stair or the ground snap is not read as speed. Tests: the unit tests in `record.rs`, and `euc_gameplay_net`'s `tests/fire_bucket.rs` (every fire mode at 60 to 3,600 rpm, 60 and 128 Hz, held and tapped: 0 overdraws).

**Done (visibility inputs, ACHT-03, done).** `MovementEnvelope` gains `jump_apex_m`, the highest a pawn's feet rise in a jump from standing in that mode (`f32::MAX` when unbounded), which `euc_gameplay_net` fills from the movement params' `jump_height` for every mode a jump starts from or carries through; `ServerMotion` gains `eye_height_m`, the pawn's eye above its feet from `euc_gameplay::eye_of`; `ServerMotion::view_side_m`, the third-person camera's shoulder offset (0 in first person); `ServerMotion::noise_radius_m`, the gait's footstep radius while the pawn moves on the ground (GAME-42); and `FireBucket::last_tick` names the last tick a weapon fired, which `FireBucket::note_shot` records for a weapon with no fire limits. Anti-cheat's visibility policy reads them to size its margins and to keep a shooter heard.

**Done (local seats, BEH-10).** `LocalSeats`, installed by the server plugin, lists the server's own seats (sorted, with `open`, `close` and `take_left`), and `bots_to_fill` turns `ai.bot_fill` into a bot count. The take still clears `ServerInputs` and fills it for transport connections; the game puts each seat's frame in `by_connection` from the world schedule before `netcode.server.before` (`euc_gameplay_net`'s `gameplay_net.bot_frames`), so a bot is stepped, fired and recorded by the one server step, with no view, claims or stats. The input buffer clears a client-set `BOT` flag and counts it (`InputBufferStats::bot_flags`): only a seat makes bot frames.

**Done (pushes in the record, ACHT-11).** `ServerMotion::pushed` is the running total of the pushes out of overlaps that the pawn's own steps made, in metres. A reader judging speed takes the difference between two samples off their feet's. NETC-20 (below) put the server's pawns at their step's pose.

**Done (a server pawn at its step's pose, NETC-20, done).** The server's `netcode.server.before` (the pawn and weapon step) runs before `physics.pose_colliders` and so before `physics.sync_in`, as a client's prediction runs before its world schedule; `netcode.server.after` stays between `physics.step` and `physics.sync_out`. Before, `sync_in` gave a stepped pawn's kinematic body the previous tick's pose as its target, so during the step other pawns were two ticks old, rewind slot N held the pawn at N-1 (and a turning pawn's head at N-2 on the ticks `sync_out` wrote the older pose back), and everything after the step saw N-1. Now the body, the hit zones posed after `physics.pose_colliders` and rewind slot N hold the step's pose for N, and `SERVER_AFTER`, interest and anti-cheat's live line of sight see N. Live queries in the step see the world as the last physics step left it: every other pawn where rewind slot N-1 holds it (`PredictionContext`'s doc). `euc_gameplay_net` pins `gameplay_net.publish_rigs` between `gameplay.movement` and `netcode.server.before`, so the step reads the rig it read before. A body the step spawns is created at this tick's `sync_in`; netcode asks physics to hold it out of this tick's step (`PhysicsWorld::hold_first_step`), so it is first stepped the tick after its spawn, as before and as on the client. (A sentence here said a client's prediction of such a body ran two steps behind the server's; that measured a fault in the test scene. NETC-22 below has the corrected account.) Tests: `euc_gameplay_net`'s `tests/server_pose.rs` (the rewound capsule and head in slot N and the transform after `sync_out` against `NetPawn(N)` within 0.1 mm and 1e-4 rad on every tick of a strafing, turning target, worst 0.2 µm; a live ray in the step hits the target's leading edge at N-1 and misses it at N; two pawns walking into each other move the same in either spawn order; the server and client order), and `euc_netcode`'s `a_predicted_spawn_with_a_dynamic_body_is_first_stepped_the_tick_after` and the server order test (`tests/plugins.rs`). The existing hit-registration, projectile, cover, visibility and anti-cheat numbers are unchanged, because those checks tolerate a server pose that lags the view; `a_press_at_the_leading_edge_is_confirmed_in_the_head` (`tests/hitreg.rs`), the same presses aimed 3 cm inside the head's leading edge, is the end-to-end control: 0 of 45 in the head before, 45 of 45 after. (NETC-22 widened the hold to any body the step adds.)

**Done (a predicted spawn with a dynamic body, NETC-22, done).** A grenade or thrown prop spawned under a key on both sides is simulated alike by the server and the client that predicts it, and the server's entity takes the client's copy's place with no rollback. **One first-step rule.** A dynamic body the prediction step adds is made in that tick, held out of that tick's physics step and first stepped the tick after. In that tick the systems after the step see it at its spawn pose, at rest; nothing collides with it, no scene query hits it and no rewind slot records it, as if it were made a tick later; a velocity set on it then is its velocity from its first step. On the server the sync makes it, and the hold covers every entity that gained a `RigidBody` during `netcode.server.before` and has no body yet: spawned under a key, spawned with none, or an existing entity given a body (NETC-20 held keyed spawns only). On a client the predicted tick makes the body itself (`euc_physics::sync_in_entity`) and holds it (`PhysicsWorld::hold_body`), for every predicted entity that gained a `RigidBody` in the tick, because the world schedule runs after the prediction; so the spawn tick's history slot holds the body. A re-simulation that reaches the tick finds the body still here, puts it back at the entity's `WorldTransform`, at rest, and holds it; in the ticks before, and while a rollback has the entity out of prediction, the body is held (disabled, in no step and no query). A system that gives an existing entity a body sets its `WorldTransform` in the same tick, and reads whether the entity has a body yet from its predicted state, not from physics. **The hand-over.** `adopt` and the re-simulation's `hand_over` give the copy's body to the server's entity with `PhysicsWorld::rebind_entity`, after copying the copy's `RigidBody`, `Collider` and `WorldTransform`, so the body, its handles and its history in the ring (kept by body) carry over, and `compare_spawn` compares a copy with a body like any other (a server entity with a body of its own still has nothing to compare). The server's entity also takes the copy's previous pose for tick interpolation (`PreviousTransform::hand_over`), so on a frame with no tick it is drawn where the copy was (`an_adopted_grenade_is_drawn_between_ticks_where_its_copy_was`). For one tick a remote client can see a just-spawned dynamic body that rewind slot N lacks, so a shot at view time N neither hits it nor is blocked by it. Only a client's world allows the move (`PhysicsWorld::set_allow_rebind`, which the client plugin turns on); a server's bodies and rewind records are never rewritten. **`SpawnKeyCheck`.** A world resource from both plugins: whether `SpawnKey` is registered with replication, and how many keyed spawns were made without it (the first logs an error); without it no server entity matches its copy. **Measured** on the grenade scene over 600 ticks, 10 grenades a client. NETC-20's baseline (435 of 435 different, about 185 rollbacks a client) measured a fault in the test scene, which never registered `SpawnKey`. With the scene fixed, main had 25 of 587 first predictions different, 20 server states `Corrected`, two rollbacks a grenade and none adopted; now 0 of 587 differ, 0 of 350 server states are `Corrected`, there are no rollbacks and all 10 are adopted, and the same holds for a grenade thrown down that bounces and for one given its body eight ticks after its spawn. When the server spawns each grenade a metre higher, each costs one rollback and its last ten ticks agree. At 20 % loss no history tick differs and each client rolls back at most once. Tests (`euc_netcode/tests/plugins.rs`): `a_predicted_grenade_agrees_with_the_server`, `a_thrown_grenade_that_bounces_agrees_with_the_server`, `a_body_given_to_an_existing_entity_is_first_stepped_the_tick_after_on_both_sides`, `a_wrong_predicted_grenade_is_corrected_with_one_body`, `a_predicted_grenade_keeps_one_body_on_a_lossy_link`, `a_replay_from_before_a_grenades_spawn_is_identical`, `a_spawn_a_replay_does_not_repeat_leaves_no_body`, `a_held_grenade_does_not_touch_a_body_at_its_spawn_point`, `a_body_the_server_step_spawns_with_no_key_is_first_stepped_the_tick_after`, `a_keyed_spawn_without_spawn_key_registered_is_counted`, `only_a_clients_world_lets_a_body_move_to_another_entity`. Left for NETC-24: a body-state restore fails whole when one of its bodies is gone.

**Done (a restore that survives a body that is gone, NETC-24).** A rollback to a tick before the server despawned a predicted bodied entity restores every predicted body still here and leaves the gone one out, through `PhysicsWorld::restore_present`; `PredictionStats::bodies_gone` counts what was left out. Before, the whole body restore was refused and no predicted body was restored.

**Done (tick interpolation, REND-17, done).** Netcode keeps `euc_physics`'s tick interpolation honest on a client. A reconcile corrects poses in `NetReceive`, outside a tick, so it shifts each corrected entity's `PreviousTransform` by the correction's `VisualError` (`PreviousTransform::shift`) whatever its smoothing; the drawn pose then moves exactly as it does without tick interpolation, and only a correction past `netcode.snap_distance_m` is a discontinuity. A remote entity is drawn in the past by NETC-05 and never between ticks as well: it gets `NoTickInterpolation` at its first interpolated draw and at the predicted-to-remote handover, and loses it when the client starts predicting it. `NETCODE_TICK_ORDER` is asserted above `RECORD_PREVIOUS_ORDER` at compile time. A client's predicted pawn may have no `RigidBody` (`follow_pawns` gives a kinematic one only to a pawn it first sees without `CharacterMovement`, and a pawn predicted from its first tick already has it from the prediction step), so default tracking cannot be relied on to find it: `gameplay_net.follow_pawns` tracks a predicted pawn itself when its world interpolates. Tests: `a_correction_between_ticks_is_drawn_as_without_tick_interpolation`, `a_correction_past_the_snap_distance_draws_no_in_between_frame`, `a_remote_pawn_is_never_tick_interpolated`, and `euc_gameplay_net/tests/tick_interp.rs`, where a lossy run with server shoves gives the same verdicts, per-tick states and rollback counts with the plugin on the server and every client.

**Done (a snap that never recovered, NETC-28, done).** `PredictionClient` keeps `history_from`, the first tick of its current unbroken history: the newest tick at a `too_old` or `ahead` snap (which drops the ring), and the first tick predicted after a resync (connect, a forward resync, a reconnect) or at the start. Per entity, `reconcile` snaps a state newer than the newest predicted tick (`ahead`) or older than the ring (`too_old`; since NETC-45 such a state is skipped instead after a compare inside the history, inside a bounded window, `reviews/netc45-fix-ruling.md` and the next paragraph); skips one inside the window but before `history_from` (`before_history`), before it counts a compare, labels the state or overrules a predicted despawn, writing nothing; and compares the rest with the history, a missing slot at or after `history_from` still `too_old`. The skip region is inside the ring, so it empties `ring_ticks` after the mark. A skipped state's values are kept and compared, whole, with the first state inside the history: a snapshot-stream state carries every component each time (replication hands every held component of the decoded state to the sink, and owned entities go to their owner every send), so that state supersedes them; keeping was for an event-stream predicted component, sent only on a change, which NETC-31 refuses at registration. Before NETC-28 one snap dropped the ring, the next state (a lag older than the newest tick) found no slot and snapped again, and the client never compared again for the session: MCP-23's UDP soak saw it on a client that began predicting with its lead built, and one latency spike over the 250 ms window did the same. `PredictionStats` gains `before_history` and `snaps` (`too_old` plus `ahead`), and `netcode_prediction` shows both; the capture record layout is unchanged. One `warn` line a streak of snapping reconciles names the state's tick, the predicted tick and why, at most once a `tick_hz` predicted ticks; skips log at debug. `before_history` counts entity states: a server state that holds two predicted entities, both skipped, counts two. A kept value is compared again on each later tick until the first state inside the history releases it, so a capture, which records the states compared, repeats it on those ticks. The soaks judge a `prediction` row per client from its first predicted tick (VER-05's loopback soak and MCP-23's UDP soak). After a warm-up of 2 s at the client's `tick_hz` it fails a snap; more than 100 states compared and none inside the history; fewer compares inside the history than half the ticks predicted, or a client that never got past the warm-up; and a skip taken a whole ring after the history last began, which a correct skip cannot be. The loopback soak has a spike scenario apart from the gate (`net-soak --spike`), judged whole: its client's snaps, skips, one resync and the shots it predicted before it compared inside its history again are excused only inside a window derived from the tick rate (the spike, a round trip at its latency, the ring and clock sync's resync), and the report lists those shots and the recovery tick. Tests in `tests/prediction.rs`: prediction that starts with its lead built, a 400 ms spike, two spikes, two mid-session resyncs, the boundary tick with a skip's lack of side effects, a change in a skipped state arriving with the next state (NETC-31 replaced the event-stream case), kept values released, and a despawn overrule from before the history waiting for it; the two 4-tick-ring cases are unchanged. Event-stream predicted components are refused at registration (NETC-31). Plan and conditions: `reviews/netc28-plan-review.md`.

**Done (stall skips, NETC-45, done).** A state older than the ring no longer always snaps. `PredictionClient` is armed by any compare inside the history and disarmed by every snap and resync (connect included); armed, it skips a state older than the ring that is not forced, counting it in `too_old_skipped`, inside a skip window that opens at the first skip and closes `ring_ticks` predicted ticks later (`skip_window()`), and, per entity, within `ring_ticks` of that entity's own first skip unless it was itself compared inside the history since, so another entity's compares cannot keep one skipping. A compare inside the history closes the window as recovered (one `debug` line with its length); a too-old state at or past the deadline snaps as before (the existing `warn`), and so do a missing slot inside the ring's window, a forced too-old and a state ahead of the newest tick. A skip comes before the compare count, the label and a predicted despawn's overrule, writes nothing, keeps nothing and drops no slot: the first state inside the ring supersedes it on the snapshot stream. It covers the states in flight across a stall of the server's sends, the client's frames or the whole host (MCP-23's UDP runs, NETC-45's cause), at no CPU, memory, wire or setting cost; the ring now bounds only the steady lag (NETC-29). `PredictionStats` gains `too_old_skipped`, `skip_windows`, `skip_windows_recovered` and `longest_skip_window_ticks`, on `netcode_prediction`. The soaks' `prediction` row reports the skips, the windows and each window's recovery tick, judges a skip at or past its deadline, and starts an excused window's recovery from a skip as from a snap. Tests in `tests/prediction.rs`: 200 ms, 500 ms and 1 s server stalls, a whole-host stall with a client stepping 8 ticks at once, a window that finds nothing and snaps once, a skip's lack of side effects, a missing slot and a forced too-old snapping at once, spikes skipped or held past the deadline, and a vehicle whose states alone stay too old snapping within a ring of its first skip beside a pawn that compares; `tests/alloc.rs` counts a skip-only reconcile; `euc_verify_bots` runs run 4's stall in the loopback soak. Ruling: `reviews/netc45-fix-ruling.md`.

**Done (predicted components on the snapshot stream, NETC-31, done).** A predicted component on the event stream does not compile: `Prediction::register` (and so `interpolate`) holds an inline `const` assertion that `T::DESC.stream` is `StreamKind::Snapshot`, and `#[derive(PredictedComponent)]` refuses `#[replicated(stream = event)]` with a spanned error that `cargo check` reports. The error names NETC-31 and the fix, `#[replicated(stream = snapshot)]` or no `stream` key. Nothing at runtime changed: reconcile, rollback, the sink, the capture and every pin are as they were, and NETC-28's kept values stay, superseded on the snapshot stream by the first state inside the history. Tests: three `compile_fail` doctests (derived, hand-written through `register`, through `interpolate`), the derive's message word for word, and `a_change_in_a_skipped_state_arrives_with_the_next_state` in place of the event-stream case. Ruling: `reviews/wp-done-and-netc31-ruling.md`, Decision 2.

**Done (each shot's path, NETC-25 PR 1, review).** Measurement only; nothing it adds changes what the server simulates. The server's input buffer counts frames whose first copy was not their message's newest frame (`InputBufferStats::recovered`, not a loss measure: 8 924 at 0% loss on loopback) and after a take reports the frame's arrival margin and its first copy's place in its message (`taken_margin`, `taken_first_index`; at place `CLAIM_REDUNDANCY` or deeper a frame carries no claims). `ServerInputs::timing` gives each client's take (real or synthesised, margin, place, target, jitter, late bump). With `ServerInputs::trace_arrivals` set, which only the soaks do, `ServerInputs::arrivals` lists each client's arrivals since the previous take (each accepted message's newest tick, each message the per-tick cap discarded, each late frame with its place and whether it carried claims); off, nothing is recorded or allocated. `NetcodeClient::set_send_record` keeps each sent message's newest tick, frame count, clock sync's server-tick estimate and the claims it carried by frame, drained by `drain_send_record`. The soaks grade each shot's path from these and the server's own weapon record (the build spec's NETC-25 note); the fix for shots lost to a late frame is PR 2's, chosen from those numbers. Measured at 1% loss: 28 to 43 unheard shots in 26 880 per 10-minute loopback run, none unexplained, mostly a single lost message; one UDP run had a claim dropped past the newest three frames after a gap on every client (run 6's path); over UDP at 0% loss a few beside host stalls (margin drift).

**Done (late claims, verdict only, NETC-25 PR 2, review).** A frame that reaches the server after its tick ran synthesised is still never applied, but the input buffer hands its hit claims over (`LateClaims` in `ServerInputs::late_claims`, one entry per synthesised tick, a differing repeat flagged). `euc_gameplay_net`'s late-claim book keeps them for `h` ticks, the rewind window (`ServerInputs::late_claim_ticks`, 16 at 60 Hz), and matches each by slot and shot number to a shot the server fired with no claim on that synthesised run or the first real tick after it; the claim is judged against the values the server stored at the shot's tick (no re-trace, no new aim) and the verdict goes out as `HitResolved` with `late_by_ticks`. Damage, health and replicated state are never changed, and before NETC-32 no verdict reached a client. A late verdict that agrees is kept out of every agreement measure; one that disagrees, a late claim on an overdrawn shot (`Rejected(FireRate)`) and a late claim that matches nothing count as they would on time (`LagCompensator`'s `LateClaimCounts`). As amended on 2026-11-20, a claim with no verdict is `expired` only when it names a shot fired with no claim in its own match window, once per shot, `duplicate` only for the buffer's repeat copies, and `unmatched` (in ACHT-01's count too) otherwise. The book is bounded per client, allocates nothing in a steady tick beyond each verdict's event, and is cleared on leave, a new pawn or owner, a gone weapon and a resync, each clear counting the queued claims first. The soaks judge the unfired row by the late-claim bar: a shot with no verdict must be a phantom (NETC-39) or one whose claim never reached the server within `h`. On loopback at 1% loss over 10 minutes this leaves only phantoms unheard (7, 2 and 3 at seeds 1 to 3, against 43, 37 and 28 before), with the verdict latency unchanged. A loss floor on the input-buffer target was measured first and rejected (it held the target up and raised the input lead by about a tick).


**Done (hit confirms reach the shooter, NETC-32, done).** The owner slot's `ServerTimingReport` carries up to 8 hit confirms (`HitConfirm`: the shooter's slot, the shot as the low 8 bits of the fire event's first input seq, the hits 0 to 32, and the best zone when there is a hit), so the timing schema is at version 2 and a v1 peer is refused at connect; `schema_hash`, `Hello` and the transport are unchanged. A hit is a server trace that hit a replicated target and was not covered (damage-based, hitscan only), and a pellet counts only if its target was relevant to the shooter as of the last send, so a confirm never names what the shooter could not see. The server repeats each confirm (`ConfirmRing`, 8 per connection) until a snapshot sent at or after its tick is acked, drops it after 127 ticks and counts overflow; the client deduplicates by (slot, shot) and puts each in the client's `HitConfirmInbox` (a world resource of at most 64, the oldest dropped and counted), which a hit marker, presentation or a soak drains once a frame; it is also a `HitConfirmed` event, which only the tick systems of the frame it arrives in see, since each tick flips the event buffers and a frame of two ticks clears it before the frame ends. The soaks time each judged shot from fire to confirm: `net_soak` judges the Target outcome's verdict latency by these rows (NETC-50, done, removed the heard-tick proxy), and `net_soak_udp` reports them and fails a judged shot with no confirm. Since NETC-49 (done) projectile and melee fire are confirmed the same way, each once it is judged: a projectile fire event when its last projectile lands or expires (one confirm per event, counting every projectile whose impact the cover rule let damage a replicated target), a swing the tick after it ends (each target once), and a miss with no hit; the confirm's age bound runs from the judging tick. The server keeps at most 256 such events open (`PendingOutcomes`). The soaks' arsenal stays hitscan only.

**Done (claims around corrections, NETC-44, done).** A too-old snap writes an older weapon state in without re-simulating, so the shot counter replays numbers the client already fired and claimed. The client's ledger (`PredictedEffects::claim_allowed`) makes no first-time claim for a number a key of the same weapon on another tick, not rejected, already covers; a rejected key leaves its numbers free, so a corrected misprediction claims again on the server's tick, and a server counter below a number it confirmed (a reset) frees the confirmed keys. Keys are kept `LEDGER_TICKS` (720, 12 s), past any replay within the client's lead and the default connection timeout. A shot first fired in re-simulation still gets no claim, by design: the ledger flags it (`PredictedShot::resim_first`), and the soaks report it as its own row, which must follow a recorded correction of its weapon within `h`. Nothing changes on the wire or on the server. A scripted too-old snap (`euc_netcode`'s `test-net` seam, tests only) shows 0 re-sent claims and 0 `unmatched`.

**Done (a catch-up's frames, NETC-43, done).** The client's input message carries `max(redundancy, ticks since the last send)` frames, the newest 12 at most, with claims on every frame not sent before (`encode_since`), so a frame that runs several ticks after a hitch sends all of them in its one message; the 1200 B cap is checked before writing and drops the oldest frames' claims first, counted in `SentInput::claims_dropped`. In steady state the message is byte-identical to before. The UDP session child and PIE's Simulate loop run a catch-up as one frame of several ticks, as the kernel's loop does, instead of one frame per tick back to back, which had burst the server's per-tick message cap. No clock is read in netcode and the flood cap is unchanged.

**Done (a claim rides as many messages as its frame, NETC-55, done).** `encode_since` gives every frame a message carries its claims (`CLAIM_REDUNDANCY` is now `MAX_REDUNDANT_FRAMES`), so a frame recovered after lost messages runs real with its claim. A message is sent within `MAX_INPUT_SEND_BYTES` (958: one unreliable datagram at the lowest `net.mtu_floor`, 1000, less the packet and block headers) rather than the 1200 B buffer, because twelve frames of the widest schema with four claims each come to 1,189 bytes. Past the limit the oldest frames give up their claims first. `SentInput::claims_dropped` now counts only those, the claims this byte guard gave up; no claim is left off for its place in the message any more. At the widest legal schema the newest 6 of 12 frames keep their claims, more than the input buffer's target of at most 3 ticks plus one, and `the_byte_cap_drops_the_oldest_claims_first` holds that depth (reviews/p4-batch957-965-security.md, C2.1). The wire format, `schema_hash` and the input-message golden do not change.

**Done (views degraded by dropped statics, NETC-52, done).** `LagCompensationStats::degraded`, beside `view_failures`, counts the rewound views built (`view_at`, `view_back`, and each of `cover_views`) at a time when a static that physics dropped from its window would have changed. A removed static or a changed one past `physics.rewind_max_colliders` is not recorded (`RewindStats::dropped_statics`). A view before its removal or change misses the removed one, or sees the changed one at its live pose. `RewindBuffer::misses_dropped_static(at)` answers whether that applies to a view at `at`: it is true when the latest dropped static's tick is after `at`. The count is server-wide, not per connection, so it is a health signal only. A verdict's own check is `misses_dropped_static(view_time)`: anti-cheat (ACHT-01) discounts or rechecks one hit through it, not through the counter. The policy is ACHT-17 (done): a shot's or projectile's view at such a time is refused (`NetcodeError::DegradedView`, counted in `degraded` but in neither `views` nor `view_failures`), the shot traces the live world, and its claim is judged under `ViewCheck::Degraded` and counted in `VerdictCounts::degraded`, outside agreement; cover views are still built and counted. A restore that undoes a drop keeps it counted, which errs toward degraded.

**Built (proxies led in a crowd, NETC-62, review).** The proxy lead and the draw-time sweep ask physics for the level alone (`query_statics`, PHYS-88), so a predicted tick builds the tree of bodies about once however many remote players stand near: with 64, 1.24 trees a tick for 127, and a client's p99 frame 4.7 ms for 24.4.

**Built (30 ticks a second, NETC-64, review).** Netcode runs at 30 or 60 Hz (`TICK_RATES`; `NetcodeConfig::at_tick_hz`). The server's `Hello` announces its rate. A client at another is refused by name (`physics.tick_hz`, NETC-59) and keeps the server's (`ReplicationClient::server_tick_rate`), so a game can build its world at it and come back. What is tuned in ticks is right at both rates or worked out from it. The client's history and the server's rewind window are three ticks longer at 30 Hz than their milliseconds say (`netcode.max_rewind_ms` 250: 10 ticks; `netcode.server_rewind_ms` 350: 13), because the part of an age that isn't the trip is counted in ticks. So both rates serve the same round trips: a two-player soak at 150 ms and 2% loss never snaps, and the hit-registration scenario on `cross_continent` confirms every claim. With 100 players in one place the server works 45% less each second than at 60 Hz.

**Built (swings in the attacker's view, GAME-86, review).** A melee swing is swept in the same rewound view as a hitscan shot, under the same cap and cover rule, on every tick its window is open.

**Still to do.** Everything else below: the rest of hit registration, and rollback mode. Clock sync and the input buffer read no settings yet (callers and `NetcodeConfig` pass `ClockSyncConfig`, `InputBufferConfig` and the sender's base redundancy); the input message's interp delay and hit claims come with NETC-05 and NETC-06 as later message versions; each datagram's own receive time is TRAN-15's on the batched backend (listen servers on `UdpIo` keep whole-tick margins), and 128 Hz and a switch of rate in a running match are not built.

**The same physics settings (NETC-59, done).** Netcode's plugins put what decides a physics tick (`PhysicsWorldDesc::deciding`) into replication's `Hello`, and a client that differs from its server is refused with the setting's name and both values.

**Led remote proxies (NETC-42, done).** For the client's predicted physics step, in every predicted and re-simulated tick, each remote entity with a pose, a collider and a kinematic body is posed at that tick instead of at its newest server pose: its interpolation buffer sampled there (between states inside them, run on through `extrapolate` by at most `PROXY_LEAD_CAP_S`, 200 ms, past the newest), swept against static geometry, stopped short by the character's skin where it meets one of the client's own characters (`Prediction::lead_stops_at`), and put back afterwards with the kinematic target sync in gave it. `Prediction::lead_proxies_for(name)` leads them for a named prediction system too (the character step; never a weapon step). The drawn pose and hit registration never see a led pose. `ProxyLeadStats` and `last_leads()` report what it did; `faults::set_proxy_lead` (`test-net`) selects the comparators (newest pose, out of prediction, statics-only sweep). The soak report carries the NETC-42 trace class. On the gate soak (600 s, seed 1) corrections fall 35% and the class's 75%, the parity test holds the led pose within 0.5 mm of the server's, but the largest class correction is 1.375 m and the class's corrections of 0.25 m or more fall 39%, short of the ruling's 0.75 m and halving bars; neither (c) nor the statics-only form meets them either. Shipped on these figures by the 2026-12-16 ruling (reviews/netc42-bars-ruling-2026-12-18.md); the unmet bars and the real-socket soak are NETC-58.

**Vehicles in prediction (VEH-17, done).** Three additions, none of which changes what a pawn does. `Prediction::lead_contacts(contacts)`: between one of the client's own bodies that the physics step moves and a led proxy, contact settles a touch. The proxy is not stopped there, and goes through the step with its own motion instead of standing at its led pose, which would stop a car that brushes against it. `Prediction::lead_proxies_before(name)` leads a named system to the end of the tick before, where a server's own systems find moving ground. `Prediction::predict_while(ready)`: an owned entity that the client cannot simulate (a model that is not loaded, or is another) is as one of another player until it can. A client's re-simulation window with a real pawn and vehicle takes 0.64 ms (`bench_resim_window_with_a_vehicle` in `euc_gameplay_net`), against 0.8 ms.

**Server teleports (NETC-41 and NETC-26, done).** The server stamps a networked entity's replicated `NetTeleport { seq, tick }` when it moves it outside its step: a respawn, which the game's motion record bumps where it detects one, or `euc_netcode::mark_teleport` (ruled in `reviews/pr973-netc41-repl25-plan-ruling.md`, Ruling 1). `mark_teleport` is server-only (a no-op that asserts in a debug build on a client), bumps an entity at most once a tick, and on a pawn also inserts `MotionDiscontinuity`, because every teleport is a discontinuity for anti-cheat's movement check. Call it for an authored warp or a placement; call the game net layer's `mark_discontinuity` for a launch pad's impulse or anything else the client predicts or smooths as motion, which excuses the move from the movement check and bumps nothing. Any networked entity may carry the stamp; gameplay inserts it on a pawn in `make_networked`, so it is in the `Spawn` and a teleport moves no archetype. The stamp is server-authored: it is not a `PredictedComponent` (refused at compile time), so it is never in the rollback set, and anti-cheat never reads it. The owner's reconcile judges the stamp that came in the same server state as the values it compares, carried with them through netcode's prediction sink, never the world's; the stamp it last accepted moves only when a state is applied, never when one is skipped. A teleport is a change of the whole stamp, `seq` and `tick`: an alias needs exactly 256·k bumps between two compared states landing on the same tick modulo 65,536, which at one bump a tick takes at least 256 ticks, longer than any interpolation buffer and than the reconcile ring at 128 Hz, and an alias fails safe (the client counts the correction or snap it would without the stamp). The first stamp a client sees for an entity is a baseline, at spawn, re-entry into relevancy, ownership gain, a resync, a predicted spawn's adoption and the hand-back to interpolation. A teleport is written and re-simulated (or written in place outside the history) with no correction, rollback or snap counted (`PredictionStats::teleports`), but its re-simulated ticks count in `ticks_resimulated`, and one that lands as a too-old or ahead state is counted in `teleport_snaps` too; it is drawn as a cut (offsets zeroed, `PreviousTransform::snap`). Remote entities' interpolation buffers cut at the stamp's tick and never blend across it, and physics' `DrawnCuts` count, read by `drawn_snaps`, moves once on the frame the drawn pose crosses the cut (counted by the type that carries the pose, however many types the entity interpolates), so motion vectors, animation and a camera following it cut. A camera rig frames at `LateLatch`, before that frame's `Extract` draws the entity, from the transform the frame's tick left, so it can frame the jump a frame before the count moves and cut on the next frame.

**Dropped server ticks (NETC-54, done).** A server stalled past `kernel.max_catchup_ticks` runs the catch-up and drops the rest, so its tick falls behind its clients' estimate by the ticks dropped and every client's lead grows by them at once. The timing report (layout version 3) ends with `server_ticks_dropped`, the server kernel's `TickClock::dropped_ticks` as a wrapping `u16` (a varuint, 3 bytes at most; the worst report is 49 of the owner slot's 64 bytes). `ClockSync` reads it as a difference from the previous report (the first is a baseline) and, when it moved, holds the predicted tick for the ticks dropped, at once and whatever the margins say, but never below the lead target: a client whose own frames stalled with the server dropped its own ticks too. A pending hold is lengthened and a pending forward resync brought back by the same ticks. These holds count in `holds()` and `server_drop_holds()`, not in `resyncs()`; `server_ticks_dropped()` counts the drops heard. Before it, the margins took seconds of dilation to bring the lead back, and in NETC-45's stall with one long server frame the states stayed older than the ring past a skip window and every client snapped (`a_host_stall_that_drops_server_ticks_does_not_snap` in `euc_verify_bots`, which now passes). Choice of fix for review: the count in the report and a hold, as the WP's scope proposed.

**Deterministic maths (NETC-53, done).** The server's shot-origin tolerance squares by multiplication, and the client's error decay calls `euc_math::det::pow`, so `xtask check-det-math` lists nothing pending in `euc_netcode`.

## Purpose and scope

Netcode makes a server-authoritative game feel local. The client simulates its own pawn,
abilities and vehicle immediately from local input (**prediction**), corrects to server truth
when they disagree (**reconciliation**: rewind to the server state and re-simulate the inputs
the server has not processed yet), and shows everyone else smoothly a few tens of milliseconds in
the past (**interpolation**). On the server, it takes inputs on time, keeps the client's clock
aligned, and when a client shoots, rewinds the targets to what that client saw before deciding
the hit (**lag compensation**). It owns the hit-registration pipeline and a separate rollback mode
for small deterministic games. On the server it also holds the bounds that predicted actions are
judged against (`ValidationLimits`, `NetValidation`): how fast a pawn may move and how often a
weapon may fire, filled by the game's net layer and read by its own verdicts and anti-cheat's
validators, and only those (the scope fence in Crate(s)).

Target outcome (README §2.3–2.4): input-to-photon ≤ 25 ms in competitive mode with no added
input delay for movement and firing, server hit verdicts for 99% of shots within one RTT + the input-buffer target + 1
tick (judged from each hit confirm's arrival at the shooter, NETC-32), ≥ 99% of corrections imperceptible (< 5 cm visual snap), rewind window ≤ 250 ms.

**In scope**

- Client and server clock synchronisation, tick alignment and time dilation (`ClockSync`).
- Input pipeline: per-tick `InputFrame`s from [input](../gameplay/input.md) sent with redundancy; server input buffers with adaptive depth; missing-input policy.
- Client-side prediction of owned pawns, abilities, weapons and vehicles (`PredictedComponent`).
- Reconciliation: predicted-state history, mismatch detection, rollback and re-simulation (`Reconciler`, `InputHistory`).
- Misprediction smoothing (visual error decay separate from simulation state).
- Interpolation and bounded extrapolation of remote entities with adaptive delay (`InterpolationBuffer`).
- Server lag compensation: hitbox history, rewind to the shooter's view time, bounded window (`LagCompensator`).
- Hit registration: client `HitClaim` → server rewind and validation → `HitVerdict`; projectile catch-up.
- Tick-rate negotiation (30/60/128 Hz) and per-mode input delay tuning.
- Rollback mode for small deterministic games (`RollbackSession`, GGPO-style).
- Net debugging tools: prediction error graphs, rewind visualiser, latency breakdown.

**Out of scope (owned elsewhere)**

- Moving bytes, RTT estimation primitives, channels: [transport](transport.md).
- What state is sent to whom, deltas, ownership assignment: [replication](replication.md).
- Raw input, action mapping, sub-tick sample timestamps: [input](../gameplay/input.md) (`InputFrame`).
- Collision queries and the collider history storage: [physics](../simulation/physics.md) (`SceneQuery`, `RewindBuffer`, which also keeps removed hit-relevant statics such as destroyed cover). Netcode decides *when* and *how far* to rewind.
- Game rules for damage, weapon spread and recoil, ability prediction keys: [gameplay-framework](../gameplay/gameplay-framework.md). Netcode provides the tick and input sequence that prediction keys are derived from.
- Deciding whether a claim is cheating beyond physical plausibility: [anti-cheat](anti-cheat.md) consumes verdicts and claim statistics.
- Animation pose sync: [animation](../simulation/animation.md) (`AnimNetState`); netcode interpolates it like any interpolated component.

## What to build

1. **`ClockSync`**: estimates server tick offset from transport packet timestamps and server-reported input-buffer occupancy; drives a client **simulation lead** of `RTT/2 + input buffer target`, where the server's adaptive target carries the jitter margin; adjusts by time dilation (tick period scaled within ±`kernel.max_time_scale_nudge`, see Interface requests) instead of jumps; hard resync only on > 250 ms error.
2. **Tick-rate negotiation**: server announces tick rate (30, 60 or 128 Hz) and mode at connect and on mode changes (the P7 densest-pocket 128 Hz switch on a tick boundary agreed 1 s ahead); client simulation tick matches the server tick rate for predicted entities.
3. **Input sender**: each client tick, take the `InputFrame` from `euc_input`, stamp it with the client tick and sub-tick sample time, append to `InputHistory`, and send the last N inputs (default 6, adaptive with loss) delta-coded on an `Unreliable` channel in the same packet as the next flush.
4. **Server input buffer**: per client jitter buffer keyed by tick; target depth adaptive (0.5–3 ticks) from measured arrival jitter; reports occupancy and drops back to the client in each snapshot so `ClockSync` converges.
5. **Missing-input policy**: if a client's input for tick T is absent when T is simulated, repeat the last input with decaying analogue values, mark the tick `InputSynthesized`, and accept the real input late only for non-competitive cosmetic fields. Counted for anti-cheat (lag switch detection). A late frame's hit claims are kept for the rewind window (`netcode.max_rewind_ms`) and matched, by slot and shot number, to a shot the server fired with no claim on that synthesised run or the first real tick after it; the claim is judged against the values the server stored at the shot's tick, for its verdict only, and damage is never changed. Every late claim counts for anti-cheat where its on-time twin would (NETC-25 PR 2).
6. **`#[predicted]` attribute and `PredictedComponent`**: marks components that the client predicts for entities it owns (or that are predicted spawns), with comparison tolerances per field (`#[predict(tolerance = 0.01)]`).
7. **Prediction schedule**: a `PredictionSet` system set in `Tick` that contains every system allowed to run during prediction and re-simulation (movement, abilities, weapon state machines, vehicle dynamics for the owned vehicle). Systems outside the set never run in re-simulation.
8. **Predicted-state history**: ring buffer of predicted component values per predicted entity per tick (column snapshots through an ECS `RollbackSet` scoped to predicted entities, captured into a preallocated ring, ECS-10), length = max rewind ticks (32 at 128 Hz ≈ 250 ms).
9. **`Reconciler`**: on receiving server state for tick T on a predicted entity, compares against history at T with tolerances; on mismatch restores all predicted components at T, re-simulates T+1…now with `InputHistory` (only `PredictionSet` systems, only predicted entities and their physics proxies), and records the error vector for smoothing.
10. **Misprediction smoothing**: visual offset component (`NetVisualOffset`) for position/rotation that decays exponentially (half-life 50 ms for small errors, snap for > 2 m or teleports); camera-attached weapons never smooth (instant).
11. **Predicted spawns**: client-predicted projectiles, grenades and effects with temporary local ids matched to server `NetEntity` by `(owner, input tick, spawn index)`; unmatched predicted spawns are destroyed after 1 RTT + 2 ticks.
12. **`InterpolationBuffer`**: per remote entity buffer of received states (≥ 3), rendered at `server_time - interp_delay`; Hermite interpolation for positions with velocity, slerp for rotations, step for discrete fields; adaptive `interp_delay` = 1.5 send intervals + 2σ jitter (clamped 16–100 ms).
13. **Extrapolation**: dead reckoning up to 100 ms (pawns) or 250 ms (vehicles, aircraft) when the buffer starves, then blend back with a correction curve; never extrapolate through geometry (sweep check against static world).
14. **`LagCompensator`**: server records per tick the hitbox poses of all lag-compensated entities (via physics `RewindBuffer` of hitbox colliders); rewinds to a fractional tick view time with interpolation between stored ticks; bounded window (`netcode.max_rewind_ms`, default 250); batched rewinds for many shots in one tick.
15. **Hit registration pipeline**: client builds a `HitClaim` from its local trace (for immediate cosmetic feedback); server validates view time plausibility, rewinds, runs gameplay's aim solve (the over-the-shoulder target-point trace from replicated pawn state) in the rewound world, re-traces with `SceneQuery`, produces `HitVerdict` (`Confirmed`, `Adjusted`, `Rejected(reason)`); gameplay applies damage from confirmed verdicts only.
16. **Projectile handling**: hitscan uses pure rewind; slow projectiles are simulated server-side from the rewound fire time with catch-up ("fast-forward" over the elapsed latency in sub-steps), then normally; projectile hits against moving players use the target pose at the projectile's simulated time with a bounded compensation.
17. **Peeker's advantage mitigation**: configurable caps on how far the shooter is favoured (`netcode.server_rewind_ms`, which is also the server's rewind window), and "victim already in cover" rule: if the victim reached cover more than `X` ms before the server processed the shot, the shot is rejected (configurable per mode).
18. **Input delay tuning**: per mode setting for added local input delay (0 for shooters, 1–3 ticks for rollback games), plus optional server-side "fairness" delay equalisation disabled by default.
19. **`RollbackSession`**: deterministic rollback for small games (fighting, arcade, sports): full world snapshot/restore via ECS, all systems re-simulated, input delay + rollback window (≤ 8 frames), peer-to-peer or server-relayed, desync detection by state checksums.
20. **Latency instrumentation**: input-to-server-apply, server-apply-to-client-confirm, interp delay, prediction error histograms, rewind distances; latency markers integrated with the kernel's input-to-photon hooks.
21. **Debug tools**: prediction error graph overlay, server-vs-client hitbox overlay at shot time (dev only), rewind visualiser in PIE, "network replay" of the last 10 s of predicted vs server states.
22. **Agent surface**: inspect clock sync, buffers, mispredictions, hit verdicts; inject latency spikes; run hit-reg accuracy scenarios (see Agent surface).
23. **Benchmarks and fixtures**: re-simulation stress (32 ticks, owned vehicle + pawn), rewind batch (150 players, 200 shots per tick), interpolation of 150 remote pawns, hit-reg accuracy suite with scripted shooters under conditioner profiles.

## How it works

### Timelines: three clocks

```text
 server time ───────────────────────────────────────────────────────────────────►
 Server sim         tick 1000      1001      1002      1003      1004
                       ▲ input for 1002 must arrive before here (buffer depth ~1 tick)

 Client predicted   ...  1002      1003      1004      1005      1006     (ahead by lead L)
   L = RTT/2 + input_buffer_target (it carries the jitter margin)   e.g. 40 ms RTT @128 Hz: 20 + 11.8 ≈ 32 ms ≈ 4 ticks

 Client interpolated (remote entities) ...  996.5     997.5  ...           (behind by D)
   D = interp_delay ≈ 1.5 send intervals + 2σ jitter   e.g. 64 Hz sends: 23 + 6 ≈ 30 ms
```

- **Predicted time** is ahead of the server so the client's input for tick T arrives just before
  the server simulates T. The local pawn is shown at predicted time: zero added input latency.
- **Interpolated time** is behind the latest received server state so remote entities always have
  two states to blend between.
- A shot fired by the client at predicted tick T is aimed at remote entities drawn at
  interpolated time. The `HitClaim` records that **view time**; the server rewinds targets to it.
  Total rewind ≈ RTT/2 + input buffer + D (≈ 60 ms in the example), always ≤ `max_rewind_ms`.

### Clock sync and time dilation

`ClockSync` runs on the client. Inputs:

1. Transport RTT samples (srtt). `Packet.remote_send_time` is not used at v1: srtt and
   the server's margin are enough. A round trip from the handshake alone
   (`TransportStats::rtt_handshake_only`, transport's TRAN-24) is not used until a data
   sample: the connect is from the server's tick, and the margins grow the lead.
2. Each snapshot for the owner carries a `ServerTimingReport`: `{server_tick,
   last_input_tick_applied, input_buffer_occupancy_ticks (the signed arrival margin, or none),
   input_buffer_target_ticks, inputs_late, inputs_dropped}`.

It maintains `lead_target = srtt/2 + buffer_target`, clamped to `max_lead_ticks` (the server's adaptive target carries the jitter margin, so there is no rttvar term), and steers the actual lead using
occupancy: if the server reports the client's inputs arrive with less than `buffer_target` ticks
of slack, the client runs slightly faster (shorter tick period) until occupancy recovers; with too
much slack it runs slower. Changes go through `TickClock::nudge_time_scale`, which clamps them to
±`kernel.max_time_scale_nudge` (0.05 by default, the top of its range; resolved by delegated review on 2026-11-06, see NC-D2), so they are invisible. This
(Overwatch-style "time dilation") avoids discrete jumps that would cause input loss or
double-ticks. Errors over 250 ms trigger a hard resync: drop prediction history, snap to the
server tick + lead, and re-request a full owned-entity state.

The server owns the authoritative tick. Clients never tell the server what time it is; they tell
it which tick an input is for, and the server enforces that the claimed tick is within
`[last_applied + 1, server_tick + max_lead_ticks]` (anti-speedhack; out-of-window inputs are
dropped and counted for anti-cheat).

### Input pipeline

```mermaid
sequenceDiagram
    participant I as euc_input
    participant C as Client netcode
    participant T as Transport
    participant S as Server netcode
    participant G as Server gameplay tick
    I->>C: InputFrame (tick T, sub-tick sample times)
    C->>C: InputHistory.push(T); predict tick T locally
    C->>T: send inputs [T-5 .. T] delta-coded (Unreliable)
    T->>S: packet (may be lost; redundancy covers 5 losses)
    S->>S: jitter buffer[T] = frame (dedupe)
    G->>S: take input for tick T (or synthesize)
    S->>G: apply to owned pawn at tick T
    S-->>C: snapshot: server state @T, last_input_tick_applied = T, occupancy
    C->>C: Reconciler compares history[T] vs server @T
```

- Input frames are small (typically 50–90 bits, ≤ 200 bits worst case, per [input](../gameplay/input.md):
  buttons, quantised axes, absolute yaw/pitch at 16/15 bits, 8-bit sub-tick edge times). Six
  redundant frames per packet ≈ 40–70 bytes; with transport's 34-byte overhead and framing that is
  ≈ 10–15 KB/s upstream at 128 Hz and ≈ 5–7 KB/s at 60 Hz (caps: 16 KB/s P6, 8 KB/s P3).
- **Sub-tick precision**: `InputFrame` carries the sample time of a fire/press within the tick
  (8 bits of 1/256 tick). The weapon system uses it for the exact firing direction and the view
  time of the shot; movement still integrates per tick. This is what makes 60 Hz servers feel
  like higher rates for shooting (CS2-style sub-tick).

### Prediction and reconciliation

```mermaid
flowchart TB
    A[Snapshot arrives:<br/>server state of owned entity @ tick T] --> B{history T matches<br/>within tolerances?}
    B -->|yes| C[drop history < T; done]
    B -->|no| D[restore predicted components @T<br/>from server state]
    D --> E[for t in T+1..=now:<br/>run PredictionSet systems with InputHistory t<br/>on predicted entities only]
    E --> F[store new history; compute visual error<br/>old_render_pose - new_pose]
    F --> G[NetVisualOffset += error; decays over ~100 ms]
```

- **What is predicted**: entities the client owns (`Owner` from replication) and predicted spawns.
  Components with `#[predicted]` are snapshotted into history after each predicted tick (column
  copy through an ECS `RollbackSet` scoped to predicted entities; ≈ 200–600 bytes per tick for a pawn plus weapon state).
- **Re-simulation scope**: only `PredictionSet` systems run, only on predicted entities. Other
  entities are treated as kinematic obstacles at their interpolated (or latest server) poses
  because the client cannot know their future. The physics world steps the predicted bodies only
  (Interface request to physics: subset step), with static geometry and kinematic proxies for
  everything else.
- **Determinism requirement**: re-simulating tick T from the same state and input must produce
  the same result as the original prediction on the same client (same build, same platform), so
  a reconciliation that finds no server change produces no error. Cross-platform determinism is
  not required: server corrections cover differences.
- **Server-side messages for prediction**: replication attaches `last_input_tick_applied` per
  owned entity and the full-precision state of predicted components for the owner (precision
  profile "owner", not the distance-based profile).
- **A state with nothing to compare** (NETC-28): the history starts again at a snap (a state
  older than the ring, or ahead of the newest predicted tick, which drops the ring), at a
  resync and at the first predicted tick. A server state inside the ring's window but older
  than that start is skipped: it is neither compared nor snapped, and its values wait for the
  first state inside the history. A state older than the ring is skipped, not snapped to, after
  a compare inside the history (NETC-45, `reviews/netc45-fix-ruling.md`): the client is armed by
  any compare inside the history and disarmed by every snap and resync (connect included); armed,
  it skips such a state, writing nothing, inside a window of `ring_ticks` predicted ticks from the
  first skip, and the first state inside the ring is compared as usual. The bound holds per
  entity too: an entity not itself compared inside the history within `ring_ticks` of its own
  first skip snaps at its next such state, whatever other entities' compares did. Unarmed, at or
  past the window's deadline or the entity's own, or forced, such a state snaps; so do a missing slot inside the ring's window
  and a state ahead of the newest tick.
- **Predicted components are on the snapshot stream** (enforced at registration (NETC-31)): a
  snapshot-stream state carries every predicted component of the entity at its tick, and
  reconciliation compares an entity whole at that tick. A predicted component on the event
  stream, sent only on a change, can be lost or wrongly corrected. Whether to refuse one at
  registration or to compare each component at its own tick is Open (NETC-31).

  Resolution (delegated review, 2026-11-20): a predicted component must be on the snapshot
  stream. `Prediction::register` (and so `interpolate`) refuses one whose
  `Replicated::DESC.stream` is not `StreamKind::Snapshot` at compile time, and
  `#[derive(PredictedComponent)]` refuses `#[replicated(stream = event)]` on the same type.
  Comparing each component at its own tick (option 2) is not built; a game that needs it files
  an engine improvement, and relaxing the refusal then breaks no game.
- **Smoothing**: simulation state snaps to the corrected value (gameplay must be correct);
  only the rendered transform is smoothed via `NetVisualOffset`. Errors < 1 mm are ignored,
  1 mm–2 m decay with a 50 ms half-life, > 2 m (teleport, respawn) snap.
- **Abilities and weapons**: gameplay-framework derives prediction keys from `(input tick,
  ability slot)`. When the server rejects a predicted activation, the reconciliation restores
  the ability state (cooldown, ammo) and gameplay cancels predicted cosmetics.

### Interpolation and extrapolation

- Each remote entity with `#[interpolated]` components has an `InterpolationBuffer` (ring of 8
  states with server tick and arrival time). Render-time sampling picks the two states
  bracketing `render_server_time = estimated_server_time - interp_delay`.
- **Position**: cubic Hermite using positions and velocities at both ends (velocity replicated
  or derived), which removes the "rubber band" corners of linear interpolation at 20–30 Hz
  effective update rates for distant entities. **Rotation**: slerp of quantised quats.
  **Discrete** (stance, weapon id, animation state): step at the state's tick.
- **Adaptive delay** per client (not per entity): grows quickly (within 100 ms) on starvation,
  shrinks slowly (2 ms per second) when the buffer is healthy. Distant entities updated at lower
  rates use a per-class delay multiplier so they do not starve.
- **Extrapolation** when the newest state is older than `render_server_time`: dead reckoning from
  the last state with velocity (and angular velocity for vehicles/aircraft), capped by class,
  with a swept check against static collision. When new data arrives the error is blended out
  over 150 ms.

### Lag compensation on the server

```text
 per tick, after physics:   RewindBuffer.record(tick, hitbox poses of lag-compensated entities)
                            (physics owns storage; ≈ 20 hitboxes × 150 players × 32 ticks)

 when a HitClaim for view_time V arrives at server tick S:
   1. validate V:  S - V ≤ max_rewind; V ≈ S - (client lead + interp_delay) ± tolerance
   2. collect shots this tick; group by view time (bucket to 1/8 tick)
   3. for each bucket: RewindBuffer::view_at(statics, V) -> RewoundView (interpolated between ticks)
   4. re-trace each claim against the RewoundView (rewound hitboxes + statics, removed cover included)
   5. apply favour caps and cover rule; emit HitVerdict
```

- Rewinding never moves the real physics bodies: physics' `RewindBuffer::view_at` returns a
  `RewoundView<'a>` of hitbox colliders (interpolated between the two stored ticks bracketing V)
  that borrows the buffer and the statics. Hit-relevant statics removed after V (destroyed cover)
  are still in it, so the trace sees what the shooter saw. No restore step and
  no interference with the live simulation; many buckets can be evaluated in parallel jobs.
- **View time validation**: the server knows each client's lead and interp delay (clients report
  their interp delay in inputs; the server bounds it to its allowed range). A claimed V outside
  `expected ± (2·rttvar + 1 tick)` is clamped and counted (anti-cheat signal for backtracking
  cheats).
- **Favour the shooter, within caps**: the server accepts hits on a target's past position up to
  `server_rewind_ms` (default 350 ms; one key for the window and the favour cap, by the delegated
  ruling of 2026-11-08). Beyond that, rejects with `TooOld`.
- **Cover rule** (optional, on in competitive modes): if the target was behind full cover for
  more than `cover_grace_ms` (default 100 ms in competitive modes, at most `server_rewind_ms`) at
  server time S, a claim against its rewound position is downgraded to `Rejected(TargetInCover)`
  and the hit does no damage. Full cover is fixed geometry only (statics, and hit-relevant cover
  destroyed since); other players never count. The eye is the shooter's at S for hitscan and the
  projectile's position at the start of its impact step for a projectile. Reduces "shot behind the wall" complaints
  at the cost of some valid shots for high-ping shooters.

> **Resolution (delegated review, 2026-11-02).** Physics' `view_at` returns an owned `RewoundView` with no lifetime. It holds the statics snapshot and its rewound hitbox tree by `Arc`, so each bucket's view can go to a job, and anti-cheat's line-of-sight sampler can keep one past the tick. Where this spec says `RewoundView<'a>`, or that the view "borrows the buffer and the statics", read the owned type. `with_rewound_view` takes `f: impl FnOnce(&RewoundView) -> R`. `step_subset` is built by PHYS-18, returns `Result<(), PhysicsError>`, and moves kinematic bodies to their targets, so re-simulation drives proxies and the predicted pawn with kinematic targets each tick.

### Hit registration pipeline

```mermaid
sequenceDiagram
    participant W as Client weapon system
    participant N as Client netcode
    participant S as Server netcode
    participant P as Physics (rewound view)
    participant G as Server gameplay
    W->>N: fire at predicted tick T, sub-tick f, view time V
    N->>N: local trace vs interpolated targets -> cosmetic impact VFX now
    N->>S: HitClaim {T, f, V, origin, dir, weapon, seed, claimed target + hitbox}
    S->>S: validate tick window, fire rate (with gameplay), V plausibility
    S->>P: view_at(V) -> RewoundView, raycast/sweep (spread from seed)
    P-->>S: hit result
    S->>G: HitVerdict Confirmed/Adjusted/Rejected
    G-->>N: damage events via replication (hit marker, kill feed)
```

- The server re-traces itself; a claim's target is only used to detect disagreement (client said
  head, server says chest → `Adjusted`, damage per server). Claims for hits the server cannot
  reproduce are `Rejected(NoHit)`. Disagreement rates per client feed anti-cheat.
- Spread and recoil are deterministic from a per-shot seed derived from `(match seed, shooter,
  input tick, shot index)` so client and server compute the same pellet directions.
- Hit markers are shown on server confirmation (≈ RTT + input-buffer target + 1 tick) by default, from `HitConfirmed`
  (NETC-32), whose fire-to-confirm ticks the soaks judge against the Target outcome; a "predicted hit
  marker" option exists for casual modes. Blood/impact VFX are predicted cosmetics.

### Rollback mode (small deterministic games)

`RollbackSession` implements GGPO-style rollback for games where the whole simulation is small
and deterministic (fighting, arcade, sports, the P1 game if it adds online play):

- All players' inputs are exchanged (peer-to-peer or relayed through a server that forwards and
  checksums). Each client simulates every tick with predicted remote inputs (repeat last), saves a
  full world snapshot per tick (ECS `WorldSnapshot` from `World::capture_world_into` with a `WorldRollbackSet`, ECS-23; deterministic mode on), and on receiving a
  real remote input for a past tick restores that snapshot and re-simulates.
- Input delay 1–3 frames trades latency for fewer rollbacks; rollback window ≤ 8 frames.
- Requires the ECS deterministic executor and `euc_math` deterministic float mode; state checksums
  exchanged every 30 frames detect desyncs (dump both snapshots for agents to diff).

### Threading and memory

- Client: input send, clock sync and reconciliation run as `Critical` priority kernel jobs in
  `PreTick` (reconcile) and right after prediction (send). Re-simulation is serial per predicted
  entity group but parallel across independent groups (pawn vs. remotely-driven turret).
- Server: input buffer drain in `PreTick`; lag compensation in `Tick` (gameplay calls it during
  weapon systems); rewind buckets evaluated as parallel jobs.
- Memory: predicted history ≤ 64 KB per predicted entity group; interpolation buffers ≈ 8 states
  × ≈ 64 B × 2,000 remote entities ≈ 1 MB; server input buffers ≈ 150 clients × 32 slots (the 300 ms window at 60 Hz, rounded to a power of two) × one `InputFrame` each; hitbox
  history lives in physics' `RewindBuffer` budget.

## Public API sketch

Signatures only. `PredictedComponent`, `InputHistory`, `Reconciler`, `InterpolationBuffer`,
`LagCompensator`, `HitClaim`, `HitVerdict`, `ClockSync` and `RollbackSession` are canonical.

```rust
// ---------- Declaring predicted and interpolated state ----------
/// Implemented by #[predicted] (from euc_netcode_macros) on replicated components.
///
/// #[derive(Component, Reflect, NetCodec, Clone)]
/// #[replicated(condition = All)]
/// #[predicted]
/// pub struct CharacterState {
///     #[predict(tolerance = 0.001)] pub position_local: Vec3,
///     #[predict(tolerance = 0.01)]  pub velocity: Vec3,
///     pub movement_mode: MovementMode,          // exact compare
/// }
pub trait PredictedComponent: Replicated + Clone {
    /// True if `predicted` is close enough to `server` that no rollback is needed.
    fn matches(predicted: &Self, server: &Self) -> bool;
    /// Visual error contributed by this component (position/rotation delta), if any.
    fn visual_error(old: &Self, new: &Self) -> Option<VisualError> { let _ = (old, new); None }
}

/// Implemented by #[interpolated]; default Hermite/slerp/step chosen per field by reflection.
pub trait Interpolated: Replicated + Clone {
    fn interpolate(a: &Self, b: &Self, t: f32, dt_s: f32) -> Self;
    fn extrapolate(last: &Self, dt_s: f32) -> Self;
    /// The pose the sampler draws the entity at, if this component carries it (NETC-05).
    fn pose(&self) -> Option<(WorldPos, Quat)> { None }
}

/// System set containing every system allowed to run in prediction and re-simulation.
/// A named set (ECS-12a: sets are named labels, so a plugin library's sets survive its unload).
pub const PREDICTION_SET: SystemSet = SystemSet::new("netcode.prediction");

/// Resource visible to systems during re-simulation (e.g. to suppress one-shot cosmetics).
#[derive(Resource, Clone, Copy, Debug)]
pub struct PredictionContext {
    pub tick: u64,
    pub is_resimulating: bool,
    pub first_time_predicted: bool, // true only on the first simulation of this tick
}

// ---------- Clock ----------
#[derive(Resource)] // a Resource once the ECS systems arrive (NETC-03)
pub struct ClockSync { /* estimators, lead target, dilation, predicted tick */ }

pub struct ClockSyncConfig { pub tick_hz: u32, pub max_nudge: f64, pub max_lead_ms: u32 }

pub enum PredictedStep { Step { tick: u64 }, Resync { tick: u64 }, Hold }
pub enum ReportOutcome { Applied, Ignored }

impl ClockSync {
    pub fn new(config: ClockSyncConfig) -> Result<Self, NetcodeError>; // 30 or 60 Hz (TICK_RATES)
    /// Fed by netcode systems from the owner slot of each snapshot and transport's stats.
    pub fn on_server_report(&mut self, report: &ServerTimingReport, stats: &TransportStats)
        -> ReportOutcome;
    /// Once per client kernel tick.
    pub fn advance(&mut self) -> PredictedStep;
    /// Nudges the clock, then keeps the scale the clock took.
    pub fn apply(&mut self, clock: &mut TickClock) -> f64;
    pub fn is_synced(&self) -> bool;
    pub fn server_tick_estimate(&self) -> f64;        // fractional server tick "now"
    pub fn predicted_tick(&self) -> u64;              // client simulation tick
    pub fn lead_ms(&self) -> f32;
    pub fn lead_target_ms(&self) -> f32;
    pub fn time_dilation(&self) -> f32;               // finite, within 1 ± kernel.max_time_scale_nudge
    pub fn resyncs(&self) -> u32;
    pub fn holds(&self) -> u32;
}

#[derive(Clone, Copy, Debug, PartialEq)] // not Reflect: reflection has no u64 yet
pub struct ServerTimingReport {
    pub server_tick: u64,
    pub last_input_tick_applied: u64,
    pub input_buffer_occupancy_ticks: Option<f32>, // signed arrival margin; None: no input arrived
    pub input_buffer_target_ticks: f32,
    pub inputs_late: u16,    // cumulative, wrapping
    pub inputs_dropped: u16, // cumulative, wrapping
}

impl ServerTimingReport {
    pub fn to_bytes(&self, out: &mut Vec<u8>);
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NetcodeError>;
}
impl NetCodec for ServerTimingReport { /* the same layout */ }

pub fn max_lead_ticks(max_lead_ms: u32, tick_hz: u32) -> u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub struct TickRate { pub hz: u16 } // 60 or 128

// ---------- Inputs ----------
// As built (NETC-02).
pub fn netcode_channels(b: ChannelLayoutBuilder, schema: &InputSchema) -> ChannelLayoutBuilder;
pub struct NetcodeChannels { pub input: ChannelId }
impl NetcodeChannels {
    pub fn from_layout(layout: &ChannelLayout, schema: &InputSchema) -> Result<Self, NetcodeError>;
}
pub fn describe_layout(layout: &ChannelLayout) -> String;

/// Client: inputs by tick (the frame carries its tick), kept until acked and while the ring has room.
pub struct InputHistory { /* ring of Option<InputFrame> */ }

impl InputHistory {
    pub fn new(capacity: usize) -> Self;
    pub fn push(&mut self, frame: InputFrame) -> Result<(), NetcodeError>;
    pub fn get(&self, tick: u64) -> Option<&InputFrame>;
    pub fn ack_through(&mut self, tick: u64);
    pub fn range(&self, from: u64, to_inclusive: u64) -> impl Iterator<Item = &InputFrame>;
    pub fn newest_tick(&self) -> Option<u64>;
    pub fn acked_through(&self) -> Option<u64>;
}

pub struct InputSender { /* base redundancy */ }
impl InputSender {
    pub fn new(base_redundancy: u8) -> Self;
    pub fn redundancy(&self, stats: &TransportStats) -> usize;
    pub fn encode(&self, history: &InputHistory, stats: &TransportStats, schema: &InputSchema,
                  out: &mut Vec<u8>) -> Result<usize, NetcodeError>;
}
pub fn decode_input_message(bytes: &[u8], schema: &InputSchema) -> Result<Vec<InputFrame>, NetcodeError>;

/// Server: one per owning connection, adaptive depth.
pub struct ServerInputBuffer { /* ring of frames, bitmasks, target, stats */ }

impl ServerInputBuffer {
    pub fn new(config: InputBufferConfig, schema: &InputSchema) -> Result<Self, NetcodeError>;
    pub fn receive(&mut self, bytes: &[u8], arrival_tick: f64, server_tick: u64) -> ReceiveOutcome;
    pub fn take(&mut self, tick: u64) -> Result<TakenInput, NetcodeError>;
    pub fn timing_report(&mut self, server_tick: u64) -> ServerTimingReport;
    pub fn target_ticks(&self) -> f32;
    pub fn occupancy_ticks(&self) -> f32;
    pub fn stats(&self) -> &InputBufferStats;
}

pub struct InputBufferConfig { pub tick_hz: u32, pub max_lead_ms: u32, pub initial_target_ticks: f32 }
pub enum TakenInput { Real(InputFrame), Synthesized(InputFrame) }
pub enum ReceiveOutcome { Accepted { kept: usize }, Malformed, Flooded }
pub struct InputBufferStats { /* real, synthesized, streaks, late, dropped_out_of_window,
                                  duplicates, malformed, forged_flags, flooded */ }

// ---------- Reconciliation ----------
#[derive(Resource)]
pub struct Reconciler { /* histories, pending server states, error accumulators */ }

impl Reconciler {
    /// Called from the replication sink when authoritative state for a predicted entity arrives.
    pub fn on_server_state(&mut self, entity: Entity, tick: u64, state: PredictedStateRef<'_>);
    /// Runs in PreTick: compare, rollback and re-simulate if needed. Returns ticks re-simulated.
    pub fn reconcile(&mut self, world: &mut World, inputs: &InputHistory) -> ReconcileReport;
    /// Drops predicted entries gameplay tagged with `key` (its `PredictionKey` value) when the
    /// server rejects that activation. Netcode stores the key; it does not interpret it.
    pub fn discard_tagged(&mut self, key: u32);
    pub fn stats(&self) -> &PredictionStats;
}

#[derive(Clone, Debug, Default, Reflect)]
pub struct ReconcileReport {
    pub rollbacks: u32,
    pub ticks_resimulated: u32,
    pub max_position_error_m: f32,
    pub components_mismatched: Vec<&'static str>,
}

/// Render-only offset decaying toward zero; read by the transform extraction.
#[derive(Component, Reflect, Default, Clone, Copy)]
pub struct NetVisualOffset { pub translation: Vec3, pub rotation: Quat, pub half_life_s: f32 }

/// Predicted spawn awaiting a server NetEntity.
#[derive(Component, Reflect, Clone, Copy)]
pub struct PredictedSpawn { pub owner_tick: u64, pub spawn_index: u16, pub expires_tick: u64 }

// ---------- Interpolation ----------
#[derive(Component)]
pub struct InterpolationBuffer<T: Interpolated> { /* ring of (server_tick, arrival, T) */ }

impl<T: Interpolated> InterpolationBuffer<T> {
    pub fn push(&mut self, tick: u64, arrival: NetInstant, value: T);
    /// Sample at fractional server tick; extrapolates up to the class cap.
    pub fn sample(&self, server_tick: f64, cap_s: f32) -> Option<Sampled<T>>;
    pub fn starved(&self, server_tick: f64) -> bool;
}

pub enum Sampled<T> { Interpolated(T), Extrapolated { value: T, age_s: f32 } }

/// The client's interpolation time, a world resource (NETC-05). Render time runs on the real
/// frame clock; the delay adapts within `interp_delay_min_ms`..`max_ms`.
#[derive(Resource)]
pub struct InterpolationClock { /* render clock, offset, jitter, delay, stats */ }

impl InterpolationClock {
    pub fn render_tick(&self) -> Option<f64>;         // fractional server tick being rendered
    pub fn delay_ms(&self) -> f32;
    pub fn newest_tick(&self) -> Option<u64>;         // newest server tick heard
    pub fn stats(&self) -> InterpolationStats;        // frames, starved, extrapolated, held, capped
}

// ---------- Lag compensation and hit registration ----------
/// Sent by the client with the fire input (same packet). Quantised on the wire.
#[derive(Clone, Debug, Reflect, NetCodec)]
pub struct HitClaim {
    pub shooter: NetEntity,
    pub weapon: NetEntity,
    pub fire_tick: u64,
    #[net(bits = 8)] pub sub_tick: u8,          // 1/256 tick
    pub view_time: TickTime,                     // server tick + fraction of rendered targets
    pub origin: WorldPos,
    pub direction: QuantizedDir,
    pub shot_index: u16,                         // seeds spread
    pub claimed: Option<ClaimedHit>,
}

#[derive(Clone, Copy, Debug, Reflect, NetCodec)]
pub struct ClaimedHit { pub target: NetEntity, pub hitbox: u8, pub distance_m: f32 }

#[derive(Clone, Debug, Reflect)]
pub enum HitVerdict {
    Confirmed { target: NetEntity, hitbox: u8, point: WorldPos },
    Adjusted { target: NetEntity, hitbox: u8, point: WorldPos, claimed_hitbox: u8 },
    Miss,
    Rejected(HitRejectReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum HitRejectReason { TooOld, ViewTimeImplausible, NoHit, TargetInCover, FireRate, InvalidWeapon, OriginMismatch }

/// Server resource. Wraps physics `RewindBuffer` and `SceneQuery`.
#[derive(Resource)]
pub struct LagCompensator { /* bucketing, caps, stats */ }

impl LagCompensator {
    /// Validate and resolve a batch of claims for this tick in parallel buckets.
    pub fn resolve(&mut self, claims: &[(ConnectionId, HitClaim)], world: &World,
                   physics: &PhysicsWorld, rewind: &RewindBuffer,
                   out: &mut Vec<(ConnectionId, HitVerdict)>);
    /// Generic rewound query for gameplay (melee, explosions with LoS, ability targeting).
    pub fn with_rewound_view<R>(&self, view_time: TickTime, rewind: &RewindBuffer, statics: &SceneQuery,
                                f: impl FnOnce(&RewoundView<'_>) -> R) -> Result<R, NetcodeError>;
    pub fn max_rewind_ticks(&self) -> u32;
}

/// ECS events for gameplay and anti-cheat.
pub struct HitResolved { pub shooter: ConnectionId, pub claim: HitClaim, pub verdict: HitVerdict,
                         pub rewind_ms: f32 }

// ---------- Rollback mode ----------
pub struct RollbackSession { /* players, input queues, snapshots, checksums */ }

pub struct RollbackConfig {
    pub players: u8,                 // 2..=8
    pub input_delay_frames: u8,      // 0..=3
    pub max_rollback_frames: u8,     // ≤ 8
    pub checksum_interval: u16,      // frames
    pub topology: RollbackTopology,  // PeerToPeer or Relayed
}

impl RollbackSession {
    pub fn new(cfg: RollbackConfig, world: &World) -> Result<RollbackSession, NetcodeError>;
    pub fn add_local_input(&mut self, player: u8, frame: InputFrame) -> Result<(), NetcodeError>;
    /// Advance one frame: may restore and re-simulate. World must be in deterministic mode.
    pub fn advance(&mut self, world: &mut World, tick_schedule: &mut Schedule) -> Result<RollbackReport, NetcodeError>;
    pub fn desync(&self) -> Option<DesyncInfo>;
}

// ---------- Plugin and errors ----------
pub struct NetcodePlugin { pub role: NetRole, pub tick_rate: TickRate, pub config: NetcodeConfig }
impl EnginePlugin for NetcodePlugin { /* registers sinks with replication, systems, cvars */ }

#[derive(thiserror::Error, Debug)]
pub enum NetcodeError {
    #[error("view time {view:?} outside rewind window (now {now}, max {max_ticks} ticks)")]
    OutsideRewindWindow { view: TickTime, now: u64, max_ticks: u32 },
    #[error("world not in deterministic mode; rollback requires it")]
    NotDeterministic,
    #[error("desync at frame {frame}: local {local:#x} remote {remote:#x}")]
    Desync { frame: u64, local: u64, remote: u64 },
    #[error("input for tick {0} outside accepted window")]
    InputOutOfWindow(u64),
}
```

Example: a movement system that runs in prediction.

```rust
fn move_character(
    ctx: Res<PredictionContext>,
    inputs: Query<&CurrentInput>,
    mut q: Query<(&mut CharacterState, &CharacterParams, &Owner)>,
) {
    for (mut state, params, owner) in q.iter_mut() {
        let Ok(input) = inputs.get(owner_entity(owner)) else { continue };
        integrate(&mut state, params, input);       // deterministic, no wall clock, no RNG
        if ctx.first_time_predicted { /* footstep audio only on first prediction */ }
    }
}
// world.add_fn_system(move_character.into_system().in_set(PREDICTION_SET));
```

## Data formats and schemas

- **Input channel** (added by `netcode_channels`): `input` = `Unreliable`, priority 4, above
  every replication channel, with `MAX_MESSAGE_BYTES`. The message, `euc.netcode.input` v3, is
  newest first, written by `BitWriter`: a 4-bit count (1 to 15; the sender writes at most 12),
  the newest frame whole (`InputFrame::write` against no frame), then each older frame
  delta-coded against the newer one before it (a negative zig-zag tick delta), then zero padding
  to a byte. Each frame is followed by its view lag (v2, NETC-06): a presence bit, then a
  varuint of round((tick − render tick) × 16), at most 4096 (256 ticks); a client sends none
  before its render clock starts. Each message decodes on its own: there is no baseline from
  earlier packets. The reader refuses a zero count, a malformed frame, ticks that do not
  decrease, a view lag past 4096, and, when it reads the whole message, more than 7 trailing bits
  or a set padding bit. A typical 6-frame message is 53 bytes without view lags, and a view lag
  of 8 to 1023 sixteenths adds 17 bits a frame; the worst case (12 frames of the largest schema,
  every field at its widest, and the largest view lag) is 725 without hit claims. After the view
  lag, each frame carries its hit claims (v3, NETC-06 part B), riding with the fire input so the
  server has both in the same tick: a presence bit, then a 2-bit count less one (1 to 4), and per
  claim the weapon slot (3 bits), the low 8 bits of the shot's sequence number, a presence bit
  and the target's 32-bit `NetEntity`, the hit zone (3 bits), and the shot origin less the
  shooter's position in centimetres, 3 × 14-bit two's complement (±81.91 m; −8192 is refused).
  Every frame a message carries keeps its claims (NETC-55), so a claim rides as many messages
  as its frame; until NETC-55 only the newest 3 did (`CLAIM_REDUNDANCY`, now every place a
  message holds). A message is sent within `MAX_INPUT_SEND_BYTES` (958, one datagram at the
  lowest `net.mtu_floor`): past it the oldest frames give up their claims first, counted. Twelve
  frames of the widest schema with 4 claims each would be 1,189 bytes, so that case gives some up;
  a typical schema's message stays far below it.
- **`InputFrame` wire layout** is owned by [input](../gameplay/input.md); netcode adds only the
  tick framing and redundancy. Typical encoded frame 50–90 bits, worst case ≤ 200 bits. Input
  implements `InputBitWriter`/`InputBitReader` for `euc_math`'s `BitWriter`/`BitReader`, so
  netcode needs no adapter. Netcode adds its `input` channel and the `euc.input` schema to the
  layout together (`ChannelLayoutBuilder::schema(INPUT_SCHEMA_NAME, schema.hash())`).
- **Server timing report**: carried in each snapshot for the owner in replication's owner slot as
  `ServerTimingReport` (a typical report is under 10 bytes, at most 26). The layout, written by
  `BitWriter`, in order, then zero-padded to a byte:
  - `server_tick` as a varuint (below `MAX_WIRE_TICK`, 2^53);
  - `server_tick − last_input_tick_applied` as a varuint;
  - a presence bit, then the arrival margin as a zig-zag varint of round(ticks × 16), clamped to
    ±64 ticks (non-finite is 0);
  - the target as a varuint of round(ticks × 16), clamped to 0 to 7.9375;
  - `inputs_late` and `inputs_dropped` as varuints;
  - (version 2, NETC-32) a 4-bit confirm count, at most 8, then per confirm the shooter's slot (3
    bits), the shot (8 bits), the hits (6 bits, at most 32) and, only when hits > 0, the best zone
    (3 bits). The worst case is 365 bits, 46 bytes of the 64-byte owner slot.

  `from_bytes` refuses a truncated report, an overlong varint, a tick out of range, a last applied
  tick past the server tick, a margin or target out of range, a count past `u16`, more than 7
  trailing bits, any set padding bit, more than 8 confirms and a confirm's hits past 32. The
  report has no version byte: the layout is versioned once per connection by the
  `euc.netcode.timing` schema at version 2
  (`TIMING_REPORT_SCHEMA_NAME`, `TIMING_REPORT_SCHEMA_VERSION`), which NETC-02's layout helper adds
  beside `euc.input`.
- **Verdict delivery**: `HitVerdict` is not sent directly; gameplay emits damage/hit-marker events
  through replication (`events` channel). The shooter's own hit confirm rides the owner slot's
  timing report (NETC-32, above), repeated until acked, and arrives as `HitConfirmed`. In dev builds, verdicts with server hitbox poses are
  sent on a debug channel for the hitbox overlay.
- **Net debug capture** (`.mnetcap`): last 10 s of `{tick, predicted states, server states, inputs,
  reconcile reports, clock sync samples}` for one client, RON for small captures, binary + zstd
  otherwise; attached automatically to bug reports and agent repro bundles.
  > **Resolution (NETC-08).** Built as binary plus zstd only, at format version 1, over the last
  > `netcode.capture_seconds` (10); its layout is in the NETC-08 paragraph of Implementation
  > status. Whether small captures also get a RON form stays Open. The engine attaches a capture
  > to nothing and sends it nowhere: `NetcodeClient::snap_seen` tells a game's bug-report flow
  > that a correction passed the snap distance, and the game decides whether to ask the player
  > and upload.
- **CVars owned**:

| CVar | Default | Meaning |
|---|---|---|
| `netcode.tick_hz` | 60 | Server tick rate for the mode (30, 60 or 128) |
| `netcode.input_redundancy` | 6 | Inputs per packet (adaptive up to 12 under loss) |
| `netcode.input_buffer_target_ticks` | 1.0 | Server jitter buffer target (adaptive 0.5–3) |
| `netcode.max_lead_ms` | 300 | Maximum client lead accepted by the server |
| `netcode.max_rewind_ms` | 250 | The client's prediction history (README §2.4); three ticks more at 30 Hz |
| `netcode.server_rewind_ms` | 350 | The server's rewind window for shots, and the favour cap; three ticks more at 30 Hz (350 becomes 433 ms, 150 becomes 233) |
| `netcode.cover_grace_ms` | 100 (competitive), off (casual) | Victim-in-cover rule |
| `netcode.interp_delay_min_ms` / `max_ms` | 16 / 100 | Adaptive interpolation delay bounds |
| `netcode.extrapolate_cap_ms` | pawn 100, vehicle 250 | Dead-reckoning caps per class |
| `netcode.smoothing_half_life_ms` | 50 | Visual error decay |
| `netcode.snap_distance_m` | 2.0 | Errors above this snap |
| `netcode.predicted_hitmarkers` | false | Show hit markers before server confirmation |
| `netcode.capture_seconds` | 10 | Seconds of `.mnetcap` capture a client keeps (0 = off, at most 30) |
| `netcode.rollback.input_delay` | 2 | Rollback mode input delay frames |

## Integration points

| Module | Netcode consumes | Netcode provides |
|---|---|---|
| [replication](replication.md) | `ReplicationSink`, `Owner`, `NetEntity`, `Rpc`, snapshot ticks, the `SnapshotMsg` owner slot for `ServerTimingReport`, handshake fields | Sinks for predicted/interpolated components; `#[predicted]` marks as reflection attributes, so replication sends owner-precision state with no crate edge back |
| [transport](transport.md) | `Packet` timestamps, `TransportStats`, `Unreliable` channel | `input` channel declaration |
| [physics](../simulation/physics.md) | `RewindBuffer` (`view_at(statics, TickTime) -> RewoundView<'a>`, `rewound_batch_raycast`, `pose_at`; removed hit-relevant statics such as destroyed cover stay in it), `SceneQuery` (`raycast`, `sweep`, `batch_raycast`), `PhysicsSnapshot`, `PhysicsWorld::step_subset`, deterministic stepping | Rewind requests with `TickTime` view times; prediction re-simulation steps through `step_subset` |
| [input](../gameplay/input.md) | `InputFrame` (timestamped, network-serialisable), `InputSchema` hash, `InputRecorder` | the `input` channel with its `euc.input` layout schema (input implements the bit adapters),  per-tick input delivery to server gameplay (`CurrentInput` component) |
| [ecs](../core/ecs.md) | `SnapshotFilter` column snapshot/restore, `WorldSnapshot`, deterministic executor, `Schedule` subsets | `PredictionSet`, `PredictionContext` |
| [runtime-kernel](../core/runtime-kernel.md) | `TickClock::nudge_time_scale` (time dilation, clamped to ±`kernel.max_time_scale_nudge`), `NetReceive`/`NetSend` phases, `TaskPriority::Critical`, latency markers | Clock dilation requests |
| [gameplay-framework](../gameplay/gameplay-framework.md) | — (gameplay is L4 and calls into netcode) | `PredictedComponent`, `InputHistory`, `HitClaim` construction helpers, `LagCompensator`, `HitVerdict`, `HitResolved` events, `Reconciler` (`discard_tagged` for prediction keys), `PredictionContext` |
| [vehicles](../simulation/vehicles.md) | `VehicleNetState` and pure `step_vehicle`, registered by gameplay as `PredictedComponent` (no crate edge) | Owned-vehicle prediction and interpolation for remote vehicles |
| [animation](../simulation/animation.md) | `AnimNetState`, registered by gameplay as an interpolated component (no crate edge) | Interpolation of animation state/phase for remote characters |
| [anti-cheat](anti-cheat.md) | — | `HitResolved` (verdicts, disagreement), synthesized-input counts, view-time clamps, input window violations |
| [telemetry-liveops](../build-ops/telemetry-liveops.md) | — (L5 reads diagnostics metrics) | Prediction error, rewind distance, hit agreement, latency breakdown aggregates as `Metrics` |
| [verification](../ai-tooling/verification.md) | — (its `PlaytestBot` drives netcode from L6) | Bot client support, `HitVerdict`, misprediction metrics, hit-reg accuracy suite, net debug captures |
| editor-shell (studio) | — | Prediction/rewind overlays, misprediction counters, net capture viewer |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `netcode.*` commands |

**Interface requests**

- **physics**: both requests resolved. `RewindBuffer::view_at(statics, TickTime) -> RewoundView<'a>`
  serves sweeps, melee and `with_rewound_view` without mutating the live world, and
  `PhysicsWorld::step_subset` steps only listed bodies for re-simulation.
- **runtime-kernel**: `TickClock::nudge_time_scale` clamps to `kernel.max_time_scale_nudge` and does
  not affect the render clock. The default was open for a person (0.02 in the code and files, 0.05
  requested by NC-D2); the NETC-01 review recommended 0.05, and the delegated review of 2026-11-06
  set it to 0.05 (see NC-D2). At 0.05 a 100 ms RTT step (a 50 ms lead change) converges inside the
  2 s target; at 0.02 it cannot (2.5 s minimum).
- **ecs**: run a schedule restricted to one system set (`PredictionSet`) and to a filtered
  entity subset, for re-simulation.

## Performance budgets

Per-phase targets follow the [roadmap](../../archive/roadmap/README.md): P3 16 players at 60 Hz (server
tick ≤ 3 ms); P6 150 participants at 60 Hz (≤ 12 ms) and 128 Hz for sessions of 48 or fewer
(≤ 6 ms); P7 150 participants at 128 Hz in the densest pockets (≤ 6 ms, README §2.4).

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Client reconcile + re-simulate, worst case (owned pawn + vehicle, full window: 15 ticks at 60 Hz, 32 at 128 Hz) | ≤ 0.8 ms | 1.5 ms | `bench_resim_window` |
| Client reconcile, typical (no mismatch) | ≤ 0.02 ms | 0.05 ms | Client profile |
| Client interpolation of 150 remote pawns + 300 vehicles/props per frame | ≤ 0.15 ms | 0.3 ms | `bench_interp_450` |
| Added input latency from netcode on the local pawn | 0 ticks | 0 ticks | Latency markers (README §2.3 ≤ 25 ms competitive) |
| P3: server lag compensation per 60 Hz tick (16 players, ≤ 40 shots) | ≤ 0.1 ms | 0.2 ms | `bench_rewind_16x60` |
| P6: server lag compensation per 60 Hz tick (150 players, ≤ 200 shots, 20 hitboxes each) | ≤ 0.6 ms | 1.0 ms | `bench_rewind_150x60` |
| P6: server lag compensation per 128 Hz tick, sessions of ≤ 48 (≤ 100 shots) | ≤ 0.25 ms | 0.4 ms | `bench_rewind_48x128` |
| P7: server lag compensation per 128 Hz tick, densest pockets (150 players, ≤ 120 shots) | ≤ 0.4 ms | 0.7 ms | `bench_rewind_150x128` |
| Server input buffer handling, 150 clients | ≤ 0.05 ms per tick | 0.1 ms | `bench_input_buffer_150` |
| Hit registration agreement (server confirms client claim) at ≤ 150 ms RTT | ≥ 99% (P3, P6, P7) | 98% | Hit-reg accuracy suite (roadmap P3, P6) |
| Hit verdict latency | ≤ RTT + 1 tick for 99% | RTT + 2 ticks | Server/client timestamp correlation |
| Misprediction visible snaps (> 5 cm) | ≤ 1% of corrections | 2% | Prediction error telemetry (README §2.4) |
| Reconciliations per minute, `good_wifi` profile, normal play | ≤ 6 | 20 | Bot soak |
| Interpolation starvation (extrapolating) at `cross_continent` | ≤ 1% of frames | 3% | Bot soak |
| Clock sync convergence after connect or 100 ms RTT step | ≤ 2 s | 4 s | Integration test |
| Upstream per client (inputs + claims), 60 Hz / 128 Hz | ≤ 6 / 10 KB/s | 8 / 11 KB/s (with replication's 5, the 16 KB/s cap in README §2.4) | Bot soak (roadmap upstream ≤ 8 KB/s P3, ≤ 16 KB/s P6) |
| Rollback mode: 8-frame rollback of a P1-scale world | ≤ 2 ms | 4 ms | `bench_rollback_8` |

Note on the hit verdict latency row. Resolution amendment (delegated review, 2026-11-25): the hard limit under loss
(`reviews/netc51-pr711-review.md`, Q2). Hit verdict latency at most RTT + input-buffer target + 1
tick for 99% of shots, unchanged. Hard limit: that plus 1 tick, plus one tick for each tick the
loss of the shot's input frame made the server fire it after its predicted tick, and one for
each snapshot to the shooter lost in an unbroken run from the judging tick, each measured per
shot. With no such loss, the hard limit is that plus 1 tick, as before. The soak also judges the
return leg on its own: from the judging to the confirm's arrival, less the lost run, at most the
link's one-way latency and jitter + 1 tick on loopback. Built by NETC-51 (done).

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| GGPO (MIT) | latest; verify at implementation time | Reference | `RollbackSession` design: input delay, advantage, checksum desync | C library; owns the game loop; built for small deterministic sessions, not 150-player shooters | Reimplement the session in-house on ECS snapshots. Do not link GGPO |
| `backroll` (MIT / Apache-2.0) | latest stable | Reference | Rust reading of the same rollback loop | Owns simulation stepping; no lag-compensated hitscan; not our ECS | Do not depend on it. `RollbackSession` is ours |
| Source engine lag compensation, and the public Valve / Riot talks on rewind | — | Reference | Rewind window, favour-the-shooter caps, "already in cover" | Not a library | The algorithm in "Lag compensation on the server" is that technique, bounded by `netcode.max_rewind_ms` (250) |
| Gaffer on Games, "Fix Your Timestep" and the snapshot-interpolation series | — | Reference | Clock, interpolation buffer, jitter | Articles, not code | Names the techniques already in this doc |

Prediction, reconciliation and hit registration are in-house. They have to sit on our `RewindBuffer`, `InputFrame` and replication snapshots. A third-party netcode loop would own the tick we already split across kernel, replication and physics.

## Everything needed to be fully operational

- **Physics**: `RewindBuffer::view_at`, `rewound_batch_raycast` and `PhysicsWorld::step_subset`, all in the physics spec.
- **Kernel**: `kernel.max_time_scale_nudge` with a range up to 0.05. Its default was open for a person; the delegated review of 2026-11-06 set it to 0.05 (NC-D2), and Ollie may override it.
- **Replication**: the `SnapshotMsg` owner slot for `ServerTimingReport`.
- **Conditioner profiles** from [transport](transport.md): `lan`, `good_wifi`, `cross_continent`, `mobile_hotspot`, `terrible`. The hit-reg suite runs on all of them.
- **Bot drivers**: [verification](../ai-tooling/verification.md) `PlaytestBot` plus `InputRecorder` traces for the scripted shooters.
- **PIE**: two local clients and a listen or dedicated server, with the prediction and rewind overlays from the debug tools in "What to build".
- **Mode table**: 16 players at 60 Hz (P3); 150 players at 60 Hz and ≤ 48 players at 128 Hz (P6); 150 players at 128 Hz only in P7's densest pockets. Match config comes from [online-services](online-services.md), which must not advertise the P7 mode early.
- **Captures**: `.mnetcap` attached to bug reports when prediction error exceeds the snap threshold.

### Definition of done

- [ ] All 23 "What to build" items exist behind the API in this doc.
- [ ] P3: 16 players, 60 Hz, hit agreement ≥ 99% at ≤ 150 ms RTT, reconcile hard limit met, added local input delay is 0 ticks.
- [ ] P6: 150-player rewind bench at 60 Hz meets the 1.0 ms hard limit and sits inside the 12 ms server tick. The 128 Hz bench is the ≤ 48-player one (0.4 ms hard limit, 6 ms tick). A 150-player 128 Hz bench is not a P6 gate.
- [ ] P7: the 150-player 128 Hz bench meets the 0.7 ms hard limit inside a 6 ms tick.
- [ ] ≥ 99% of corrections under 5 cm on the `good_wifi` bot soak at P6 (98% is not the P6 bar; see the budget table).
- [ ] Misprediction does not play a second footstep or a second shot sound (`first_time_predicted`).
- [ ] Rollback mode desync on the P1-scale fixture is detected by checksum within one interval.
- [ ] Agent surface contract tests green.

## Testing and acceptance criteria

The hit-reg suite is a headless dedicated server plus scripted shooters driven by `InputRecorder`.
The transport `NetConditioner` applies one profile at a time: `lan`, `good_wifi`, `cross_continent`,
`mobile_hotspot`, `terrible`. Agreement is "server verdict matches the client's claimed target and
hitbox, or `Adjusted` to a hitbox on that same target". A miss the client also called a miss counts
as agreement. `Rejected` on a claim the client presented as a hit counts as disagreement.

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Dilation stays inside ±`kernel.max_time_scale_nudge`, input window drop, view-time clamp, cover rule, redundancy dedupe, predicted-spawn expiry | All branches of those paths |
| Property | Re-simulate tick T from the stored state and the same `InputFrame` | Bit-identical predicted components on one client, one build, 1k scripted ticks, zero drift |
| Integration | Two clients, `good_wifi`, scripted duel, 60 Hz | Verdict within RTT + 2 ticks for every shot; damage only from `Confirmed` or `Adjusted` |
| Hit-reg | Suite at ≤ 150 ms RTT | Agreement ≥ 99% (P3, P6 and P7 gates). Hard floor 98%, matching the budget table |
| Negative | View time older than `netcode.server_rewind_ms`, origin off the shooter, fire faster than the weapon | `Rejected(TooOld \| OriginMismatch \| FireRate)`; gameplay applies no damage |
| Golden | `.mnetcap` of the scripted duel | Byte match, or a human-approved diff |
| Perf | `bench_resim_window`, `bench_interp_450`, `bench_rewind_16x60`, `bench_rewind_150x60`, `bench_rewind_48x128`, `bench_rollback_8` | Hard limits block merge; > 5% regression versus baseline blocks merge |
| Phase gate | `bench_rewind_150x128` | P7 only. A P6 merge does not run it and does not fail for its absence |
| Soak | 150 bots, 60 Hz, 1 hour, `good_wifi` | Reconciliations ≤ 20/min; snaps > 5 cm ≤ 1% of corrections (P6 bar; 2% is only the hard limit); lag-comp p99 ≤ 1.0 ms |
| Soak | 48 bots, 128 Hz, 30 min, `good_wifi` | Lag-comp p99 ≤ 0.4 ms; upstream ≤ 12 KB/s |
| Clock | 100 ms RTT step after connect | Lead back inside the buffer target within 4 s (target 2 s) |
| Rollback | P1-scale world, one forced divergent system | Checksum reports `Desync` within one `checksum_interval`; a clean run reports none |
| Alloc | Client reconcile when nothing mismatched | 0 allocations |

P6's 150-player soak is 60 Hz. A configuration that puts 150 players on a 128 Hz tick is a
misconfiguration in P6, not a performance goal. The 6 ms ceiling at 128 Hz is the ≤ 48-player soak.

## Implementing with AI

### Task slicing (in order)

1. **`ClockSync` and `ServerTimingReport` parsing**, dilation only, 60 Hz fixed. Context: "Clock sync and time dilation". Gate: the 100 ms RTT-step test. Do not negotiate 128 Hz in this task.
2. **Input sender, redundancy, server jitter buffer, synthesized-input flag.** Context: input pipeline and [input](../gameplay/input.md) `InputFrame`. Gate: loss of 5 consecutive packets still delivers every tick; out-of-window inputs are dropped.
3. **`PredictedComponent`, history ring, `Reconciler`, `PredictionSet`.** Physics re-simulation uses `PhysicsWorld::step_subset`. Gate: property test (re-sim matches).
4. **`NetVisualOffset` and `first_time_predicted`.** Gate: a resimulated tick does not emit a second footstep event.
5. **`InterpolationBuffer` for remote pawns.** Gate: `bench_interp_450` and the starvation counter on `cross_continent`.
6. **`LagCompensator` and `HitClaim` / `HitVerdict`** on `RewindBuffer::rewound_batch_raycast`, and `with_rewound_view` on `RewindBuffer::view_at`. Gate: negative tests, a destroyed-cover fixture and the 16-player hit-reg suite.
7. **Projectiles, favour cap, cover rule.** Gate: a target in cover for > `cover_grace_ms` rejects; a legal sub-tick shot confirms.
8. **`RollbackSession` on the P1 fixture.** Separate from the shooter path. Gate: checksum test. Human review on the determinism requirement.
9. **P6 benches:** `bench_rewind_150x60` and `bench_rewind_48x128` only. Gate: hard limits inside 12 ms (150 players, 60 Hz) and 6 ms (≤ 48 players, 128 Hz).
10. **Agent surface and `.mnetcap`.** Gate: contract tests.
11. **P7, later:** `bench_rewind_150x128` and the densest-pocket tick switch. Not scheduled against a P6 branch.

### Context each task needs

This doc's matching subsection, the neighbour API named in the task (physics `RewindBuffer` and
`SceneQuery`, replication `Owner` / `NetEntity`, input `InputFrame`), the crate `AGENT.md`, and
the budget row the task's bench must hit. Task 6 builds `with_rewound_view` on physics' `RewoundView`;
the agent never invents a second collider history.

### Invariants to put in every prompt

1. The server re-traces. A `HitClaim` never applies damage by itself.
2. Re-simulation runs only `PredictionSet` systems, only on predicted entities and their proxies.
3. Simulation state snaps to the server correction. `NetVisualOffset` is render-only.
4. Lag compensation reads a rewound query view. It does not move live physics bodies.
5. One-shot cosmetics (footsteps, muzzle, predicted VFX) run only when `first_time_predicted` is true.
6. Time dilation stays inside ±`kernel.max_time_scale_nudge`. Errors under 250 ms do not jump the clock.
7. P6 does not require 150 players at 128 Hz. That bench is P7.
8. Same client, same build, same input and state → the re-sim matches the original prediction. Cross-platform bit identity is not required.

### Known traps

- Treating `bench_rewind_150x128` as a P6 exit bar, or advertising that mode from match config.
- "Fixing" a desync by relaxing `matches()` tolerances until the property test is meaningless.
- Playing audio or spawning VFX inside a system that also runs on re-simulation, without the `first_time_predicted` guard.
- Mutating the live `PhysicsWorld` inside `resolve` and restoring it afterwards. Use the query view.
- Linking GGPO or `backroll`. `RollbackSession` sits on ECS snapshots.
- Storing a full `WorldSnapshot` per tick for the shooter path. Shooter history is predicted-component columns, capped at 64 KB per entity group.
- Rewriting `netcode.server_rewind_ms` downward to paper over peeker complaints. The cap is a mode decision, reviewed by a human.

### Human review required

Changes to `max_rewind_ms`, `server_rewind_ms`, or the cover rule; any competitive mode with non-zero added input delay; the rollback checksum failure policy; and the physics interface (`view_at`, `step_subset`) if the signatures move.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under `netcode.`. Reads need
`world.read`. `inject_latency` needs `net.simulate`; `hitreg_scenario` needs `session.manage` and
`net.simulate`, plus `perf.measure` for its timings; `capture` needs `capture`. All calls are
audit-logged. Tools follow `AgentSurface` (`Permission`, not the kernel `Scope`).

| Command | Input | Output | Side effects |
|---|---|---|---|
| `netcode.clock` | `{world}` | Lead, interp delay, dilation, server-tick estimate | None |
| `netcode.buffers` | `{connection}` | Input occupancy, interp starvation, redundancy depth | None |
| `netcode.prediction` | `{entity}` | Last `ReconcileReport`, visual error, history depth | None |
| `netcode.hit` | `{match_tick}` | `HitResolved` rows for that tick | None |
| `netcode.inject_latency` | `{profile}` | `{applied}` | Dev and PIE only; sets the transport conditioner |
| `netcode.hitreg_scenario` | `{scenario, profile, tick_hz, players, phase?}` | Agreement, p99 rewind µs, disagreement samples | Runs the suite headless. Refuses `tick_hz: 128` when `players` > 48 unless `phase: "P7"` is set |
| `netcode.capture` | `{seconds}` | `.mnetcap` id | Writes a capture in the session |

> **Resolution (NETC-08).** The tools are named `netcode_clock`, `netcode_buffers`,
> `netcode_prediction`, `netcode_hit`, `netcode_inject_latency` and `netcode_capture`, after every
> other surface's `module_tool` names (the MCP tool-name rule takes no dots); this is a naming
> change, not a design change. As built: `netcode_clock` takes `{client?}`; `netcode_buffers` takes
> `{client?}` or `{server?, connection}`; `netcode_prediction` takes `{client?, entity?}` and also
> gives `StepCounts` and the entity's `NetVisualOffset`; `netcode_hit` takes `{server?, match_tick}`
> and gives the per-connection `VerdictCounts` too, from the last 120 ticks; `netcode_inject_latency`
> takes `{endpoint?, profile}` and exists only in a `tools` build; `netcode_capture` takes
> `{client?, seconds?}` and gives `{id, path, bytes, ticks, ...}`, written to the host's capture
> directory. Reads need `world.read`. `netcode_hitreg_scenario` is built by NETC-19: see
> its paragraph under Implementation status.
>
> **Resolution (NETC-19).** A tool takes one permission (`ToolDesc::permission`), so
> `netcode_hitreg_scenario` needs `net.simulate` alone, not `session.manage` and `net.simulate`
> with `perf.measure` for its timings: it opens no session of the host's, and its timing is
> reported as wall time on shared cores. Whether agent tools should take more than one permission
> is Open.

Invariants exposed to agents: the eight invariants above. `netcode.hitreg_scenario` is the gate
that keeps a P6 run off the 150-player 128 Hz bench.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P3–P5 | 16 players at 60 Hz: prediction, reconcile, interpolation, hitscan rewind, sub-tick fire. Rollback mode for the small deterministic games. Vehicles interpolate; owned-vehicle prediction can be kinematic | P6 public tests at 150 players, or the resim window misses 1.5 ms once vehicles predict for real |
| v2 | P6 | 150 players at 60 Hz inside 12 ms, with lag compensation ≤ 1.0 ms. 128 Hz only for modes of ≤ 48 players, inside 6 ms, lag compensation ≤ 0.4 ms. Adaptive buffers, projectile catch-up, cover rule, owned vehicles | The sim can hold 150 players at 128 Hz inside 6 ms, which is a P7 requirement, not a P6 one |
| v3 | P7 | Switch to 128 Hz in the densest pockets with 150 players still connected, lag compensation ≤ 0.7 ms inside that 6 ms tick. Prediction state survives a shard handoff by replay of `InputHistory` on the destination, not by copying hitbox memory | — |

P4 and P5 keep the v1 shooter path and add vehicle interpolation (P4) and longer-lived sessions
(P5). They do not move the 150-player budget earlier. The roadmap marks those phases as "↑" on
this module: same netcode, more callers.

## Risks and open questions

- **Clock convergence.** The kernel nudge default was open for a person (0.02 in the code and files, 0.05 requested by NC-D2 and recommended by the NETC-01 review); the delegated review of 2026-11-06 set it to 0.05, so a 100 ms RTT step converges inside 2 s. The 4 s hard limit stays as the test's failure line at both 0.02 and 0.05. Do not keep a private collider copy or clock in this crate.
- **Re-sim cost once the owned vehicle is in `PredictionSet`.** Mitigation: `bench_resim_window` includes the vehicle. If it misses 1.5 ms, shrink the predicted component set before lowering the tick rate.
- **Cover rule versus high-ping shooters.** A legal hit can become `Rejected(TargetInCover)`. Mitigation: the rule is on only in competitive modes, and `server_rewind_ms` (the favour cap) stays a human-tuned setting. Open question: per-weapon grace. Not in v2.
- **A system in `PredictionSet` reads wall-clock time or an unseeded `Rng`.** Re-sim then diverges every tick. Mitigation: the property test, and a lint that `PredictionSet` systems do not call `Instant::now`.
- **P6 match config requests 128 Hz with a 150-player cap.** Mitigation: `netcode.hitreg_scenario` refuses it, and [online-services](online-services.md) must not advertise it (ON-D7). This crate logs and falls back to 60 Hz if a config still arrives.
- **Rollback mode mistaken for the shooter path.** Full-world snapshots at 150 players will not fit the tick. Mitigation: `RollbackSession` is a separate type, capped at 8 players and 8 frames.
- **Melee: decided** (delegated, `reviews/crowd-ruling.md`). A client's swing is swept at the attacker's view time on every tick its window is open, under hitscan's cap and cover rule (GAME-86). Before the view times have warmed up, or when no view can be built, it is swept in the live world, as a shot is.
- **Open question**: whether explosion line-of-sight uses the attacker's view time or the server tick.
- **Proposed:** no new module. Shard handoff of input history stays in this crate at v3, using replication's `ShardHandoff` as the trigger.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| NC-D1 | Server re-traces every claim | The client's trace is a cosmetic hint | Accepting the claimed hitbox when the rewind "almost" agrees |
| NC-D2 | Time dilation inside ±`kernel.max_time_scale_nudge` (0.05 requested), hard resync only past 250 ms | Jumps drop or double inputs | Snapping the client tick whenever the offset drifts |
| NC-D3 | Sim state snaps; only `NetVisualOffset` eases | Gameplay and hit registration need the corrected pose immediately | Easing the authoritative position |
| NC-D4 | Rewind is a query view | The live tick must not stall on a restore of 150 bodies | Mutate-and-restore of the physics world |
| NC-D5 | Shooter history is predicted columns, not world snapshots | 64 KB per owned group fits the client; a world snapshot does not fit a 150-player re-sim | GGPO-style full snapshots on the 150-player path |
| NC-D6 | P6 128 Hz is ≤ 48 players; 150 players at 128 Hz is P7 | Matches README §2.4 and the [roadmap](../../archive/roadmap/README.md) phase table | A single 150-player 128 Hz budget used as the P6 gate |
| NC-D7 | `RollbackSession` is a second mode | Fighting and arcade need different bounds (≤ 8 frames, deterministic world) | One rollback loop for shooters and fighting games |

NC-D2's nudge default. Resolution (delegated review, 2026-11-06): 0.05 by the Decision Maker under Ollie's delegation of person-only calls; reasoning in reviews/netc01-expansion-review.md Q1. Ollie may override it.
