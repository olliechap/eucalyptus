# Anti-cheat build spec (`euc_anticheat`)

| | |
|---|---|
| Module spec | [networking/anti-cheat.md](../../modules/networking/anti-cheat.md) |
| Crates | `euc_anticheat` (event and case types; the build manifest, attestation and heartbeat bytes, and `IntegrityMonitor`); `euc_anticheat_integrity` (client: `IntegrityProvider`, `DevNull`, `SignedBuild`) |
| Level now | started (ACHT-01, done; ACHT-06, done) |
| Next level | v1 server validation (P3b), v2 models and review (P6), v3 (P7) |
| Checked against | `main` at `0cc707a5` |

## Where the code stands

- `euc_anticheat`: violation events, review cases and their state machine in a `CaseBook`,
  enforcement requests, RON case files, the settings read by key and `anticheat.*` gauges
  (ACHT-01, done).
- `euc_anticheat::integrity`: `BuildDigest`, the versioned `BuildManifest` with its manifest id,
  the 98-byte `Attestation` and 5-byte `Heartbeat`, and the server's clock-free
  `IntegrityMonitor` over a set of `AcceptedManifests`, with `accept_dev` only in `tools` builds
  (ACHT-06, done).
- `euc_anticheat_integrity` (client): `IntegrityProvider`, `DevNull` and `SignedBuild` (ACHT-06,
  review).
- Integrity on the wire and the server loop (ACHT-10, done): the `anticheat` channel and its
  four messages, `AntiCheatServerPlugin` (the validators, the monitor, the notice and the kick)
  and the client's `IntegrityClientPlugin`.
- **Missing:** detection, the agent surface, the case log on disk, the accepted manifests from
  packaging (PKG-13). Settings: 30 keys, 21 live.

## Work packages

### ACHT-01 Event and case types

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | — | done |

**Goal.** `euc_anticheat` (L4) with violation events, the case state machine, metrics and settings.

**Tests.** Case state machine unit tests.

**Done when.** `cargo test -p euc_anticheat`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Server-only code builds without client features.

**Done.** Marked done on Ollie's instruction of 2026-11-02 ("Sign them off then."), which signed off
the P3b work packages waiting at `review`. Every dependency is `done`.

### ACHT-02 Movement and fire-rate validators

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-01, GAME-14 | done |

**Goal.** Validators check movement speed per mode and fire rate against gameplay's published limits.

**Tests.** Injected-fault integration tests (speed hack, rapid fire) are caught; clean bots are not.

**Done when.** `cargo test -p euc_netcode -p euc_gameplay_net -p euc_anticheat`; `cargo run -p
xtask -- ci` (corrected by the GAME-14 plan ruling).

**Review.** No false positives in a 10-minute bot soak.

**From GAME-14.** Read `ValidationLimits` and each pawn's `NetValidation` (netcode), filled by
`euc_gameplay_net`; a missing limit is an `Info` "no data" finding, never a violation.
`euc_anticheat/tests/limits.rs` is the fixture to build on. Still yours: the shared fire bucket's
state in netcode beside `HitRejectReason::FireRate` (N1), a flag on `NetValidation` for ticks
with an outside impulse (N2), the slack and the sweep.

**Built.** Planned in `reviews/acht02-plan.md` and ruled in `reviews/acht02-plan-review.md`
(approved with changes R1 to R11, and the Decision Maker addendum).
- **Server record.** `euc_netcode::record`, a fence of its own: `ServerMotion { tick, feet, mode,
  discontinuity_tick }` per networked pawn, `FireBucket` per weapon, `ServerRecord` listing both.
  `euc_gameplay_net` writes `ServerMotion` after the step and gameplay's respawns on
  `ServerInputs::tick`, and stamps a discontinuity for a respawn (the feet moved across
  `gameplay.respawn`: `Respawned` is only readable a tick later), `MovementMode::External` and
  the tick after it, a damage impulse, a moving ground body, and `mark_discontinuity`. It spends
  the bucket once per server shot, refuses overdrawn shots, and rejects their claims with
  `HitRejectReason::FireRate`. `MovementEnvelope` gains `step_up_m` and `snap_down_m`. The
  record systems are pinned with `add_system_between`: `gameplay_net.record_before_respawn`
  between `physics.sync_out` and `gameplay.respawn`, then `gameplay_net.respawn_mirrors` and
  `gameplay_net.record_motion` before `gameplay.camera` (review finding 1). This moves gameplay's
  respawn on a networked server: unpinned, the sort put `gameplay.respawn`, `gameplay.camera`,
  `gameplay.saves` and the record ahead of `physics.step` (after `physics.sync_in`), so the record
  read the previous tick's step. Now the respawn, the camera and the saves run after
  `physics.sync_out`, so a respawn lands in the tick it is requested, after that tick's step, and
  the camera follows it in the same tick. `gameplay_net.publish_interest` still runs before the
  respawn, so a respawned pawn's relevancy view moves on the next tick.
- **C1.** `LimitsTick` is gone: `NetValidation` ticks are `ServerInputs::tick`, and the docs say
  so. `tests/limits.rs` checks the host passes `ServerInputs::tick` and that a hold counts server
  ticks after a late install and a skipped run.
- **Validators.** `MovementValidator` (the gain rule per axis, both modes' envelopes, the step
  allowances, two skipped samples after a discontinuity, unowned pawns counted only),
  `FireRateValidator`, `UnmatchedClaimValidator`; `Review` at most, `CheckCounters` as
  `anticheat.*` gauges. Settings: `anticheat.movement_slack`, `anticheat.unmatched_window_s` and
  `anticheat.unmatched_share`, read by `AntiCheatSettings` and live with `AntiCheatServer` in the
  server loop (not marked live: nothing running reads them yet); no `movement_restrict_ticks`.
  A sample with no envelope is `Info` and re-bases the next sample with one, so nothing is
  judged on the state from before the gap (review finding 5). The fire validator logs a
  weapon's first overdraw and counts the rest (N1).
- **Fire bucket property test.** `euc_gameplay_net/tests/fire_bucket.rs`: the real weapon step in
  `Auto`, `Single` and `Burst(3)` at 60, 600, 900 and 3,600 rpm, at 60 and 128 Hz, magazines of
  4,000 and 30, held for 60 s and tapped with three seeds (192 cases): 0 overdraws. With the
  cooldown cleared every tick, a 600 rpm automatic overdraws.
- **Soak.** `euc_gameplay_net/tests/anticheat.rs`, 8 networked bots on `cross_continent` with
  prediction and rollback over the standard course (sprint, jump, crouch, slide, ladder, mantle,
  fall), one bot a strip of the floor (lanes A, B, C and E and the strips between them) behind a
  wall across the floor's far end, every 600 ticks a respawn, a marked warp every 700 and a 30%
  sprint buff 400 ticks in every 1,000; even bots carry the 600 rpm automatic, odd ones a
  3,600 rpm one, and all a 300 rpm single and a 900 rpm burst. It counts each pawn's
  discontinuity stamps and asserts they equal the script's respawns and warps (review finding
  2). Two minutes at 60 Hz run in CI. Netcode refuses any rate but 60 Hz until P6
  (`UnsupportedTickRate`), so there is no networked 128 Hz run: 128 Hz is covered by the
  property test and the movement unit test at 128 Hz, and the networked run is a note on NETC-10
  (review finding 6).
- **What the stamp count found.** The first soak put bots 2 to 7 on the harness's default line,
  past the floor's edge: they fell below the kill height and respawned on about half of all
  ticks, so most of the soak was skipped samples. Moving them onto the floor then showed that an
  owned pawn's respawn never stuck: prediction steps it from its mirrors, `gameplay.respawn` moved
  only its gameplay state, and the next step put it back (a pawn below the kill height respawned
  every other tick). `gameplay_net.respawn_mirrors` now writes a respawned pawn's mirrors, and
  `an_owned_pawn_that_respawns_stays_respawned` pins it (78 stamps in 4 s without the fix, at
  most 2 with it). The earlier person check ran on the broken soak and is replaced below.
- **Person check (delegated, Decision Maker), rerun on the fixed soak.** `cargo test --release
  -p euc_gameplay_net --test anticheat -- --ignored --nocapture`: 36,000 ticks at 60 Hz, 8 bots
  on `cross_continent`: 0 movement and 0 fire-rate findings at `Review` or above, 0 `Restrict`;
  movement excess 0 (unowned 0), fire overdraws 0, unmatched reviews 0, no events; stamps per
  pawn 67, 67, 67, 66, 66, 66, 66, 66, each exactly its 60 respawns and 6 or 7 warps, so every
  other tick of every pawn was judged. Signed (delegated, Decision Maker, 2026-11-09,
  `reviews/acht02-pr390-review.md`:216); rerun clean at cf7150da
  (`ci-logs/done-sweep/extra-b13.log`:47, :52).
- **Budget.** `bench_ac_16` and `bench_ac_150x60` in `euc_anticheat/tests/bench.rs` (release, this
  container): the three validators take a median 0.0017 ms (p99 0.0033 ms) a tick for 16 players
  against 0.15 ms, and 0.0179 ms (p99 0.0344 ms) for 150 players with 40 shots a tick against
  0.50 ms. GAME-14's N1 refill is not needed.
- **Outside moves.** A respawn (asserted stamped), a marked warp and a damage impulse are
  clean; `MovementMode::External`, moved 12 m unmarked, is stamped entering and leaving and
  clean; a pawn riding a kinematic platform at 9 m/s is stamped on the ride's ticks and clean;
  an honest pawn sprinting, jumping, crouching and on the ladder for 600 ticks is never stamped
  (the positive control); an unmarked raw move is `Review`, never `Restrict`. A schedule test
  asserts `sync_out < record_before_respawn < respawn < respawn_mirrors < record_motion <
  camera` with nothing else between the record systems.
- **Unit tests from the review.** `motion.rs`: a gap with no envelope re-bases; a view reset
  and an owner change drop the ceiling to the floor and check that sample not. `fire.rs`: the
  unmatched share at the threshold is clean, just above it is `Info` at 29 claims and `Review`
  at 30, each window is judged on its own claims, `FireRate` claims count in the denominator and
  are never unmatched, a connection that left is forgotten, and no lag compensator is no event.
  The honest `cross_continent` client runs 1,900 frames, three 10 s windows (finding 3). Gameplay has no launch pad, pawn impulse or placing
  possession yet, and nothing applies a damage impulse to a pawn, so those stamps are ahead of
  them: a game's launch, placement or warp calls `mark_discontinuity`, and a moving platform is
  caught by the moving-ground check.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-a.md` A2, with the security sign-off (delegated) for its `euc_anticheat` changes; the ten-minute release soak is `ci-logs/done-sweep/extra-b13.log`:41 to :57 and the benches :25 to :40; record `reviews/done-sweep/ACHT-02.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### ACHT-03 Visibility policy

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-01, REPL-14, REPL-26 | done |

**Goal.** A `RelevancyPolicy` that withholds entities a client cannot see or hear (with margins), to
blunt wallhacks.

**The hook (REPL-14).** Register with `world.add_relevancy_policy(VisibilityPolicy { .. })` from
the plugin, without the server's handle. Keep the 150 ms hysteresis per target in the policy's
`ClientState`, which replication makes per client and frees when the client leaves. A policy
judges every candidate at its first send, so a wall is in force from the tick it is added.

**Tests.** A client never receives an entity the policy drops.

