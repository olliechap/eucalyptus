# Anti-cheat (`euc_anticheat`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-11-09 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | networking |
| Layer | L4 Gameplay |
| Crate(s) | `euc_anticheat` (server validators, detection, review); `euc_anticheat_server` (server: reads the accepted manifests at launch, PKG-13); `euc_anticheat_integrity` (client: `IntegrityProvider`, `DevNull`, `SignedBuild`; depends on `euc_anticheat` for the shared types, never the reverse; side `client`, so no dedicated-server build links it) |
| Depends on | [replication](replication.md), [prediction-lag-compensation](prediction-lag-compensation.md) (including netcode's `ValidationLimits` and `NetValidation`, filled by `euc_gameplay_net`; anti-cheat does not depend on gameplay-framework, GAME-14), [diagnostics](../core/diagnostics.md); downward extras: [physics](../simulation/physics.md) (`RewindBuffer::view_at`), [transport](transport.md) |
| Used by | [online-services](online-services.md) (enforcement), [telemetry-liveops](../build-ops/telemetry-liveops.md) (event export) |
| Phase first needed | P3 (v1 server validation); v2 at P6; v3 at P7 |
| Status | Design |

## Implementation status

**Done.** Event and case types (ACHT-01, done). `euc_anticheat` (L4, shared, so a dedicated server links it; it links no presentation crate) holds the types the validators, the detection model and online services share. A `ViolationEvent` (also an ECS event) names its tick, its subject (`SubjectId::Connection` or `Account`, never an address), its `ViolationKind`, its `Severity` and a `ViolationDetail` of a reason code with the observed and allowed values. A `CaseBook` keeps the review cases: an `Info` event is counted only; a `Review` or `Restrict` event goes to the subject's live case in the match, opening one if there is none; a model score above `anticheat.model_threshold` does the same and keeps the case's highest score. New evidence opens a `Watching` case again, and `Dismissed`, `RestrictRequested` and `BanRequested` cases take none, so a later event opens a new case. A (match, subject) has at most one live case: `open_case` files only `Open` cases with at least one event or a score that pass `ReviewCase::check` (at most 64 events, all about the case's subject, a score in 0..=1), rebuilds their replay span from their events, merges them into the subject's live case when there is one and records a `Filed` decision either way, and `Watch` and `Reopen` are refused while another case holds the slot. A `Restrict` event requests a matchmaking restriction without a person only for the kinds listed in code (`ViolationKind::auto_restrictable`: `Movement`, the speed envelope, and `FireRate`) with `anticheat.auto_restrict` on, which can only switch the list off; a score never restricts or bans, and scores outside 0..=1 are refused. A person's `CaseAction` (watch, dismiss, reopen, request a restriction or a ban, each at a tick) moves a case through the same state machine, and requests queue `EnforcementRequest`s for online services (`take_enforcement`) carrying the match, the case and their `RequestOrigin` (`Person`, or `AutoRule` with the kind and reason code; a filing's decision is `Filed`). A case keeps its first `MAX_CASE_EVENTS` (64) events and its first `MAX_CASE_DECISIONS` (32) decisions (each move's status, origin and tick) and counts the rest, and covers its events' ticks with a `ReplaySpan` (its `replay_id` stays 0 until replication binds a replay). A case file is versioned RON (`CASE_FILE_VERSION` 1; `ReviewCase::to_ron` and `from_ron`, which refuses a newer file before reading its body and checks the case), with `MatchId(u128)` as 32 hex digits. `AntiCheatSettings::from_values` reads the seven `anticheat.*` keys ACHT-01 added (every key since, twenty in all) with their declared ranges; none is live, since nothing in the server loop runs validators yet. `CaseBook::publish` writes `anticheat.*` gauges to diagnostics. Tests: `tests/cases.rs` (22).

Build integrity, both sides (ACHT-06, done). `euc_anticheat::integrity` (shared, no file IO) holds `BuildDigest` (blake3-256; a file's digest is plain blake3 of its raw bytes, the same bytes as `ContentHash` and `euc_package::Digest`; 64 lower-case hex digits in text), the versioned RON `BuildManifest` (`BUILD_MANIFEST_VERSION` 1: a build id, the executable and the sorted native modules, each named by its `/` path relative to the package root and refused unless normalised, sorted and unique; `from_ron` refuses a newer version before the body, and any version but 1), its id `manifest_digest()` and the module-set digest, each blake3 `derive_key` under its own dated context over a fixed encoding (never the RON text, so CRLF cannot change an id), the 98-byte `Attestation` (version, stamp, then the manifest, executable and module-set digests) and the 5-byte `Heartbeat` (version, `seq` from 1), whose decoders read the version first, then the length, then the stamp, and never panic. The server's `IntegrityMonitor` is pure and clock-free (the caller's monotonic `now_ms`; `tick` only stamps events): `connect` starts the clock, `attest` judges the first attestation against a set of `AcceptedManifests` keyed by manifest id (one per client platform package, each checked on insert; a second attestation, or one from a connection the monitor does not know, is ignored and counted), `heartbeat` accepts only an increasing `seq` after the attestation, `poll` reports a connection with no attestation, or no heartbeat, for twice `heartbeat_s`, once per stop, and `step` applies a call's heartbeats before polling so a server stall flags nobody. A verdict carries the outcome (`Ok`, `Mismatch` with code `UNKNOWN_MANIFEST`, `EXECUTABLE` or `MODULES`, `DevAccepted`, `DevRefused`, `NotAttested`, `HeartbeatStopped`), the stamp the server recorded (`Signed` only after `Ok`, `Dev` after any dev attestation, never from the client's byte), `disconnect` (only with `integrity_required` and an outcome other than `Ok` or `DevAccepted`) and an `Integrity` event, `Review` for a mismatch against a known manifest and `Info` otherwise, never `Restrict`; the monitor disconnects nothing itself. Only a `tools` build has `IntegrityPolicy::accept_dev`, which the host sets for editor, PIE and dev servers and which no setting reads. `euc_anticheat_integrity` (L4, client) holds `IntegrityProvider`, `DevNull` (attests `Dev`) and `SignedBuild::from_files`, which hashes the running executable and the manifest's modules from the package root once (a missing module folds a marker digest in and mismatches; only an unreadable executable is an error), and `manifest_from_files`, a test and dev helper. No vendor SDK, no key, no new third-party crate; neither setting is live. Tests: `tests/integrity.rs` (27, and 2 more with `tools`) and `euc_anticheat_integrity`'s `tests/signed_build.rs` (11).

**Done (input and RPC validators, ACHT-04, done).** The scheduler: `ServerValidator` (a name, a cadence in ticks, `inspect(&mut self, &InspectCtx, &mut Vec<ViolationEvent>)`; `&mut self` because "pure" means pure over the world and every validator keeps per-connection state) and `AntiCheatServer` (`new(match, tick_rate, event_interval_s, CaseBook)`, `register_validator`, `view_reset`, `tick(world, tick, connected) -> TickReport`, `take_events`, the case book). `InspectCtx` is `#[non_exhaustive]` with a constructor and carries the world, the tick and tick rate, the connected set, the connections that `left` (every validator drops their state) and the view resets. A validator runs when `(tick + index) % cadence == 0`, in registration order, reporting connections in id order, so the same inputs give the same events. One rate limit holds one event per (subject, kind, code) per `anticheat.event_interval_s`, passes a more severe one, and puts the count held back in `ViolationDetail::suppressed` (`#[serde(default)]`); the events go to the case book. `tick` returns counts, not the spec's microseconds: the crate reads no clock, so the host times the call. It is not a plugin yet: the game calls `tick` after netcode has filled `ServerInputs`, until ACHT-10 moves it into the server loop. `InputValidator` reads netcode's taken frames and cumulative counters: a stick pair (the game names its axes on `InputLimits`) over 1 plus the larger of `anticheat.stick_slack` and the pair's own rounding from its axis bits (`Info`, `Review` at `anticheat.stick_count` in `anticheat.strike_window_s`); the view's speed between consecutive real frames, `Review` only for a gamepad stick view over `InputLimits::max_stick_view_rad_per_s` `anticheat.view_strikes` times in the window, and `Info` for a mouse, keyboard, gyro look (`InputFrameFlags::GYRO_LOOK`), flick stick or a mode with no stick cap, the baseline starting over after a gap, a synthesised frame or a view reset; the synthesised share over `anticheat.synth_window_s` above `anticheat.max_synth_ratio` (`Info` once, then `Review`, at most once a window, recording only after the connect warm-up); flooded and malformed messages past `anticheat.flood_allowance` (`Info`); frames dropped for running ahead (`Info`, `Review` at `anticheat.ahead_count`); forged synthesised flags (`Review`). The synthesised share and the ahead count wait out `anticheat.warmup_s` after connect and after each resync-sized timing report. `RpcRejectionCounter` diffs replication's per-client `RpcRejections::totals` (not the 16-entry list) into `RPC_PROTOCOL`, `RPC_RATE` (at `anticheat.rpc_rate_strikes` in the window) and `RPC_INVALID`, all `Info`, including the last refusals of a connection that left that tick (replication disconnects for a protocol error in the same receive); an event carries counts and a code, never argument bytes. `AntiCheatSettings` reads the eleven new rows (none live) and builds `InputThresholds` and `RpcThresholds`. The client's frame assembler keeps every 2D action inside the unit disc. Tests: `tests/validators.rs` (17), `tests/replication.rs` (a flood and a protocol error from a real `ReplicationServer`), `tests/soak.rs` (ten simulated minutes on a bursty `cross_continent` link, zero `Review`), `tests/alloc.rs` (no allocation in a steady tick or a held-back flood tick), `tests/bench.rs` (the flood bound; the ignored release bench `bench_server_tick_150` with a live flooding endpoint), and `euc_input/tests/stick_disc.rs` (2). The 2% flood gate is not met: a flood at transport's per-poll cap adds about 3 ms to the server tick, nearly all of it transport's poll and decryption (the build spec's Built note has the numbers).

**Done (validation data, GAME-14, done).** Validators read movement envelopes and fire limits from netcode's `ValidationLimits` and each pawn's `NetValidation`, which `euc_gameplay_net` fills on the server from the same weapon library and movement params the game steps with. `tests/limits.rs` runs the real `AntiCheatServer` over a server world built as a game builds it, with two test validators: a speed hack at 1.5 times the envelope and shots 2 ticks apart at 600 rpm are caught, a buffed pawn and one slowing after its buff ends are clean, and a weapon with no limits gives `Info` "no data", never a violation. The real validators are ACHT-02's.

**Done (movement and fire-rate validators, ACHT-02, done).** Both checks judge the server's own simulation, so they are defence in depth: an excess means a gameplay or mod fault, not the client's doing, and they report `Review` at most, never `Restrict` (the Resolutions in "Movement and fire rate"). They read netcode's server record (`euc_netcode::record`): each networked pawn's `ServerMotion` and each weapon's `FireBucket`, which `euc_gameplay_net` writes on `ServerInputs::tick`, the tick the host passes to `AntiCheatServer::tick`. `MovementValidator` (`anticheat.movement_slack`, read by `AntiCheatSettings`; live once `AntiCheatServer` is in the server loop) takes horizontal, up and down speed between a pawn's samples and bounds each by the carried ceiling `K = max(s·E + allowance, min(K′, x′ + (s − 1)·E))`, with `E` the field-wise maximum of both samples' modes' effective envelopes (`NetValidation`, else `ValidationLimits`) and the step-up and snap-down allowances on the ground; it resets on a first sample, a new owner or a view reset, skips the sample of a discontinuity and the next, and takes the ceiling from the speed after; a missing envelope is `Info` "no data" and judges nothing on the state from before the gap: the first sample with an envelope re-bases the same way. A pawn with no owner is counted, never reported. `FireRateValidator` reports each weapon's new overdraws as `Review`, with an error log line for its first; netcode refuses those shots and rejects their claims with `HitRejectReason::FireRate`. `UnmatchedClaimValidator` (`anticheat.unmatched_window_s`, `anticheat.unmatched_share`, read by `AntiCheatSettings`; live with the movement slack) takes each connection's share of claims that matched no server shot over the window from `LagCompensator::connection_stats`: above the share it is `Info`, and `Review` from `UNMATCHED_MIN_CLAIMS` (30) claims. `CheckCounters` counts movement excesses (and the unowned share), overdraws and unmatched reviews and publishes them as `anticheat.*` gauges. The server's record systems are pinned: `gameplay_net.record_before_respawn` between `physics.sync_out` and `gameplay.respawn`, then `gameplay_net.respawn_mirrors` (a respawned pawn's mirrors written from its gameplay state, so prediction steps it from where it respawned instead of putting it back) and `gameplay_net.record_motion` before `gameplay.camera`. Tests: the unit tests in `motion.rs` (momentum carried in the air, a slide, a landing and after a buff is clean; 1.5 times the envelope gained, a slow climb and a gain after a launch are caught; stairs are clean; a gap with no envelope re-bases; a view reset and an owner change drop the ceiling to the floor unchecked) and `fire.rs` (the unmatched share at, just above and below 30 claims, per window, `FireRate` claims in the denominator, a connection that left, no lag compensator); `tests/limits.rs` (C1: the host passes `ServerInputs::tick`, and a hold counts server ticks after a late install and a skipped run); `euc_gameplay_net`'s `tests/anticheat.rs` (an 8-bot soak on `cross_continent` with prediction and rollback, one bot a strip of the course's floor behind an end wall, 2 minutes at 60 Hz in CI and 10 minutes ignored and run in release, with 0 `Review` or `Restrict` and every discontinuity stamp one of the script's respawns and warps; the schedule order; an honest pawn on the course never stamped; an owned pawn that falls below the kill height respawns once and stays; `External` stamped in and out and clean; a ride on a moving platform stamped and clean; every outside move clean and an unmarked raw move `Review` only; an injected cooldown fault refused, its claims rejected and reviewed; a client predicting twice the rate reaching `Review` and an honest one on `cross_continent` staying below over three windows) and `tests/fire_bucket.rs` (the real weapon step never overdraws, in every fire mode at 60 to 3,600 rpm and 60 and 128 Hz); `tests/bench.rs` (`bench_ac_16`, `bench_ac_150x60`; the numbers are in the build spec's Built note).

**Done (visibility policy, ACHT-03, done).** `VisibilityPolicy` is a replication `RelevancyPolicy` that withholds the pawns and projectiles a client could neither see nor hear, with margins derived from the connection's latency (the Resolutions in "Information hiding"). `install_visibility(world, registry, settings, VisibilityConfig)` registers it with `add_relevancy_policy` and adds the `anticheat.visibility_gather` system, which takes each tick's `GameplayLoudness` events and the weapons that fired (netcode's `FireBucket`, mapped to their carrier through `NetRelevancyParent`); it refuses a world with no physics or a configured class the registry lacks. The view point is the pawn's eye, or for a `NetViewKind::ThirdPerson` camera the centre of its boom (the eye moved back along the look by the follow distance), with the shoulder offset (`ServerMotion::view_side_m`) widening the sideways peek on both sides, which `euc_gameplay_net`'s `publish_interest` sets as the client's view. A candidate is kept when it is heard (within the larger of `anticheat.visibility_hearing_m` and its own movement noise, `ServerMotion::noise_radius_m`, or inside the radius of a discrete `GameplayLoudness` it made within `anticheat.visibility_noise_memory_ms`; since GAME-42 a shot is heard only through its noise), in sight (one of five rays from the eye, its sides and the top of the viewer's reach to the target's chest, head and sides is clear of `VisibilityConfig::blocking_layers`, skipping characters and rewound movers), or held for `anticheat.visibility_hysteresis_ms`; owned entities, teammates, forced entities and other classes are never judged, and a carried entity hides with its carrier (REPL-26), as a loudness its carried entity makes is heard as its carrier's. Projectiles are judged by `VisibilityConfig::point_classes` (`projectile` by default): a point target has no record, so its speed is estimated from its last two origins, while a judged pawn with no `ServerMotion` is kept and counted. `euc_gameplay_net` spawns projectiles with the `NetProjectileClass` resource's class when it is set, so they are judged as projectiles rather than as their weapon. A viewer with no pawn uses the widest envelope of the match; with no envelope at all, every candidate is kept. A target the cap keeps is cleared from its hold, so it is judged again from scratch, and `FireBucket::note_shot` records a shot for weapons with no fire limits. The margins come from `LagCompensator::connection_stats`' ceiling and the pawns' envelopes (`NetValidation`, else `ValidationLimits`, with netcode's new `jump_apex_m` and `ServerMotion::eye_height_m`): the viewer's eye may move `v_view × T` sideways and `min(jump_apex_m, max_up × T)` up, the target `v_target × (k + 1) / hz`, with `T` capped at `netcode.server_rewind_ms`. A hidden target is cast at every `anticheat.visibility_rejudge_ticks` ticks, staggered, and a pass casts at most `anticheat.visibility_max_rays` rays nearest first; past the cap, and with no view, frame or physics, every candidate is kept (it fails open) and counted. `install_visibility` reads the four settings through `AntiCheatSettings`; none is live, since nothing in the server loop installs the policy yet (the game does, until ACHT-10 puts anti-cheat in the server loop). `VisibilityCounters` publishes `anticheat.visibility_rays`, `_drops` and `_fail_open`, and a fail-open with no record or no reach warns once. Replication's `RelevancyCandidate` now carries the source entity and origin, behind constructors. Tests: `tests/visibility.rs` (20: a wall, glass, a fence and a door, a corner and a jump-peek within the margins, the hold, hearing, a shot and a loudness, the own pawn, a teammate and a prop, no view, no frame or physics, the ray cap, the stagger, determinism, install errors, a target the cap keeps judged again, a pawn standing in between, a pawn with no record and a projectile at its origin, a viewer with no pawn, a third-person shoulder and a carried entity's noise; and the ignored `bench_visibility_16`), `tests/alloc.rs` (a steady visibility pass for 16 clients allocates nothing), and `euc_gameplay_net`'s `tests/visibility.rs` (a peek round a wall's edge, a sprint across a gap and a jump-peek over a crate, each on `good_wifi` and `cross_continent` over real replication: the hidden target is absent on the client, and the client holds it with two samples before its predicted eye first has a clear ray to the target as drawn; the leads are in the build spec's Built note; the server relevant to client 0 for at least the interpolation delay plus the round trip before the first clear ray; a third-person pawn's view is its boom's centre; and a projectile fired behind a wall never reaches client 0, while one in the open does). Networked vehicles do not block sight for it (GAME-80): they are hit-relevant movers, and what is behind one is sent.

**Done (line-of-sight sampler, ACHT-05, done).** `LosSampler` (a `ServerValidator`, cadence 1, `anticheat.line_of_sight`) re-traces a sample of confirmed hitscan hits along the server's own ray in the rewound view the verdict used. Netcode's `HitResolved` carries the server's trace for a `Confirmed` or `Adjusted` hitscan hit as `HitTrace`: the view time the shot's rewound view stood at after NETC-06's clamps (`LagCompensator::rewound_time`, so a clamped view is the one it used), the shot's origin, where it hit the target, the shooter's pawn and the entity hit, what a shot from a vehicle's seat went through (`HitTrace::through`: the vehicle and who sat in it, passed over by the sampler too; no trace with more than 8), and the weapon's bullet layers (`euc_gameplay_weapons::bullet_filter`, the filter `trace_in` uses, solids only), never the visibility policy's sight mask. The sampler builds `RewindBuffer::view_at` at that time, which still holds cover removed after it, and casts from the origin to 1 cm short of the hit with those layers, the shooter's and the target's bodies and entities left out, with the colliders under them by `ChildOf`, walking up from the collider hit (the trace names a hit zone's owning pawn as the target, so a headshot past the target's own chest zone is not blocked, while a wall that shares a parent group with the pawn still blocks); anything in the way is a `LineOfSight` event at `Review` (`los_codes::BLOCKED`, observed the distance to the blocker, limit the distance to the hit), never `Restrict`, and the verdict and damage stand. What it catches: NETC-07's cover rule already refuses a hit through fixed geometry when the server traces it, so an honest server never confirms a blocked hit; the sampler is defence in depth against hits through rewound kinematic or removed cover and server-path bugs. It is not an aimbot detector: perfect aim along a clear line passes. Sampling: an `Adjusted` hit is always checked; otherwise every hit while the server judged at most `EVERY_HIT_SHOTS` (40) shots over the last second, and one in `anticheat.los_sample_n` per shooter above that, by a counter; at most `anticheat.los_max_per_tick` (16, new, not live until `AntiCheatServer` is in the server loop) checks run a tick, the rest shed and counted. `LosStats` counts traced, checked, sampled-out, shed, unviewable (the view left the rewind window; of them, the rows judged late, `late_unviewable`, NETC-25) and blocked hits, readable after registration through `stats_handle`. Projectiles send no `HitResolved` (NETC-07 judges them where they land) and are not checked; swings make no claims yet. Tests: `tests/los.rs` (cover destroyed after the view is reported and a view after its removal is clear; the shooter's and target's own bodies do not block, nor the target's own hit zones, while another pawn's zone does and so does a wall in the same parent group as the target; a sensor and a collider on a layer outside the bullet layers do not block, the same wall on a seen layer does; one in `los_sample_n` above 40 shots a second and every hit again once the second passes; `Adjusted` always sampled; the tick cap sheds and counts; a view out of the rewind window is unviewable; the setting is declared and read), `euc_netcode`'s `tests/lagcomp.rs` (the rewound time of a clamped and a too-old shot is the view it used), and `euc_gameplay_net`'s `tests/anticheat.rs` (on the hit-registration scene every confirmed hit carries a trace and all 90 are re-traced clear; the 8-bot soak raises no line-of-sight finding). Budget in the build spec's Built note.

**Done (server seats, BEH-10).** A fill bot on one of the server's own seats (`ConnectionId::is_local_seat`) is judged by every validator with the same thresholds as a client. `AntiCheatServer::tick` puts an event whose subject is a seat in its `SeatTally` (by kind, code and severity, published as `anticheat.seat.<kind>.<severity>` gauges, with an error log for each `Review` or `Restrict` that passes the rate limit) instead of the case book: it never opens a case, never makes an `EnforcementRequest` and is not in `take_events`. `movement_excess_unowned` stays for pawns with no owner. The input validator reports a client-set `BOT` flag, which netcode clears, as `Info` under `BOT_FLAG`. Nothing exempts a frame for its `BOT` flag; only a seat's events change destination.

**Done (pawn pushes, ACHT-11, done).** A pawn pushed by another pawn is not a movement finding. The character controller credits each push out of an overlap to its source. A push out of another character's collider (`ColliderDesc::character`, set on every pawn capsule) is reported as `MoveResult::character_push`; gameplay's step sums it into `CharacterMovement::pushed_out`, and the server's motion record keeps a running total in `ServerMotion::pushed`. `MovementValidator` takes the change in that total off the feet's motion, capped per axis at what any pawn could move into it (the largest `s·E` of any recorded pawn in any mode, over the time between samples, plus two 0.02 m skins). A push above the cap stays judged. A push out of a kinematic door or platform (`MoveResult::mover_push`) stamps a discontinuity, as a carry does. A push out of level geometry or a dynamic prop is the pawn's own motion and is judged, because a pop out of a ceiling, a corner or a shoved prop is the exploit this check exists for. A push explains only itself, so running half again over the envelope while pushed is still caught, and no tick is skipped. The record also reads a pawn's feet from its `NetPawn` mirror, the step's own result, not from its `WorldTransform`: on the server a turning pawn's transform holds last tick's pose on every other tick (NETC-20, which ACHT-10 now waits for). Tests: `pawns_pushing_pawns_are_clean` (head-on, a sprint into a pawn walking back, and an angled meeting), `a_pop_out_of_level_geometry_is_the_pawns_own_motion`, and the cap and 128 Hz unit tests. BEH-10's bot fill soak is clean again with its clients beside the bots.

**Done (pawns pressed into walls, ACHT-12, done).** A pawn pressed into a wall by another pawn is pushed out of both in one step, and the wall pushes it back. `MoveResult::character_push` reported the whole push out of the pawn, so the validator took off more than moved and read the wall's push back, and the slide along the wall, as the pawn's own: the 16-client net soak's 6 findings in 10 minutes (4.38 m/s against 4.2). The push reported is now what the pawn kept of it, wall by wall (the physics spec gives the rule). Before PHYS-21 and PHYS-22 the soak's 10 minutes give 0 movement findings on seeds 1, 2 and 3. With them, seed 3 gives none and seeds 1 and 2 one movement `Review` each, a glancing move that ends inside a wall's skin (PHYS-25, on the P3b → P4 gate), not the push credit; the physics build spec's PHYS-21 Built note has the figures. Tests: `a_pawn_squeezing_between_pawns_and_a_wall_is_clean`, `a_speed_gain_while_held_against_a_wall_is_still_caught` (along the wall, back under the push, diagonally into it, out of a corner, with pushers off the axes, and up the steepest walkable ramp along the wall), `held_against_a_wall_on_the_steepest_walkable_slope_is_clean`, and the pinch, slope and invariant cases in `euc_physics`.

> Resolution (delegated review, 2026-11-15; `reviews/acht12-plan-review.md`, with its addenda): the credit is taken wall by wall and may point along a wall, so a colluding pawn holding another obliquely against a wall can slide it along at up to its own push speed without a finding, as a push in the open already could. A pawn's own sweep is never credited, nor a wall's pop out of its skin, nor motion out of a steep wall it was pressed into beyond a steep corner's final check (its tolerance: the walkable contacts' pushes across plus 1e-3 of the credit; PHYS-25's C6, `reviews/phys25-plan-review.md`, which replaces the tilt allowance), nor any climb beyond the push's own. The rule merged first credited the pop's part across the push, which gave one movement finding a seed once PHYS-21 and PHYS-22 landed. The cap, slack and envelopes are unchanged.

**Done (integrity on the wire and the server loop, ACHT-10, done).** Both ends add `anticheat_channels` to their channel layout: the channel `anticheat` (Reliable ordered, priority 0) and the schema `euc.anticheat.integrity` = 1, so a build without them fails at connect with `LayoutMismatch`. A message is one kind byte and a body: `Attest` and `Heartbeat` (ACHT-06's bytes) from the client, `Policy` (the server's `heartbeat_s`) and `Notice` (a coarse reason) from the server. `AntiCheatServerPlugin` (`euc.anticheat`, after replication) owns the `AntiCheatServer` and the `IntegrityMonitor`: at `NetReceive` it connects each connection whose `Hello` passed and sends it `Policy`, judges an attestation and queues heartbeats; at `Tick` it runs the validators on `ServerInputs::tick` and steps the monitor; at `NetSend` it files each verdict's event through the same rate limit and case book as a validator's (`AntiCheatServer::file`) and, where the verdict disconnects, sends `Notice` and then disconnects with `Kicked` once the notice is acked or after 4 × srtt (250 ms to 2 s). `register_engine_validators` adds the six engine validators from the resolved settings, and the host names the match with `begin_match`. The server's own seats are never connected to the monitor. The client's `IntegrityClientPlugin` (in `euc_anticheat_integrity`) hashes the install on a background job started when the app is built (`ProviderSource::SignedBuild`) or takes a ready provider (`DevNull`), attests once after `Hello` and the server's `Policy`, heartbeats at the server's interval (clamped to 5 to 120 s) and keeps the notice for the game's repair message. In `tools` builds a `Dev`-stamped connection under `accept_dev` is not disconnected for stopped heartbeats (a paused PIE session); one that never attests still is. The plugin also copies each connection's `TransportStats::rate_limited_drops` and `malformed_packets` into `ConnectionTransportStats`, which the input validator reports as `Info` only, once per `anticheat.event_interval_s`: the counts are unauthenticated, so an on-path spoofer can raise them and they never reach `Review`. Since TRAN-20 a datagram the replay window has already seen (an upstream duplicate or a replay) counts in `replays_rejected` only, not also in `malformed_packets`, so `malformed_packets` no longer rises on a link that duplicates packets; a threshold set from earlier counts reads lower now (PR #626 review, K2). Twenty `anticheat.*` settings are live (all but the five visibility keys); every one of them applies at the next server start (#415). Since PKG-13, packaging writes each client's `integrity.ron` and the server image carries the accepted set (below). Tests: `euc_anticheat_integrity/tests/wire.rs` (the integrity row end to end on loopback), `euc_anticheat/tests/server_loop.rs`, and the gameplay soaks run through the plugin.

**Done (accepted manifests at launch, PKG-13, done).** `euc_anticheat::integrity` names the files (`INTEGRITY_FILE`, `integrity.ron` at a client package's root; `ACCEPTED_MANIFESTS_DIR`, `/server/integrity`, and `ACCEPTED_MANIFESTS_ENV`, `EUC_ACCEPTED_MANIFESTS`, which the server image sets) and `AcceptedManifests::from_ron_files` turns `(file name, text)` pairs into a set without IO: in name order, refusing an empty set, a malformed file, a name given twice or two files holding one manifest, each by file name. The new server-side crate `euc_anticheat_server` (side `server`, layer 4) is the IO: `accepted_for_launch(&IntegrityPolicy)` reads nothing when integrity is not required, and otherwise fails closed before the server listens if the variable is unset or empty, not absolute, or names a folder that is missing, empty, or holds anything but valid `.ron` manifests; a `tools` dev server under `accept_dev` with the variable unset gets an empty set. `read_accepted_dir` is the folder read. The client reads its own sidecar with `euc_anticheat_integrity::read_package_manifest`. The verification soak's server launches through it. Tests: `euc_anticheat_server/tests/launch.rs`, `euc_anticheat/tests/integrity.rs` (`accepted_files`), and `euc_package/tests/integrity.rs` (a packed client attests `Ok` against the set its server image carries, read from the image's folder; a one-byte change to the executable or a module does not).

**Built (forged tap counts, ACHT-24, review).** `InputValidator` turns growth in netcode's `tap_overflow` (presses a frame's tap counts claim past what the synthesised run could hold, never applied) into findings: one strike a tick whatever the size, `Info` with code `TAP_OVERFLOW` (15), and `Review` at `anticheat.tap_strikes` (3) in `anticheat.strike_window_s`. One strike can be honest, when a hitch puts several presses in one frame. In `tests/soak.rs`'s simulated input path, 40,000 ticks a run, a player tapping up to 15 times a second raises nothing on `good_wifi`'s shape or at 1% loss in bursts and loses no tap at 5 or 10 a second (one of 9,820 at 15 a second, in a run past netcode's 16-tick limit for recovered presses); three hitches a second give at most 2 `Info` a run; forged counts go to `Review` within a second.

**Done (a server audit of clients' aim assist, ACHT-18, done).** `AimAssistAuditor`, a `ServerValidator` a game registers with its `ServerAimTargets` (the server's own targets over its rewound state) and the match's `SampleKey`, checks each frame's `AimAssistDelta` from netcode's `ServerInputs`. On every frame, assist on a mouse frame (`MOUSE_ASSIST`, code 10) and an axis past the bound (`ASSIST_OUT_OF_BOUNDS`, 11) are `Review`. On a sample, about one in `anticheat.assist_sample_n` assisted frames with a baseline per connection, drawn by a keyed hash of the connection and tick under the server's secret key so a client cannot predict it, and at most `anticheat.assist_max_per_tick` a tick from a start that moves each tick, it rebuilds the tick's `AssistInput` from the frames (the previous frame's view, the look, `assist_moving` over the game's axes, the source) and recomputes it with `aim_assist` as `audit_check` does, with the mode's `max_tier` and tuning from the server. A delta no honest choice recomputes within a codec step (any tier up to the mode's, the gyro toggle, no held target or the one named) is `ASSIST_DIFFERS` (12), `Info` only unless a game opts in to `Review` at three in the strike window, never `Restrict`; a delta that agrees but names another target agrees. The two settings are declared, not live. Tests: `tests/assist.rs`. The player's tier reported and targets named by net id are ACHT-21, below.

**Done (the player's assist tier declared, and targets named by net id, ACHT-21, done).** The frame names its aim-assist target by net id (`INPUT_FRAME_VERSION` 3, input spec), so the auditor matches it in the server's own list whatever the game's order. The client declares its player's tier and gyro toggle once a session and on change in `AimAssistDeclaration`, a reliable `ToServer` RPC (4 a second, with replication's 3 s server burst) naming the first frame tick it applies to, registered by `register_assist_declaration`; the client's `AssistDeclarer` sends the first at once and a change no sooner than `anticheat.assist_declare_interval_s` (1 s) after the last, and holds the runner at the declared tier until it goes out. The auditor reads replication's `RpcInbox` and recomputes each frame at the tier and toggle declared for its tick, the tier capped at the mode's `max_tier` as the client's runner caps it; with a tier in force, a pad frame with no assist is sampled too, so `Off` frames under a declared tier are caught. These rules are the server's, never the declarer's: after a connection's first declaration, none comes into force less than the interval after the last one's in-force tick, counted in server ticks, so one naming a sooner or back-dated first tick is deferred to `max(from_tick, last in force + interval)` (`AssistAuditStats::declarations_deferred`); one whose first tick is more than the server's `netcode.max_lead_ms` past its receipt, or past 8 pending, is refused and moves nothing (`ASSIST_DECLARE_RATE`, code 14, `Info`); a change after the first is counted in `AssistAuditStats::tier_changes`. A connection whose assisted frames run `anticheat.assist_undeclared_grace_s` (2 s) with no declaration is `ASSIST_UNDECLARED` (13, `Info`, once), and until it declares it is checked at any tier, as before (`AssistAuditStats::undeclared`). `AimTarget::net_id` is replication's `NetEntity` id on both ends, and a game's `ServerAimTargets` lists only targets replicated to that connection. The two settings are declared, not live. Tests: `tests/assist.rs`.

**Done (projectiles launch from the eye, ACHT-20, done).** The server launches every networked projectile from the shooter's eye (`look_from_eye`, from its own feet), never from a muzzle, so its first sweep starts inside the pawn and a barrel clipped through a thin wall puts no spawn point past it. A slug fired into a zero-thickness trimesh wall nearer than the muzzle is stopped on the wall on the server (`euc_gameplay_net` `a_projectile_from_a_muzzle_through_a_thin_wall_is_stopped_at_the_wall`). An origin other than the eye, which `projectile_shot` accepts from a game's own code, is not swept from the eye yet: ACHT-23.

**Still to do.** A pawn touching a box or hull wall within a few millimetres can be pushed straight up by about 4 cm, which the movement check reads as its own: PHYS-24, on the P3b → P4 gate. The potentially visible set for large maps (P6), the visibility policy's blocking mask from physics' `ai_sight` query preset once `collision_layers.ron` exists, the line-of-sight check for the first weapon with penetration (it must trace through what the bullet passes, not stop at the first solid) and for swing claims once swings make them, installing the visibility policy from the server plugin with its settings live, feature rows and the model (with the lag-compensation signals ACHT-04 left to ACHT-07, and real mouse and gamepad sessions in its labelled set: a human's mouse view speed is unmeasured), the agent surface, and the case log on disk. The Definition of done line "A competitive client with a mismatched manifest is disconnected. PIE is not." has its tests (ACHT-10, `wire.rs`); a person ticks it.

**Deterministic maths (ACHT-16, done).** The visibility policy squares its ranges by multiplication, not `powi`, so `xtask check-det-math` lists nothing pending in `euc_anticheat`.

**Hits through a degraded rewind (ACHT-17, done).** A shot whose rewound view would miss a static that physics dropped from its rewind window (`RewindBuffer::misses_dropped_static`, NETC-52) is not judged through that view. `LagCompensator::view_at` and `view_back` refuse it with `NetcodeError::DegradedView` and count it in `LagCompensationStats::degraded`. The server then traces the shot in the live world, as before the warm-up, so damage comes from where things are now: a wall removed with enough others to push it out of the window cannot be shot through at a time it still stood. The shot's check becomes `ViewCheck::Degraded`, and its claim counts in `VerdictCounts::degraded`, outside agreement like `warmup`, with no rewind and no trace for the line-of-sight re-trace, so an honest player's live-traced disagreement is no signal. A projectile's degraded view falls back to the live world the same way. Cover views are still built, since they only ever refuse a hit. A hit with no dropped static is unchanged. The policy chosen is the live re-trace, over refusing the hit (which would cost honest hits after mass destruction) and over only discounting it (which would still apply damage through the missing wall); its person check is accepted by delegated review (`reviews/p4m-pr929-review-sec.md` C2). Its cost: mass static removal past `physics.rewind_max_colliders` denies lag compensation to every lagging client for one rewind window, which favours low-ping players while destruction repeats; a game bounds it by its destruction rate or the cap. Tests: `euc_netcode` `views_taken_while_the_window_has_dropped_a_static_are_degraded` and the verdict count and `rewinds` cases; `euc_gameplay_net` `a_shot_through_a_window_that_dropped_a_static_traces_the_live_world` (more statics than `physics.rewind_max_colliders` removed mid-run); the hit-registration checks assert no degraded claim on an honest run; the two- and ten-minute bot soaks print `degraded` beside their hit counts and assert 0.

## Purpose and scope

`euc_anticheat` is the competitive-integrity layer. The server already decides hits, movement
and damage ([prediction-lag-compensation](prediction-lag-compensation.md),
[gameplay-framework](../gameplay/gameplay-framework.md)). This crate checks that those results
are physically plausible, hides state the client should not have, scores suspicious play for
review, and checks that the client build is the one we shipped. It does not replace authority.

P3 ships rule checks for 16 players. P6 adds statistical and model-based detection, a review
queue and an integrity plugin for 150-player matches. P7 hardens the same pipeline for 128 Hz
in the densest pockets and a persistent world.

**In scope**

- Server validators: movement envelope, fire rate, line of sight, impossible inputs.
- A `RelevancyPolicy` that drops entities the client is not allowed to see.
- Statistical detection and a small model on server telemetry (aim, reaction, tracking).
- Replay review: open a `ReplayLog`, annotate a `ReviewCase`, record a verdict.
- Client integrity behind `IntegrityProvider` (signed build, optional vendor plugin).
- Player reports and enforcement *events*. Bans and account state live in online services.
- Budgets so checks stay inside the server tick (see Performance budgets).

**Out of scope (owned elsewhere)**

- Hit rewind and `HitVerdict`: [prediction-lag-compensation](prediction-lag-compensation.md). This crate reads `HitResolved`.
- What is replicated and how: [replication](replication.md). This crate supplies a `RelevancyPolicy` and an `RpcValidator`.
- Weapon numbers, movement limits, `DamageLog`: [gameplay-framework](../gameplay/gameplay-framework.md).
- Collider history, including destroyed cover: [physics](../simulation/physics.md) `RewindBuffer`, which keeps removed hit-relevant statics. No destruction edge.
- Sockets, encryption, IP rate limits: [transport](transport.md). This crate consumes ban-list and malformed-packet counters.
- Account bans, matchmaking, and the player record: [online-services](online-services.md).
- Dashboards and upload: [telemetry-liveops](../build-ops/telemetry-liveops.md).
- Mod sandbox: [scripting](../gameplay/scripting.md). Loaded-module hashes arrive in the replication handshake (scripting's existing workaround). This crate does not depend on `euc_script`.
- Writing or testing cheat software. The docs and the code describe checks and review, not bypasses.

## What to build

1. **`ServerValidator` trait**: a named check with a cadence in ticks and a pure `inspect` over server state. The scheduler runs due validators in a job and collects `ViolationEvent`s.
2. **Movement validator**: compare the pawn's server displacement to the mode's speed envelope (walk, sprint, vehicle, falling). Teleports only through authored warps. Uses a sweep when the displacement exceeds the envelope.
3. **Fire-rate validator**: token bucket from netcode's `FireLimits` (derived from the weapon's def, gameplay's `WeaponStats` once attachments exist). A claim that exceeds the bucket becomes `ViolationEvent::FireRate` and is rejected if netcode has not already rejected it (`HitRejectReason::FireRate`).
4. **Line-of-sight validator**: for a sample of confirmed hits, re-trace at the claim's view time through `RewindBuffer::view_at`, whose `RewoundView` still holds cover removed after that time. Disagreement raises a violation; it does not change the verdict the player already received.
5. **Input validator**: analogue magnitude ≤ 1 after the dead zone, view angular speed under the mode cap, and `InputSynthesized` rate. A client that is synthesized too often is flagged for lag-switch review, not instantly removed.
6. **RPC and spawn validators**: `RpcValidator` implementations for rate and argument ranges. Rejected RPCs are the replication `RpcRejected` event, counted here.
7. **Information hiding**: a `RelevancyPolicy` that drops entities outside fog, team rules and line of sight, with hysteresis so targets do not flicker. Cadence is the policy's `cadence_ticks` (default 4).
8. **`DetectionModel` trait**: offline-to-the-tick scoring. Input is a feature row (hit rate by distance, angle error, time-to-acquire, tracking jerk). Output is a score in \[0, 1\] plus a reason code. v1 is empty. v2 ships one gradient-boosted model.
9. **Feature extractor**: builds those rows from `HitResolved`, `DamageLog` and view deltas, on a job, at most once per player per second.
10. **`ReviewCase`**: a case file (player id, match id, score, rule hits, replay span). Analysts and agents open it through the agent surface. Actions are `Dismiss`, `Watch`, `Restrict`, `BanRequest`.
11. **Report pipeline**: a client report becomes a case with low priority. Reports alone never ban.
12. **`IntegrityProvider` trait**: `attest` at connect, `heartbeat` every 30 s, `module_digest`. Implementations: `DevNull` (editor, PIE), `SignedBuild` (hash of the executable and allow-listed modules versus a manifest), `VendorPlugin` (optional, not linked unless the platform feature is on).
13. **Enforcement events**: `EnforcementRequest` emitted for online services. This crate does not store bans.
14. **Obfuscation of client-only secrets**: no unrevealed objective locations, no other players' inventory in replicated state. This is a checklist on replication registrations, enforced by a test that fails if a component marked `Hidden` is relevant.
15. **Metrics**: violations per minute, false-positive rate on the clean bot set, validator CPU, model latency. Spans `euc.anticheat.<check>`.
16. **Agent surface**: list cases, run a validator on a replay slice, explain a score (see Agent surface).

## How it works

```mermaid
flowchart TD
  TICK[Server tick] --> VAL[Validator scheduler<br/>due checks only]
  VAL --> PHYS[Movement, fire rate, input]
  VAL --> LOS[LoS sample<br/>RewindBuffer::view_at]
  HIT[HitResolved] --> FEAT[Feature extractor<br/>job, ≤ 1 Hz per player]
  DMG[DamageLog] --> FEAT
  FEAT --> MODEL[DetectionModel<br/>off the tick]
  PHYS --> EV[ViolationEvent]
  LOS --> EV
  MODEL --> EV
  EV --> CASE[ReviewCase queue]
  REP[Player report] --> CASE
  CASE --> ENF[EnforcementRequest]
  ENF --> ONLINE[euc_online]
  EV --> TEL[euc_telemetry export]
  POL[Visibility RelevancyPolicy] --> REPL[euc_replication]
  INT[IntegrityProvider heartbeat] --> EV
```

### What runs on the tick

Validators are budgeted. Each declares `cadence_ticks`. Movement and fire rate run every tick for
the connections that sent input or a shot. Line of sight runs on a sample: every confirmed hit
in P3 (≤ 40 shots), one in four confirmed hits in a 150-player match, always on a hit whose
client claim disagreed with the server. The sample cap is a cvar so a busy tick sheds LoS checks
before it sheds the simulation.

A validator returns findings. It does not mutate gameplay state, except the visibility policy,
which only vetoes replication candidates. Damage the server already applied stays applied.
Sanctions happen later, through `EnforcementRequest`, so a bad check cannot corrupt the match.

### Movement and fire rate

Movement uses the gameplay envelope for the current mode (speed, acceleration, slope). The
check is `displacement ≤ envelope * dt * slack` with slack 1.05 to absorb a single tick of
collision resolution. Over the slack, a `SceneQuery` sweep must show a legal path (launch pad,
vehicle exit, authored teleport). Vehicle occupants use `VehicleNetState` limits, not the
on-foot envelope.

> Resolution (delegated review, 2026-11-09; `reviews/acht02-plan-review.md`): the check bounds
> speed *gained*, not displacement. Per axis (horizontal, up, down), with `s` the slack and `E`
> the field-wise maximum of both samples' modes' effective envelopes, the ceiling is
> `K = max(s·E + allowance, min(K′, x′ + (s − 1)·E))` and a violation is `x > K`. Below the
> envelope any gain is allowed; above it the ceiling can only fall, so momentum carried in the
> air, a slide, a landing or after a buff is clean while it does not grow. Grounded modes add
> `step_up_m` and `snap_down_m` a tick. Acceleration is not checked.

> Resolution (delegated review, 2026-11-09): no `SceneQuery` sweep. The server steps movement
> itself, so it stamps every move that is not the pawn's own step (respawn, external mode, damage
> impulse, moving ground, a game's `mark_discontinuity`) on netcode's `ServerMotion`, and the
> check skips that sample and the next, then takes the ceiling from the speed after. An
> unstamped outside move gives at most a `Review` case.

> Resolution (delegated review, 2026-11-09): while the pawn is server-stepped and the shot
> server-fired, movement and fire-bucket findings are `Review` with a counter for the game team,
> never `Restrict`; `anticheat.movement_restrict_ticks` is not added. `Restrict` for these kinds
> comes with the first client-authoritative mode, judged on the client's claim.

> Resolution (delegated review, 2026-11-09): a rapid-fire client is caught by its hit claims
> that match no server shot, netcode's unmatched-claim count per connection: over
> `anticheat.unmatched_window_s`, a share above `anticheat.unmatched_share` is `Info`, and
> `Review` from 30 claims. Never `Restrict`: loss, misprediction and refused fire make honest
> unmatched claims.

Fire rate is a token bucket filled from `FireLimits::rounds_per_s` (netcode's, filled from the weapon's stats by `euc_gameplay_net`). The bucket lives on
the server weapon, not on the client claim. Netcode's `HitRejectReason::FireRate` and this
validator share that bucket so they cannot disagree.

### Line of sight

The trace runs against the same `RewoundView` the lag compensator used (`RewindBuffer::view_at`
at the claim's view time). It still holds cover removed *after* that time, because the client
could not have seen through it yet. A miss on a shot the server already confirmed is a
violation, not a damage undo. Undo-on-cheat is a P7 open question; v1 and v2 record only.

### Detection off the tick

The feature row is fixed-width and versioned: shots, hits, headshot fraction, median angle
error, time from first visibility to first shot, and a smoothness term (mean absolute jerk of
the view, in rad/s³). The v2 model is a gradient-boosted tree (depth ≤ 6, ≤ 200 trees) loaded
as a data asset, scored on a worker job. A score over the mode threshold opens or updates a
`ReviewCase`. It does not ban. Auto-`Restrict` is allowed only for rules with a measured
false-positive rate under 0.1% on the clean bot set (speed, fire rate). Model scores never
auto-ban in v2.

### Information hiding

The policy implements `RelevancyPolicy::filter`. Candidates the client cannot perceive (fog,
no line of sight, wrong team for hidden objectives) are `Drop`. A candidate that was relevant
stays relevant for `anticheat.visibility_hysteresis_ms` (default 150) so a target stepping
behind a post does not vanish for a single tick. The policy is pure: it only reads
`ClientView` and the world. For a client with a pawn, the line-of-sight check runs from a view point the server derives from the pawn (its aim rig's shoulder point), never from a client-supplied camera position (delegated review of 2026-10-23). Cost is bounded by the candidate list replication already built,
not by a scan of every entity.

> **Resolution (ACHT-03 ruling, delegated review, Decision Maker, 2026-11-09): the view point.**
> "Its aim rig's shoulder point" means the point where the client's camera can be. In first
> person that is the eye (`euc_gameplay::eye_of`, crouch included). In a third-person mode it is
> the end of the camera's boom: the full follow distance behind the eye along the server's look,
> moved sideways by the aim rig's shoulder offset, ignoring the camera's pull-in in front of
> walls (`euc_gameplay_net::NetViewKind`). The server derives it; the client never supplies it.
> The peek margins are added around that point.

As built (the ACHT-03 review, F4): the server cannot know which shoulder the client's camera is on
ahead of a swap, so the view point is the boom's centre line (the follow distance behind the eye)
and the shoulder offset (`ServerMotion::view_side_m`) widens the sideways margin to both sides.
`NetViewKind` is the game's to set on each server pawn: a third-person game that leaves it out
gets first-person margins.
>
> **Resolution (same ruling): the margins are derived, not set.** No margin settings rows. The
> time from the server judging a target visible to the client drawing it is
> `T = rtt_p + lead + (k + 2) / hz` (the connection's lag-compensation ceiling for the first two,
> `k` the hidden-target re-judge interval, one send interval and one more for a second
> interpolation sample), capped at `netcode.server_rewind_ms`. The viewer's eye may move
> `p = v_view × T` sideways and `min(jump_apex_m, max_up × T)` up in that time, with `v_view` its
> fastest grounded speed from its validation envelopes (`MovementEnvelope::jump_apex_m` is the
> jump bound); the target, drawn in the past, only `m = v_target × (k + 1) / hz`. At most five rays
> are cast, stopping at the first clear one: eye to chest, eye to head, the left eye to the
> target's right point, the right eye to its left point, and the upper eye to the head. A
> target's chest and head come from netcode's `ServerMotion` (`feet` and `eye_height_m`); any
> other class is a point at its `NetOrigin`. The direction of view never hides a target: a flick
> turns faster than the server's eye.
>
> **Resolution (same ruling): what blocks sight.** Solid colliders on the game's sight-blocking
> layers (`VisibilityConfig::blocking_layers`, all by default), except characters and rewound
> movers. Level authors put glass, fences and foliage on a layer outside the mask; walls and
> doors stay on it.
>
> **Resolution (same ruling): hearing.** From `euc_audio_types::GameplayLoudness` by `source`: a
> target whose noise reaches the view is kept for the hold. Until gameplay emits it (GAME-42),
> `anticheat.visibility_hearing_m` is a fallback floor (every target that close is kept), and a
> pawn that fired within the hold is kept for every client, since no radius is known for a shot.
> Once the events exist, the floor shrinks to touching distance.

As built (GAME-42, after the GAME-42 ruling's amendment): gameplay emits the events, so the floor
is close presence, 4 m by default, the crouched footstep's radius, and applies to every source as
a minimum. A pawn that fired is no longer kept for every client: its shot is heard only within the
weapon's noise radius, and a silent weapon gives nothing away. A moving pawn is heard
continuously: the viewer is within max(floor, `ServerMotion::noise_radius_m`, the radius of a
discrete noise within the memory), where `noise_radius_m` is its gait's footstep radius while it
is grounded and moving faster than 0.1 m/s, so a walker is sent from the tick it starts moving,
before its first footstep. `anticheat.visibility_noise_memory_ms` (0.5 s, not live) keeps a
discrete noise's source heard (a shot, a landing, an explosion); footsteps are not remembered. `anticheat.visibility_gather`
runs after `gameplay.loudness` (`GATHER_AFTER`), which runs after `gameplay.weapon_loudness`.
>
> **Resolution (same ruling): hiding with the parent.** A carried weapon, an attachment or
> anything placed by a carrier hides with it through replication's `NetRelevancyParent`
> (REPL-26), under every policy; the policy never sees it. Projectiles are judged by their own
> position. Competitive modes do not enable the policy without REPL-26.
>
> **Resolution (same ruling): scheduling and cost.** Replication judges a candidate that was not
> relevant last tick on every tick, so a hidden target is judged every tick and showing one is
> at most a tick late; a kept one is re-judged every `cadence_ticks` (4), so hiding it can be up
> to a cadence late, which errs the safe way. The policy casts a hidden target's rays only every
> `anticheat.visibility_rejudge_ticks` (`k`, 1 to 4, default 2) ticks, staggered by target and
> client, and keeps its `Drop` between; `k` is in `T`, so the margins pay for it. A client's pass
> casts at most `anticheat.visibility_max_rays` rays, nearest candidates first; past the cap the
> rest are kept and counted (`anticheat.visibility_fail_open`).
>
> **Resolution (same ruling): it always fails open.** No view, no physics query or no gathered
> frame keeps every candidate, with a warning once. `install_visibility` refuses a world with no
> physics, which is a configuration error.

### Replays are full-information records

Replication's server replay log records every replicated entity, regardless of relevancy, of
`VisibilityPolicy` and of distance. So a log undoes information hiding for anyone who is sent it.
The rule (REPL-09's ruling, `reviews/repl09-plan-review.md`, C2; the replication spec's Replay
log section carries the same text):

1. **No server log to a live match's players.** No part of a server replay log, and nothing
   derived from it, may be sent to any client of a match while that match is running. This
   includes kill-cams, "watch your death" views and spectator feeds sent to participants.
   "Running" means until the match ends, not the round.
2. **Kill-cams during a match.** They are built from what that client was itself sent: its own
   received stream, recorded client-side (the replication spec's item 16). If they are served from the
   server, they must come from a per-viewer stream that applies the same relevancy and
   visibility policies, for that viewer, as live. The GAME kill-cam WPs must state which they
   use.
3. **Live spectators (Open).** They are a separate connection type. Showing full information to
   a spectator who could relay it to a participant needs a broadcast delay. That delay is a
   policy and product decision and stays Open; REPL-09 does not build or decide it.
4. **After a match (Open).** Whether a full-information replay is offered to its players, and
   when, is a product and policy decision and stays Open. The engine imposes no rule beyond (1).

A teamless log cannot show what one player was able to see. Review of a visibility case needs
replication's per-client sent-entity logs, which are not built.

### Integrity

At connect the client sends `SignedBuild`'s digest (executable hash, allow-listed module
hashes, manifest id). The server compares it to the manifest published with that build. A
mismatch is a violation and a disconnect in competitive modes. `VendorPlugin` is a dyn trait
loaded only when the platform feature is compiled in; the default PC and server builds do not
link a kernel component. Heartbeats that stop for 60 s in a competitive match disconnect the
client. Editor and PIE use `DevNull` and stamp the session `integrity: dev` so those sessions
cannot enter ranked matchmaking (online services reads the stamp).

> **Resolution (delegated review, 2026-11-02).** The server decides whether a `Dev` attestation is
> acceptable (only with the `tools` feature, never from a setting) and records the session
> stamp itself; it accepts a set of manifests, one per client platform package; a connection
> that does not attest within twice `anticheat.heartbeat_s` is treated like a stopped
> heartbeat. The attestation travels as anti-cheat's own message after replication's `Hello`
> passes (ACHT-10), not inside the `Hello`. It carries no nonce and no signature: "signed"
> means a release-signed package.

**What the check proves (ACHT-10).** A client that reports the digests of an unmodified install
passes. A modified client can report honest digests, by design: nothing here is a nonce, a
signature or a kernel component. So the check is a tripwire for naive tampering and for stale or
broken installs, and the source of the session stamp. It is not proof of an unmodified client,
and no validator relies on it.

**What the client is told.** Before an integrity disconnect the server sends a `Notice` with one
of four coarse reasons: build mismatch, dev build refused, not attested, heartbeats stopped. The
game uses it to tell the player to verify or repair the install. Which digest failed stays in
the server's case, so a tamperer learns nothing from the notice. The server sends its
`anticheat.heartbeat_s` to each client at connect, and the client heartbeats at that interval
(clamped to 5 to 120 s), never its own. In `tools` builds a `Dev`-stamped connection is not
disconnected for stopped heartbeats, so a PIE session paused in a debugger survives.

### Tick budget fit

P6 150-player matches are 60 Hz with a 12 ms server budget. Validators aim at ≤ 0.5 ms of that.
128 Hz within 6 ms is only for modes of ≤ 48 players, and the validator budget there is ≤ 0.25 ms.
150 players at 128 Hz is a P7 requirement; the validator budget stays ≤ 0.35 ms so the 6 ms tick
still has room for simulation. Model scoring is never inside these numbers.

## Public API sketch

Signatures only. Canonical names: `ServerValidator`, `ViolationEvent`, `DetectionModel`,
`IntegrityProvider`, `ReviewCase`.

```rust
use euc_ecs::{Event, Resource, World};
use euc_netcode::{HitResolved, HitRejectReason};
use euc_replication::{ClientView, RelevancyCandidate, RelevancyPolicy, RelevancyVerdicts, ReplayLog, RpcValidator};

/// A pure server-side check. Must not allocate on the hot path; must not change the match.
pub trait ServerValidator: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn cadence_ticks(&self) -> u32;
    fn inspect(&self, ctx: &InspectCtx, out: &mut Vec<ViolationEvent>);
}

pub struct InspectCtx<'a> { /* world, tick, connections due this tick, budgets */ }

#[derive(Clone, Debug)]
pub struct ViolationEvent {
    pub at_tick: u64,
    pub subject: SubjectId,          // connection or account id, never a raw IP
    pub kind: ViolationKind,         // Movement, FireRate, LineOfSight, Input, Rpc, Integrity, Report
    pub severity: Severity,          // Info, Review, Restrict
    pub detail: ViolationDetail,     // small structured payload, no screenshots
}

/// Off-tick scorer. Implementations live behind the `server` feature.
pub trait DetectionModel: Send + Sync + 'static {
    fn version(&self) -> ModelVersion;
    fn score(&self, row: &FeatureRow) -> ModelScore; // score 0..=1, reason code
}

#[derive(Clone, Copy)]
pub struct FeatureRow { /* fixed fields listed in How it works; versioned */ }

#[derive(Clone, Debug)]
pub struct ModelScore { pub value: f32, pub reason: u16 }

/// Client build check. `VendorPlugin` is a separate impl, feature-gated, not the default.
pub trait IntegrityProvider: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn attest(&self) -> Attestation;          // digest + manifest id
    fn heartbeat(&self) -> Result<(), IntegrityError>;
    fn module_digest(&self) -> ContentHash;
}

#[derive(Clone, Debug)]
pub struct ReviewCase {
    pub id: CaseId,
    pub subject: SubjectId,
    pub match_id: MatchId,
    pub status: CaseStatus,          // Open, Dismissed, Watching, RestrictRequested, BanRequested
    pub events: Vec<ViolationEvent>,
    pub score: Option<ModelScore>,
    pub replay: ReplaySpan,          // tick range into a ReplayLog, not a copy of the log
}

#[derive(Resource)]
pub struct AntiCheatServer { /* validators, cases, caps */ }

impl AntiCheatServer {
    pub fn register_validator(&mut self, v: Box<dyn ServerValidator>);
    pub fn register_model(&mut self, m: Box<dyn DetectionModel>);
    /// Run due validators. Returns how many microseconds were used.
    pub fn tick(&mut self, world: &World, tick: u64) -> u32;
    pub fn open_case(&mut self, case: ReviewCase) -> CaseId;
}

/// Visibility policy. Registered with replication; does not live in the tick scheduler.
pub struct VisibilityPolicy { pub hysteresis_ms: u32 }

impl RelevancyPolicy for VisibilityPolicy {
    fn name(&self) -> &'static str { "anticheat.visibility" }
    fn filter(&self, client: &ClientView, world: &World, candidates: &mut [RelevancyCandidate],
              out: &mut RelevancyVerdicts);
    fn cadence_ticks(&self) -> u32 { 4 }
}

/// Online services consumes this. This crate does not apply it.
#[derive(Clone, Debug)]
pub struct EnforcementRequest { pub case_id: CaseId, pub action: EnforcementAction, pub expires_s: Option<u64> }

pub enum EnforcementAction { RestrictMatchmaking, BanRequest }

/// Client plugin registration. Server builds do not call this.
pub fn install_integrity(provider: Box<dyn IntegrityProvider>);
```

> **Resolution (delegated review, 2026-11-02).** `BuildDigest` (plain blake3 of the file, the same
> bytes as `ContentHash`) replaces `ContentHash` here; `heartbeat()` returns the next
> `Heartbeat`; there is no `install_integrity`; the owner holds the provider.

`RpcValidator` implementations for gameplay RPCs are ordinary impls of the replication trait
in this crate. They share rate-limit state with `AntiCheatServer`.

## Data formats and schemas

- **`ViolationEvent` log**: append-only per match, binary, zstd chunks. Fields as in the API. No IP addresses, no device names. Subject is the account id once online services has bound the connection; until then it is the connection id.
- **`FeatureRow` v1**: 32 bytes, little-endian, version byte. A version bump is a new model asset, not a silent layout change.
- **Model asset (`.acmodel`)**: header `{magic "ACM1", feature_version, model_version}`, then a gradient-boosted tree blob. Signed with the build key. The server refuses an unsigned model in competitive modes.
- **Build manifest**: `{build_id, executable ContentHash, modules: [(name, ContentHash)]}`. Published next to the dedicated-server image. Clients send the same hashes at attest.
  > Resolution (delegated review, 2026-11-02): versioned RON; names are relative to the package
  > root, `/`-separated and sorted, and the executable is named; the id is
  > `manifest_digest()` over a fixed encoding, never the RON text; packaging writes it from
  > `PackageManifest`.
- **`ReviewCase` file**: RON for analyst tools, plus a `ReplaySpan { replay_id, tick_start, tick_end }` into replication's `ReplayLog`. The case does not embed the replay.
- **Match id**: `MatchId(u128)` defined in this crate. Online services stores the same guid on `Session`. This crate does not depend on `euc_online` (that would be an upward edge).
- **CVars owned**: `anticheat.movement_slack` (1.05), `anticheat.los_sample_n` (1 = every hit at ≤ 40 shots, 4 = one in four above that), `anticheat.visibility_hysteresis_ms` (150), `anticheat.model_threshold` (0.97), `anticheat.heartbeat_s` (30), `anticheat.integrity_required` (true in competitive), `anticheat.auto_restrict` (true; a toggle over the code list `ViolationKind::auto_restrictable`, never a list). The input and RPC checks (ACHT-04) add `anticheat.event_interval_s` (1), `anticheat.strike_window_s` (1), `anticheat.view_strikes` (3), `anticheat.stick_slack` (0.02), `anticheat.stick_count` (10), `anticheat.ahead_count` (10), `anticheat.tap_strikes` (3, ACHT-24), `anticheat.flood_allowance` (32), `anticheat.max_synth_ratio` (0.25), `anticheat.synth_window_s` (10), `anticheat.warmup_s` (5) and `anticheat.rpc_rate_strikes` (5); the view caps and stick pairs are mode data on `InputLimits`.

## Integration points

| Module | Anti-cheat consumes | Anti-cheat provides |
|---|---|---|
| [replication](replication.md) | `RelevancyPolicy` slot, `ClientView`, `RpcValidator`, `RpcRejected`, `ReplayLog`, handshake module hashes | `VisibilityPolicy`, RPC validators, per-client violation counts |
| [prediction-lag-compensation](prediction-lag-compensation.md) | `HitResolved`, `HitRejectReason`, synthesized-input counts, view-time clamps | — (does not change verdicts) |
| [gameplay-framework](../gameplay/gameplay-framework.md) | Through netcode: `ValidationLimits` (movement envelopes per mode, `FireLimits` per weapon) and each pawn's `NetValidation`, filled by `euc_gameplay_net` from gameplay's own assets (GAME-14); interaction ranges through replication's `RpcValidator` data; `DamageLog` | `ViolationEvent`s gameplay may show as a server log line |
| [physics](../simulation/physics.md) | `RewindBuffer::view_at` (`RewoundView`, with removed hit-relevant statics), `SceneQuery` | — |
| [transport](transport.md) | Malformed-packet and rate-limit counters; IP ban list is *applied* by transport | Account-level ban requests go to online services, not to the IP list, except a short transport ban on packet floods the transport already detected |
| [diagnostics](../core/diagnostics.md) | `Metrics`, `BudgetMonitor` | Spans `euc.anticheat.*`, violation counters |
| [online-services](online-services.md) | — (L5 depends downward on this crate) | `EnforcementRequest`, `ReviewCase` ids, integrity stamp `dev` / `signed` |
| [telemetry-liveops](../build-ops/telemetry-liveops.md) | — | `ViolationEvent` and model scores as export rows. No crate edge upward |
| [scripting](../gameplay/scripting.md) | Handshake `ContentHash` list via replication | Allow-list check. No dependency on `euc_script` |
| [post-upscaling](../rendering/post-upscaling.md) | — | Interface request: a profile hash to include in attest |
| [verification](../ai-tooling/verification.md) | Exploit-hunter `Finding`s as candidate cases, and the clean-bot soak as the false-positive baseline, both as data (no crate edge to L6) | — |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `anticheat.*` commands |

**Interface requests**

- **post-upscaling**: `PostStack` should expose `integrity_hash() -> ContentHash` of the active competitive post profile (no frame generation, no hidden zoom). Anti-cheat will put it in the attestation. Until that exists, attest covers the executable and modules only.
- **transport**: answered. `TransportStats` carries `malformed_packets` and `rate_limited_drops` per `ConnectionId`. This crate does not own the IP ban list.
- **replication**: answered. The handshake carries `module_hashes [(name, ContentHash)]`, scripting's loaded-module list. This crate only reads it.

## Performance budgets

Server CPU for *this crate*, inside the phase tick budget. Model scoring is excluded from the tick numbers.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| P3: validators per 60 Hz tick, 16 players, ≤ 40 shots | ≤ 0.15 ms | 0.30 ms | `bench_ac_16` (tick budget ≤ 3 ms) |
| P6: validators per 60 Hz tick, 150 players | ≤ 0.50 ms | 0.80 ms | `bench_ac_150x60` (tick budget ≤ 12 ms) |
| P6: validators per 128 Hz tick, ≤ 48 players | ≤ 0.25 ms | 0.40 ms | `bench_ac_48x128` (tick budget ≤ 6 ms) |
| P7: validators per 128 Hz tick, 150 players, densest pockets | ≤ 0.35 ms | 0.50 ms | `bench_ac_150x128` (tick budget ≤ 6 ms). Not a P6 gate |
| Feature extract, per player, off tick | ≤ 0.05 ms | 0.10 ms | job timer, ≤ 1 Hz |
| Model score, one row, off tick | ≤ 0.20 ms | 0.50 ms | `bench_ac_model` |
| Visibility policy, per client, per tick | ≤ 0.02 ms | 0.05 ms | `bench_visibility_16` |
| False positives on the clean bot set (rule checks) | ≤ 0.1% of player-hours | 0.5% | nightly clean soak |
| False positives on the clean bot set (model, watch-only) | ≤ 1% | 2% | labelled replay set |
| Case open to durable log | ≤ 1 s | 5 s | integration test |

150 players at 128 Hz is not a P6 target. A P6 build that only meets the 150-player budget at 60 Hz is acceptable.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `lightgbm` data format, or `catboost` model export, scored by a small in-house walker | train offline; verify at implementation time | 1 | v2 detection model | Training is Python, not in the server tick | Ship only the scored trees. Replace the walker if score time exceeds 0.5 ms |
| `ed25519-dalek` (BSD-3-Clause) | latest stable | 0 | Sign model assets and build manifests | None | Keep. BSD-3 is acceptable; flag in `cargo-deny` |
| Platform integrity SDKs (vendor, proprietary) | platform current | 2 | Optional `VendorPlugin` | Proprietary, kernel component, certification cost | Behind a feature. Default builds use `SignedBuild` only. Why a plugin: we will not fork a kernel driver |
| EasyAntiCheat / BattlEye / similar | — | Reference | What a vendor plugin must cover (attest, heartbeat) | Closed source, not a crate | Do not link them in engine CI. A game may opt into `VendorPlugin` |

Rule checks, the visibility policy and the case file are in-house. There is no permissive crate that knows our movement envelopes or our rewind buffer.

## Everything needed to be fully operational

- **Gameplay numbers**: envelopes and `FireLimits` filled for every shipped weapon and movement mode. A missing envelope fails the match start, not the check (fail closed).
- **Manifest pipeline**: the build publishes the manifest next to the server image. Ranked rejects `integrity: dev`.
- **Replay store**: `ReplayLog` retained for matches that produced a case, for the review window (14 days at P6, longer only by policy).
- **Clean bot set**: the verification soak with no injected faults, used as the false-positive baseline. For the checks on the server's own simulation (movement, fire rate, the input frame checks), the server's own seats are the clean set: fill bots judged with the same thresholds, their findings tallied, never cases (BEH-10). The client-honesty checks (input buffer, RPCs, claims, synthesised share) take their clean set from simulated clients over transport, such as the bot fill soak's 4 clients.
- **Labelled set**: analyst-labelled replays for the model. Humans label; agents may propose labels.
- **Analyst tool**: the agent surface plus a small editor panel that opens a `ReviewCase` and seeks the replay. The panel lives in the editor crate.
- **Enforcement path**: online services applies `EnforcementRequest` and records the outcome on the account.
- **Privacy review**: logs contain account ids and match ids, not IPs or voice.

### Definition of done

- [ ] P3: movement, fire rate, input and visibility policy on for 16-player matches. Tick budget met. Dev sessions cannot queue ranked.
- [ ] P6: model, review cases, signed manifests, report pipeline. 150-player tick at 60 Hz meets the validator hard limit. 128 Hz gate is the ≤ 48-player bench only.
- [ ] Clean-bot false-positive bars met for 7 nights.
- [x] A competitive client with a mismatched manifest is disconnected. PIE is not. (Person check, delegated, Decision Maker, 2026-11-28: met, reviews/done-sweep/batch29-ruling.md P2.)
- [ ] No validator mutates health, position or inventory.
- [ ] Agent surface contract tests green. Model assets rejected when unsigned.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Token bucket, movement slack, hysteresis, sample cap | All branches |
| Integration | Speed and fire-rate faults injected by the exploit bot | 100% become `ViolationEvent`s; match state unchanged |
| Negative | Clean bot soak | False-positive bars in the budget table |
| Replay | Known-bad and known-clean labelled set | Model watch-list recall ≥ 80% on the bad set at the 1% false-positive cap on the clean set |
| Integrity | Tampered manifest, missing heartbeat | Disconnect in competitive; no disconnect in PIE |
| Perf | Phase benches | Hard limits block merge |
| Policy | Hidden component marked relevant | Test fails the build |
| Soak | 150 bots, 60 Hz, 1 hour | Validator p99 under the hard limit; no case file corruption |

## Implementing with AI

### Task slicing (in order)

1. **Event and case types**, metrics, cvars. Gate: unit tests for the case state machine.
2. **Movement and fire-rate validators** against gameplay fixtures. Gate: injected-fault integration.
3. **Visibility policy** as a `RelevancyPolicy`. Gate: a client never receives an entity the policy drops (replication test).
4. **Input and RPC validators**. Gate: flood does not move server tick by more than 2%.
5. **LoS sampler** using `RewindBuffer::view_at`. Gate: destroyed-cover fixture.
6. **`SignedBuild` attest and heartbeat**. Gate: integrity tests. `VendorPlugin` is a later task with human review.
7. **Feature rows and the model walker**. Gate: score bench and the labelled set.
8. **Agent surface and review open**. Gate: contract tests.
9. **Enforcement event** consumed by online services (that crate's task).

### Invariants

1. Validators do not change health, position, inventory or hit verdicts.
2. Model output never auto-bans or auto-restricts. Auto-restrict is only for the rule checks listed in code (`ViolationKind::auto_restrictable`: movement speed and fire rate), and only while `anticheat.auto_restrict` is on. The setting can turn the list off; it never adds to it. Changing the list needs a person's review.
3. Logs and cases store account or connection ids, not IP addresses.
4. Visibility policy is pure and cadence-bounded.
5. Server builds do not link `VendorPlugin`.
6. A missing movement envelope refuses match start.
7. P6 does not claim a 150-player 128 Hz budget.

Resolution (delegated review, 2026-11-01): invariant 2 described the setting as a list; it is a toggle over a list held in code, so that widening automatic sanctions always goes through a reviewed change.

Resolution (delegated review, Decision Maker, 2026-11-09): `Movement` and `FireRate` stay `auto_restrictable`, so invariant 2 is unchanged. A validator judging a server-stepped pawn or a server-fired shot emits `Review` only; `Restrict` for these kinds comes with the first client-authoritative mode, judged on the client's claim. Whether invariant 2's wording fits a server-authoritative engine is in Risks and open questions.

### Known traps

- "Fixing" a cheat by deleting the offending pawn inside a validator. That races the sim and hides bugs.
- Scoring the model on the tick "because the row is small".
- Logging raw IPs in the violation detail.
- Tightening `max_rewind_ms`. That cvar belongs to netcode.
- Adding a dependency on `euc_online` or `euc_script`.

### Human review required

New validator kinds, model updates, the auto-restrict list, any `VendorPlugin` change, retention of replays, and sanction policy.

## Agent surface

Registered under `anticheat.`. Reads need `world.read`. `anticheat.decide` declares `SideEffect::External`, which the engine server refuses in v1, so a human analyst makes every decision outside the engine. Every call is audit-logged. Tools follow `AgentSurface`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `anticheat.cases` | `{status?, limit}` | Case summaries | None |
| `anticheat.case` | `{id}` | Case JSON and replay span | None |
| `anticheat.decide` | `{id, action, note}` | `{status}` | Writes the decision; may emit `EnforcementRequest` |
| `anticheat.run_validator` | `{replay_span, validator}` | `[ViolationEvent]` | None (read-only replay) |
| `anticheat.score` | `{feature_row}` | `ModelScore` | None |
| `anticheat.budgets` | — | Last tick's validator microseconds | None |

Invariants exposed to agents: the seven invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P3–P5 | Movement, fire rate, input, visibility, RPC limits, signed-build digest optional | P6 ranked and 150-player public tests |
| v2 | P6 | Model, review cases, required manifests, reports, enforcement events. 150 players at 60 Hz; 128 Hz only for ≤ 48 players | Persistent world or 150 players at 128 Hz (P7) |
| v3 | P7 | Same checks inside the 6 ms / 150-player / 128 Hz tick; mesh-wide case identity; sanction consistency across shards | — |

## Risks and open questions

- **False positives on high-skill players.** Mitigation: model is watch-only until the labelled set says otherwise; humans decide bans.
- **Validator cost at 150 players.** Mitigation: LoS sampling and cadence. If `bench_ac_150x60` fails, drop the sample rate before touching simulation.
- **Kernel vendor SDK.** Mitigation: not in the default build. A game opts in per platform with legal and certification review.
- **Undo of already-applied damage** when LoS later disagrees. Open. v1–v2 record only, so a late check cannot rewrite the killfeed.
- **Handshake hashes.** Depends on the replication handshake field the scripting doc already asked for. Until it exists, integrity covers the executable only.
  > Resolution (delegated review, 2026-11-02): the manifest covers native modules in the package;
  > scripting's loaded-mod `module_hashes` are a separate handshake field, still to come.
- **Invariant 2 on a server-authoritative engine.** Open. Invariant 2 says movement speed and fire rate restrict automatically, but every pawn is stepped and every shot fired by the server, so an excess is a server or mod fault. Does the wording still fit, or does it apply only once a client-authoritative mode exists?
  > Resolution (delegated review, Decision Maker, 2026-11-09): the kinds stay
  > `auto_restrictable` and server-owned results are `Review` only (invariant 2's Resolution);
  > the wording question stays open for a person.
- **What the visibility policy does not hide.** Known leaks in v1: anything sent outside replication's relevancy (a kill feed or scoreboard carrying positions, a minimap, game RPCs and multicasts with a position), sight through smoke and particles (only colliders block), and sounds a game makes without a `GameplayLoudness` event, which only the hearing floor covers. A game that adds a positioned event or multicast must route it through relevancy or accept the leak.
- **Wallhacks see through smoke.** Since GAME-32, smoke blocks gameplay sight (bots and server
  line of sight) once it is dense enough, but the visibility policy (ACHT-03) rightly does not
  treat it as a blocker. So the server still sends a client the targets behind smoke, and a
  wallhack sees them (`reviews/game32-pr399-review.md` N1).
- **Glass blocks sight by default.** `VisibilityConfig::blocking_layers` defaults to every layer,
  so until a game moves glass, fences and foliage to a layer outside the mask, a target behind a
  window is hidden and pops in for an honest player. `install_visibility` warns once when the mask
  is every layer.
- **Ghosting.** A client with no view (dead, spectating, before its pawn) is sent everything, as
  the fail-open rule requires; a dead player can pass positions to a living teammate over voice.
- **The cap on T.** `T` is capped at `netcode.server_rewind_ms`, so on a link slower than that a
  lost spawn can still pop in; wider margins would send more to every client.
- **NetViewKind is the game's to set.** A third-person game that does not set it on its server
  pawns gets first-person margins and its players see targets pop in round corners.
- **Proposed:** no new module. Enforcement stays in online services.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| AC-D1 | Authority stays in gameplay and netcode | Checks that also mutate state become a second, disagreeing sim | Rolling back damage inside the validator |
| AC-D2 | Models do not auto-ban | False positives on legitimate play are worse than a delayed ban | Score threshold bans the account |
| AC-D3 | Visibility is a `RelevancyPolicy` | Replication already has the candidate list and the cadence | A second interest system in this crate |
| AC-D4 | `MatchId` is a local newtype | Avoids an L4 → L5 dependency | Depending on `euc_online` |
| AC-D5 | `VendorPlugin` is feature-gated and off by default | Kernel components are a certification and privacy decision | Linking a vendor SDK in every PC build |
| AC-D6 | P6 128 Hz budgets are for ≤ 48 players | Matches the roadmap and README §2.4 | Treating 150 players at 128 Hz as a P6 exit bar |
| AC-D7 | No dependency on `euc_script` | Module hashes ride the replication handshake | An L4 peer edge the spec does not list |