**Done when.** `cargo test -p euc_anticheat -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Margins prevent pop-in at corners.

**Built.** Planned in `reviews/acht03-plan.md` and ruled in `reviews/acht03-plan-review.md`
(the Resolutions in the spec's "Information hiding"). `euc_anticheat::visibility` holds
`VisibilityPolicy`, `install_visibility` (which registers the policy through
`add_relevancy_policy` and adds the `anticheat.visibility_gather` system: each tick's
`GameplayLoudness` events and the weapons that fired, mapped to their carriers through
`NetRelevancyParent`), `VisibilityConfig` (judged classes, `pawn` and `projectile` by default,
and the sight-blocking layers), `VisibilityTuning` and `VisibilityCounters`. The hysteresis is
per target in the policy's `VisibilityState`, so replication frees it when the client leaves, and
the policy judges every candidate at its first send. Netcode gains `MovementEnvelope::jump_apex_m`,
`ServerMotion::eye_height_m` and `view_side_m`, `FireBucket::last_tick` and `note_shot`; replication's `RelevancyCandidate`
gains its `source` and `origin` behind constructors; `euc_gameplay_net` gains `NetViewKind`, so a
third-person pawn's view is its camera boom's centre, widened by the shoulder on both sides, and `NetProjectileClass`, so projectiles are judged as `projectile`. Three new settings (`anticheat.visibility_hearing_m`,
`_rejudge_ticks`, `_max_rays`) join `anticheat.visibility_hysteresis_ms`; `install_visibility`
reads all four, and none is live, since no server loop installs the policy yet. (ACHT-10 put
the validators in the server loop; installing the policy there is still the game's call, and
the visibility keys stay not live.)

**Margins against pop-in** (`euc_gameplay_net/tests/visibility.rs`, over real replication with
prediction and interpolation). The client lead is the time between client 0 first holding the
target with two samples and the first frame its predicted eye has a clear ray to the target as
drawn; the server lead is the time from the server first making the target relevant to that frame,
which the test requires to be at least the interpolation delay plus the smoothed round trip:

| Case | Profile | Client lead | Server lead | Interpolation + round trip |
|---|---|---|---|---|
| Peek round a wall's edge at a sprint | `good_wifi` | 200 ms | 233 ms | 25 + 44 ms |
| Target sprints across a gap | `good_wifi` | 217 ms | 250 ms | 25 + 44 ms |
| Peek round a wall's edge at a sprint | `cross_continent` | 133 ms | 233 ms | 37 + 178 ms |
| Target sprints across a gap | `cross_continent` | 300 ms | 400 ms | 36 + 179 ms |

In the peek and the sprint-out the client has no copy of the target before the action. The
jump-peek over a 2.4 m crate is kept throughout by the rise margin (the client holds the target
667 ms and 600 ms before its first clear ray), so it is not a hidden case: the margin's rise is the jump's whole apex (1.1 m)
whenever the client's lead exceeds about 0.22 s, because the linear `max_up × T` bound ignores
gravity. That is conservative; a tighter bound would need gravity on the envelope.

**Cost.** `bench_visibility_16` (release, ignored): one client over 15 opponents behind a field
of walls with the hearing floor off. Per tick (a quarter of the hidden targets re-judged, as the
stagger spreads them) the median is 0.011 to 0.014 ms and the p99 0.026 to 0.037 ms over three
runs, against the spec's 0.02 ms target and 0.05 ms hard limit per client per tick; a whole
cadence (every target judged once) is 0.043 to 0.059 ms. `tests/alloc.rs` holds a steady pass
for 16 clients to no allocation; since ECS-34 it counts the gather too, which reads the tick's
noises in place and allocates nothing. The person check of the row (per client, per tick) was signed on 2026-11-09 (delegated, Decision Maker). The row names `bench_visibility_16`, whose baseline entry in `verify/baselines/reference/euc_anticheat.json` (written by `budgets-sync --write`) the budgets check enforces; qa-lead's sign-off on it is delegated to the Decision Maker. The default
`anticheat.visibility_max_rays` of 64 covers a 16-player match with room; at 150 players the cap
and the P6 potentially visible set carry the cost.

**Positioned events.** Audited: `euc_gameplay_net` sends no positioned event, RPC or multicast;
its positions travel only in snapshot components on entities the policy judges (pawn mirrors,
projectiles) or that hide with their carrier (weapons). The leaks that remain are named in the
spec's Risks: kill feed and minimap, smoke and particles, and sounds with no loudness event.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch35-ruling-security.md` (MARK): F1 to F10 of `reviews/acht03-pr392-review.md` stand on main; `bench_visibility_16` median 0.0063 ms and p99 0.0220 ms (`extra-b35.log` L189), within the row; record `reviews/done-sweep/ACHT-03.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b35.log` (the standing rule, condition 2). Every dependency is `done`.

### ACHT-04 Input and RPC validators

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-01, REPL-05 | done |

**Goal.** Rate and shape checks on input frames and RPCs.

**Tests.** A flood does not move the server tick by more than 2%. Not met by ACHT-04: almost all of a
flood's cost is transport's poll, so the whole-tick gate moves to TRAN-17 (ruling in
`reviews/acht04-pr382-review.md`, Resolution).

**Done when.** `cargo test -p euc_anticheat`; `cargo run -p xtask -- ci`.

**Review.** Validators are cheap enough for every packet.

**Built.** Planned in `expansions/acht04-plan.md` and ruled in `reviews/acht04-plan-review.md`
(Decision Maker, 2026-11-08: proceed with five required changes, all made).
- **Scheduler.** `ServerValidator`, `InspectCtx` and `AntiCheatServer` land here for ACHT-02, 05
  and 10. Two deviations from the spec's sketch, as ruled:
  - `inspect` takes `&mut self`: "pure" means pure over the world, and every validator keeps
    per-connection state.
  - `tick` returns a `TickReport` of counts, not microseconds: the crate's lints forbid a wall
    clock, so the host times the call.

  `InspectCtx` is `#[non_exhaustive]` with a constructor. It carries the connected set, the
  connections that `left`, which every validator drops, and the `view_resets` gameplay reports.
  Validators run in registration order and report connections in id order. One central rate
  limit holds one event per (subject, kind, code) per `anticheat.event_interval_s`; a more severe
  event always passes, and the next event carries the held count in
  `ViolationDetail::suppressed` (`#[serde(default)]`, so older case files still read).
  `AntiCheatServer` was not a plugin here: the game called `tick` from a `Tick` system after
  netcode had filled `ServerInputs`. ACHT-10's `AntiCheatServerPlugin` does that now.
- **Input validator.** Stick pairs over 1 plus the slack, view speed, synthesised share and
  netcode's counters, with the ruled false-positive guards:
  - `VIEW_SPEED` reaches `Review` only for a gamepad stick view against
    `InputLimits::max_stick_view_rad_per_s`; mouse, keyboard, flick-stick and no-cap views are
    `Info`;
  - the view baseline resets on a gap, a synthesised frame or `AntiCheatServer::view_reset`;
  - `SYNTH_RATE` and `INPUT_AHEAD` wait out `anticheat.warmup_s` after connect and after each
    resync-sized timing report;
  - `STICK_MAGNITUDE` and `INPUT_AHEAD` reach `Review` only on a count in the strike window;
  - `INPUT_FLOOD` is `Info`, above an allowance;
  - `FORGED_FLAG` is `Review`.
- **RPC counter.** Rates come from replication's new cumulative per-client
  `RpcRejections::totals`, not from the 16-entry list. `RPC_PROTOCOL`, `RPC_RATE` and
  `RPC_INVALID` are all `Info`, and an event carries counts and a code, never argument bytes.
- **Other crates.**
  - `euc_netcode`: `ServerInputs::stats`, updated in place and pruned on leave, and
    `InputBufferStats::resync_reports`.
  - `euc_replication`: `RpcRejections::totals` and `record`.
  - `euc_input`: the frame assembler clamps every 2D action to the unit disc, and
    `InputFrameFlags::GYRO_LOOK` marks a gamepad frame whose view came from the gyro
    (`LookSource::mark` and `of_frame`). It travels as device kind 3, so the four wire flags and
    every frame without gyro look keep their bytes; `INPUT_FRAME_VERSION` is 2, which moves the
    schema hash (the netcode duel capture's header was re-blessed).
- **Settings.** Eleven new `anticheat.*` rows, none live; `AntiCheatSettings` defaults equal them.
  The view caps and stick pairs stay game data on `InputLimits`.
- **Tests.**
  - `tests/validators.rs` (17): the scheduler, the rate limit, determinism, sticks (6- and 4-bit
    sticks round past the slack and are never reported: each pair's allowance is 1 plus the
    larger of the slack and its own rounding from the axis bits), a gyro flick (180 degrees in a
    quarter second, once a second, zero `Review`; the same turns on the stick go to `Review`), a
    high-sensitivity mouse and flick stick with zero `Review`, a respawn, teleport, gap and
    synthesised tick not flagged, the synthesised share, the connect burst, the counters, the RPC
    totals, the no-payload privacy check, the `left` cleanup, and the settings rows.
  - `tests/soak.rs`: ten simulated minutes of netcode's clock controller, sender and jitter
    buffer over `cross_continent`'s shape with a 300 ms outage both ways every 20 s, two seeds,
    zero `Review`.
  - `tests/replication.rs`: end to end on a real `ReplicationServer` over loopback, with
    replication's own connected set: a `Reload` flood is filed as `RPC_RATE`, and a garbage RPC id
    as exactly one `RPC_PROTOCOL`, though replication drops that client in the same receive (the
    counter reads the totals of connections in `left` before it forgets them).
  - `tests/alloc.rs`: no allocation in a steady tick for 64 connections, nor in a flood tick
    whose events the rate limit holds back.
  - `tests/bench.rs`: the deterministic bound, where a flooder at transport's per-poll cap costs
    the validators one connection and at most one event per reason a second.
  - `euc_input/tests/stick_disc.rs`: a keyboard diagonal and a square-gate corner.
  - Replication's RPC tests now check the totals and their pruning.
- **The 2% gate** (`reviews/acht04-pr382-review.md`): the flood's added time, flooded tick minus
  clean tick, against 2% of the 12 ms P6 server tick (0.240 ms). The ignored release bench
  `bench_server_tick_150` times, for 150 clients, the server endpoint's poll of one live
  loopback flooder, netcode's receive, take and report, replication's RPC records and the
  anti-cheat tick, with clean and flooded ticks interleaved. The flooder sends transport's
  per-poll cap, 8192 input messages a tick, one per datagram, its own send budget lifted. On this
  machine the clean tick is 0.262 ms and the flooded one 3.303 ms: **the flood adds 3.04 ms,
  25.3% of the budget, so the gate is not met.** Transport's poll is 2.998 ms of it (about
  0.37 us per datagram, decryption and dispatch); netcode and anti-cheat add 0.04 ms (0.36%), and
  anti-cheat's own share is 0.0136 ms of the flooded tick (0.4%). Meeting the gate needs
  transport to shed a connected flooder's datagrams before it decrypts them; that is
  transport's work, not anti-cheat's. Neither number is in a gate row. TRAN-17 (done) now
  owns the gate and meets it on the batched UDP path: the flood adds 0.138 ms (1.15%); see its
  Built note.
- **Not done here.** The streak shape in `SYNTH_RATE`'s detail (N1) and the FNV code table (N2)
  wait for the case log. The lag-compensation signals are a follow-up on ACHT-07.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-a.md` A3, with the security sign-off (delegated) for its `euc_anticheat` changes; the release benches are `ci-logs/done-sweep/extra-b13.log`:25 to :40, and the whole-tick gate is TRAN-17's; record `reviews/done-sweep/ACHT-04.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### ACHT-05 Line-of-sight sampler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-01, PHYS-08 | done |

**Goal.** Sampled line-of-sight checks on rewound views for hits and aim.

**Tests.** The destroyed-cover fixture.

**Done when.** `cargo test -p euc_anticheat`; `cargo run -p xtask -- ci`.

**Review.** Sampling rate within the tick budget.

**Built.** Under the ruled plan (the Decision Maker's GO with five conditions):

- **The view used.** `HitResolved` gains `trace: Option<HitTrace>`, set by `euc_gameplay_net`'s
  `judge_claims` for a `Confirmed` or `Adjusted` hitscan hit with a target, `None` otherwise.
  `HitTrace::view` is `LagCompensator::rewound_time(physics, tick, view)`, the time `view_at`
  actually rewound to after the clamps; `the_rewound_time_of_a_clamped_shot_is_the_view_it_used`
  checks a clamped and a too-old shot against `ShotView::view_time`.
- **Hitscan only.** Projectiles send no `HitResolved` (NETC-07 judges them where they land), so
  they are not checked; swings make no claims yet. Both are in the spec's Still to do.
- **The bullet's layers.** The trace carries `euc_gameplay_weapons::bullet_filter().layers`, the
  filter `trace_in` uses, solids only; `a_hit_through_what_bullets_pass_is_not_reported` covers a
  sensor and a wall on a layer outside the mask. The first weapon with penetration must extend
  the check to trace through what the bullet passes.
- **What it catches.** In the module docs of `los.rs` and the spec: defence in depth behind
  NETC-07's cover rule (rewound kinematic and removed cover, server-path bugs), not an aimbot
  detector.
- **Fixture.** `a_hit_through_cover_destroyed_after_the_view_is_reported`: a wall destroyed at
  physics tick 10, a hit seen at tick 5 is `Review` `BLOCKED` at 4.5 of 10 m; the same line seen
  at tick 13 is clear. On the hit-registration scene (two shooters, strafing targets, clean link)
  all 90 confirmed hits carry a trace and are re-traced clear; the 2-minute 8-bot soak raises no
  line-of-sight finding. After review (#404, non-blocking): the target's and the shooter's hit
  zones never block (`the_targets_own_hit_zones_do_not_block`), walking up from the collider
  hit so a wall in the pawn's parent group still blocks (`a_wall_beside_a_parented_pawn_still_blocks`,
  #406 review C1).
- **Budget.** Against the P3 validator row (0.15 ms a 60 Hz tick, 16 players, at most 40
  shots), not a new `bench_*` row: `line_of_sight_cost_on_the_p3_row` in `tests/los.rs`
  (ignored; release, this container) runs the cap's 16 checks every tick, each 6 ticks back,
  through 120 static boxes and 16 moving pawns with 32 ticks of history, every line blocked: a
  median 0.0204 ms (p99 0.0538 ms) a tick, 0.0013 ms a check. With ACHT-02's 0.0017 ms the
  validators stay under a fifth of the row. A P3 match at 40 shots a second averages under one
  check a tick.
- **Setting.** `anticheat.los_max_per_tick` (16, 1 to 1024) declared in
  `anti-cheat.settings.ron` and read by `AntiCheatSettings`; ACHT-10 made it live with the
  server loop.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-b.md` B6, with the security sign-off (delegated) for the `euc_anticheat` paths; record `reviews/done-sweep/ACHT-05.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### ACHT-06 Signed build attestation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-01 | done |

**Goal.** An optional signed-build digest and heartbeat (`SignedBuild`). Vendor plugins come later
with a person's review.

**Tests.** Integrity tests.

**Done when.** `cargo test -p euc_anticheat -p euc_anticheat_integrity`;
`cargo test -p euc_anticheat --features tools`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- check-server`; `cargo run -p xtask -- ci`.

**Review.** No vendor SDK added; off in dedicated-server builds.

**Built.** Expanded and ruled in `reviews/acht06-expansion.md` and
`reviews/acht06-expansion-review.md` (delegated review, 2026-11-02, with the architect sign-off on
the `layers.ron` row and peer edge and the security sign-off on `euc_anticheat*`). The shared side
is `euc_anticheat::integrity` (no file IO); the client side is the new `euc_anticheat_integrity`
(L4, `side = "client"`). No vendor SDK, no `VendorPlugin`, no key and no new third-party crate;
neither setting goes live (ACHT-10). Tests: `euc_anticheat/tests/integrity.rs` (27, plus 2 with
`tools`) and `euc_anticheat_integrity/tests/signed_build.rs` (11). `xtask check-deps` passes the
layer and side checks, and `xtask check-server` passes, so no shared or server closure reaches the
client crate. Still to do: packaging writing `integrity.ron` from `PackageManifest` and the
server image carrying the accepted manifests (PKG-13). ACHT-10 carries the bytes.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the ACHT-06 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### ACHT-07 Feature rows and the model walker

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | ACHT-05 | todo |

**Scope.** Feature extraction and a model walker scoring cases. Gate: score bench and the labelled set.

**Follow-up from ACHT-04** (`reviews/acht04-plan-review.md`). The lag-compensation signals are
feature rows here, tuned alongside `HitResolved` disagreement: the clamp rate, ceiling clamps,
`too_old`, and srtt against the arrival margin. Each needs one of three calibrations from NETC-06:
- transport's ack delay inflates srtt;
- ceiling clamps at connect are noise while srtt is 0;
- a synthesised frame repeats the last lag.

ACHT-04's `VIEW_SPEED` `Info` events from mouse views are features here too. The device kind and
the gyro flag on a frame are the client's word (`reviews/acht04-pr382-review.md`, N4), so
`VIEW_SPEED` `Review` only catches clients that declare a stick; a device kind or gyro flag that
flips often is a feature here. Aim-assist eligibility by device kind is gameplay's exposure.

**Spec.** Task slicing step 7.

**From TRAN-20.** `MALFORMED_PACKETS` (code 9) no longer counts duplicates: an honest connection's count is 0, and duplicates go to transport's `replays_rejected`, which a network makes (about one per 16 s on `cross_continent`) and which is not evidence.

### ACHT-08 Review, reports and enforcement

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | ACHT-07 | todo |

**Scope.** Review cases, player reports, `anticheat.*` tools, enforcement events for online services. `SubjectId::Account` widens to `u128`, the online services' opaque random `AccountId`, with a `CASE_FILE_VERSION` bump; only reviewed builds exist, so no migration is needed. Do it earlier if ACHT-01 is reopened (`reviews/onln01-pr282-review.md`, follow-up F2).
`EnforcementAction` gains a lift request that carries the sanction's globally unique case
reference, so a person can overturn any restriction or ban (`reviews/acht01-pr276-review.md`,
C2) and online services can purge sanction holds for it (ONLN-12).

**From REPL-09 (noted, undecided).** The server replay log is the stream of a viewer with no team
that sees everything (`reviews/repl09-plan-review.md`), so it cannot show what one player was
able to see. A review that asks "could this player see that target" needs a per-player view:
replication's per-client sent-entity logs, or the relevancy and visibility policies re-run over
the replay for that player. Neither is built or planned in a WP, and which one this WP uses is
not decided.

**Spec.** Task slicing steps 8 and 9.

### ACHT-09 v3: mesh-wide cases

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | ACHT-08, REPL-16 | todo |

**Scope.** Checks inside the 6 ms 128 Hz tick at 150 players; case identity and sanctions across shards.

**Spec.** Evolution path v3.

### ACHT-10 Integrity on the wire

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-06, REPL-03, ACHT-11, NETC-20 | done |

**Scope.** Send the attestation and heartbeats as anti-cheat messages on a reliable channel
after replication's `Hello` passes. The server calls `connect` there, runs the monitor in its
loop, acts on `disconnect`, and tells the client why before disconnecting, so the player can be
told to repair the install. Carry the server's `heartbeat_s` to the client. The game client
runs `SignedBuild::from_files` on a background job. Make `anticheat.integrity_required` and
`anticheat.heartbeat_s` live. Tests: the spec's integrity row end to end on loopback (tampered
manifest, missing heartbeat: disconnect in competitive; no disconnect in PIE). Also read
transport's flood counters (`TransportStats::rate_limited_drops`,
`EndpointCounters::flood_drops`, TRAN-17) into the input validator, as `Info`-only evidence:
the datagrams were never opened, so the counts are unauthenticated and never reach `Review`, a
restriction or a ban (`reviews/tran17-plan-review.md`). `TransportStats::malformed_packets` is
`Info`-only for the same reason: anyone with a player's address can raise it with datagrams
that fail to open (`reviews/tran17-pr384-review.md`, N1).

**Spec.** How it works, Integrity; task slicing step 6.

**Built.** Planned and ruled in `reviews/acht10-plan.md` and `reviews/acht10-plan-review.md`
(M1 to M10). Provisional on: ACHT-06, ACHT-11, NETC-20, REPL-03 (all `done`).

- **Channel and messages** (`euc_anticheat::integrity::channel`). Both ends add
  `anticheat_channels` to their layout: the channel `anticheat` (Reliable ordered, priority 0)
  and the schema `euc.anticheat.integrity` = 1, so a build without them fails at connect with
  the existing `LayoutMismatch`. A message is one kind byte and a body: `Attest` (1 + 98 bytes)
  and `Heartbeat` (1 + 5), ACHT-06's bytes unchanged, from the client; `Policy` (1 + 3: version,
  `heartbeat_s` u16) and `Notice` (1 + 3: version, coarse reason u16) from the server. Decoders
  read kind, version, then length and never panic. Nothing in transport or replication changed:
  no packet, header, handshake, `DisconnectReason` or `Hello` change.
- **Server** (`AntiCheatServerPlugin`, `euc.anticheat`, after replication). It owns the
  `AntiCheatServer` and the `IntegrityMonitor`, so there is one case book.
  - `NetReceive` (order 30): transport disconnects leave the monitor; a connection whose `Hello`
    passed is connected to the monitor and sent `Policy`; `Attest` is judged at once and
    heartbeats queue for the step; a message in the wrong direction, before `Hello`, malformed
    or from a connection under notice is counted and dropped. Time is transport's poll time;
    the crate still reads no clock.
  - `Tick` (order 10): the validators on `ServerInputs::tick`, then the monitor's step.
  - `NetSend` (order -30): each verdict's event goes through `AntiCheatServer::file` (the same
    rate limit, seat tally and case book as a validator's). With `disconnect` set the server
    sends `Notice`, then disconnects with `Kicked` once the notice is acked or after
    `clamp(4 × srtt, 250 ms, 2 s)`.
  - `register_engine_validators(schema, limits)` adds the six engine validators (input, RPC,
    movement, fire rate, unmatched claims, line of sight) from the resolved settings.
  - The plugin refuses a replication plugin that is not a server, a layout without the channel,
    and `integrity_required` with no accepted manifest and no `accept_dev`.
  - `MatchId` comes from the host (`AntiCheatHandle::begin_match`, M7).
  - A poisoned lock logs an error, counts in `anticheat.integrity.internal_errors` and stops
    the plugin acting for that phase; it never kicks on its own fault. The gauges
    (`anticheat.integrity.connections`, `notices_sent`, `kicks`, `dropped_messages`,
    `internal_errors`) name no address.
- **Notice (M2).** The client is told one of four coarse reasons: `BuildMismatch`, `DevRefused`,
  `NotAttested`, `HeartbeatStopped`. Which digest failed (unknown manifest, executable or
  modules) stays in the server's case, so a tamperer gets no oracle.
- **Client** (`IntegrityClientPlugin` in `euc_anticheat_integrity`). `ProviderSource::Ready`
  takes a provider (`DevNull` for editor, PIE and dev clients); `ProviderSource::SignedBuild`
  hashes the install on a `Background` job (`euc.anticheat.hash`) started when the app is built.
  After `Hello`, a `Policy` and a ready provider it attests once, then heartbeats at the
  server's interval on the transport poll time. It clamps `heartbeat_s` to 5 to 120 and ignores
  a `Policy` or `Notice` at an unknown version (M3). `IntegrityClient::notice()` keeps the
  reason for the game's "verify or repair the install" message until the next connect. A failed
  hash logs the local path and attests nothing, so the server reports `NotAttested`.
- **PIE (M4, `tools` builds only).** A connection the server stamped `Dev` under `accept_dev` is
  not disconnected for `HeartbeatStopped` (a session paused in a debugger); the event is still
  filed. `NotAttested` still disconnects, and no other build has the rule.
- **Seats (M8).** The server's own seats never connect to the monitor and are never filed for
  integrity. The bot fill soak asserts it.
- **Transport evidence (M5).** The plugin copies each connection's
  `TransportStats::rate_limited_drops` and `malformed_packets` into `ConnectionTransportStats`.
  The input validator reports each one's growth once per `anticheat.event_interval_s` as `Info`
  (`TRANSPORT_FLOOD` 8, `MALFORMED_PACKETS` 9; `observed` is the growth), with no threshold and
  no strikes. Both are unauthenticated: an on-path spoofer can raise them for another player's
  address, so they never reach `Review`, a restriction or a ban, and they are not a model
  feature until ACHT-07 decides. `EndpointCounters::flood_drops` has no subject and stays
  transport's gauge: each drop it counts is also in that connection's `rate_limited_drops`.
- **Settings live (M1, M6).** Twenty keys, each with a test that a changed value reaches what
  reads it (`every_live_key_reaches_what_reads_it`, and `LIVE_SETTING_KEYS` must equal the
  file's live rows): `anticheat.movement_slack`, `los_sample_n`, `los_max_per_tick`,
  `model_threshold`, `integrity_required`, `heartbeat_s`, `auto_restrict`, `event_interval_s`,
  `strike_window_s`, `view_strikes`, `stick_slack`, `stick_count`, `ahead_count`,
  `flood_allowance`, `max_synth_ratio`, `synth_window_s`, `warmup_s`, `rpc_rate_strikes`,
  `unmatched_window_s`, `unmatched_share`. `integrity_required` and `heartbeat_s` are also
  `restart: true`: the plugin reads them once when it is built, so the client's interval and
  the server's window cannot drift. The five `anticheat.visibility_*` keys stay not live.
  - **Follow-up (PR review N3, 2026-11-13).** The other 18 live keys are `restart: true` too:
    all 20 are read once in `AntiCheatServerConfig::from_values`, so a change in a running
    server did nothing and the catalogue did not say so. `RESTART_SETTING_KEYS` is now the 20
    keys. A reload path would be its own WP.
- **What the check proves.** A client that reports the digests of an unmodified install passes.
  A modified client can send honest digests by design: there is no nonce, no signature and no
  kernel component. The check is a tripwire for naive tampering and for stale or broken
  installs, and the source of the `dev` or `signed` session stamp. It is not proof of an
  unmodified client; the validators and the visibility policy do not rely on it.
- **Accepted manifests by hand until PKG-13.** Nothing writes a client package's
  `integrity.ron` or places the accepted set in the server image yet. Until PKG-13, a
  competitive dedicated server must be given its `AcceptedManifests` by hand
  (`AntiCheatServerConfig::accepted`); `euc_anticheat` still does no file IO.
- **Hash time.** `SignedBuild::from_files` over a 256 MiB executable and four 64 MiB modules
  (512 MiB) takes 247 ms median (225 to 276 ms, five runs, release, 4 cores, files in the page
  cache): about 2 GiB/s, so a cold disk's read speed is the bound, not blake3
  (`hash_time_of_a_large_package`, ignored). The job has from app start to the first connect.
- **Unmeasured.** A human's mouse view speed is still unmeasured on real devices: the soaks'
  clients are bots. ACHT-07's labelled set should include real mouse and gamepad sessions
  before any view-speed evidence feeds the model.
- **Tests.**
  - `euc_anticheat_integrity/tests/wire.rs` (16, loopback with transport, replication and both
    plugins). The spec's integrity row: a tampered executable, a tampered module and an unknown
    manifest each get `Notice(BuildMismatch)` then `Kicked` with the detailed code in a
    `Review` case; a client that stops heartbeating, and one that never attests, are noticed and
    kicked after twice `heartbeat_s`; `a_competitive_mode_turns_integrity_on_through_the_settings_rule` runs the
    tampered row with `gameplay.competitive` on through the settings rule; with the check not
    required the events are filed and nobody is disconnected; a PIE client that stops
    heartbeating stays, and one that never attests is kicked. Also: an honest signed build
    through five windows, a shipping server refusing `DevNull`, the server's interval of 7 s
    reaching a client, a stalled server flagging nobody, the kick without an ack, messages
    before `Hello`, twice, in the wrong direction and malformed, the client's clamp and unknown
    versions, and the plugins' refusals.
  - Mutations: a server that never sends the notice fails 7 of the 16; one that never kicks
    fails 8.
  - `euc_anticheat/tests/server_loop.rs` (12): the layout, the message bytes pinned and every
    truncation and kind byte, `file`, `begin_match`, the seat tally, the transport codes
    (`Info` whatever the count, never auto-restrictable), the PIE rule, and the live keys.
  - Soaks through the plugin with all six engine validators and integrity required (M10):
    ACHT-02's two-minute soak and BEH-10's bot fill minute run in CI; the ten-minute soaks are
    ignored release tests. Each asserts 0 `Review` for clients, an empty case book, every
    client attested and heartbeating, and no notice or kick. Rollbacks per client are the
    same as `main` at `d1c4fad`: [37, 39, 36, 38, 23, 22, 22, 24] in the two-minute soak and
    [0, 0, 27, 0] in the bot fill, whose seat tally is also unchanged (205 `Info`, 0 `Review`).
  - **Follow-up (PR review N1, N2, N4, N5, 2026-11-13).**
    - N2: the two-minute soak's output on the merged tree is `ci-logs/acht10-two-minute.log`
      (rollbacks [37, 39, 36, 38, 23, 22, 22, 24]); `ci-logs/netc22-soaks.log` has the same
      run again at `ddcb5bf`, with the commit and tree header.
    - N1: every honest connection in the `cross_continent` soaks counts one
      `malformed_packets` at about tick 488, filed as an `Info` code 9. TRAN-20 is filed to
      find the source. Until it reports, code 9 is not evidence for ACHT-07.
      TRAN-20 reported: the count was an upstream duplicate, now counted in
      `replays_rejected` only; code 9 is 0 on an honest connection
      (reviews/done-sweep/batch-m3-ruling.md F1).
    - N4: `every_live_key_reaches_what_reads_it` calls the plugin's constructors, not the
      built plugin. Two keys go end to end through the plugin (`heartbeat_s`,
      `integrity_required`); the rest do not, and a version that reads `AntiCheatHandle` is
      left as optional.
    - N5: the mutation logs (`acht10-mut-no-notice.txt`, `acht10-mut-no-kick.txt`) now carry a
      header with the commit they were taken over. CI logs from this thread name the
      `CARGO_PROFILE_*` and `CARGO_INCREMENTAL` overrides in their header by hand; `xtask ci`
      does not print them.
- **Harness.** `euc_gameplay_net::harness::Setup` gained `channels`, `server_plugins` and
  `client_plugins` hooks so a test adds plugins beside netcode's; no shipped behaviour changed.
- **Pinned numbers changed.** None. New pins: the four kind bytes, the four notice codes, the
  message lengths (99, 6, 4, 4), schema version 1, codes 8 and 9.
- **Checks.** `euc_anticheat` now depends on `euc_kernel` (it was a dev-dependency); `xtask
  check-deps` and `check-server` pass with no `layers.ron` change.

**Definition of done line.** "A competitive client with a mismatched manifest is disconnected.
PIE is not." is covered by `wire.rs`: `a_tampered_executable_is_told_why_then_disconnected`,
`a_tampered_module_and_an_unknown_manifest_get_the_same_coarse_notice`,
`a_competitive_mode_turns_integrity_on_through_the_settings_rule` and
`pie_accepts_a_dev_build_and_never_kicks_it_for_a_paused_heartbeat`. Person check (delegated,
Decision Maker, 2026-11-28): met, reviews/done-sweep/batch29-ruling.md P2; the box is ticked.

**TRAN-20 (result).** The one malformed packet every honest connection counted on `cross_continent` (code 9, `Info`, about tick 488) was an upstream duplicate failing the replay window, which counted it as malformed. Since TRAN-20 a duplicate counts in `replays_rejected` only, so an honest connection counts no malformed packet and code 9 is evidence of the peer.

Security sign-off (delegated, Decision Maker, 2026-11-28, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `euc_anticheat*` as changed by #412 and #415, approved, reviews/done-sweep/retro-ACHT-10.md.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 15 and Q4 (no Done when line: scope, review approval, named tests, Definition of done), with the security retro-review `reviews/done-sweep/retro-ACHT-10.md`; Definition of done ticked (P2); `hash_time_of_a_large_package` run in `ci-logs/done-sweep/extra-b29.log`, no carry (P7); record `reviews/done-sweep/ACHT-10.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### ACHT-11 Pawn pushes in the motion record

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | ACHT-02 | done |

**Goal.** A pawn pushed by another pawn is not a movement finding. The character controller's
`depenetrate` (`euc_physics` `character.rs`) moves a capsule out of whatever it overlaps,
another pawn included, inside the pawn's own `move_character`, so the push is part of the pawn's
own step with no discontinuity stamp, and ACHT-02's gain rule reads it as speed above the
ceiling. BEH-10's bot fill soak found it: a client walking back into a bot's lane gave 170
`Review` findings on that one seat at 7.97 m/s against a 4.2 m/s ceiling
(`reviews/beh10-pr407-review.md`, 2.4). It would hit honest players the same way, so ACHT-10
waits for this WP before any human gets a case from the server loop.

**Scope.** `MoveResult` (or the controller) reports the step's depenetration displacement;
`gameplay_net.record_motion` stamps a discontinuity, or adds the displacement to the motion it
explains, when it is over a threshold, so the gain is judged on the pawn's own intent. The
threshold is a new setting in `anti-cheat.settings.ron`, not live until it is read. Then the
BEH-10 soak's clients go back to their original place beside the bots
(`euc_gameplay_net/tests/bot_fill.rs`, `client_place`), which they left only because of this.

**Tests.** `pawns_pushing_pawns_are_clean` in `euc_gameplay_net/tests/anticheat.rs` is ignored
until this WP and must pass with it. Two pawns walk into each other head-on, and one sprints into
a pawn walking back into it. Today the sprint case fails, at 5.6 m/s against a 4.2 m/s ceiling.
The head-on walk is clean, and it stays in as a regression. Add cases as the work finds them,
such as a pawn walking into a standing one at an angle.

**Done when.** `cargo test -p euc_physics -p euc_gameplay_net -p euc_anticheat`;
`cargo run -p xtask -- ci`.

**Built.** Two causes, both fixed. The soak's 170 findings came from the second.
- **Pushes, by source.** The character controller's `depenetrate` credits each push to the
  contact it moved out of:
  - another character's collider (`ColliderDesc::character`, set on `pawn_capsule`):
    `MoveResult::character_push`;
  - a kinematic body that is not a character, such as a door or platform the server moves:
    `MoveResult::mover_push`;
  - a static or dynamic body: neither. It is the pawn's own move. A dynamic prop is not a
    mover: players place and shove props, so treating its push as a mover's would grant a
    stamp on every tick a pawn hugs one and hide prop boosting.

  How each is handled:
  - `step_movement` sums the character part over the step's moves into
    `CharacterMovement::pushed_out`, and sets `pushed_by_mover` for any mover part. Both are
    `#[serde(skip)]` outputs, cleared at the step's start.
  - `gameplay_net.record_motion` adds `pushed_out` to `ServerMotion::pushed`, a running total
    in metres. It stamps a discontinuity on `pushed_by_mover`, as for a carry, because a mover's
    speed is not a pawn's. Then it clears both.
  - `MovementValidator` takes the change in `pushed` between two samples off the feet's motion,
    capped per axis at `c·Δ + 2·skin`. `c` is the largest `s·E` of any recorded pawn in any mode
    with limits, since no pawn can move into another faster than that. The skin is 0.02 m, the
    controller's default. A push above the cap stays in the pawn's own motion.
  - A push out of level geometry or a prop is never subtracted. A pop out of a ceiling, a corner or a
    wedge is the speed and clip exploit the check exists for, and ACHT-02's soak along walls
    was clean with it counted.
- **Why subtract, not stamp.** A push explains only its own displacement, so a speed gain on
  top of it is still caught, and a pawn pushed on every tick is still judged on every tick. A
  stamp would skip the push tick and the one after it, so a pawn kept in contact would never be
  judged.
- **No threshold setting.** A subtraction needs no threshold: a 2 mm push explains 2 mm. The
  scope's threshold would only have let small pushes through as speed. The cap derives from the
  limits the validator already reads, so `anti-cheat.settings.ron` is unchanged.
- **The transform a tick behind.** With the soak's clients back beside the bots, the soak still
  gave 170 findings on one seat, with pushes under 5 mm. The seat's samples alternated between
  this tick's feet and last tick's.
  - Cause: netcode's server prediction steps pawns between `physics.sync_in` and the physics
    step, so the kinematic body gets last tick's pose. `physics.sync_out` writes that pose back
    over `WorldTransform` whenever it differs from what `sync_in` wrote, and while the pawn
    turns, the re-normalised quaternion differs in its last bits.
  - Fix: the record reads the feet from the pawn's `NetPawn` mirror, the step's own result and
    what clients are sent.
  - The respawn check still compares transforms. That is correct only because both reads come
    after `sync_out` in the same tick, which a comment in the code now says.
  - The mirror is on the codec's 2^-10 m grid inside ±1024 m. When REPL-25 gives owners exact
    values, or a large world leaves that range, the record moves to the step's exact pose.
    REPL-25's scope says so. *(REPL-25, review: the mirror holds the step's exact pose now.)*
  - The same order puts every server pawn's body, and the rewind slot, a tick behind (two for a
    turning pawn's hit zones on alternate ticks). Making `sync_out` skip kinematic poses turned
    the hit-registration mutation `ignoring_the_press_loses_the_head` green. So it is filed as
    NETC-20 (P3b, L, after NETC-18), and ACHT-10 waits for it.
- **Residuals.**
  - The feet are on the 2^-10 m grid and the push is not, so the pawn's own motion carries up
    to about one grid step per axis per sample: about 0.13 m/s per axis at 128 Hz, inside
    ACHT-02's allowance.
  - If a server pawn were ever stepped twice in a tick, the second step's clear would lose the
    first step's push. That fails toward a finding, the safe direction, and nothing steps a pawn
    twice today.
  - A kinematic mover's push stamps on any non-zero push. It could instead be subtracted,
    bounded by the mover's own velocity, so a pawn kept against a moving platform stays
    judged. Later, not in this WP.
  - A teammate pushing at right angles can carry a sprinting pawn at up to about √2 × sprint.
    That is honest physics. If a game does not want it, it belongs in a GAME WP (soft pawn
    collision, or a push speed limit).
- **Tests.**
  - `euc_physics` `tests/physics.rs`,
    `a_push_out_of_a_character_is_reported_and_one_out_of_level_geometry_is_not`: a wall's
    push is in neither field, another capsule's is `character_push`, and a kinematic door's is
    `mover_push`, and a dynamic prop's is in neither.
  - `euc_gameplay_net` `tests/anticheat.rs`:
    - `pawns_pushing_pawns_are_clean` is no longer ignored. It covers a head-on walk, a sprint
      into a pawn walking back, and a walk into a standing pawn 0.4 m to the side, which meet at
      an angle. Without the record's push, the sprint case fails at 5.57 m/s against 4.2.
    - `a_pop_out_of_level_geometry_is_the_pawns_own_motion`: a block dropped 0.3 m into a
      standing pawn pops it out, `pushed` is unchanged, and the pop is a movement `Review`.
      With static pushes credited as character pushes, the test fails.
  - `euc_anticheat` `motion.rs`:
    - `a_push_out_of_another_pawn_is_not_the_pawns_speed`;
    - `a_push_above_the_cap_leaves_the_excess_judged`, horizontal and downward;
    - `at_128_hz_a_push_out_of_another_pawn_is_clean`. Netcode runs at 60 Hz until P6, so the
      networked tests run at 60 Hz.
  - BEH-10's soak has its clients back at x = 1, so one walking back runs into a bot's lane.
    It is clean: 0 `Review` in the seat tally and among the clients' events, and every bot
    walked 134 m (bot 7, which the client bumps, 135 m). Before this change it gave 170. The
    hand-over test is clean too; before, it gave 7.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-a.md` A4, with the security sign-off (delegated) for its `euc_anticheat` changes; record `reviews/done-sweep/ACHT-11.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### ACHT-12 An honest pawn walking against another pawn gets no movement finding at the gate's scale

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-11, VER-05 | done |

**Goal.** The 16-client net soak (VER-05) runs 10 simulated minutes with no `Review` finding
about a client. Its first run gave 6 movement findings on honest clients, about one every 100
simulated seconds across 16 players, each a case in the case book. The P3b to P4 gate depends on
this WP: the soak's anti-cheat criterion stays strict at 0 and `gate.net_soak` is red until it
passes.

**The finding.** Every one is `ViolationKind::Movement`, code 1 (horizontal). The first, which
reproduces in 45 simulated seconds: server tick 2831, client 14 (connection 16398), 4.38 m/s
observed against the 4.2 m/s ceiling. The pawn is grounded and walking at 4.0 m/s in -z, in
contact with another client's pawn 0.71 to 0.73 m away (the two capsules touching) for at least
the 15 ticks before, with its x sliding by up to 13 mm a tick as it is pushed out sideways. Its
feet moved 4.11 m/s on the ticks around the finding, push included. The other five are at
ticks 9170, 12347, 18037, 21256 and 29421, on five different clients. No finding in any run of
30 simulated seconds or less.

```bash
cd engine
cargo run --release -p xtask -- soak net --seconds 45 --clients 16 --seed 1
```

The run is deterministic; the report (`engine/target/soak/net_soak.json`, `anticheat.first`)
gives each finding's tick, connection, observed value and limit. The first full report is
`ci-logs/ver05-soak-first-run.txt`.

**Where to look.** ACHT-11's push accounting: the validator takes the change in
`ServerMotion::pushed` between two samples off the feet's motion, capped. Not yet known, and the
first thing to find out:
- whether the push the record subtracts is the one that moved the feet in the same sample, or
  the one of a neighbouring tick (a pawn sliding round another has a push that changes sign
  from tick to tick, and here subtracting it adds speed);
- whether a third body is part of it: a push out of a wall or a prop is never subtracted, so a
  pawn pressed between another pawn and level geometry carries the wall's push as its own;
- how much the 2^-10 m grid of the recorded feet adds at 60 Hz against an exact push
  (ACHT-11's residual puts it at about one grid step per axis per sample).

**Scope.** Find the cause with the repro above, fix it where it is (the record, the validator's
subtraction, or the cap), and keep the property ACHT-11 chose: a push explains only its own
displacement, so a speed gain on top of a push is still caught. No allowance wide enough to
hide a speed gain; no stamp that stops a pawn in contact being judged.

**Tests.** A deterministic case in `euc_gameplay_net/tests/anticheat.rs` that reproduces the
finding without the soak (a pawn walking round another that holds its ground, at the soak's
angles), failing before and clean after. ACHT-11's cases stay: a push above the cap leaves the
excess judged, and a pop out of level geometry is the pawn's own motion. Then the soak: 10
simulated minutes, seed 1, 0 `Review`.

**Done when.** `cargo test -p euc_physics -p euc_gameplay_net -p euc_anticheat`;
`cargo run --release -p xtask -- soak net --minutes 10 --clients 16 --seed 1` reports no
anti-cheat failure; `cargo run -p xtask -- ci`.

**Review.** Filed by VER-05's first full run (delegated review, 2026-11-13). This is the
ACHT-10 ruling's M10 at 16 clients: the first evidence at the gate's scale, and it found a
source that puts honest players into cases.

**Built.** The third body: each finding is a pawn pressed into level geometry by another pawn.
- **The cause.** `depenetrate` pushes the capsule out of the other pawn (`c`, reported as
  `character_push`) and out of the wall (`st`, reported nowhere) in the same step, going back
  and forth between them. The pawn moves by `c + st`, but the validator took off `c`, so the
  wall's push back counted as the pawn's own speed. At tick 2831, seed 1: `c` = +24.8 mm in x,
  `st` = −32.4 mm, a net of −7.6 mm. Taking off +24.8 mm where the pawn moved −7.6 mm read
  32.4 mm a tick (about 1.9 m/s across a 4.0 m/s walk) as the pawn's: 4.38 m/s against 4.2. Its sweep alone matched its input (4.0 m/s,
  no hit). The grid and a push from a neighbouring tick are ruled out: the push and the feet
  are from the same step. Each of the six findings' traces, with `c`, `st`, the net and the
  speed before and after, is in `ci-logs/acht12-six-findings.txt`.
- **The fix** (reported values only; the plan ruling and its addendum,
  `reviews/acht12-plan-review.md`). `depenetrate` totals its static pushes, and
  `kept_character_push` reports, when `st·c < 0`: across, the net's horizontal part less any
  part back towards the pusher, at most `c`'s horizontal length; upright, the upright part of
  `ĉ · clamp((c + st)·ĉ, 0, |c|)`. With `|c| < 1e-6` or `st·c ≥ 0`, `c` as before. The
  capsule's position is untouched, so no position, replay, determinism or replication pin
  moves. No setting; the cap, slack and envelopes are unchanged.
- **Why across, not along the push.** The plan's rule credited only the net's part along `ĉ`.
  That left one finding on seed 1 (tick 12349, 4.24 m/s): a push at a slant into a wall, where
  the wall takes back the part along its normal and the pawn slides along the wall. That slide
  is the push's doing. A wall's push back past cancelling `c` (a pop towards the pusher) stays
  the pawn's own, and nothing upward is credited that `c` did not have, so a pair cannot push
  a teammate up a steep face unseen.
- **Not fixed here.** `depenetrate` can end a step on a push out of a pawn, leaving the capsule
  about 1 cm inside the wall; the next step's push out of the wall has no pawn's push beside
  it, so it is the pawn's own motion under any crediting rule. It did not occur in the three
  soaks below, and it is a physics defect: PHYS-21, on the P3b → P4 gate.
- **Tests.** `euc_physics`: `kept_character_push`'s unit tests (no wall against the push, a
  wall straight back, a slant, a tiny push, a slope, and a 20,000-case seeded sweep of the
  invariants `|r_h| ≤ |c_h|`, `r_h·ĉ_h ≥ 0`, `r_h` a part of the net, `|r_y| ≤ |c_y|` with
  `c_y`'s sign, finite); in `physics.rs`, a push a wall takes back (three gaps), a wall that
  pushes back past the push, a wall behind the pusher, a slant (13°, 37° and 45°), a slope,
  two pushers, contact order, and a seeded sweep of pinch scenes. `euc_gameplay_net`:
  `a_pawn_squeezing_between_pawns_and_a_wall_is_clean` (12 samples over before, 0 after, and
  the pawn ends where it did; since PHYS-25 PR B the pawn stops at the first pawn, its claim of
  no `Review` stands, and the pinch's push coverage moved to
  `a_pawn_overlapped_against_a_wall_walks_out_clean`, R91 to R104 of
  `reviews/phys25-prb-measurement-plan-review.md`) and `a_speed_gain_while_held_against_a_wall_is_still_caught`: a
  pawn held against a wall by a colluding pawn and moved half again faster than its walk is
  caught running along the wall, back under the push, diagonally into the wall, and out of a
  corner. ACHT-11's cases pass unchanged.
- **Mutations** (`ci-logs/acht12-mutations.log`), each caught by named tests: the rule
  removed; the full horizontal net credited; the full net vector credited (caught by the slope
  cases); the horizontal cap dropped (the sweep); the rule applied with the static push along
  the push; the last static push instead of the total; the tiny-push guard removed; the part
  back at the pusher kept; the capsule moved by the difference (the squeeze case's end
  position); the upright clamp dropped.
- **The soak.** `cargo run --release -p xtask -- soak net --minutes 10 --clients 16`: 0
  anti-cheat findings on seeds 1, 2 and 3 (`ci-logs/acht12-soak-seed{1,2,3}.txt`, with
  `net_soak.json` beside each). `unfired_shots` still fails on each seed (NETC-25's).
- **Sign-off.** This changes what the movement check excuses, so it needs security's approval;
  the delegated review of the PR records it.

**Built (the 2026-11-15 rule, with PHYS-21 and PHYS-22).** One deviation from the addendum's
B1, ruled at PR review: its final check zeroes a credit left pointing out of an opposing wall
by more than 1e-6 m, and a floor's normal is never exactly upright. In ACHT-12's slanted-wall
pinch at 13° (slant 1), two pushes out of the wall cancel the push into it exactly, leaving the
credit at the wall's surface; the floor's push then has normal (0.00019, 1, 0), above B1's
1e-6 skip, and its pass step moves the credit 3.8e-6 m across, 2.4e-6 m out of the wall, so B1
as written zeroed a true slide (`a_push_at_a_slant_into_a_wall_reports_the_slide_along_it_from_any_side`
failed). The check's tolerance is now 1e-6 plus an allowance, each static push's part across
weighted by how upright its normal is, `Σ amount·|n_h|·|n_y|`: a wall's normal is level, so a
wall adds next to nothing, and floors still take part in the pass, so no credit is added. It
is continuous in the normals, so a contact at the walkable limit changes nothing by crossing
it. Largest allowance seen: 0.56 mm in the 10-minute soaks (seeds 1 to 3: 3.9e-5, 5.6e-4 and
1.2e-4 m), and 8.1 cm in the property sweep, which draws steep tilted normals with pushes of
several centimetres, so that figure is the formula's bound on synthetic input, not a game
reading. Accepted with no cap at plan review (2026-11-15). **Resolution (delegated review, 2026-11-15),
`reviews/phys21-22-pr437-review.md`:** the plan ruling described a `steep` flag on each static
push; the built continuous tilt allowance is confirmed in its place, with no cap: it has no
cliff at the walkable limit, it is tighter on walkable ground (`b·|n_y|`, not `b`), and it
checks every opposing contact; it can never make the credit longer than the push across.
Security's sign-off on the rule, the allowance and `motion.rs`'s doc is in that review.
**Superseded (delegated review, 2026-11-15), `reviews/phys25-plan-review.md` C6:** that
confirmation of the tilt allowance is withdrawn. The tilt design zeroes legitimate credit on a
walkable slope beside an oblique wall, and on normal noise between contacts on one face. The
final check now covers only steep opposing contacts (`StaticPush::steep`, the controller's
walkable test), with tolerance `1e-6 + Σ_{walkable} b + 1e-3·|r|`; the pass is unchanged. Of
PR #437's 51 traced zeroings, 48 are now credited; 3 with wall contacts 1.2e-3 to 1.2e-2 rad
apart stay zeroed. `faults::set_face_noise_off` (`EUC_PHYSICS_BEFORE=facenoise`) restores the
tilt rule for the switch matrix. Built in PHYS-25's PR A.
- **The rule.** `depenetrate` records its static pushes one by one (`StaticPush`, at most
  eight, a fixed array), and `kept_character_push(c, statics)` makes one pass over them in
  order: against each wall the credit still points into, it keeps the slide along the wall in
  full and only the part into the wall that wall did not cancel; then the final check. Upright
  unchanged. Only the report changes.
- **Why.** The rule as merged took the net's part across the push, which keeps the
  perpendicular share of a wall's pop out of its skin: in PHYS-21/22's soak, seed 3, it read
  2.134 m/s against 2.1 for a crouched pawn at tick 5273 (`ci-logs/phys21-22-soak-review.md`);
  with this rule that finding is gone. The soaks still give seeds 1 and 2 one movement `Review`
  each, with no depenetration beside the move and the same under the merged rule: PHYS-25's
  glancing move, so C9's 0 `Review` is not met and is amended for this PR only (PHYS-21's Built
  note).
- **Tests.** `character.rs`: the soak's tick 5273, the six findings and 12349, the over-push, an
  oblique wall's slide off the axes, square and 135° corners in both orders (with the final
  check's count), a floor alone, a floor's tilt beside a wall (the 13° numbers), a slope at the
  walkable limit ± 0.01°, degenerate inputs (no NaN), and a 20,000-case property sweep of 1 to 4
  pushes. `euc_gameplay_net`: abuse case 6, a gain up the steepest walkable ramp (49°) along
  the wall, is caught, and `held_against_a_wall_on_the_steepest_walkable_slope_is_clean`.
  `faults::set_wall_credit_off` restores the merged rule for the switch matrix.
  `a_pinch_through_move_and_slide_never_credits_the_walls_pop_out_of_its_skin` holds the rule
  through `depenetrate` over 384 slanted pinches and fails under that switch (the merged rule
  credits up to 4 cm out of the wall).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 15 and Q7, with the security sign-off (C8) cited from `reviews/acht12-pr433-review.md`:3 and :89; the 10-minute 16-client soak passed at aa2a6d64 (`extra-b32.log` L1815); record `reviews/done-sweep/ACHT-12.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### ACHT-13 A ceiling's normal noise never zeroes a slide's credit

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ACHT-12, PHYS-25 | todo |

**Goal.** The credit rule's final check judges a steep opposing contact by its normalised
horizontal direction (`flat_unit`). A ceiling or overhang is steep, and its normal's horizontal
part is only noise, 1e-6 to 1e-4. The contact still counts as opposing whenever the credit
points into that noise direction. A later wall's slide out of that direction then zeroes a
legitimate credit, for example a pawn pushed along a wall under a low ceiling. This predates
PHYS-25 PR A (the tilt rule did the same). The soak's yard has no ceilings, so it is not on the
P3b → P4 gate. Filed by the review of PR #442 (F7, `reviews/phys25a-pr442-review.md`).

**Scope.** Compare `r·n_h` unnormalised, the motion out of the surface along its true normal,
against the same tolerance:
- unchanged for walls;
- at most 1.3 times more lenient for steep slopes;
- removes the ceiling noise.

A test slides a pawn along a wall under a low ceiling, with the credit kept. It needs its own
security review when built, like ACHT-12's rule.

### ACHT-14 Selective withholding of claim-carrying frames

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NETC-25 | todo |

**Goal.** Decide with data. Since NETC-25 PR 2 a late frame's claims are matched for their
verdict only, and every late claim counts where its on-time twin would. A client could still
choose which frames to deliver late. Report, per connection, the share of claim-carrying
frames that arrive late against the share of frames with no claims that arrive late, as `Info`
only. Filed by the delegated review of NETC-25's plan revision 3 (L5, and the Resolution's (g),
`reviews/netc25-plan-review.md`).

**Scope.** The two shares over a window, from the input buffer's late frames and their claims.
The window and threshold are declared in `anti-cheat.settings.ron` without `live: true` until a
validator reads them. `Info` only: an honest player on a lossy link loses both kinds of frame
at the same rate.

**Done when.** A plan ruling, with a person's review of the signal. Then a scripted client that
delays only its claim-carrying frames is reported, an honest client at 1% loss is not, and
`cargo run -p xtask -- ci`.

### ACHT-15 Line-of-sight sampling for shots with no claim

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ACHT-05 | todo |

**Goal.** Close a gap on main: a shot the server fires with no claim produces no `HitResolved`,
so the line-of-sight sampler never sees it. A client that never sends claims escapes line-of-sight
sampling entirely. Sample from the server's own shot record instead, or as well. Filed by the
delegated review of NETC-25's plan revision 3 (L6, `reviews/netc25-plan-review.md`). It predates
NETC-25 and is anti-cheat's to fix. It is not reachable in the P3b gate's scenes, whose bots all
send claims, so it is P4.

**Scope.** Which record the sampler reads for an unclaimed hit (the server's trace at the shot's
tick, kept as for a confirmed hit), and its share of the sampling budget.

**Done when.** A client that sends no claims has its hits sampled, an honest client's sampling
is unchanged, and `cargo run -p xtask -- ci`. Detection changes get a person's review.

### ACHT-16 Anti-cheat calls `euc_math::det` for its transcendentals

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VER-41 | done |

**Goal.** Filed by VER-41. `xtask check-det-math` counts two `powi(2)` in
`euc_anticheat/src/visibility.rs` (the server's hearing and sight ranges, on the tick) as pending
in `engine/ci/det-math/allow.ron`. Write them as `x * x`, the same bits, and remove the entry.

**Tests.** `cargo run -p xtask -- check-det-math` passes with no `euc_anticheat` entry;
`cargo test -p euc_anticheat`.

**Spec.** [anti-cheat.md](../../modules/networking/anti-cheat.md); VER-41 in
[verification](../ai-tooling/verification.md).

**Built.** `visibility.rs` squares the hearing range and each source's distance as `x * x` (the bits `powi(2)` gave), and `engine/ci/det-math/allow.ron` has no `euc_anticheat` entry. `xtask check-det-math` and `cargo test -p euc_anticheat` pass.

Provisional on: VER-41 (done).

Person checks carried from VER-41: settled by VER-41's marking (its Done line: the `det math check` step, `clippy.toml` and `allow.ron` signed off, qa-lead, delegated); no determinism golden moved (batch 46 ruling A1).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch46-ruling-a.md` A1: MARK; record `reviews/done-sweep/ACHT-16.md`, built in #928 (`01d3b665`, commit `0eb64e0c`), merged tree = reviewed final head 31e2b4e3 (`ci-logs/p4m/batch4-31e2b4e3-ci.log`, "ci ok", with Miri), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`). Every dependency is `done`.

### ACHT-17 A policy for hits judged through a degraded rewind

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | NETC-52, ACHT-01 | done |

**Goal.** Filed by the #896 review (`reviews/p4m-b19-pr896-review.md`, NETC-52). A removed static, such as a destroyed wall or door, that was dropped from physics' rewind window is missing from a view taken before its removal. A shot the victim saw as blocked can then be accepted through it. A player who removes many statics quickly can push older ones past `physics.rewind_max_colliders`. NETC-52 counts such views server-wide in `LagCompensationStats::degraded`, but a server-wide count cannot discount one verdict. Decide the policy per hit through `RewindBuffer::misses_dropped_static(view_time)`: reject the hit, re-check it against the present-time statics, or only discount it in the verdict signals. Have the ACHT soak report `degraded` beside its hit counts.

**Done when.** A hit judged through a degraded view follows the chosen policy, an honest hit with no dropped static is unchanged, the soak reports `degraded`, and `cargo run -p xtask -- ci`. Detection changes get a person's review.

**Built.** The policy is a live re-trace. `LagCompensator::view_at` and `view_back` refuse a view at a time `RewindBuffer::misses_dropped_static` answers true for, with the new `NetcodeError::DegradedView`, and count it in `LagCompensationStats::degraded` (in neither `views` nor `view_failures` now). The server's hitscan view (`euc_gameplay_net` `server_hitscan_view`) then traces the shot in the live world, a live fallback, and returns the shot with the new `ViewCheck::Degraded` (`ShotView::degraded`; `rewinds()` is false for it). Its claim is counted in the new `VerdictCounts::degraded`, outside agreement as `warmup` is, with no rewind and no `HitTrace`, so ACHT-05's re-trace does not run in a view it cannot trust; a late claim carries the same check. A projectile's degraded `view_back` falls back to the live world through the existing path. Cover views are still built and counted, since they only refuse hits. Why this policy: refusing the hit would cost every honest hit for a window after mass destruction; only discounting it would still apply damage through the missing wall; tracing live gives damage from where things are now, which is never through a wall that still stands. Tests: `euc_netcode` `views_taken_while_the_window_has_dropped_a_static_are_degraded` (the shot's view refused, the cover views still built), `a_lag_past_the_window_rewinds_to_its_oldest_tick` (`degraded()` stops a rewind) and the verdict-count test (degraded claims out of agreement); `euc_gameplay_net` `a_shot_through_a_window_that_dropped_a_static_traces_the_live_world` (6,001 statics removed in one tick mid-run: the window drops statics, the shots in it are degraded, judged live with no trace, and the rest agree at 0.99 or better); `hitreg.rs`'s `check` asserts no degraded claim on an honest run; the two- and ten-minute bot soaks print views built, `degraded`, live fallbacks and degraded claims beside their hit counts and assert none (the two-minute soak: 8,889 claims, 8,894 views, 0 degraded).

Provisional on: NETC-52 (done).

Person check (ACHT-17, module rule 3): the live re-trace policy for hits through a degraded rewind is accepted. The residual, that mass static removal denies lag compensation for one rewind window, is recorded under Still open. (Decision Maker, delegated under Ollie's standing instruction, 2026-12-05: `reviews/p4m-pr929-review-sec.md` C2.)

Still open: mass static destruction denies lag compensation to lagging clients for one rewind window (`reviews/p4m-pr929-review-sec.md` S2). A player who removes more statics at once than `physics.rewind_max_colliders` leaves room for makes every connection's views degraded until the window passes, so every lagging client's shots trace live, without lag compensation; repeated destruction keeps that going and favours low-ping players. It is not a hit or wall exploit. The levers are `physics.rewind_max_colliders` and the game's destruction rate: a game with destructible props may bound destruction per tick or raise the cap. NETC-52 carries no person check of its own.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch46-ruling-a.md` A4: MARK; record `reviews/done-sweep/ACHT-17.md`, built in #929 (`626f2247`), merged tree = final head de9de059 (`ci-logs/p4m/batch5-de9de059-ci.log`, "ci ok", with Miri); `p4m-pr929-review-sec.md` S1 met in 2a763162, C1 and C2 met, S2 recorded above. Every dependency is `done`.

### ACHT-18 A server audit of clients' aim assist

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | INPUT-17, ACHT-04 | done |

**Goal.** Filed by the #937 review (`reviews/p4-pr937-review.md`, F1). Since INPUT-17 a client
computes aim assist and sends it as the frame's `AimAssistDelta`, but nothing on a server calls
`euc_input::audit_check`. Until something does, a modified client can send any delta up to
`AIM_ASSIST_MAX_RAD` a tick, or mark mouse frames `DeviceKind::Gamepad` to get assist mouse look
never gets. Audit a sample of each connection's assist on the server before any competitive mode
ships with assist.

**Scope.** A sampled server check, in netcode's server receive or as an anti-cheat
`ServerValidator`, that recomputes a frame's assist with `audit_check` against the server's own
rewound targets and the mode's `max_tier` from the server, never the client's. It rebuilds the
tick's `AssistInput` from the frames themselves, with `moving` from `euc_input::assist_moving` over
the move and look axes the game names, so an honest client is never `Differs`. `MouseAssist`,
`OutOfBounds` and `Differs` become anti-cheat signals (`Review` at most, never `Restrict`, until a
person reviews them). The sample rate and the per-tick cap are settings in
`anti-cheat.settings.ron`, without `live: true` until a validator reads them. The device kind stays
a client claim: telling a mouse from a pad is ACHT-07's heuristics, not this WP's.

**Tests.** An honest pad client's sampled frames pass; a client sending a delta on mouse frames, a
delta past the bound, or a delta that differs from the recompute is reported with the matching
signal; the sampled check fits the server tick's budget.

**Spec.** [anti-cheat.md](../../modules/networking/anti-cheat.md); [input.md](../../modules/gameplay/input.md) (aim assist); INPUT-05 and INPUT-17 in [input](../gameplay/input.md).

**Done when.** The tests above, `cargo test -p euc_anticheat`, and `cargo run -p xtask -- ci`.
Detection changes get a person's review.

**Built.**
- **`AimAssistAuditor`** (`src/assist.rs`), a `ServerValidator` a game registers with its
  `ServerAimTargets`, the server's own targets for a connection's player over its rewound state.
  It reads netcode's `ServerInputs` each tick, and takes the mode's assist tuning and `max_tier`
  from the server (`AimAssistSettings`) and the move and look axes the game names.
- **Every frame**, with no targets needed: assist on a mouse frame is `MOUSE_ASSIST` and an axis
  past `AIM_ASSIST_MAX_RAD` is `ASSIST_OUT_OF_BOUNDS`, each `Review`. No honest client produces
  either.
- **A sample** of the frames that carry assist and have a baseline: about one in `sample_n`,
  drawn by a keyed hash (blake3) of the connection and the tick under a `SampleKey`, the
  match's secret, which the server holds and never replicates (`SampleKey::random` in a match,
  `SampleKey::from_seed` for tests and replays, which draw the same sample again). A client
  cannot tell which of its frames are checked, and withholding the frame before one does not
  spend the sample, since only a frame with a baseline is drawn. At most `max_per_tick` are
  recomputed a tick, starting from a connection that moves on each tick, so the cap sheds every
  connection alike; the rest are shed and counted (`AssistAuditStats`). The tick's
  `AssistInput` is rebuilt from the frames themselves:
  - the view the previous real frame ended at, and the look from it;
  - `moving` from `assist_moving` over the game's axes;
  - the source from `LookSource::of_frame`;
  - the tick's length.
  Each honest choice (below) is one run of `aim_assist`, compared as `audit_check` compares, so
  a failed choice is not run twice.
- **`ASSIST_DIFFERS`**: a delta more than one codec step from every recomputation. A delta
  within a step of a recomputation that held another target agrees and is counted as
  `target_only`: a quantised view flips the choice between near-equal candidates, so the target
  alone is never a strike. `ASSIST_DIFFERS` is `Info` only by default;
  `AssistAuditConfig::differs_review` (off) makes `differs_strikes` (3) in the strike window a
  `Review`. It is never `Restrict`.
- **What the server cannot see, accepted in any honest form:**
  - the player's own tier, any up to the mode's `max_tier`, or `Off`;
  - the gyro toggle, for a gyro frame;
  - the held target, none or the one the frame names.
  A frame agrees when any of these recomputes it. So a client may hold any target its assist
  could hold, at any tier the mode allows. It cannot add more than that tier adds, add any on a
  mouse frame, or pass the bound. Ruled acceptable for now by the #983 review
  (`reviews/p4m-pr983-review.md`, ruling 1); ACHT-21 reports the tier and names targets by net
  id.
- No baseline, no sample: a first frame, a frame after a gap or a synthesised tick, and a frame
  after a view reset only set the baseline.
- Settings `anticheat.assist_sample_n` (1 to 64, default 8) and
  `anticheat.assist_max_per_tick` (1 to 32, default 16) in `anti-cheat.settings.ron`, without
  `live: true` or `restart: true` (`the_keys_the_server_loop_reads_are_the_live_rows` holds the
  restart keys to the ones the plugin reads): no engine plugin registers the auditor yet, and
  `AssistAuditConfig` takes the values. The cap's top was 1024 and is 32: at about 3.4 µs a
  recomputation at worst at the median (16 in 0.054 ms), 32 is about 0.11 ms a tick; at the
  worst case's p99 (16 in 0.127 ms), about 0.25 ms.
- Reason codes 10 (`MOUSE_ASSIST`), 11 (`ASSIST_OUT_OF_BOUNDS`) and 12 (`ASSIST_DIFFERS`) are
  `Input` events, after `input_codes`' own. `euc_anticheat` depends on `getrandom` (already in
  the graph through `euc_transport`) for the key.

**Tests** (`tests/assist.rs`):
- `an_honest_pad_clients_sampled_frames_agree`: a client's own `AimAssistRunner` at Standard,
  Low and High under a High mode, and on gyro look, with its frames quantised as the server
  decodes them. No event, and every recomputed frame agrees.
- `an_honest_client_holding_its_target_agrees`: a view sweeping from one target to another
  while the client holds the first within the switch margin agrees. It fails if only "no held
  target" is tried.
- `assist_on_a_mouse_frame_is_reported`, `a_delta_past_the_bound_is_reported`.
- `a_delta_that_differs_from_the_recompute_is_reported`: by default every one is `Info`, never
  `Review`; with `differs_review`, Info then Review at the third in the window, never Restrict.
- `a_client_counting_its_frames_cannot_dodge_the_sample`: the #983 review's probe P1, a client
  honest on every eighth assisted frame by its own count and 0.01 rad over on the rest. Of
  3,599 frames, about one in eight is checked (380 to 520), over eight in ten of those differ,
  and each is reported. The same key draws the same ticks again, another key other ticks.
- `assist_above_the_modes_tier_differs`: a client at High under a Low mode.
- `a_frame_differing_only_in_its_target_agrees`: honest deltas naming a target the server does
  not have agree, as `target_only`, with no event.
- `the_sample_keeps_to_its_cap`: 32 connections, one in 2, 4 a tick, with every assisted frame
  accounted as checked, sampled out, shed or without a baseline.
- `the_cap_sheds_every_connection_alike`: 40 connections, every frame sampled, a cap of 16, 400
  ticks: each connection is checked 160 times, the fewest within 5% of the most. It fails with
  the start fixed at the lowest id.
- Mutations: with the tier search cut to the mode's `max_tier`, the honest Standard client
  differs; with a fixed start, the shedding test fails.
- `bench_assist_audit_16` (ignored, release), 16 pad players assisted every frame and every
  frame sampled at the default cap of 16, on a 4 vCPU container:

  | case | median | p99 |
  |---|---|---|
  | honest, 2 targets | 0.0069 ms | 0.025 ms |
  | every frame differing, 16 targets | 0.054 ms | 0.093 to 0.127 ms |

  Two runs: the p99s of the worst case were 0.093 ms and 0.127 ms (the second in the gate's
  log, `ci-logs/p4m/a18-ad669a22-targeted.log`); the medians agree. The worst case is 36% of
  the 0.15 ms every validator shares at 16 players (the review's probe
  measured 0.141 ms before a failed choice stopped being run twice). 105,584 frames in each
  case; all agree in the first and all differ in the second.

**Still open, filed as ACHT-22 (batch55-ruling).**
- Registering the auditor from `AntiCheatServerPlugin`, with the game's targets and a
  `SampleKey::random` per match, and making its two settings live.
- A game's `ServerAimTargets` over its rewound state; the game supplies it.
- The input spec's bar (≥ 99.9% agreement on honest clients in soak) measured against a game's
  real `ServerAimTargets` over rewound state. That measurement also sets the tolerance (one
  codec step today) and decides whether `differs_review` may be turned on. The #983 review's
  probes saw an honest stick player differ on 138 of 449 sampled frames when the server's
  targets lagged the client's by a quarter tick.
- The client passes the nominal tick length to `assemble_frames`, not a clock-dilated one: a
  5% `ClockSync` nudge moves the rotation term by up to 3 codec steps. `assemble_frames` has
  no production caller yet.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 14: MARK WITH FILING (ACHT-22, the audit's wiring); record `reviews/done-sweep/ACHT-18.md`; built in #983 (d5755be3); code-pin rows #1014, #993; on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`.

### ACHT-21 The player's assist tier reported, and targets named by net id

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ACHT-18 | done |

**Goal.** Filed by the #983 review (`reviews/p4m-pr983-review.md`, ruling 1 and condition 5).
ACHT-18's auditor cannot see the player's tier, gyro toggle or held target, so it accepts any
honest choice of each per frame. A client can hop tiers (`Off` while flicking away, `High` while
tracking), hop the gyro toggle, and pick any holdable target, each bounded by the mode's own
tier. And the frame names its target by an index into the client's list, looked up in the
server's, which names another target when the game orders the two lists differently.

**Scope.**
- The player's tier and gyro toggle reported to the server once a session and on change,
  rate-limited, so the auditor recomputes at the declared tier and a change mid-life is visible.
- The frame's target named by net id, as the input spec's `target: Option<u32> /* opaque net
  id */` says, rather than an index into the client's list; or a stated ordering contract
  between `AimAssist` and `ServerAimTargets` that both sides keep, with a test.
- A frame or schema change bumps `INPUT_FRAME_VERSION` and its pinned schema hash, and its
  goldens move with it.

**Gate.** `done` before any competitive mode ships with assist at more than one allowed tier.

**Spec.** [anti-cheat.md](../../modules/networking/anti-cheat.md); [input.md](../../modules/gameplay/input.md) (aim assist); ACHT-18.

**Done when.** The auditor recomputes at the reported tier and toggle, a tier change mid-life is
visible in its stats, targets match by net id (or the contract is tested), `cargo test -p
euc_anticheat -p euc_input`, and `cargo run -p xtask -- ci`. Detection changes get a person's
review.

**Built.**
- **Targets by net id.** `AimAssistDelta::target` is the held target's net id (`Option<u32>`),
  not an index into the client's candidate list. On the wire: the target flag, then 1 bit "the
  previous frame's target" or 0 and the net id as a varint (7-bit groups and a continue bit),
  so a held target costs 2 bits, a new one up to 127 costs 10 and the widest 42. A "previous"
  bit with no previous target, a net id past `u32` and the previous frame's target sent whole
  are malformed. `INPUT_FRAME_VERSION` is 3; the input spec's wire table says so. The auditor
  takes the frame's net id as the held target, so the server's `ServerAimTargets` may order its
  list as it likes.
- **The tier declared.** `AimAssistDeclaration` (`src/declare.rs`), a reliable `ToServer` RPC
  (`max_per_second = 4`, the most the shortest interval sends, with replication's 3 s server
  burst) carrying the first frame tick it
  applies to, the tier (0 to 3, checked by the codec) and the gyro toggle; its validator refuses
  a tick past the wire's. `register_assist_declaration` registers it; both ends call it. The
  client's `AssistDeclarer`, one per session, sits before its `AimAssistRunner`: the first tick
  of the session declares at once, a change no sooner than `anticheat.assist_declare_interval_s`
  (default 1 s) after the last one, and the runner keeps the declared tier and toggle until the
  change goes out, so every frame is computed at what the server was told. This is replication's
  RPC path, the one anti-cheat already reads (`RpcRejections`): the auditor reads
  `RpcInbox<AimAssistDeclaration>` each tick (a receipt tick it has read is not read again, for
  frames that run several ticks), and `RpcInbox::push` is new in `euc_replication` for a host or
  test that feeds the inbox itself, as `RpcRejections::record` is (a pushed arrival skips the
  validator and the rate limit). The declarer is the client's convenience, never the control:
  every rule below is the server's own, and the tests feed the inbox hostile schedules directly
  (the #1010 review, condition 4).
- **The auditor at the declared tier.** A declaration comes into force at the first frame of its
  tick, so a change arriving ahead of its frames, as the jitter buffer holds them, never
  recomputes earlier frames at the new tier. With one in force, each sampled frame is recomputed
  only at that tier, capped at the mode's `max_tier` as the client's runner caps it (an honest
  High under a Standard mode runs at Standard), and toggle, the held target still none or
  the one named; and a pad frame with no assist that the declared tier would have assisted is
  sampled as well (`AssistAuditStats::owed`), so `Off` frames under a declared tier are seen. A
  change of tier or toggle once in force, after the first, is counted in
  `AssistAuditStats::tier_changes`, beside `declarations`, `declarations_deferred` and
  `declarations_refused`.
- **Rate limit on the server, in server ticks** (the #1010 review, condition 1). A declaration
  comes into force at `max(from_tick, the tick the server reads it)`: a first tick already past
  is this tick's. After a connection's first, none comes into force less than the interval after
  the last one's in-force tick: a sooner one is deferred to it, not refused, and counted in
  `declarations_deferred`. So a client cannot buy rate by back-dating its first ticks (the
  review's R1: 24 changes in 5 s before, 5 now), and an honest client, which declares no sooner
  than the interval, is never deferred; network clumping only delays a declaration's frames as
  Still open says. Refused, `ASSIST_DECLARE_RATE` (code 14), `Info`, and moving nothing: a first
  tick more than `max_lead_ticks` (the server's `netcode.max_lead_ms`, `AssistAuditConfig::
  max_lead_ms`) past the receipt tick, which no honest client sends, and one past 8 pending.
- **No declaration.** A connection sending assisted frames for
  `anticheat.assist_undeclared_grace_s` (default 2 s) with none in force is `ASSIST_UNDECLARED`
  (13), `Info`, once. Until it declares, its frames are recomputed at any tier the mode allows
  and either toggle, as ACHT-18 did, and counted in `AssistAuditStats::undeclared`.
- Settings `anticheat.assist_declare_interval_s` (0.25 to 10 s) and
  `anticheat.assist_undeclared_grace_s` (0.5 to 30 s) in `anti-cheat.settings.ron`, without
  `live: true`: no engine plugin registers the auditor yet; `AssistAuditConfig` and
  `AssistDeclarer::new` take the values.

**Tests** (`euc_anticheat` `tests/assist.rs` unless named):
- `a_client_hopping_tiers_between_frames_is_caught_once_declared`: a client at Low then High,
  and at Off then High, frame by frame under a High mode. Undeclared, every frame agrees, as
  ACHT-18 accepted it; declared High, every hopped frame with a baseline differs (49 of 100) and
  no High frame does, the Off frames as owed frames. With the declaration ignored it fails.
- `a_declared_tier_change_mid_life_is_counted`: an honest player switches Standard to High at
  tick 30; the declarer holds it to tick 61, the declaration arrives two ticks early, every
  frame agrees, `declarations` 2 and `tier_changes` 1. Applying a declaration on receipt instead
  of at its first tick fails it.
- `the_target_matches_by_net_id_when_the_lists_are_ordered_differently`: the held-target sweep
  with the server's list reversed; every frame agrees outright, none only by its target.
- `declarations_are_rate_limited`: the client's declarer, with the player flipping tiers each
  tick, sends at most one a second and changes the runner's tier only when it sends; on the
  server, a declaration every ten ticks, Low and High in turn, is in force at ticks 1, 61, 121
  and 181 only (3 changes), 11 deferred and 12 refused at the pending cap, each an `Info`.
- Added for the #1010 review, each feeding `RpcInbox` directly:
  - `back_dated_declarations_buy_no_rate` (R1): Low at tick 1, 20 s idle, then 12 declarations
    in consecutive ticks and one every 15 ticks, each naming the last one's first tick plus the
    interval, High and Low in turn, the runner following each on arrival. At most one change a
    second (5 in the 5 s), the frames the client hopped ahead differ (155), none before the
    burst.
  - `a_declaration_too_far_ahead_is_refused_and_moves_nothing` (R3): a first declaration at
    `2^53 - 1` refused, an honest one at tick 5 taken; later one a tick past the 18-tick lead
    refused and one inside it taken undeferred.
  - `a_declared_tier_above_the_modes_is_capped` (R2): the player's High under a Standard mode,
    honest declarer and runner: no `ASSIST_DIFFERS`, `undeclared` 0.
  - `a_declaration_seen_by_several_ticks_is_taken_once` (condition 3): two arrivals in an inbox
    no one drains over four ticks are taken once each, the second deferred, with no event.
    With the auditor's `through` check removed it fails (6 taken).
- `an_undeclared_client_is_reported_once`: one `ASSIST_UNDECLARED` at tick 121, and every frame
  still checked at any tier.
- `the_declaration_registers`.
- Changed: the honest tests (`an_honest_pad_clients_sampled_frames_agree`, the counting client's
  honest run and its draws, and the bench's honest case) now declare their tier as an honest
  client does, so they recompute at that tier only; the bench's worst case stays undeclared, the
  costlier path.
- `euc_input`: `the_aim_target_travels_as_a_net_id` (the encoding, its sizes and its malformed
  forms, a varint padded with an empty group among them: only a value's shortest form reads); `schema_hash_is_pinned` re-pinned for version 3, 0xc198_2d6b_8530_f85c to
  0xb94f_d140_3cfd_d009; `targets_switch_only_past_the_margin` reads net ids.
- `euc_netcode`: the duel capture's golden (`tests/golden/duel.mnetcap.txt`) re-pinned: only
  its header's input schema hash moved, 0xeceac69b1278bb1b to 0x75e08daa1929b558;
  `worst_case_message_fits_the_mtu_floor` sends the widest net id.

**Still open, filed as ACHT-22 (batch55-ruling).**
- A client plugin that runs `AssistDeclarer` before the runner and sends the RPC, and the
  auditor's registration (ACHT-18's Still open), with the two settings made live.
- A declaration that arrives after its first frame was checked (a reliable resend behind loss
  longer than the jitter buffer) leaves those frames checked at the old tier: `Info` only by
  default, and measured with ACHT-18's honest-agreement soak. A deferred declaration widens that
  window by its deferral.
- A connection that never declares keeps ACHT-18's any-tier check, with one `Info`. Before
  ACHT-21's gate (a competitive mode with assist at more than one tier), the wiring WP decides
  between refusing assist to an undeclared connection and checking it at the mode's `max_tier`
  after the grace.
- A frame marked `Mouse`, or `GYRO_LOOK` with gyro declared off, is not owed, so a client can
  mark a flick frame so to dodge the owed check; per-frame device-kind changes are not counted
  yet.
- The target match rests on a contract the wiring WP must keep: `AimTarget::net_id` is
  replication's `NetEntity` id, the same on both ends, and the game's `ServerAimTargets` lists
  only targets replicated to that connection, or an honest client is recomputed against one it
  could not see.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 15: MARK WITH FILING (ACHT-22, shared with ACHT-18); record `reviews/done-sweep/ACHT-21.md`; built in #1010 (3efb8c25); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`.

### ACHT-19 The flood cap against honest clients

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | ACHT-04 | done |

**Goal.** Opened by NETC-43's Scope ("If honest clients still hit it after this, anti-cheat's
review opens on it"; `reviews/done-sweep/batch46-ruling-b.md`, NETC-43 addendum). After NETC-43,
honest clients still had ticks synthesised by the flood cap (`MAX_MESSAGES_PER_TICK`, 4): 3 in the
G3 session's seed 2 (`ci-logs/sweep2/netc43-g3/udp-seed2-loss1.json`) and 13 in NETC-45's seed 2
(`ci-logs/netc45/fix-udp-seed2-loss1-ee87558d.json`), none beside an unheard shot. Decide with
data: whether the bunches are a client's sends or datagrams queued in the server's host during a
hitch (`io_events`, `after_poll_us`), and whether the cap should stay 4 a tick, count frames past
the newest, or allow a bounded catch-up.

**Done when.** A short analysis from those two runs' JSON, and a ruling. No engine change here: a
change the ruling asks for is its own WP, with a security review.

**Analysis.** From the JSON in the repository; the G3 run's file
(`ci-logs/sweep2/netc43-g3/udp-seed2-loss1.json`) was never checked in, so its 3 are taken from
the NETC-43 addendum and not re-read, and the newer NETC-55 runs stand in as the second data set.

| Run | Synthesised ticks: flood cap | Margin drift | Server late ticks | Host overshoot max |
|---|---|---|---|---|
| NETC-45 seed 1 loss 1 (`ee87558d`) | 0 | | 10 | 30 ms |
| NETC-45 seed 2 loss 1 (`ee87558d`) | 13 | 76 | 26 | 83 ms |
| NETC-45 seed 3 loss 1 (`ee87558d`) | 0 | | 6 | 63 ms |
| NETC-55 seeds 1, 2, 3 loss 1 (`57ffcb75`) | 0, 0, 0 | 0, 0, 0 | 1 (seed 2) | 9 ms (seed 2) |

- *Whose bunches.* NETC-45 seed 2's 13 are spread over 11 of the 16 clients, one or two each
  (clients 2 and 11 have two). One client's own burst of sends would show as several on that
  client; one a client is spread over most clients, which is what the server's host holding every
  connection's datagrams through one stall and handing them to the next tick looks like. The
  same run's margin-drift events, which do carry ticks in `io_events`, bunch the same way: the
  busiest 10-tick windows hold 10, 9 and 7 events over 3 to 6 clients each, with `after_poll_us`
  of 1 to 28 ms. The host probe's 83 ms maximum overshoot is the largest of the three seeds and
  that seed alone hit the cap.
- *What it cost.* 13 of 675 synthesised inputs in 36,005 server ticks across 16 clients; none
  within a tick of an unheard shot (`near_shots` and `far_shots` flood cap 0) and no
  `anticheat.input` case above `Info`. A flood-capped frame is dropped and the tick's input is
  synthesised, the same as a lost one, so an honest player sees one repeated input.
- *Now.* At `57ffcb75` all three seeds have flood cap 0 and margin drift 0, with the host's worst
  overshoot down to 9 ms and one late server tick: the bunches went away with the hitches, with
  the cap unchanged.
- *Limit.* The flood-capped ticks themselves are not in `io_events` (it lists margin drift,
  take-frame and client-late causes), so "the host's hitch queued them" is inferred from the
  spread over clients and the run that hit it, not read tick by tick.

**Recommendation (for a person's ruling).** Keep `MAX_MESSAGES_PER_TICK` at 4 a tick, counted as
now. Counting only frames past the newest, or a bounded catch-up after a stall, would let a client
that holds its sends and releases them together through the same door, which is what the cap is
there to shut; the honest cost seen was 13 repeated inputs in a hitching run and none since. If
the cap shows again, the follow-up is a measurement, not a change: list flood-capped ticks in
`io_events` with `after_poll_us` so the hitch link is read directly.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-19): `reviews/done-sweep/sweep9-ruling.md` row 11: built in #1094. Ruling recorded by this marking: `MAX_MESSAGES_PER_TICK` stays at 4 a tick, counted as now; no engine change. Base: main `40dede62e`'s full `xtask ci` (`ci-logs/dm/main-40dede62-full-ci.log`: all 71 steps at that commit and tree, resumed after container restarts and once after a full disk, on the 1.3.275 validation layer, 0 SIGSEGV, 0 VUID, Miri and cargo-deny run; one timing flake in `euc_verify` passed on the test step's rerun and is VER-69; `ci ok`, exit 0). Every dependency is `done`.

### ACHT-20 Projectiles launch from a validated origin

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PHYS-27 | done |

**Goal.** Filed by `reviews/p4-batch957-965-security.md` (F4.1, PHYS-27's anti-cheat ruling). Server hit validation for
projectiles depends on the sweep never passing a wall, which PHYS-27 now holds. But a thin trimesh
wall has no inside: a projectile whose spawn point (the muzzle) is already past the wall, with the
barrel clipped through it, is caught by no sweep. Check that the server launches projectiles from
a validated origin, the eye, with the eye-to-muzzle segment swept against statics, as melee swings
already sweep from the eye, and pin it with a test. If it does not, make it so.

**Tests.** A shooter whose muzzle is through a thin wall has its projectile stopped at the wall
on the server.

**Spec.** [anti-cheat.md](../../modules/networking/anti-cheat.md).

**Built.** Checked, and it holds: the server has no muzzle. A networked projectile weapon's
launch (`euc_gameplay_net` `launch_projectiles`) takes each pellet's line from
`pellet_line_in`, whose origin is `look_from_eye`, the pawn's eye from the server's own feet,
eye height and crouch; the over-the-shoulder aim only turns the direction toward what the
camera sees, never moves the origin. `projectile_shot` starts the projectile there, and its
first tick's sweep runs from the eye, so a barrel clipped through a wall gives the client no
spawn point past it, as melee swings already sweep from the eye. The offline path
(`spawn_projectile` from `fire_one`) launches from the same line. No code change was needed;
`projectile_shot`'s doc comment now says the line starts at the eye, not the muzzle. Test:
`euc_gameplay_net` `a_projectile_from_a_muzzle_through_a_thin_wall_is_stopped_at_the_wall`. A
zero-thickness trimesh wall, with no inside, stands 0.45 m ahead of the shooter's feet, outside the
capsule and short of a muzzle 0.9 m along the shot. The server-only wall is checked between
the eye and that muzzle. A 200 m/s slug (3.3 m a tick) fired into it has one impact on the
server, on the wall at its face, and no server projectile is ever past it. Mutation: launching
from 0.9 m along the line instead of the eye fails it ("a server projectile at x 2.68 is past
the wall at 0.45").

**Still open, filed as ACHT-23 (`reviews/p4m-pr1083-review.md`).** `projectile_shot` is `pub` and
starts a projectile at whatever origin it is given, and nothing checks that the eye it is given
lies inside the shooter's capsule.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 1: MARK; built in #1083 (`63c1d8e41`). Reviewed in `reviews/p4m-pr1083-review.md` (APPROVE WITH CONDITIONS): C1, the stamped restamp at `da7fd93f` with check-server, check-test-hooks, check-feature-tests and `euc_engine_mcp`; C2, ACHT-23 filed; C3, "zero-thickness" for "one-sided"; all met. `a_projectile_from_a_muzzle_through_a_thin_wall_is_stopped_at_the_wall` passes in main's ci, and launching from a 0.9 m muzzle fails it (`ci-logs/p4m/acht20/mutation-muzzle-0.9m.txt`). ACHT-23 now also carries the review's non-default eye settings, the crouched pawn under a thin ceiling and the Invariants line. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### ACHT-22 The aim-assist audit wired into the server and the client

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | ACHT-21 | todo |

**Goal.** Filed by `reviews/done-sweep/batch55-ruling.md` (ACHT-18 and ACHT-21), which mark the
auditor and the declaration done with their Still open pointing at "the wiring WP". Today no
engine plugin registers `AimAssistAuditor`, no client plugin runs `AssistDeclarer`, and the four
`anticheat.assist_*` settings are not live. Before any competitive mode ships with assist, wire
both ends and measure the honest bar the input spec sets.

**Scope.**
- Server: `AntiCheatServerPlugin` registers the auditor with the game's `ServerAimTargets` and a
  `SampleKey::random` per match; `assist_sample_n`, `assist_max_per_tick`,
  `assist_declare_interval_s` and `assist_undeclared_grace_s` read from resolved settings and
  made `live: true`.
- Client: a plugin that runs `AssistDeclarer` before the aim-assist runner and sends the
  declaration RPC; `assemble_frames` given the clock-dilated tick length, not the nominal one.
- The net-id contract (ACHT-21 Still open): `AimTarget::net_id` is replication's `NetEntity` id,
  and a game's `ServerAimTargets` lists only targets replicated to that connection; a test that
  breaks either fails.
- Per-frame device-kind changes (a `Mouse` or gyro-off mark on a flick frame) counted per
  connection.
- A soak of honest assisted clients against a real `ServerAimTargets` over rewound state, which
  measures the input spec's ≥ 99.9% agreement, sets the tolerance (one codec step today) and
  reports whether `differs_review` can be turned on.
- The undeclared-connection policy (refuse assist, or check at the mode's `max_tier` after the
  grace): propose one with the soak's numbers; a person decides.

**Tests.** A server built through the plugin audits a connection end to end (a mouse-frame
delta is `MOUSE_ASSIST`, a hopped tier differs once declared); the honest soak's agreement and
tolerance printed and asserted at the bar; the settings read live; the net-id contract test.

**Done when.** The tests above, `cargo test -p euc_anticheat -p euc_input`, and
`cargo run -p xtask -- ci`. Detection changes get a person's review (security).

**Spec.** [anti-cheat.md](../../modules/networking/anti-cheat.md); [input.md](../../modules/gameplay/input.md)
(aim assist); ACHT-18, ACHT-21.


### ACHT-23 Any projectile origin is swept from the eye, and the eye is checked inside the capsule

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ACHT-20 | todo |

**Goal.** Filed by the #1083 review (`reviews/p4m-pr1083-review.md`, condition 2). ACHT-20 found
that every engine caller launches a projectile from the eye, but `projectile_shot` is `pub` and
takes any origin, so a game's own launch code (a muzzle socket, a turret, a grenade from the
hand) could start one past a thin wall; and nothing checks that `eye_of` lies inside the pawn's
capsule, which the eye-origin argument rests on.

**Scope.** On the server, a projectile launched from an origin other than the shooter's eye has
the eye-to-origin segment swept against statics first, with the projectile's radius, as melee
sweeps from the eye; a hit there stops it at the wall, as a hit in flight would. A shooter with
no eye (no pawn) keeps today's behaviour. A debug check (and a test) that `eye_of` is inside the
pawn's capsule, standing and crouched, for the default `MovementParams` and `AimRig`, and a
settings validation or server debug assertion that holds it for whatever `PawnEye`,
`AimRig::crouch_drop` and `MovementParams` a game sets: they are three independent settings, and
`crouch_drop` 0.3 with the default crouch capsule puts the crouched eye 0.2 m above the capsule
(the review's (b)). The rule goes into the anti-cheat spec's Invariants: the server launches
every projectile and trace from its own eye, or sweeps from the eye to the origin it is given.

**Done when.** Tests: a projectile given a muzzle origin past a thin trimesh wall is stopped at
the wall on the server; one given a clear muzzle origin flies as before (its path unchanged);
the eye is inside the capsule standing and crouched; a crouched pawn under a thin ceiling whose
settings would put its eye above the capsule is refused or caught by the check. `cargo test -p
euc_gameplay_weapons -p euc_gameplay_net`; `cargo run -p xtask -- ci`.

**Review.** Security (anti-cheat, server hit validation).

**Spec.** [anti-cheat.md](../../modules/networking/anti-cheat.md).

### ACHT-24 A finding on forged tap counts, and the tap soak row

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NETC-33 | review |

**Scope.** Filed by the delegated review that marked NETC-33 (`reviews/done-sweep/sweep9-ruling.md`
row 3). The server clamps a frame's recovered taps to ⌈run/2⌉ of the ticks it synthesised and
counts the excess in `InputBufferStats::tap_overflow`, but raises no finding: a client that sends
counts no honest client can (more taps than the run's ticks allow, again and again) is not
reported. Add an anti-cheat finding on `tap_overflow` with a threshold no honest client reaches
under the bot soak's loss profiles, and a soak row: the `good_wifi` and bursty-loss bot soaks
with a tap-heavy input pattern report zero lost taps and zero findings.

**Done when.** A forged-counts test raises the finding and an honest bursty 1% loss run of 40,000
ticks raises none; the soak row is logged; `cargo run -p xtask -- ci` passes.

**Spec.** [anti-cheat.md](../../modules/networking/anti-cheat.md);
[prediction-lag-compensation.md](../../modules/networking/prediction-lag-compensation.md)
(tap counts).

**Built (review).** `InputValidator` reads the growth of netcode's `tap_overflow` each tick. A tick
with any growth is one strike, however many presses it claims, and an `Info` event with the new code
`TAP_OVERFLOW` (15; 10 to 14 are the aim-assist audit's). `anticheat.tap_strikes` strikes (new:
default 3, 1 to 60, live) inside `anticheat.strike_window_s` go to `Review`; it never restricts. One
strike can be honest: a client hitch puts its presses in one frame, and that frame's own tick can be
the one that ran synthesised.

The soak row is the simulated input-path soak in `euc_anticheat/tests/soak.rs`, not VER-05's net
soak, whose schema marks no taps: netcode's real history, sender, clock controller and server buffer
with the real `AntiCheatServer`, 40,000 ticks a run (`ci-logs/acht24/soak.log`).

| Player | `good_wifi` shape (1 seed) | 1% loss in bursts (4 seeds) |
|---|---|---|
| 5.5 and 10 taps a second | 0 lost, 0 findings | 0 lost, 0 findings |
| 15 taps a second | 0 lost, 0 findings | 1 of 9,820 lost on one seed, 0 findings |
| three two-press hitches a second | not run | 0 to 2 `Info`, 0 `Review` |

The one lost press fell in a run of 19 synthesised ticks: netcode drops recovered presses that still
wait after 16 ticks as stale, by NETC-33's design. The test allows one lost press at 15 a second
when a run passes 16 ticks, and none otherwise. A client that forges its counts goes to `Review`
within a second (`forged_tap_counts_go_to_review`).

**Ruling.** `reviews/p4-followups-ruling.md`, point 3 (Decision Maker, 2026-12-21): the severity, the default, the setting, the
soak and the 15-a-second bound accepted.

**Tests.** `tests/validators.rs`: `repeated_tap_overflow_goes_to_review`; `tests/soak.rs`: three;
`tests/server_loop.rs`: the setting is live.

## Module rules for implementers

1. The server validates; the client is never trusted.
2. Bots are held to the same checks as players.
3. Detection and enforcement changes get a person's review.

Still open:
- Person check: INPUT-17: INPUT-05: the tier strengths (Off 0, Low 0.5, Standard 1, High 1.25) are fairness defaults for a person to review.
- INPUT-17 N1 (batch36-ruling-b): the recompute takes a tick's look as INPUT-17's runner does (the frame's view less the previous frame's). State in the input spec whether a frame's view includes earlier applied assist; if a game folds the delta into the latched view, assist feeds its own `moving`.

