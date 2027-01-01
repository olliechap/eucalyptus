# Gameplay framework build spec (`euc_gameplay`)

| | |
|---|---|
| Module spec | [gameplay/gameplay-framework.md](../../modules/gameplay/gameplay-framework.md) |
| Crates | `euc_gameplay` (L4), `euc_gameplay_grid` (L4), `euc_gameplay_weapons` (L4, GAME-07), `euc_gameplay_camera` (L4, GAME-12); `euc_gameplay_abilities` and `euc_gameplay_save` are specified, not built (abilities and saves are modules of `euc_gameplay` until a split: GAME-18, GAME-16 rulings) |
| Level now | v1 (P2): controllers, pawns, feel-spec movement, cameras, checkpoints, saves, grid movement |
| Next level | grid split, tags and attributes (M1), weapons, damage and missions for the 3D slice (P3a), prediction keys (P3b), vehicles and races (P4), v2 (P5 to P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 6,548 lines, 57 tests: `PlayerController` (`ControllerKind::{LocalHuman, RemoteHuman, Bot, NpcBrain}`),
  pawns and possession, `GameMode`, `MoveIntent`, `CharacterMovement` (walk to ladder),
  riding moving bodies, `MovementParams` from RON, root motion and animation parameters, third- and
  first-person cameras, checkpoints, respawn, versioned `SaveGame`, the scripted-input harness.
- `euc_gameplay_grid` (GAME-01, done) holds top-down tile movement for 2D games (`GridMover`,
  `Wander`), moved out of `euc_gameplay` so the core framework has no genre code (RFC-002).
- GAME-02 (review): `src/tags.rs` (`TagRegistry`, `TagSet`) and `src/attributes.rs`
  (`AttributeSet`, `aggregate`).
- GAME-12 (review): `src/aim.rs` (`AimRig`, `AimStance`, `solve_aim`, `look_angles_to`), the converging
  over-the-shoulder aim weapons and bots use, and the rigs in `euc_gameplay_camera`.
- GAME-24 (review): `src/present.rs` (`present_cameras`, `CameraPresentation`), per-frame camera
  presentation.
- GAME-26 (review): `PawnEye` and `eye_of` in `src/aim.rs`, the one eye the camera, weapons and bots'
  aim read.
- GAME-11 (done): missions in the game live in `euc_narrative::mission` (narrative depends on
  gameplay): `MissionMode`, fail rules on `Killed`, and retry from the checkpoint save.
- **Missing:** predicted abilities (GAME-65), attribute replication, damage and hit zones, weapons, interaction
  and inventory, prediction keys, anti-cheat data,
  vehicle seats, the session-world agent commands. Settings: 7 keys, 2 live (the others are for
  systems not built yet, or session scope).
- BEH-04 (review): `src/bots.rs`, the bot controller that drives pawns from behaviour's brain actions.
- GAME-03 (done): `src/scenario.rs` (`.scenario.ron`, `run_scenario`, `validate_gameplay_assets`);
  engine-mcp's `gameplay_validate_assets` and `gameplay_run_scenario`.

## Work packages

### GAME-01 Move grid movement into its own crate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** `grid.rs` moves to `euc_gameplay_grid` (L4), following the module's sub-crate pattern, so the
core framework has no genre code (RFC-002 "when touched" item).

**Change.** Move the code and tests; add the new crate to the workspace,
`LAYERS` and the module spec's crate list.

**Tests.** Moved tests pass.

**Done when.** `cargo test -p euc_gameplay -p euc_gameplay_grid`;
`cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** No behaviour change.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-a.md` A1, with the architect sign-off (delegated) for `engine/xtask/src/layers.rs`, whose row now lives in `engine/layers.ron`; record `reviews/done-sweep/GAME-01.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### GAME-02 Tags and attributes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | REFL-02 | done |

**Goal.** Hierarchical gameplay tags and attributes (base, modifiers, current) with aggregation, the
base for damage, effects and abilities.

**Read first.** Module spec tags and attributes section.

**Tests.** The aggregation property test (any modifier order gives the same value); tag hierarchy
queries.

**Done when.** `cargo test -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** Deterministic aggregation order.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-a.md` A7; record `reviews/done-sweep/GAME-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### GAME-03 Settings and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** `gameplay.*` tools: `gameplay.run_scenario` (scripted input harness headless) and
`gameplay.validate_assets` (movement params and modes), plus the keys the code honours made live.

**Tests.** Contract tests.

**Done when.** `cargo test -p euc_gameplay -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Scenarios run on the fixed tick, deterministic.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-c.md` C7 (sample, passed), with the `gameplay_run_scenario` description corrected to "on this machine" and GAME-48 filed (C10); record `reviews/done-sweep/GAME-03.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### GAME-04 AI controller path

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | done |

**Goal.** `ControllerKind::NpcBrain` and `Bot` controllers take actions (fire, reload, use) as well as
`MoveIntent` through one `ControllerInput`, so behaviour drives pawns exactly as players do.

**Tests.** `bot_controller_fires_through_same_path` (the weapon sees the same request a human sends).

**Done when.** `cargo test -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** No bot-only shortcut in weapons or movement.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-b.md` B9; record `reviews/done-sweep/GAME-04.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### GAME-05 Effects

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | GAME-02 | done |

**Goal.** Instant, duration and periodic effects that apply attribute modifiers and tags, stack by
rule, and expire on the tick.

**Tests.** Unit and determinism tests; stacking rules.

**Done when.** `cargo test -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** Effects are data.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-b.md` B7 (sample, passed); record `reviews/done-sweep/GAME-05.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### GAME-06 Damage pipeline and hit zones

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | GAME-05 | done |

**Goal.** Damage requests flow through modifiers (armour, hit zone multipliers, resistances) to
health, with death, downed and kill events, hit zones mapped from physics colliders on bones.

**Tests.** Golden damage scenarios; `headshot_multiplier_applies`; events in order.

**Done when.** `cargo test -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** One pipeline for players, bots and environment damage.

Still open:
- Optional: rename `tests/damage.rs`:281 `effects_and_damage_share_the_tick`, which pushes
  hand-built `DamageSource::Effect` requests (for example to
  `effect_source_requests_take_resistance`). Its comment was corrected by the done sweep's fix PR
  (#529). Effects through the pipeline are GAME-46.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-b.md` B3 (sample, failed on the module spec's claims), with the module spec corrected in this change, GAME-46 filed for effects through the pipeline, and the test name and comment at `tests/damage.rs`:281 left to a comment-only fix; record `reviews/done-sweep/GAME-06.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### GAME-07 Hitscan weapons

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | GAME-06, PHYS-03 | done |

**Goal.** `euc_gameplay_weapons` with a weapon data asset, fire modes, hitscan traces through the
query snapshot, ammo and reload, and fire events for VFX and audio.

**Tests.** `fire_rate_matches_asset`, `hitscan_hits_target`, reload state machine.

**Done when.** `cargo test -p euc_gameplay_weapons`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Weapons for the slice are game data; the engine ships a neutral example.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-b.md` B5 (doubled sample, read in full), with the architect's `layers.ron` sign-off (delegated); record `reviews/done-sweep/GAME-07.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### GAME-08 Recoil and spread

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | GAME-07 | done |

**Goal.** Deterministic recoil patterns and spread (seeded per shot), so the client and server agree.

**Tests.** Spray goldens; `spread_seeded_same_on_both_sides`.

**Done when.** `cargo test -p euc_gameplay_weapons`; `cargo run -p xtask -- ci`.

**Review.** No unseeded randomness.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-b.md` B8 (read in full); record `reviews/done-sweep/GAME-08.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### GAME-09 Projectiles, ballistics and melee

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | GAME-07 | done |

**Goal.** Projectile weapons with gravity and drag on batched sweeps, and melee swings as shaped
sweeps on animation notifies (the slice's melee weapon).

**Tests.** Ballistic arc test; melee hit window from notifies; the hit-registration test offline.

**Done when.** `cargo test -p euc_gameplay_weapons -p euc_animation`; `cargo run -p xtask -- ci`.

**Review.** Same sweep code on client and server.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-b.md` B9 to B14; record `reviews/done-sweep/GAME-09.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### GAME-10 Interaction and pickups

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | GAME-02 | done |

**Goal.** Interactables (doors, switches, pickups) with focus, prompts and use requests, enough for
the slice's ammo and health pickups.

**Tests.** `use_request_reaches_interactable`, `pickup_conserves_items` (property test).

**Done when.** `cargo test -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** Inventory proper is GAME-17.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-a.md` A8; record `reviews/done-sweep/GAME-10.md`, on `main` 022822a3 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### GAME-11 Missions: objectives, fail and retry

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | NARR-02 | done |

**Goal.** A game mode hook that runs narrative's missions, fails on rules (player dead, objective
lost), and retries from the last checkpoint with a clean state.

**Tests.** `fail_then_retry_restores_checkpoint`; the harness plays a sample mission to the end.

**Done when.** `cargo test -p euc_gameplay -p euc_narrative`; `cargo run -p xtask -- ci`.

**Review.** Mission content is game data.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-b.md` B2 (sample, passed), with GAME-49 filed; record `reviews/done-sweep/GAME-11.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### GAME-12 Camera crate and aiming camera

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** Cameras move into `euc_gameplay_camera`, with an over-the-shoulder aiming rig (zoom, shoulder
swap, collision) for the slice.

**Tests.** Moved tests pass; camera goldens per mode.

**Done when.** `cargo test -p euc_gameplay -p euc_gameplay_camera`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Existing games keep their camera behaviour.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-b.md` B6, with the architect's sign-off (delegated) for the `layers.ron` row and edge; record `reviews/done-sweep/GAME-12.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### GAME-22 Deprecate the root camera re-exports

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | GAME-12 | done |

**Goal.** Before the first public release, the root re-exports of the camera types in
`euc_gameplay` are deprecated, so `euc_gameplay_camera` (or `euc_gameplay::camera` as a module) is
the one path to them.

**Done when.** `cargo test -p euc_gameplay -p euc_gameplay_camera`; `cargo run -p xtask -- ci`.

**Review.** No game breaks without a deprecation warning first.

**Built.** `#[deprecated]` has no effect on a `pub use`, so the six root paths in `euc_gameplay`
(`AimParams`, `CameraMode`, `CameraParams`, `CameraPose`, `CameraRig`, `CameraView`) are now
deprecated type aliases of `camera::*`: old code still builds struct literals, enum variants and
patterns through them and gets a warning naming the new path. `euc_gameplay` itself, and its tests,
use `camera::*`. `tests/camera_paths.rs` builds through the old paths; a `compile_fail` doctest on
`CameraRig` checks that the old path warns. The reflected names (`euc_gameplay::CameraRig`,
`euc_gameplay::CameraView`) stay as they are, so saved scenes still load. No crate in the engine or
the studio used the root paths. Stable Rust cannot deprecate every use of an alias, so three
patterns that built before now fail without a warning, and the fix for each is to import from
`euc_gameplay::camera` instead: a `use` through the alias into the enum
(`use euc_gameplay::CameraMode::ThirdPerson`, E0432), and a glob of `euc_gameplay::*` together with a
glob of `euc_gameplay::camera::*` or `euc_gameplay_camera::*` (E0659, the name is ambiguous).
Provisional on: GAME-12 (review).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-b.md` B5; record `reviews/done-sweep/GAME-22.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### GAME-23 Active view arbiter and blending

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | GAME-12 | done |

**Goal.** One active view in `euc_gameplay_camera`, chosen and blended between gameplay rigs,
narrative's `CinematicCamera`, photo, spectator and replay cameras. A narrative → camera edge needs
its own `layers.ron` review when it is proposed.

**Done when.** `cargo test -p euc_gameplay_camera`; `cargo run -p xtask -- ci`.

**Review.** Blends are data; no game names in the engine.

**Built.** `euc_gameplay_camera/src/view.rs`, with three one-line hooks in `euc_gameplay`
(`gameplay.view` after `gameplay.camera`, `resolve_views` at the end of `present_rigs`,
`note_followed` in `frame_rig`) and `ViewCandidate` registered as `euc_gameplay::ViewCandidate`.
Types: `ViewKind`, `ViewCandidate`, `ViewBlend`, `BlendCurve`, `BlendRule`, `ViewBlends`,
`ViewArbiter` (a resource), `ViewArbitration`, `ActiveView` (a resource), `mix`, `source_view`,
`resolve_views`, `note_followed`, `CameraView::looking_at`; `CameraRig` gains `cuts` (serde
default 0) and `cut()`. No settings, no new crate edges, no new dependencies.

Provisional on: REND-28 (review) for `drawn_snaps`, which the rig's cut count reads.

Choices:
- **Candidates are entities.** Every camera that may be the view is an entity with a
  `CameraView` and a `ViewCandidate`; a rig writes its own view, anything else has its owner
  write it. One uniform input, and gameplay needs no knowledge of cinematics, photo or replay.
- **The choice is simulation, the mix is presentation.** `choose` (on the tick, from candidates
  and `dt` only, ties by entity id) decides which camera and when each blend starts, on the
  arbiter's own clock; `resolve` evaluates the weight at the drawn time, so a blend moves every
  frame and at alpha 1 is the tick's view. Blends therefore pause with the world, which is why
  the default table cuts into and out of photo mode.
- **Live blends.** The outgoing camera keeps moving while it blends out (a rig following a
  running pawn); an interrupted blend starts from the mix it reached; an outgoing camera that
  cuts or goes is held at its last view.
- **Cuts are a count, as in REND-28.** `ActiveView::cuts` grows on a cut switch, a rig's new or
  snapped target (`note_followed` compares `drawn_snaps`, so the cut is seen on the first frame
  that draws it, however many ticks that frame ran), `CameraRig::cut` and `ViewCandidate::cut`. A
  blend is never a cut. A cut of the camera being blended into drops the blend rather than
  mixing towards a jump. The drawer turns a changed count into `renderer.reset_history()` and
  post's `reset_history()`; `euc_client` already exposes both, so it is not changed.
- **No transcendental in the mix.** Rotations use a normalised lerp the short way, so the view is
  the same on every machine; with the eased curves the speed difference from a slerp is not
  visible.
- **No narrative edge.** `CameraView::looking_at` turns a `CinematicCamera` into a view in game
  code, and a sequence's `cut` becomes `ViewCandidate::cut`, so `layers.ron` is unchanged.
- **A rig's cut count does not change its lag.** `note_followed` only counts; whether the lag
  resets stays GAME-28's rule (`started`), so the tick path's views are unchanged.

Tests: `euc_gameplay_camera/tests/view.rs` (11) and `euc_gameplay/tests/view.rs` (3); see the
spec's Implementation status.

Still open:
- The spectator and replay cameras themselves (photo mode is built in GAME-75, the race
  replay viewer GAME-77's; spectating a race is GAME-20's). Spectating and kill-cams need a networked view:
  a P4m follow-up, not built here.
- One arbiter per world. Split-screen needs one per local viewer (a component on the
  controller rather than a resource).
- Reduced motion does not yet turn blends into cuts; a game can set a cut table.
- `euc_client` could take the `ActiveView` and do the history reset itself once the client
  runs the kernel's frame loop with the gameplay world (GAME-29's note).

Person check:
- (Delegated, Decision Maker, 2026-12-08: decided, reviews/done-sweep/batch37-ruling.md P7.) Default priorities (gameplay 0, spectator 100, replay 200, cinematic 300, photo 400) and the
  default table (0.5 s smooth step; photo cuts both ways).
- (Delegated, Decision Maker, 2026-12-08: decided, reviews/done-sweep/batch37-ruling.md P7.) That the first view a world draws counts as a cut (the drawer has no history then anyway).
- (Delegated, Decision Maker, 2026-12-08: decided, reviews/done-sweep/batch37-ruling.md P7.) `CameraRig::cuts` is serialized (serde default 0), so it is in `snapshot_ron` with the rest of
  the rig's cosmetic state; ECS-24 would leave it out of a state hash with the rig.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 10; record `reviews/done-sweep/GAME-23.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`.

### GAME-24 Per-frame camera presentation with late latch

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | GAME-12, INPUT-02 | done |

**Goal.** Camera presentation (lag, shake, collision pull-in) runs each frame with input's late
latch (input spec item 11) instead of on the fixed tick.

**Done when.** `cargo test -p euc_gameplay_camera -p euc_input`; `cargo run -p xtask -- ci`.

**Review.** Presentation never feeds back into simulation.

**Built.** `euc_gameplay::present_cameras(world, frame_dt, latched)` moves every `CameraRig` by one
rendered frame and writes its `CameraView`, in entity order; the rig `latched` names looks along the
view input latched this frame, and every other rig along its pawn's tick view. The shoulder point is
recomputed with the latched yaw, so a third-person camera turns about the right shoulder within the
frame. Rotation lag and the collision sweep run at the frame's `dt` (lag is exponential, so four
1/240 s frames land where one 1/60 s frame does). A game opts in by putting the resource
`CameraPresentation::Frame` in the world; `gameplay.camera` then does nothing, `present_cameras` does
nothing without it, and the default `CameraPresentation::Tick` runs the rigs on the tick as before.
Both paths share one function (`frame_rig`), which reads the pawn, its aim rig and the physics query
snapshot and writes only `CameraRig` and `CameraView`, neither of which any simulation system reads.
To call it, a game registers a `FramePhase::LateLatch` callback with an order above 0 (after
`input.late_latch`, before `Extract`), reads the view with `runtime.look.as_ref().map(LookLatch::latched)`,
names the rig of the controller `LookLatch::player` drives, and passes the unscaled `ctx.frame.dt as f32` (it is an `f64`).
One GAME-12 rule changed: `CameraRig::update` with a `dt` of 0 (or NaN, or negative) now holds the
rotation lag instead of snapping it, so a paused or repeated frame does not pop; `started = false`
stays the explicit cut, and the tick path, whose `dt` is always positive, is unchanged. Tests
(`tests/present.rs`, `euc_gameplay_camera/tests/rig.rs`): 120 ticks with four latched presents a tick
give bit-identical movement traces and `PawnInput` to the tick-presented run; the latched yaw reaches
the view and the shoulder but not `PawnInput`; a second rig on the same pawn keeps the tick's view;
lag at 60 and 240 frames a second agrees to 1e-5; `present_cameras` does nothing in `Tick` mode; a
frame time of 0, NaN, infinity or -1 holds the lag; a cut still snaps. Not built: camera shake
(GAME-30), and interpolating the pawn between ticks (GAME-28, on REND-17), so between ticks the camera
turns at the frame rate but follows the pawn at the tick rate; the engine calling `present_cameras`
for windowed clients is GAME-29.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-b.md` B8 and B12 (full read), its named test succeeded by `zero_frame_time_holds_the_lag` (`tests/present.rs`:194); record `reviews/done-sweep/GAME-24.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### GAME-13 Networked pawn: `euc_gameplay_net`, wire mirrors and predicted movement

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | NETC-03, NETC-12, NETC-13, NETC-15, REPL-24 | done |

> **Resolution (delegated review, 2026-11-07).** Split from the L GAME-13 into GAME-13 (pawn),
> GAME-38 (fire) and GAME-39 (projectiles). The networked declarations live in a new L4 crate,
> `euc_gameplay_net`, not behind a feature: `euc_gameplay` and `euc_gameplay_weapons` stay net-free.
> Ruling: `/mnt/project-files/reviews/game13-expansion-review.md`.

**Goal.** The pawn is predicted for its owner and replicated to everyone else. `PawnEye`, `AimRig` and
`AimStance` are replicated with the pawn, so the server's eye and aim match the client's.

**Steps.**
- New crate `euc_gameplay_net` (L4).
  - Add it to `layers.ron`, with the peer `("euc_gameplay_net", "euc_gameplay")`.
  - Its edges go down to `euc_netcode`, `euc_replication`, `euc_transport`, `euc_physics`, `euc_input`
    and L0.
  - It never depends on `euc_gameplay_camera`.
- `euc_gameplay` exposes its movement and aim-stance steps as `pub` pure functions over
  `CharacterMovement`, `AimStance`, the `InputFrame` and the physics world. Its own systems wrap these
  functions, and offline behaviour does not change.
- Wire mirrors: `NetPawn` and `NetPawnMotion`.
  - `NetPawn` is the `#[predicted(pose)]` carrier, condition All: position ±1024 m at 21 bits
    (tolerance 0.002), yaw 0..2π at 16 bits (tolerance 0.001), velocity ±64 m/s at 16 bits
    (tolerance 0.01), and mode, grounded, crouched and hanging exact.
  - `NetPawnMotion` is OwnerOnly: stamina, the three timers, ground_normal, prev_jump, prev_crouch, and
    the wall, ladder and mantle grips, all lossless and compared exactly.
- Wire mirrors: `NetAimStance` and `NetPawnRig`.
  - `NetAimStance` is condition All: shoulder and started exact, side −1..1 and aim_blend 0..1 at
    10 bits (tolerance 0.005).
  - `NetPawnRig` is condition All, replicated but not predicted: `PawnEye` and `AimRig`, lossless.
- `ground_body` is never sent. It is re-derived by the ground probe each time the mirror loads.
- `GameplayNetPlugin::register(side)`.
  - It registers the components with replication on both sides.
  - It adds the movement and aim systems to the server's `GameplaySet::Movement`, and adds the same
    functions, in the same order, to the client's `Prediction`.
  - Each system loads the mirror, calls the step and stores the result.
- `eye_of` and `aim_of` read only `NetPawn`, `NetAimStance` and `NetPawnRig` state, which is what
  NETC-06 rewinds.

**Tests.**
- `pawn_prediction_is_consistent`, the prediction-consistency test.
  - Setup: a client and a server, with a scripted run, jump, crouch, ladder and mantle course of 600
    ticks.
  - On a clean link: no mispredictions, and the client's `NetPawn` and `NetPawnMotion` match the
    server's at every acked tick.
  - At 100 ms RTT with 5% loss: the two converge within the tolerances once the inputs stop.
- `a_server_push_corrects_the_pawn`: a server-side impulse mispredicts once, and the client resimulates
  and matches.
- `shake_never_reaches_predicted_state`: the consistency run, repeated with camera shake on, gives
  identical `NetPawn` and `NetAimStance` bytes.
- `remote_pawn_sees_no_owner_only_state`: a second client receives `NetPawn`, `NetAimStance` and
  `NetPawnRig`, but no `NetPawnMotion`.
- `cargo tree -p euc_gameplay` shows no `euc_netcode`, `euc_replication` or `euc_transport`.

**Done when.** `cargo test -p euc_gameplay -p euc_gameplay_net -p euc_netcode`;
`cargo run -p xtask -- ci`.

**Review.**
- The server stays authoritative for every outcome.
- One registration function serves both sides.
- No world-local handle or `Entity` goes on the wire.
- The gameplay crates gain no networking edge.

**Built.** New crate `euc_gameplay_net` (L4; `layers.ron` gains it and the peer
`("euc_gameplay_net", "euc_gameplay")`), depending down on `euc_netcode`, `euc_replication`,
`euc_transport`, `euc_physics`, `euc_input`, `euc_ecs`, `euc_reflect` and `euc_math`; never on the
camera crate.
- Mirrors (`mirror.rs`): `NetPawn` (`#[predicted(pose)]`, All: position at 21 bits over
  `-1024..=1024 - 2^-10` m, tolerance 0.002; yaw at 16 bits over `-4..=4 - 2^-13`, which holds
  the `-π..=π` movement keeps `facing_yaw` in, tolerance 0.001; velocity at 16 bits over
  `-64..=64 - 2^-9` m/s, tolerance 0.01; mode, grounded, crouched, hanging exact; each range a
  power-of-two grid with zero on it, so a pawn at rest or facing yaw 0 stays exactly so, against
  the ruling's ±1024, ±π and ±64, which put zero between grid points), `NetPawnMotion` (OwnerOnly, every field lossless and
  compared exactly; each grip and the mantle is a `has_` flag and its fields, and `f64` values
  travel as their bits in an `i64`, since `Reflect` has no `u64`), `NetAimStance` (All; side and
  aim blend at 10 bits, tolerance 0.005) and `NetPawnRig` (All, replicated, not predicted;
  `PawnEye` and every `AimRig` field). `load_movement` builds `CharacterMovement` from them.
- **Interim: the quantised mirrors are stored on their codec grid** (`on_grid`, a codec round
  trip), on the server and in prediction alike, so every step ends on the grid. Without it a
  client carries a step of quantisation after each correction and the exact fields that depend on
  the pose (the ground normal, a mantle path) mispredicted every tick (237 rollbacks over the
  clean run); with it the clean run has none. Accepted for now by the review of #364, and wrong
  long term because it ties gameplay to the wire format: a coarser replication profile changes
  how a networked pawn moves, speeds below half a velocity step (about 1 mm/s) are lost, and
  movement differs from an offline pawn's by up to half a step per field each tick. A field
  outside its codec range keeps its exact value (the codec clamps it on the wire), so the range
  is not a wall in the world, but such a pawn mispredicts while it is out there. REPL-25 removes
  the grid: once the owner receives exact values the mirrors store them unrounded. *(REPL-25,
  review: removed; the mirrors are `owner_exact` and store exact values.)*
- `GameplayNetPlugin { side, intent, params }`: `register_replication` registers the four mirrors;
  `register(&mut Prediction)` registers the three predicted ones and the `gameplay_net.pawn`
  system, the same on both sides (the server's `NetcodeServerPlugin` and each client's
  `NetcodeClientPlugin` take that `Prediction`); `install(&mut World)` adds the side's world
  systems: on the server `gameplay_net.hand_over` before `gameplay.movement` (a pawn carries
  `ExternalStep` only while it has an `Owner` or `HostOwned`, so the server's prediction steps it;
  a pawn with no owner, a bot or a player who left, is stepped by `gameplay.movement` like an
  offline pawn) and `gameplay_net.publish_rigs` between `gameplay.movement` and
  `physics.sync_in` (a pawn's `NetPawnRig` follows its `PawnEye` and `AimRig`, and an unowned
  pawn's `NetPawn`, `NetPawnMotion` and `NetAimStance` follow its gameplay state, each written
  only on change); on a client, before `physics.sync_in`,
  `gameplay_net.follow_pawns` (a replicated pawn gets a kinematic body, capsule, movement state
  and `ExternalStep` the first time, its eye and rig follow `NetPawnRig`, and a pawn it does not
  predict follows its newest `NetPawn` and `NetAimStance`). `NetIntent` is the game's frame layout
  and `IntentBindings`; `NetPawnParams` the movement params a client gives replicated pawns.
- `gameplay_net.pawn`: per predicted pawn, the owner's `InputFrame` through `intent_from_frame`,
  `AimStance::advance` (before movement, as `gameplay.controllers` does), the ground body probed
  straight down (world-local, never sent), `step_movement`, then the mirrors stored and the
  caches written (`WorldTransform`, `CharacterMovement`, the capsule on a crouch change,
  `PawnInput`). So `eye_of` and `aim_of` read, through those caches, only mirror state.
- `make_networked(world, pawn, class)` turns a `spawn_player` pawn into a networked one on the
  server (with `ExternalStep` only when it already has an owner).
- `NetPawn::pose_error` wraps the yaw difference into `-π..=π`, so a correction across ±π is
  smoothed the short way rather than as a spin.
- `euc_gameplay`: `ExternalStep`, a marker `gameplay.movement` skips and whose `PawnInput` and
  `AimStance` `gameplay.controllers` leaves alone. It is not registered for snapshots, so a
  networked world saved and loaded offline does not leave its pawns unstepped (gameplay saves
  never held it). A climber may stop up to 2 mm below a ladder's
  exit height and still step off (`LADDER_EXIT_SLACK`, was 0.1 mm), since a position on the
  millimetre grid could not reach 0.1 mm of it and hung at the top.
- Tests in `euc_gameplay_net/tests/pawn.rs`, each a server and one or two clients on the kernel
  plugins over the loopback link, with gameplay and the standard course in every world:
  `pawn_prediction_is_consistent` (600 scripted ticks through sprint, jump, crouch, ladder and
  mantle onto the platform; no rollbacks on a clean link; `NetPawn` and `NetAimStance` match and
  `NetPawnMotion` is equal at every tick both sides simulated),
  `a_lossy_link_converges_once_input_stops` (50 ms each way, 5% loss),
  `a_server_push_corrects_the_pawn`, `shake_never_reaches_predicted_state` (bit-identical
  records with a shaking camera on the pawn), `remote_pawn_sees_no_owner_only_state`,
  `a_pawn_with_no_owner_is_stepped_by_gameplay` (an unowned pawn falls, an owned one is
  predicted, and one whose owner left falls again and its client follows it) and
  `the_gameplay_crates_stay_net_free`; unit tests of the mirrors' round trips, zero staying
  exactly zero, the range constants matching the codec, out-of-range values kept exact, and the
  yaw wrap.

Still open:
- Movement params are fixed for a match: they are data, not replicated, and a client gives
  every replicated pawn `NetPawnParams` (or the pawn's own `MovementParams`). A change on the
  server mid-match (a buff, a different class) mispredicts until GAME-40 replicates them.
- Gameplay that moves a pawn by writing its gameplay components (respawn, teleports, root
  motion, a shoulder swap) is overwritten by the mirrors on a networked pawn; it must write the
  mirrors on the server. Root motion is not applied under prediction.
- The ground body is probed with a short ray down from the feet rather than taken from the move's
  contact, so a pawn standing on a moving body's edge may not ride it.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 6, with the architect's `engine/layers.ron` sign-off for `"euc_gameplay_net": 4` and its peer edge cited from `reviews/game13-pr364-review.md`:13 and :174; record `reviews/done-sweep/GAME-13.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### GAME-38 Predicted fire, prediction keys and rejected fire

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | GAME-13, GAME-07, GAME-08, NETC-14 | done |

**Goal.** A client's fire, ammo, reload and recoil are predicted. Prediction keys tie its cosmetic
effects to the server's confirmation or rejection, and a rejected shot rolls back ammo and effects.

**Steps.**
- Add the peer `("euc_gameplay_net", "euc_gameplay_weapons")` to `layers.ron`.
- Add `SpawnKey::pack(tick, slot)` and `SpawnKey::unpack` to `euc_netcode`.
  - `pack` places the tick's low 24 bits above an 8-bit slot, with a unit test of the round trip and the
    wrap.
  - Update the netcode module spec's Implementation status.
- `PredictionKey(pub u32)` in `euc_gameplay_net`.
  - A shot's key is `SpawnKey::pack(input_tick, weapon_slot << 5)`.
  - `weapon_slot` runs 0..=6; 7 is reserved for abilities and non-weapon effects. `pellet` runs 0..=31.
  - Debug assertions check both bounds.
- `euc_gameplay_weapons` exposes its fire, reload and recoil step as a `pub` pure function of the weapon
  state, the owner's `InputFrame` and `shot_rng(seed, shot_seq)`.
- Wire mirrors on the weapon entity, whose `Owner` is the controller:
  - `NetWeaponBinding` (All, set at spawn): the pawn as a `NetEntity`, the slot and the def.
  - `NetWeaponSeed` (OwnerOnly, set by the server at spawn).
  - `NetWeapon` (OwnerOnly, predicted):
    - exact: state, ammo_in_mag, shot_seq, burst_left, last, swing and spray_index;
    - lossless: cooldown;
    - recoil pitch and yaw: ±45° at 14 bits;
    - bloom: 0..15° at 12 bits;
    - recoil tolerance: 0.01°.
  - `Weapon.owner` is derived from the binding.
- Fire for an owned weapon runs in `Prediction` after `gameplay_net.pawn` on both sides (amended from
  the review of PR #365: the server's prediction step is where it has the owner's input for the tick).
  An unowned weapon stays in `GameplaySet::Weapons`.
  - Cosmetic effects play only when `first_time_predicted` is true, and are recorded in a
    `PredictedEffects` ledger by key.
  - A key is decided by the server's state for the weapon at or after its tick: confirmed when that
    state matched the prediction, and otherwise by the state's fired bit for the key's tick (or its
    shot_seq past the bits). A resimulation firing it again does not confirm it.
  - A rejected key's effects are cancelled. A key whose weapon is gone, or that no state decides
    within the ledger's window, is rejected.
- Client fire sends a `HitClaim` that carries the key and shot_seq. Damage stays on the server.

**Tests.**
- `predicted_fire_matches_the_server`: a 3-weapon loadout fires, reloads and swaps over 600 ticks. There
  are no mispredictions on a clean link, and ammo, shot_seq and recoil match at every acked tick.
- `rejected_fire_rolls_back_ammo_and_effects`.
  - Setup: the server empties the magazine before the client's shot arrives.
  - The client's ammo returns to the server's value.
  - The shot's key is rejected, its muzzle and sound effects are cancelled, and no `HitClaim` is
    confirmed.
- `effects_play_once_across_resimulation`: a forced misprediction resimulates over a confirmed shot, and
  the effect count stays 1.
- `spawn_key_pack_round_trips`, in `euc_netcode`.

**Done when.** `cargo test -p euc_gameplay_weapons -p euc_gameplay_net -p euc_netcode`;
`cargo run -p xtask -- ci`.

**Review.**
- The server stays authoritative for every outcome.
- No damage, health or inventory is predicted.
- A resimulation never replays an effect.
- The seed goes only to the owner.

**Built.**
- `euc_netcode`: `SpawnKey::pack(tick, slot)` and `SpawnKey::unpack`, with
  `spawn_key_pack_round_trips` (round trip, the 24-bit wrap, the slot kept out of the tick). Also
  `ServerStateTick { tick, outcome }`, which `reconcile` puts on each predicted entity it compares:
  the tick of that server state and whether it `Matched` the prediction, `Corrected` it (restored
  and resimulated) or `Snapped` it (left at the state's tick). The ledger decides keys from it; the
  client world had no other way to know it. This goes beyond the steps.
- `layers.ron`: the peer `("euc_gameplay_net", "euc_gameplay_weapons")`.
- `euc_gameplay_weapons`: `step_weapon(&mut Weapon, &WeaponDef, PawnActions, reserve, &GameplayClock,
  &mut WeaponStep)` is the fire, reload and recoil step as a pure function (recoil and spread only from
  `shot_rng(seed, shot_seq)`); it takes the owner's actions rather than an `InputFrame`, since
  decoding a frame is `euc_gameplay`'s `intent_from_frame`. `WeaponStep` lists the shots (each with
  the recoil and spread it leaves with), a swing start, a reload's start and the rounds it took, and a
  dry pull. `apply_weapon_step` carries a step out with authority, `shot_line` gives a shot's origin
  and direction, and `run_weapons` is now the two together; it skips weapons with `ExternalStep`.
  A melee swing now starts without a look (it used to need one: `step_weapon` has no look, and the
  swing's hits still need one in `apply_weapon_step`); nothing else changes offline, and every weapons
  test passes unchanged.
- `euc_gameplay_net`:
  - `PredictionKey(pub u32)` with `PredictionKey::shot(tick, weapon_slot, pellet)` and `unpack`, debug
    assertions on slot 0..=6 and pellet 0..=31.
  - Mirrors: `NetWeaponBinding` (All: the pawn as a `NetEntity`, the slot, the def's `WeaponId`),
    `NetWeaponSeed` (OwnerOnly), `NetWeapon` (OwnerOnly, predicted: reloading and ticks left, ammo,
    shot_seq, burst_left, the last actions, spray_index and `fired` exact; cooldown as its bits;
    recoil pitch and yaw at 14 bits, bloom 0..15° at 12 bits, tolerance 0.01°). Stored on the
    codec grid like the pawn's (interim until REPL-25; REPL-25, done, removed it). Recoil uses `-64..=64 - 2^-7` rather than the
    ruling's ±45°, so zero is on the grid: `RecoilState::recover` resets the spray only at exactly
    zero, and ±45 would never reach it. A recoil or bloom outside its range keeps its exact value.
    `Weapon.owner` is derived from the binding on a client and from `NetWeaponOf` on the server.
  - `NetWeapon::fired`, a bit per tick for the last 64 ticks (`FIRED_HISTORY_TICKS`), beyond the
    ruling: the server's state says which of its recent ticks fired, so a key is decided by the bit
    for its tick, whatever the resimulation does. `GameplayNetPlugin::check_prediction` errors when
    the prediction ring is longer than the bits (128 Hz at 250 ms is 33 ticks).
  - `NetLoadout { active }` on the pawn (All, predicted) and `NetIntent::slots`, the slot buttons (held
    selects): the spec's "swaps" need a predicted active slot, and `PawnActions` has no swap. Beyond
    the ruling.
  - `gameplay_net.weapons`, registered after `gameplay_net.pawn` in the `Prediction` both sides take
    (not in `GameplaySet::Weapons` on the server as the steps say: the server's prediction step is
    where it has each owner's input for the tick, so the server fires on the same input tick, with the
    same pawn pose, as the client). It sets each predicted pawn's slot and `ActiveWeapon`, then per
    predicted weapon loads the mirrors, reads the pawn's `PawnInput` actions (written by the pawn step
    this tick) when its slot is active, runs `step_weapon`, and stores the mirrors and the `Weapon`
    cache, with the pawn's `ViewKick`. On the server it then runs `apply_weapon_step`. On a client it
    applies no damage, reserve or projectile: on a tick's first prediction it sends the shots'
    `WeaponFired` (with a cosmetic trace) and the reload and dry-fire events, records the shot in
    `PredictedEffects` under its key, and queues a `HitClaim` (key, weapon, tick, shot_seq, origin,
    direction, the client's target) in `HitClaims`; in a resimulation it only notes that the key fired
    again (a key first seen there is confirmed with no effects).
  - `PredictedEffects`: on a tick's first prediction, each weapon with pending keys and a new
    `ServerStateTick` decides its keys at or before the state's tick. `Matched` confirms. Otherwise
    the bit `tick - 1 - key tick` back (after a correction the world holds the resimulated newest
    tick) or `state tick - key tick` back (after a snap) decides, and past the 64 bits the server's
    shot_seq at the state's tick does. A resimulation that fires a key again keeps it pending; one
    that does not fire a pending key after its restored tick rejects it. Keys whose weapon lost its
    `NetWeapon`, and keys older than `LEDGER_TICKS` (512), are rejected. A rejection with effects
    sends `PredictedFireCancelled { key, weapon, effects }`. Decided entries, and `HitClaims`, are
    kept 512 ticks.
  - Server: `make_networked_weapon(world, weapon, pawn, slot, class) -> Result<(), NetWeaponError>`
    (refuses melee, a reserved slot or a missing weapon); in
    `gameplay_net.hand_over` a weapon's `Owner` and `HostOwned` follow its pawn's and its
    `ExternalStep` its own ownership; `gameplay_net.publish_rigs` writes the binding once the pawn has
    a `NetEntity`, and an unowned pawn's `NetLoadout` from its `ActiveWeapon`. Client:
    `gameplay_net.follow_pawns` gives a replicated weapon its `Weapon` and `ExternalStep` once its pawn
    is there, and a pawn it does not predict the `ActiveWeapon` its loadout names. The weapon step
    and `follow_weapons` borrow the `WeaponLibrary` rather than clone it.
- Tests (`euc_gameplay_net/tests/fire.rs`, on the scene now shared with `pawn.rs` in
  `tests/common`): `predicted_fire_matches_the_server` (an automatic, a single-shot and a burst weapon;
  fire, two reloads, three swaps and an aimed spray over 600 ticks; no rollbacks, `NetWeapon` and the
  loadout match at every shared tick, every kept key is confirmed with one effect, a claim per shot);
  `rejected_fire_rolls_back_ammo_and_effects` (the server empties the magazine two ticks before the
  shot; the key is rejected with its one effect cancelled, no claim confirmed, and the client's weapon
  matches the server's, which never fired); `effects_play_once_across_resimulation` (a shove two ticks
  before the shot resimulates over it; one entry, confirmed, one effect, one claim). Unit tests of the
  key packing, the reserved slot, and the weapon mirror's round trip with zero recoil exact; and of
  the ledger on a synthetic world: `rejected_fire_decided_by_server_bits` (a shot at or before the
  restored tick, decided by the bit either way, failing if every bit reads fired),
  `rejection_survives_an_earlier_pawn_correction` (a pawn rollback before the weapon's state fires
  the shot again; the state's bit still rejects it and cancels its effect),
  `a_match_confirms_and_a_snap_reads_its_own_tick`, `past_the_bits_the_server_shot_seq_decides`,
  `a_gone_weapon_and_a_stale_key_are_decided`, `ten_minutes_of_fire_keep_the_ledger_and_claims_bounded`
  and `the_history_fits_128_hz_at_250_ms`. In `euc_netcode`, `reconcile_labels_each_server_state` checks the outcomes reconcile gives: `Matched` on a clean link, `Corrected` on late input with a rollback, `Snapped` past a 50 ms window.

Still open:
- The pawn's reserve (`Carried`) is not replicated, so a weapon with an ammo item predicts a
  reload's rounds from it and, on a client, such a reload mispredicts until the server's state
  corrects it.
- The weapon defs are matched by `WeaponId`, so every side must load the same library in the same
  order.
- Slot selection reads `NetIntent::slots` in `euc_gameplay_net`; it belongs in `euc_gameplay`'s
  intent once a swap action exists there.

Closed since (Decision Maker, 2026-11-28, reviews/done-sweep/batch29-ruling.md row 8):
- `HitClaims` was an outbox nothing sent: NETC-06 added the message, the server's rewind and
  `HitVerdict`.
- Melee weapons were not networked: GAME-39 made `make_networked_weapon` accept them.
- Projectile weapons fired on the server only: GAME-39 predicts the projectile.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 8, with the architect's `engine/layers.ron` sign-off for `("euc_gameplay_net", "euc_gameplay_weapons")` cited from `reviews/game38-pr365-review.md`:16; three stale Still open items moved to Closed since; record `reviews/done-sweep/GAME-38.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### GAME-39 Predicted projectiles through `spawn()`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | GAME-38, GAME-09, NETC-14 | done |

**Goal.** A client's projectiles are predicted entities that spawn through NETC-14's `spawn()` under
the shot's key. They are matched to the server's projectiles or expire, and the same sweep code runs on
both sides.

**Steps.**
- Projectile spawning, in `run_projectiles` and `spawn_projectile` under prediction, goes through
  `PredictionContext::spawn(world, pawn, SpawnKey::pack(input_tick, weapon_slot << 5 | pellet))`.
  `Owner` is copied from the pawn.
- `NetProjectile` is the `#[predicted(pose)]` carrier, condition All: position ±1024 m at 21 bits
  (tolerance 0.002), velocity ±512 m/s at 18 bits (tolerance 0.01), and age and pellet exact.
- `NetProjectileSpec` (All, set at spawn): def, shooter as a `NetEntity`, and shot_seq.
- The projectile sweep runs in `add_after_physics`, at the same point in the server's schedule.
- A projectile's impact is cosmetic on the client. The verdict and damage come from the server.
- Visuals follow `spawns_matched` until replication rebinds a confirmed spawn's `Entity` (NETC-07's note
  from NETC-14).
- Predicted melee swings (from GAME-38's review, PR #365): network melee weapons, which
  `make_networked_weapon` refuses today. A swing's start is predicted with the weapon step; its hits
  come from the server.

**Tests.**
- `predicted_projectiles_match_server_spawns`: a burst of 3 rockets plus an 8-pellet shotgun shot.
  - Every client spawn is matched by key in `spawns_matched`, with none unmatched.
  - Positions are within tolerance at every acked tick.
- `rejected_shot_projectiles_expire`: in the GAME-38 rejection setup, the client's projectiles expire and
  despawn, and none reappears.
- `owned_projectiles_never_starve`: a pawn with 3 weapons and 10 live projectiles.
  - Each changed owned entity reaches the owner every tick.
  - Each unchanged weapon reaches it at least every 2 ticks (REPL-24's cap).

**Done when.** `cargo test -p euc_gameplay_weapons -p euc_gameplay_net -p euc_netcode`;
`cargo run -p xtask -- ci`.

**Review.**
- The server stays authoritative for every outcome.
- Projectiles spawn only through `spawn()`.
- Only `NetPawn` and `NetProjectile` carry a pose.

**Built.** Provisional on: GAME-38, GAME-09 and NETC-14 (each `done`).
- `euc_gameplay_weapons`:
  - `WeaponDef::pellets` (1 by default, 1 to 32), beyond the steps: the test's 8-pellet shotgun
    needs it, and the weapons had none. Each pellet of a shot draws its own spread from
    `pellet_seed(seed, pellet)`, which is the weapon's seed for pellet 0, so a one-pellet weapon is
    unchanged; `pellet_line` is a pellet's line (`shot_line` is pellet 0's). Every pellet of a
    hitscan or projectile shot fires, each with its `WeaponFired`. `ProjectileShot::pellet`.
  - The projectile step split for networked use: `projectile_shot` (the projectile a pellet
    launches, without spawning it), `projectile_life`, `fly_projectiles` (one tick of flight for a
    list, in one batched sweep, returning each one's `ProjectileFate` and changing nothing) and
    `projectile_impact` (the `ShotImpact`, with damage only with authority). `run_projectiles` is
    those together and skips projectiles with `ExternalStep`. `apply_weapon_step_with(..,
    Launch::Caller)` leaves a projectile weapon's launches to its caller. `run_swing` is public and
    takes a `sweep` flag. Offline behaviour is unchanged; every weapons test passes as before.
- `euc_gameplay_net`:
  - `NetProjectile` (All, `#[predicted(pose)]`): position ±1024 m at 21 bits (tolerance 0.002),
    velocity ±512 m/s at 18 bits (tolerance 0.01), age and pellet exact, stored on the codec grid
    with zero on it (`-512..=512 - 2^-8` for velocity). `NetProjectileSpec` (All, set at spawn):
    the def, the weapon as a `NetEntity` (the "shooter"), the shot_seq. `register_replication`
    now also registers both and netcode's `SpawnKey`.
  - The weapon step launches a projectile weapon's shots on both sides through
    `PredictionContext::spawn(world, weapon, key)`, one spawn per pellet. The key is
    `PredictionKey::shot(input_tick, slot, index)` with `index` the pellet's place among the
    tick's pellets (shot × pellets + pellet), so two shots in one tick never share a key;
    `make_networked_weapon` refuses a weapon whose pellets in one tick could pass 32
    (`NetWeaponError::Pellets`). The spawn is given its `ProjectileShot`, `NetProjectile`,
    `NetProjectileSpec` and `ExternalStep`, and on the server the weapon's `NetReplicate` class
    (`spawn` adds `SpawnKey` and the weapon's `Owner`). The server applies the step with
    `Launch::Caller`, so the projectiles exist only through `spawn()`.
  - `gameplay_net.projectiles` runs in `Prediction::add_after_physics` on both sides: every
    networked projectile on the server, the predicted ones on a client, loaded from
    `NetProjectile` (age gives the ticks left), flown by `fly_projectiles`, and stored on the grid.
    A hit damages on the server; on a client it is a cosmetic `ShotImpact` on a tick's first
    prediction. A hit or an expiry despawns through `PredictionContext::despawn`.
  - A hitscan shot still queues a `HitClaim`; a projectile shot no longer does (its hit is its
    own, NETC-07), a change from GAME-38.
  - Melee: `make_networked_weapon` accepts melee weapons (`NetWeaponError::Melee` is gone).
    `NetWeapon` gains `swinging`, `swing_seq` and `swing_ticks`; the hit window and the targets hit
    stay in the weapon's local `Weapon` cache (kept across the step's load and store when it is the
    same swing). A client runs the swing on without its sweep (`run_swing(.., false)`); the server
    sweeps with authority. A swing's start is a shot for the ledger: one cosmetic `WeaponFired`
    under its key, and its tick's `fired` bit set, so it is confirmed or rejected like a shot.
  - From the review (`reviews/game39-pr366-review.md`): `PredictedFireCancelled` carries the
    key's first `shot_seq` and its `shots`, and `ProjectileExpired` its `weapon` and `shot_seq`,
    so presentation cancels a rejected shot's `WeaponFired`, `ShotImpact` and
    `ProjectileExpired` by `(weapon, shot_seq)`: a fast projectile can hit before its shot is
    rejected.
  - Visuals following `spawns_matched` are presentation's, not built here.
- Tests (`euc_gameplay_net/tests/projectile.rs`, on the shared scene, which now records each
  side's projectiles by key after physics and each owned weapon and projectile entry a client
  receives, through a sink on `NetWeaponBinding` and `NetProjectileSpec`):
  - `predicted_projectiles_match_server_spawns`: a 3-rocket burst, an 8-pellet shotgun shot and a
    sword swing. All 11 spawns matched by key (`spawns_confirmed` 11, `spawns_expired` 0); every
    projectile within tolerance at every shared tick (each compared at least 10 ticks); the
    weapons, the swing included, match at every shared tick. A matched spawn re-simulates from the
    tick before it by NETC-14's design, so the test checks that every rollback comes with a matched
    spawn and that no component ever mismatched, rather than no rollbacks.
  - `rejected_shot_projectiles_expire`: a fast slug hits the ladder on the client, and only then
    does the server, still before the shot's tick, empty the gun. The slug's impact played once
    and the cancel covers it by `(weapon, shot_seq)`; the slug never reappears; the server never
    launched, nothing matched, and no local spawn is left.
  - `impacts_play_once_across_resimulation`: a shove before a rocket burst lands re-simulates over
    the impacts; each rocket's `ShotImpact` plays once. It and the test above fail if impacts play
    in every re-simulation.
  - `owned_projectiles_never_starve`: 3 weapons and 10 live projectiles; each projectile's state
    reaches its owner every tick, and each unchanged weapon at least every 2 ticks.
  - `too_many_pellets_a_tick_are_refused`, and unit tests of the projectile mirror's ranges and
    round trip. In `euc_gameplay_weapons`: `pellets_spread_apart_and_pellet_zero_is_the_shot`.

Still open:
- Remote clients receive others' projectiles as `NetProjectile` only: nothing interpolates or
  draws them yet (now in NETC-05's notes).
- Every matched spawn rolls back the latency window, by NETC-14's design: NETC-16 adopts a
  matching spawn in place, and this test then asserts zero rollbacks.
- `launch_projectiles` skips a spawn past index 31 without a warning; that happens only at a tick
  rate slower than the one `make_networked_weapon` checked (review N1: the crate has no logger).
- A projectile that hits another player's interpolated proxy on the owner's client and not on the
  server mispredicts until the server's state corrects it (NETC-07's lag compensation).
- The melee hit window comes from the owner's animation notifies on the server only.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 10; record `reviews/done-sweep/GAME-39.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### GAME-40 Replicate a networked pawn's movement params when they change

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | GAME-13 | done |

**Goal.** A networked pawn's `MovementParams` reach its owner and the other clients when the
server changes them (a buff, a class change, a mode's settings), so movement params need not be
fixed for a match. From the review of #364 (GAME-13).

**Approach.** A replicated mirror of `MovementParams` (All, reliable, sent only on change, the
way `NetPawnRig` is), which a client loads into the pawn's `MovementParams` in
`gameplay_net.follow_pawns`, and which the pawn step reads, so a rollback that crosses the change
re-simulates with the params of each tick. `NetPawnParams` stays the default until the first
arrives.

**Tests.** The server changes a pawn's jump speed mid-run: the owner's prediction matches the
server from the change on, with at most the rollbacks of one correction; a pawn whose params never
change sends them once.

**Done when.** `cargo test -p euc_gameplay_net`; `cargo run -p xtask -- ci`.

**Review.** Params are sent only on change; nothing in `euc_gameplay` depends on networking.

**Built.** Provisional on: GAME-13 (`done`).
- `NetMovementParams` in `euc_gameplay_net` (All, snapshot stream, predicted): every
  `MovementParams` field, exact (raw `f32` bits and the two tags). It is declared from the list of
  fields by a macro whose `load` builds `MovementParams` without `..`, so a field added to the params
  and not to the mirror does not compile. `make_networked` gives the pawn one from its
  `MovementParams`.
- On the server the pawn's `MovementParams` stays the source. The pawn step writes the mirror from
  it, only when it differs, before stepping, so a tick's snapshot carries the params that tick was
  stepped with; `gameplay_net.publish_rigs` does the same for every pawn, including those
  `gameplay.movement` steps.
- It is predicted (beyond the approach, which named only the rig's send-on-change): the owner's
  history holds each tick's params, so a rollback that crosses a change re-simulates every tick with
  its own, and the change itself is one correction. On a client the pawn step loads the mirror into
  the pawn's `MovementParams`, and `gameplay_net.follow_pawns` does the same for pawns the client
  does not predict and for a pawn's first components. `NetPawnParams` is used until the first
  arrives.
- A params change that changes the capsule's shape (radius, heights, skin) re-inserts the pawn's
  capsule on the side that loads it.
- Tests in `euc_gameplay_net/tests/pawn.rs`:
  - `a_params_change_reaches_the_owner_and_other_clients`: the server raises pawn 0's jump height
    to 2.4 m at the tick of its jump, which the owner has already predicted. The server jumps
    higher; the owner rolls back exactly once and matches the server on every tick after the
    change; both clients' copies hold the new params.
  - `params_that_never_change_are_sent_once`: over the whole 600-tick script the server never
    rewrites a pawn's mirror, and the other client's copy is never written again after it arrived.
  - Mutation-checked: a client stepping with its own `MovementParams` instead of the mirror fails
    the first; a server writing the mirror every tick fails the second.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch36-ruling-b.md` B4, #367 reviewed at merge (`reviews/game40-pr367-review.md`, approve; `ci-logs/game40.log` "ci ok" at 02e5ffcd, whose tree the squash `f19fc89c` keeps); record `reviews/done-sweep/GAME-40.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Every dependency is `done`.

### GAME-41 Feed replication's interest management from the networked pawn

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | GAME-13, REPL-06 | done |

**Goal.** A networked game uses REPL-06's spatial relevancy with no setup of its own. Filed by
REPL-06 (`reviews/repl06-plan-review.md`, Q5): without it, spatial mode sends a real game's
clients nothing placed, which is why `euc_gameplay_net`'s harness sets `RelevancyMode::Everyone`
today.

**Approach.** In `euc_gameplay_net`, on the server:
- a system before `NetSend` writes `NetOrigin` from `WorldTransform` for every replicated entity
  that has one, only when it moved;
- each client's view in the `NetViews` resource comes from its pawn's aim rig (the eye and aim
  direction GAME-26 defines), since the client sends no camera position; a client with no pawn
  keeps the last view, or a spectator's view when it has one;
- gameplay's `TeamId` maps to replication's `NetTeam`, on the pawn entity and on the client
  (`NetViews::set_team`).
Then the harness drops its `Everyone` override. Once world-partition streams, the same views
become server `StreamingSource`s (its interface table).

**Tests.** Two pawns 2 km apart on a map with 150 m props do not hold each other or the far props,
and do when one walks over; a `TeamOnly` component reaches only the pawn's team; the existing pawn
tests pass in spatial mode.

**Done when.** `cargo test -p euc_gameplay_net`; `cargo run -p xtask -- ci`.

**Review.** No view or origin is taken from the client.

**Built (2026-11-09).**
- `euc_gameplay_net::interest` (`PUBLISH_INTEREST`, `gameplay_net.publish_interest`), installed on
  the server after `physics.sync_out`, so it sees the tick's moved transforms before `NetSend`:
  - every `NetReplicate` entity's `NetOrigin` from its `WorldTransform`; a projectile without one
    from its `ProjectileShot` position, a weapon without one from its carrier's transform. It is
    written only when it changed;
  - for each pawn with an `Owner`, the owner's view is `eye_of` (feet plus the eye height, less
    the crouch drop, from replicated pawn state) looking along `look_of` (the pawn's input look),
    zero direction when it has none. Nothing comes from the client but the input the pawn already
    steps with. A client with no pawn keeps its last view;
  - the owner's team is the pawn's `NetTeam`, or none.
- **Deviations.** Gameplay has no `TeamId` yet, so there is no mapping: a game puts replication's
  `NetTeam` on its pawns, and the client's team follows. There is no spectator view yet, so a
  client without a pawn keeps its last view. World-partition `StreamingSource`s wait on world
  partition.
- The harness drops its `Everyone` override. In spatial mode, `impacts_play_once_across_resimulation`
  found a bug: a weapon that arrives inside the rewind window had its `ExternalStep` cleared by a
  rollback to before it arrived, and the client's offline weapons step fired it, playing extra
  impacts. `follow_weapons_with` now restores `ExternalStep` on every replicated weapon.
- **Tests** (`tests/interest.rs`, three clients):
  - `far_pawns_and_props_are_held_only_in_range`: pawn 0, a runner 165 m east of it, and a pawn
    2 km east, with a `prop` class (150 m) prop behind pawn 0 and one beside the far pawn. At the
    start each holds only the prop beside it and no other pawn. Once the runner sprints within
    100 m, pawn 0 holds it, the runner holds pawn 0 and its prop, and the far pawn still holds
    only its own prop.
  - `a_team_only_value_reaches_only_the_pawns_team`: pawns on teams 1, 1 and 2, each with a
    `TeamOnly` badge, all in range. Every client holds both other pawns, team 1's clients see
    only each other's badge, and team 2's client sees none.
  - Every existing `euc_gameplay_net` test passes in spatial mode.
- **Follow-ups (PR #387 review, non-blocking, filed here):**
  - Document that a client keeps its last view and team after its pawn is gone, and confirm
    `NetViews` drops a client's entry on disconnect, with one assertion if no test covers it.
  - Document that the last pawn wins when several pawns share an owner.
  - REPL-12's critical-path measurement includes `gameplay_net.publish_interest`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 16, reviewed in `reviews/game41-pr387-review.md`; record `reviews/done-sweep/GAME-41.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### GAME-42 Emit gameplay loudness

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | GAME-07, GAME-09 | done |

**Goal.** `euc_gameplay` emits `euc_audio_types::GameplayLoudness` for footsteps by gait, shots
by weapon, landings and explosions, with `source` set to the pawn or the exploding entity, so
NPC hearing, audio and anti-cheat's visibility policy (hearing, ACHT-03) read one event. Filed by
the ACHT-03 ruling (`reviews/acht03-plan-review.md`, R5); it does not block ACHT-03, which uses
`anticheat.visibility_hearing_m` as a fallback floor and keeps a pawn that fired recently.

**Tests.** A walk, a sprint, a shot, a landing and an explosion each emit one event with the
radius their data gives; a crouch-walk is quieter than a walk.

**Done when.** `cargo test -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** Every radius comes from data, not a constant in code.

**From ACHT-03's review (PR #392).** With loudness emitted, anti-cheat's hearing changes:
- pin `anticheat.visibility_gather` after the loudness systems, with an order test (it is
  unanchored in ACHT-03);
- set the `anticheat.visibility_hearing_m` default to 4 m, with the help text "close presence,
  the minimum hearing radius", and test that a still pawn 10 m behind a wall is hidden, one at
  3 m is kept and a walking one at 10 m is kept;
- replace "a pawn that fired is kept for every client" with the shot's noise radius;
- test end to end that a shot with a 120 m radius keeps a shooter 60 m behind a wall.
ACHT-03 already maps a noise's `source` through `NetRelevancyParent` to its carrier.

**Built.** Ruled in `reviews/game42-plan-review.md` (with
its amendment: R1 withdrawn, R5 clarified, the floor retuned to 4 m). `euc_gameplay::emit_loudness`
is the one entry point for a noise: it stamps the physics tick and skips a radius that is not
positive. `gameplay.loudness` (between `gameplay.respawn` and `gameplay.camera`, after
`gameplay_net.record_motion` on a server) makes footsteps and landings from each pawn's committed
state, in entity order, with at most one noise a pawn a tick: a footstep each `stride_m` (1.6 m)
of grounded travel with its gait's radius (`footstep_walk_m` 12, `footstep_sprint_m` 25,
`footstep_crouch_m` 4, `footstep_slide_m` 15), and an `Impact` of `landing_m` (20) on a landing
faster than `landing_min_speed` (4 m/s), so a step down or a hop is silent. A pawn's first tick, a
respawn, an `External` tick and a warp start the stride over with no noise; a landing resets it.
Ladders and climbing make no footsteps (N1). The radii are `MovementParams` content, validated as
finite and not negative, mirrored in `NetMovementParams`. Weapons: `WeaponDef::noise` is
`Gunshot { radius_m }`, `Suppressed { radius_m }` or `Silent`, `Gunshot` with no radius by
default, which carries `gameplay.weapons.default_shot_noise_m` (120 m, `WeaponNoiseDefaults`; not
live, since nothing reads the setting at install yet); a default melee weapon is silent.
`gameplay.weapon_loudness` (between `gameplay.weapons` and `gameplay.loudness`) sends each
`WeaponFired` as a noise at the shot's origin, made by the owner. Explosions are API only: nothing
in the engine explodes yet, so an explosion is the caller's `emit_loudness`.

Anti-cheat, from ACHT-03's review: `anticheat.visibility_hearing_m` defaults to 4 m ("close
presence, the minimum hearing radius"); the fired-for-everyone rule is gone, so a shot is heard
within its noise radius; a moving pawn is heard continuously within its gait's radius, which
`gameplay_net.record_motion` records as `ServerMotion::noise_radius_m` (`movement_noise_radius`:
grounded and faster than 0.1 m/s), so a walker reaches a client before its first footstep (the
review's C1, PR #394); a new `anticheat.visibility_noise_memory_ms` (500 ms, not live) keeps a
discrete noise's source heard (shots, landings, explosions; footsteps are not remembered); and
`anticheat.visibility_gather` runs after `gameplay.loudness`. A game that raises the sprint,
slide or landing radii widens what its clients hold (N2).

Tests: `euc_gameplay`'s `tests/loudness.rs` (10: a walk a stride apart with the walk radius, sprint
louder and crouch quieter, every radius from the params, one landing impact and a silent hop,
standing still, the explosion entry point, a respawn and a warp make no footsteps, at most one a
tick, the same walk making the same noises, the movement noise by gait); `euc_anticheat`'s
`tests/visibility.rs` (the 4 m floor, a shot with no noise keeps nothing, a noise heard for the
memory then hidden, a moving pawn heard through its movement noise and a footstep not
remembered); and
`euc_gameplay_net`'s `tests/visibility.rs` over real replication on `good_wifi`: a still pawn 10 m
behind a wall is hidden and one 3 m away kept, a walking one 10 m away is kept from its first
footstep with the same server footsteps on two runs, a 120 m shot keeps its shooter 58 m away
behind a wall while a silent one does not, a half-speed walker (a step every 0.8 s) 10 m behind a
wall is never dropped over 10 s and reaches client 0 at server tick 233, before its first
footstep at 280, and the gather runs after both loudness systems.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-a.md` A2, with the security sign-off (delegated) for `engine/crates/networking/euc_anticheat/**` (641f91a0); record `reviews/done-sweep/GAME-42.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### GAME-14 Anti-cheat validation data

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-01, GAME-08 | done |

**Goal.** Weapons and movement publish the limits validators check (fire rate, spread bounds, max
speeds per mode) as data.

**Tests.** Validators read the limits from the asset; an injected fault is caught.

**Done when.** `cargo test -p euc_netcode -p euc_gameplay_net -p euc_anticheat`; `cargo run -p
xtask -- ci` (corrected by the plan ruling).

**Review.** Limits come from the same asset the game uses.

**Plan ruling.** `reviews/game14-plan-review.md`: option B, the limit types in a fenced
`euc_netcode::limits` filled by `euc_gameplay_net`, with no `layers.ron` change; R1 to R7.

**Built (2026-11-09).**
- `euc_netcode::limits` (R1, the fence in its module doc and the netcode spec's Crate(s) row):
  - `MovementEnvelope` (horizontal, up and down speed, horizontal acceleration);
  - `FireLimits::derive` (rounds a second, `min_interval_ticks` rounded down, burst, pellets,
    spread range, reload ticks rounded down);
  - `ValidationLimits` (a resource: envelopes by mode code, fire limits by weapon id, sorted
    `Vec`s, a `generation`, `check_coverage` returning `MissingLimits`);
  - `NetValidation` (a pawn's own envelopes, with a decrease held for the ticks the filler gives).
  - The module doc shows how a game without `euc_gameplay_net` fills the resource (N4).
- `euc_gameplay_net::validation` (R2 to R5):
  - `gameplay_net.publish_limits`, a server world system before `gameplay.movement`, so before
    netcode's prediction systems and anti-cheat's validators. It fills every weapon in the
    library (keyed by the id `NetWeaponBinding.def` carries) and the default envelopes from
    `NetPawnParams`, and each networked pawn's `NetValidation` from its own `MovementParams`. It
    compares before it writes, so it allocates only on a change, and every change bumps the
    generation in the same tick.
  - A decrease holds the previous envelope for the pawn's `stop_time` in ticks, rounded up, plus
    one, counted in the server tick (`ServerInputs::tick`; ACHT-02, C1).
  - The tick rate is the physics world's; a change recomputes every tick count.
  - `envelope` per mode is lenient. Acceleration is the fastest of speeding up, braking and
    turning round (`2 × speed / turn_time`, which movement uses). Falling keeps a slide's speed,
    mantling is the vault path over its duration, and `External` is `UNBOUNDED`.
  - `mode_code` is the wire `NetMode`, and `MODES` lists every variant; a test fails to compile
    when one is added.
  - `validation_coverage(world)` reports missing modes or weapons, for a match start to fail
    closed on.
  - `WeaponLibrary` gained `len`, `is_empty` and `iter`.
- **Not built here.** The shared fire bucket and `HitRejectReason::FireRate` (N1), and flagging
  outside impulses (N2), are ACHT-02's. Vehicle limits (N3) come with vehicles. Weapon
  instances cannot change their own rate or spread yet, so limits are per def.
- **Tests:**
  - `euc_netcode` (unit): 600 rpm at 60 and 128 Hz gives 6 and 12 ticks; bad numbers derive
    nothing; the generation bumps only on a change; coverage names what is missing; a decrease
    is held.
  - `euc_gameplay_net` (`tests/validation.rs`):
    - the limits equal the library's defs, a weapon added mid-match has limits after one tick,
      and an edited def (600 to 300 rpm) moves them;
    - a client world holds neither type;
    - a buff raises the sprint envelope in the tick it lands, and its end holds it 5 to 7 ticks.
  - `euc_anticheat` (`tests/limits.rs`; dev-dependencies on the gameplay crates, test only,
    turning on no feature, R3): the real `AntiCheatServer` over a server world built as a game
    builds it, with two test validators.
    - 95% of sprint is clean, and 1.5 times is caught.
    - A buffed pawn at 95% of its buffed sprint is clean, and slowing after the buff ends is
      clean (it fails with no hold).
    - 1.5 times the base envelope after the hold is caught.
    - Shots 6 ticks apart at 600 rpm are clean, and 2 apart are caught.
    - A weapon with no limits gives three `Info` "no data" findings and no violation.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-a.md` A6, with the security sign-off (delegated) for the `euc_anticheat` test-only changes; record `reviews/done-sweep/GAME-14.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### GAME-15 Vehicle seats

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VEH-10, INPUT-10, ANIM-25 | done |

**Goal.** A pawn gets into a vehicle, drives or rides along, changes seat and gets out, with the seats its `VehicleDesc` already has. Split: seats over the network are GAME-73,
race starts GAME-74, photo mode GAME-75, the replay viewer GAME-77, and the blind feel tests, which take people, GAME-76. Ruling: `reviews/game15-ruling.md`.

**Read first.** `euc_gameplay/src/riding.rs`, `interaction.rs`, `vehicles.rs`, `follow_pose` in `plugin.rs`; `euc_animation/src/mount.rs`; `SeatDesc` in `euc_vehicles/src/desc.rs`; `docs/guide/driving.md`.

**Change.** One way to sit: a vehicle becomes a `Mountable` and `riding.rs` does the rest (capsule out and back, montages warped onto the seat and off it, free exits, thrown off, saves). No second state machine.

1. **A seat on the entity itself.** `SocketAttach::Entity` (`euc_animation`): the mount's own `WorldTransform`, with no skeleton or pose and no `ModelFacing`. The seat's frame is that times the offset, and is the rider's entity frame.
   `MountSeat::on_entity(offset)` makes one. `exit: Option<u8>` is the seat's own door, tried first; without one, the first free exit in order, as before. `NetRiderSeat::capture` gives `None` for such a seat until GAME-73.
2. **Choosing.** A use takes the free seat whose door is nearest to the user, or the driver's while it is free with `Mountable::driver_first` (off unless `seats_of` sets it). Focus and reach go to the nearest seat's point. `start_mount_on` asks for a seat.
   A rider who takes a seat from another door eases on, without the montage. `change_seat` moves a seated rider at once, at any speed; it sends `Mounted` and no `Dismounted`, and a taken seat is refused. `riders_of` lists who sits on a mount.
3. **Speed.** `Mountable::max_speed_mps` (vehicles: 2): neither on nor off above it (`TooFast`), against the ground the pawn stands on or would land on. It is checked on every tick of the climb, which then ends as refused.
4. **Thrown, and `bail_out`.** Both leave at any speed without a montage, at the first free exit at its own height, falling with the mount's velocity: the mount's own frame, then turned level, then on top. A point behind a wall from the seat is not free.
   With none free `bail_out` is refused, and a thrown rider stays, drives no more and is tried again each tick. Someone still climbing on is thrown too. Only a mount that is gone leaves its riders standing where they are.
5. **Vehicles** (`src/vehicle_seats.rs`, feature `vehicles`). `seats_of(desc, SeatFit)` makes the `Mountable` of a description. System `gameplay.vehicle_seats`: `RiderEjected` and `Destroyed` throw everybody off;
   the balance of a two-wheeler is off once its seated driver has left above the limit, and what the game had in `assists_override` comes back with the next driver or once it stands. A driver who gets out leaves the handbrake on at or below the limit,
   or the brake where no axle has a handbrake, and every other input at rest. A destroyed vehicle and a fallen two-wheeler take nobody. Vehicles of `NetVehiclePlugin` are refused (`Predicted`) and left alone.
6. **Driving.** `seat_of`, `control_mode`, and `drive_seated(world, &VehicleIntent, frames)`, which writes the `VehicleInput` of every vehicle whose driver has a frame. A bot at the wheel writes it as before.
7. **Camera.** The pivot is the drawn seat's point, `camera_offset.x` along the level right and `y` up; the distance is `z`. The vehicle's body is left out of the sweep. Getting in, changing seat and getting out ease over 0.3 s and are no cut. First person looks from the seated eye. The look stays free.
   `MountSeat::camera` carries it, so any mount can.
8. **Order.** `gameplay.riders`, `gameplay.vehicle_seats`, `gameplay.movement`, `gameplay.warped_starts`, `vehicles.lod`, `vehicles.chassis`, `vehicles.follow`, `physics.pose_colliders`; and after the step `physics.sync_out`, `vehicles.telemetry`, `vehicles.damage`, `gameplay.effects`.
9. **Guide.** `driving.md` gets "Get in and out"; GAME-15 leaves "Not built yet".

**Tests.** `euc_gameplay/tests/vehicle_seats.rs` (every example vehicle, on physics), `tests/riding.rs`, `euc_gameplay_net/tests/vehicle_seats.rs`.

| What | Bound |
|---|---|
| Every seat of every example vehicle | in by `use` with a default `Interactor`, out by its own door, feet on the ground, clear of everything; a held `use` does nothing more |
| Seated through a drive with turns, 20 s | within 1 mm of the seat after the ease; the vehicle's path bit for bit as with no rider |
| Facing | the vehicle's, for the four pairs of model facing 0 and pi |
| Two at two doors; two for one seat; a third | each the nearest seat; one gets it; `SeatTaken` |
| At 10 m/s | `TooFast` both ways; a climb is given up; `bail_out` keeps the velocity |
| A crash into a wall at 20 m/s | off within 2 ticks, on this side of the wall |
| A motorbike left at speed; one a bot rides | falls and stays down; the same as without this system |
| On its roof; against walls; under a low roof | out at a free point, or refused and still seated |
| Left on a 15 % slope; a driver who leaves a passenger | stands |
| Despawned or destroyed with two inside | both off, once |
| Boats | off into the water swimming, or onto a dock |
| Camera | at 30 m/s within 1 cm, tick and frame presentation; never pulled in by the vehicle, while it eases out too; no cut but for a respawn; no jerk at speed |
| Saves | old rows and old saves read; a save with everybody seated loads so; a seat that is gone puts its rider at a free exit |
| Order | the same state whichever plugin is first, on 0, 1, 4 and 14 workers; the same drive with and without `NetVehiclePlugin` |

**Not in it.** The network (GAME-73). A sit pose, doors that open and hands on the wheel: the game's graph and montages. Entering a train or an aircraft in flight. Weapons from a seat. Entry over a distance: the warped montage covers the last metre.
`SaveGame` does not keep a vehicle's input, so a loaded vehicle's handbrake is off until somebody drives it or the game sets it.

**Spec.** Evolution path v1 (P4); item 16; vehicles' item 18; task slicing steps 12 and 14.

**Done.** By delegated review (Decision Maker, 2026-12-27): the plan and the code, `reviews/game15-ruling.md`; its six fixes are in, each with a test that failed before it. A respawn from a seat now leaves the seat: `anim.mounts` used to put the pawn back on it in the same tick.

### GAME-73 Seats over the network

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | L | GAME-15, VEH-17, ANIM-26 | review |

**Goal.** Online, a player gets into a networked vehicle with their own `use`, drives or rides along, changes seat and gets out, and everybody sees it, with no new wire cost while seated and no corrections because of the seat. Two pull requests: `DrawnOn`, then the rest. Ruling: `reviews/game73-ruling.md`.

**Built.**

1. **`euc_physics::DrawnOn`.** An entity drawn at a fixed place in another one's drawn frame, whatever smoothing, lead or interpolation that has. `drawn_transform` and `drawn_snaps` honour it, four deep; a target that is gone or a cycle falls back to the entity's own. Presentation only: not hashed, saved or reflected.
2. **`NetSeat`** (`ride.rs`): vehicle, seat, whether the weapon is safe, and whether the pawn left to be somewhere else. On every networked pawn from the start, so that it is in the spawn and in prediction's history at every tick.
3. **Server.** `gameplay_net.sync_rides` after `gameplay.vehicle_seats`, and again after the tick's uses and respawns, writes it from `Riding`. Getting in: the pawn's mirrors stand still, `External`, at rest. Getting out: the mirrors are written from where gameplay put it, and it is marked as teleported. `ByTheSeat` on a vehicle remembers whom the seats gave it to, so that an owner the game set is never taken; it outlives the hand-back until `gameplay_net.hand_over_vehicles` has read it, which leaves the parked input as it is.
4. **Pawn step.** A seated pawn does not move. It is placed on the seat before the step and after physics, also when a tick is simulated again. No trigger, a burst ends, and a held trigger stays dead until it is let go on foot.
5. **Clients.** `gameplay_net.follow_rides` gives vehicles their `Mountable` from the model and `NetSeatFit`, takes the riders' bodies away, gives them a `Riding` (`euc_gameplay::follow_ride`) and draws them by `DrawnOn`. A pawn first seen seated gets nothing until its vehicle and model are here.
6. **`euc_gameplay`.** `NetworkedSeats { wheel_is_given }` no longer refuses; a client's vehicle does. The camera's shoulder is probed where a rider is drawn, not where it is simulated.

**Limits.** From a standing car, with the throttle held through getting in and out, a client draws it at most 0.25 m from the server's while the wheel changes hands (50 and 100 ms each way, 5% loss), and nothing drives it afterwards. At speed the difference is prediction's ordinary lead: about 2 m for who jumps out at 14 m/s.

**Not in it.** Predicted getting in; montages in and out online; weapons from a seat (GAME-78); players on skeleton mounts (GAME-72); races online; a player's request to bail out or change seat (the game's own message).

**Spec.** Item 16; vehicles' item 18.

### GAME-80 Shots at vehicles and the people in them

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | GAME-73, NETC-20 | review |

**Goal.** Online, a shot hits the vehicle, or whoever sits in it, where the shooter saw them. Filed by `reviews/game78-ruling.md`: a client's shot is judged in a rewound view, and a networked
vehicle was not in one. So on the server shots went through every vehicle, and riders were a tick behind it.

**Change.**
1. `gameplay_net.hit_hulls` makes the collider of every networked vehicle `hit_relevant` on both sides, before the step. A collider that the game set itself too.
2. A rider's hit zones are posed before the step, on a vehicle that the step then moves. `gameplay_net.place_riders` has the tick's rewind record hold them on it: `PhysicsWorld::carry_recorded`.
3. On a client, `gameplay_net.place_riders` puts everybody seated whom it does not predict where the step left the vehicle's body. They had none, so they were one to four ticks ahead of their own hit zones, which were drawn, and traced, that far off.

**Tests.** `euc_gameplay_net/tests/vehicle_shots.rs`: 24 shots each at a car that passes at up to 23 m/s and at its driver's head, at 0 and 50 ms each way and with 2 % loss: at least 95 % `Confirmed` for what was
aimed at (measured: all); a rider's recorded zone within 2 cm of the seat on the recorded hull (measured: 0.03 mm; 0.38 m without the change). `euc_physics`: `a_record_is_carried_along_with_what_moved_it`, `a_record_is_carried_along_across_a_seam`. A hull stops a shot at who is behind it; with the cover rule on, a car with its middle behind a pillar is hit at its bonnet, by a rifle and by a rocket.

**Not in it.** Shooting from a seat (GAME-78). NETC-07's cover rule for vehicles: it counts fixed geometry only as cover, and a networked vehicle as a target is never in cover.

**Ruling and code review.** `reviews/game78-ruling.md`, "GAME-80".

### GAME-78 Weapons from a vehicle's seat

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | GAME-73, GAME-39, GAME-80 | review |

**Goal.** Filed by `reviews/game73-ruling.md`. Offline a seated pawn's weapon fired as on foot; online it had no trigger. One rule for both: the seat says whether it may shoot and within what arc, and a shot passes the shooter's own vehicle and whoever sits in it.

**Change.**
1. `MountSeat::shoot`: `SeatShot::Free` (ridden animals and old rows), `Never`, or a `ShootArc` in the mount's frame. `SeatFit::driver_shoots` and `passengers_shoot` give a vehicle's seats theirs, `Never` by default.
2. `may_shoot` is the trigger's rule: the arc, no shot while getting on or off, and none with a solid between the seat and the eye. Bodies that a server rewinds do not count as one. No melee from a seat on a mount's own frame.
3. `ShotPasses` is what a shot goes through: from such a seat the shooter, the mount, what is attached to it, and who sits there. Hitscan, projectiles (which keep the mount they left), the aim's shoulder probe and the camera use it. It goes by a hit zone's owner, and has no limit on how many bodies.
4. Online, for the length of the weapon's step a seated pawn's `WorldTransform` is the place its player saw. A driver's, and the host's, is the vehicle as it stands. A passenger's client takes it as drawn, keeps it for each predicted tick and uses the kept one when the tick is simulated again; the server takes the vehicle's recorded pose at the shot's view time. Nothing new is sent. A vehicle that is not on record then gives no shot, counted in `LagCompensationStats::seats_unseen`.
5. `NetSeat::safe` ends on a seat that may shoot, once the trigger was let go.
6. `HitTrace::through` tells anti-cheat what the shot went through (the vehicle and up to seven others), and its line of sight passes that too. With more on board there is no trace to sample, counted in `LagCompensationStats::untraced`.
7. Whoever has just got out still sits there in what a player sees, and in the past that the server judges the shot in. `LeftSeat` keeps what a pawn left and when, and a shot whose view is older passes them too.
8. `PhysicsWorld::colliders_of` goes by the body's own list, no longer through every collider.

**Tests.** `euc_gameplay_weapons/tests/seats.rs` offline. `euc_gameplay_net/tests/seat_shots.rs`, from a car at 25 m/s at 0 and 50 ms each way and with 2 % loss: every claim `Confirmed` (24 of 24 and 22 of 22), and the place the shot left within 5 cm of the client's; the wheel left for a passenger's seat, a vehicle put elsewhere, the arc's edge with the trigger held, rockets, a late claim after the driver left, a driver who jumps out of the line of fire (six rifle shots and seven rockets hit them on the empty seat without item 7).

**Limits.** The place agrees as well as the view time does. Where netcode moves that (a claim outside the band it believes, or a client's clock that was put forward between the frame on screen and the shot) the place moves with it, by what the car drove meanwhile: 0.1 to 0.5 m in 3 of the 171 shots, all confirmed. Somebody on foot has the same error in their targets. A shot that a client predicts from a seat the server has already moved it out of is judged from the new one. Somebody who got in after the time that the shooter saw is passed, though the shooter saw them outside. One who got out may be hit up to a snapshot before the shooter sees them outside. A driver whose client cannot predict the vehicle, as its model differs, sees none of their own shots, while the server fires them.

**Not in it.** Projectiles with the vehicle's velocity (GAME-81); a turret; shooting from an animal online (GAME-72); a client's kick of the view.

**Ruling and code review.** `reviews/game78-ruling.md`, "GAME-78".

### GAME-81 Projectiles with the vehicle's speed

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | GAME-78 | review |

**Goal.** Filed by `reviews/game78-ruling.md` (answer F). What is thrown or launched from a vehicle's seat can leave with the vehicle's own velocity.

**Change.**
1. `inherits` on `Delivery::Projectile`, from 0 to 1: the share of the seat's velocity that is added to the projectile's own, 0 by default, so that shots go where the reticle is.
2. `seat_velocity` is the seat's, with the vehicle's turn; zero on foot and on a ridden animal.
3. Online each side takes it as the shooter saw it. A client has the vehicle's sent velocity at the time it draws it, and the server the way between two recorded poses at the shot's view time. A tick across which the vehicle was put elsewhere (`RewindBuffer::put_at`) is not one.

**Tests.** `a_grenade_leaves_with_the_vehicles_velocity` (alone; a car that turns, half a share, on foot) and `a_passengers_rockets_have_the_cars_velocity` (50 ms each way, a car with its centre of mass 0.5 m behind its origin: at most 0.08 m/s apart), and the same with the car put 2 m aside in every seventh tick.

**Not in it.** What is fired on foot from a moving platform, or from an animal. An aim that leads for the player.

**Code review.** `reviews/game81-review.md`.

### GAME-82 Items of streamed entities, and dropped items, in saves

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-63, GAME-45 | todo |

**Scope.** Outline, filed by `reviews/saves-batch-ruling.md`; expand before starting. An entity that a
streamed cell owns loses its `Inventory` when the cell unloads: the component is not reflected, so the
cell's delta leaves it out. A chest a player filled comes back as authored. An item dropped by
`InventoryOp::Drop` is not `Persistent`, so a load loses it. To settle when expanding: a reflected form by
string id that a cell's delta can hold, though `ItemId` needs the catalog to be named; which cell takes a
dropped item; and when dropped items are cleared away.

**Spec.** Gameplay-framework Save/load in a streamed world.

### GAME-74 Race starts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | GAME-15, NARR-08, NARR-16, VEH-12 | review |

**Goal.** A race with pawns, vehicles and ridden mounts from one call: placed on the grid, held through the countdown, followed through the course, put out by the rules a game picks, and put back at the last gate. `euc_narrative::challenge` goes on judging the run. Ruling: `reviews/game74-ruling.md`.

**Read first.** `euc_narrative/src/challenge/{system,run,saving,ghost}.rs`; NARR-08's "Still open"; `euc_gameplay/src/{riding,vehicle_seats}.rs` and `respawns` in `plugin.rs`; `euc_vehicles/src/{repair,lod}.rs`.

**Change.**

1. **`euc_narrative/src/race.rs`**, behind a new feature `race`, off by default. It turns on `euc_gameplay/vehicles`, so that a dialogue game links neither `euc_vehicles` nor `euc_env_water` (a row in xtask's `WEB_LEAN`). Nothing in `challenge/` uses physics or vehicles.

```rust
pub enum RaceStart {
    /// Nobody moves before "go".
    Held,
    /// Everybody may; whoever is further than this from the grid slot before "go", along the ground, is out.
    Free { false_start_m: f64 },
}
pub struct RaceRules {
    pub start: RaceStart,              // Held
    pub off_for_s: Option<f64>,        // Some(10.0): out after so long off what one started on
    pub wreck_is_out: bool,            // true
}
pub struct Race;                       // the resource: rules, and by slot the entity, its mount and seat
pub fn start_race(world, run: ChallengeRun, racers: &[Entity], rules: &RaceRules) -> Result<(), RaceError>;
pub fn resume_race(world, racers: &[(Entity, Option<Entity>)], rules: &RaceRules) -> Result<(), RaceError>;
pub fn reset_racer(world, slot: u16) -> Result<(), RaceError>;
pub fn leave_race(world);              // no result
pub fn add_race_systems(world);        // these and add_challenge_system
```

2. **Racers.** `racers[i]` is slot `i`: a pawn, or a vehicle for a computer driver. A pawn that sits on a mount races on it, from a seat that drives. Slots left over are the run's ghosts. `start_race` checks everything first and then places; an error changes nothing. It refuses a run that has ticked or has another tick rate, more racers than slots, a slot that is a ghost's,
   a left-over slot that is none, a missing grid slot, an entity or a mount twice, a pawn in a warped move, anything networked, and what cannot be placed.
3. **Placing.** `euc_gameplay::place_pawn(world, pawn, at, yaw)`, for a pawn and a ridden animal, is what `gameplay.respawn` does, bit for bit. `euc_vehicles::place_vehicles(world, &[(vehicle, at, yaw)], also_moving)` puts all or none: on their springs, or their hulls on the water, at rest, with their damage as it is, drawn as a cut.
   It is `repair.rs`' `standing` for a place that is asked for. Nothing that moves is in the way of the others where it stood; where they come to stand they are tested by their turned boxes. Refused: on a path, exploded, a wheel lost, no ground, no room. The grid's height is the ground's; up to 2 m off is found.
   Whoever sits on a mount that is moved is seated again there at once, without an ease or a lean.
4. **Held**, while the run is in its countdown and the racer still races. `race.hold`, between `gameplay.controllers` and `gameplay.riders`: a pawn's `PawnInput` keeps only its look. A `use` that is held at "go" stays masked until it was let go. `race.hold_vehicles`, after `gameplay.vehicle_seats` and `gameplay.warped_starts` and before `vehicles.lod`:
   brake and handbrake on, no throttle, steering and `assists_override` as asked; gears and clutch only for a manual. A driver that writes its input every tick drives off at "go".
5. **Followed.** `race.follow`: after `physics.sync_out`, `vehicles.telemetry`, `vehicles.damage` and `gameplay.respawn`, before `narrative.challenge` and `gameplay.saves`. It writes each `Racer`'s position, that of what the racer started on, and puts out by name: `race.false_start`, `race.wreck` (its vehicle exploded or is gone, its mount died),
   `race.left` (off it for longer than `off_for_s`; on again in time counts from nothing) and `race.gone` (the racer itself is no more, whatever the rules). A respawn is a jump and takes no gate. `add_challenge_system` now runs after `physics.sync_out` in every world that has both, so a game that added it earlier gets this tick's positions and not last tick's.
6. **Back at the last gate.** `ChallengeRun` gains `last_gate(slot)`, the end of its route, `is_ghost(slot)`, and `moved(slot, position)`: the racer's next segment starts there, nothing is taken on the way, and its leash starts anew. A ghost that is recorded keeps the moves (its bytes are version 2 only then).
   `reset_racer` puts the racer 0.5 m or more past the last gate it took, on the ground, facing as a plane gate does or towards the next gate; where there is no ground or room, 3 m and 6 m to either side, then at the gate before it, and at last on its grid slot; else `NoRoom`. A fallen bike stands up by it; nothing is repaired.
   A rider who is off is seated again in the seat they had, without the climb. The clock and the gates taken stay.
7. **Loads.** `resume_race` after a load says who races on what, since a save does not. The run goes on as it was; a vehicle goes on from rest, and the time off starts from nothing.
8. **Guide.** A new page `docs/guide/races.md`, in the guide's index and the `make-a-game` skill's list.

**Tests.** `euc_narrative/tests/race.rs`, on physics; `euc_vehicles/tests/place.rs`; more in `tests/challenge.rs` and `tests/challenge_ghost.rs`.

| What | Bound |
|---|---|
| Every example land vehicle placed on level ground, along and across a 10 % slope, from asleep, Reduced and its side | at rest, and with its brakes on within 2 cm of there 3 s later |
| No ground; over a wall; two that would overlap; the last of three refused | refused, nothing moved |
| A boat on still water | afloat, within 5 cm |
| Eight on a grid: cars, bikes, one on foot, one on a mount; two change places | each on its slot, facing its yaw; riders in their seats, one camera cut, no lean |
| 3 s countdown with throttle, stick and `use` held; a computer driver that writes late; an automatic with the brake held; a manual | nobody moves 5 cm; all still seated 10 ticks after "go"; the car goes forward within a tick of one that was never held |
| Free start | 0.5 m too far is out as `race.false_start`; one that stands is not, whatever its height |
| Two computer drivers over a course | placed in the order they drove; the result's bytes the same on 0, 1, 4 and 14 workers and in either plugin order |
| Wreck; despawned vehicle; despawned racer; off for 9 s and on again; off for 11 s | out; out; out; racing; out; the last one out in the countdown ends the run |
| Reset: in a lap, with one gate, at a branch, in any order, over a gap, on a taken place, before the first gate | no gate on the way, the next still counts |
| A respawn in a race | no gate on the way |
| A ghost of a run with two resets | the same splits; damaged version 2 bytes never panic |
| Saved between a reset and the next tick; in the countdown | `resume_race` goes on |
| Bad calls | each error; nothing changed |

**Not in it.** Races over the network (GAME-73 first, then P6's sessions). Ghost cars drawn. Revving on the line: a held vehicle has no throttle; a game that wants it uses `Free`. AI drivers: the game writes `VehicleInput`, by `pursue` or its own. Repairs at a reset. The countdown's UI and sound: `ChallengeEvent`s. Boats are held by having no throttle, so a current may carry them.

**Built (review).** As above. Decided while building:

- A `Respawned` event is read a tick late, and by then the run has judged the jump. `race.before_respawn`, just before `gameplay.respawn`, notes where the racers are, and `race.follow` takes any difference as a jump.
- `seat_at_once` and `may_sit` in `euc_gameplay::riding` seat a rider without a climb; `standing_place` finds the ground for a pawn. `RaceError::NoSystems` for a world without `add_race_systems`.
- One on foot is off when it rides anything, by the same `off_for_s`.
- A pawn on the grid is tested against the outlines of whoever else goes there; vehicles by `place_vehicles`.
- NARR-08 fixed: with a single round gate, one pass could close two laps, as the point on its rim counted as outside again. A segment takes a gate at most once.
- `place_vehicles` refuses a place whose wheels' ground is more than 0.5 m from that under the middle (a roof, a ledge), and never takes another vehicle or a loose body for ground when it looks from above.
- The row is in `WEB_LEAN`: `LEAN` refuses a crate whose dev-dependency on itself turns features on, as this one's has since NARR-16. The two resolve the same here.
- On a 10 % slope the bicycle and the truck settle up to 2.2 cm, so the bound there is 2.5 cm.

**Spec.** Item 1, win conditions; NARR-08's "Still open"; evolution path v1 (P4).

### GAME-75 Free camera and photo mode

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | GAME-12, GAME-23 | review |

**Goal.** Split from GAME-15. The player stops a single-player game and flies a camera round it, out of walls and inside a range the game gives; a HUD hides by a resource. Ruling: `reviews/game75-ruling.md`.

**Change.**

1. **`TimeFlow::pause`, `resume`, `paused`** (`euc_kernel`). `set_speed(0, 0)` waits for a slow motion that runs and overwrites the game's own speed; a pause holds everything where it is. A flow held at real time refuses it.
2. **`euc_gameplay_camera/src/free.rs`.** `FreeCamera`, `FreeCameraParams`, `FreeCameraRange` (sphere or box), `FreeCameraInput`. Each target is put in the range before the sweep to it. In a contact it moves only along or out, in pieces of a quarter of its radius that a ray looks ahead of, at most a radius a frame; with its middle in a solid it stays. GAME-77 flies the same one.
3. **`euc_gameplay/src/photo.rs`.** `add_photo_camera` at set-up, `open_photo_mode`, `update_photo_mode`, `close_photo_mode`, `PhotoMode`, `PhotoError`. A paused world runs no tick, so it lets the arbiter choose itself, at a `dt` of 0, and cuts whatever the game's blends are (`ViewArbiter::cut`). From first person it leaves out the pawn, what that sits in, and the hit zones round its eye.
4. **`anim_lod.rs`.** A camera of kind `Photo` is never animation's viewer: it is made before the player's and would be the first.
5. **Guide.** "Photo mode" in `camera-3d.md`; pausing in `time.md`.

**Acceptance.**
- [x] Never in a wall or out of its range over 8,000 seeded frames; out of what its ball starts in, and not through a wall behind that.
- [x] The same world, and the same later entity ids, with a photo taken and without.
- [x] One cut in, one out; it flies with no tick run, under `Tick` and `Frame`.
- [x] Every refusal by name, with nothing changed.
- [x] Numbers instead of camera pictures, as in GAME-12 and GAME-23.

**Not in it.** A picture file from a running game, filters, depth of field, poses, touch controls, photos online.

**Spec.** Item 25; evolution path v1 (P4).

### GAME-77 Replay viewer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | GAME-75, REPL-27 | review |

**Goal.** Split from GAME-75. Follows a chosen entity, or flies GAME-75's camera, over a `ReplayPlayer`, with seek, pause and step. Gate: a replay seek test. Ruling: `reviews/game77-ruling.md`.

**Change.**

1. **`euc_gameplay_replay`**, a new crate (L4, client): `ReplayViewer`, `ReplayLook`, `ReplayViewError`, `LANDING_TICKS`. The other gameplay crates stay net-free. The camera is an entity of kind `Replay`; each change between following and flying makes a new one, so nothing of the old rig's easing is left and the arbiter counts the one cut.
2. **Time is ticks.** `ticks(due)` gives what the app steps: 0 while paused and at the end; two for a seek, the player held after the first; a step on plays, a step back seeks.
3. **`euc_replication`.** `ReplayReader::last_tick`, since a file may leave tick numbers out; `ReplayPlayer::reader_mut`; playback clears the RPC inboxes at each tick, which grew without end before.
4. **`euc_physics`.** `QueryFilter::static_only`.
5. **`euc_gameplay`.** `FramePresenter::present_looking`, the look given for a rig by its entity.
6. **`euc_gameplay_net`.** `follow_pawns` and the vehicles' follow snap an entity whose `NetTeleport` changed, where nothing else draws it (netcode does that for a live client's). `harness::{record_replay, Playback}`.
7. **Guide.** `docs/guide/replays.md`.

**Acceptance.**
- [x] After a seek, on, back, paused and playing, the replicated state is bit for bit what playing to there gave; every pawn and car is drawn within 1 mm of it, and the camera frames the same point.
- [x] One tick does not land a rider and two do.
- [x] A paused world's snapshot and view do not change; a step is one tick; the ends hold.
- [x] The same id over a seek; the view holds while it is not there.
- [x] One cut for a seek and for a jump in the file, and no other.
- [x] The flying camera is stopped by the ground and not by a car.
- [x] A damaged file pauses, says why, and plays on elsewhere.
- [x] No allocation in a frame of `update`.

**Not in it.** Kill-cams in a match (a second world); a picture or film file; a drawn time line; playing backwards; a view through a player's eyes.

**Spec.** Item 25; evolution path v1 (P4m).

### GAME-79 Recording without a server

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-77, REPL-09 | review |

**Goal.** A race against bots, or any match with no network, can be watched again with `ReplayViewer`. The game plays
exactly as it would without the recording.

**Read first.** `reviews/next2-ruling.md`, `reviews/game77-ruling.md`, `docs/guide/replays.md`; `euc_replication`'s
`src/server/record.rs` and `src/plugin.rs`; `euc_gameplay_net`'s `publish_rigs` and `publish_mirrors` in
`src/plugin.rs`, `publish` in `src/vehicle.rs`, `sync_pawn` in `src/ride.rs`; `euc_gameplay_replay`'s `tests/scene`.

**Change.**

| File | Change |
|---|---|
| `euc_replication` `src/recorder.rs` (new), `src/lib.rs` | `ReplicationRecorder` and `RecorderPlugin`. |
| `euc_gameplay_net` `src/session_record.rs` (new), `src/lib.rs` | `SessionRecordPlugin`, `record_pawn`, `record_vehicle`. |
| `euc_gameplay_net` `src/plugin.rs`, `src/vehicle.rs`, `src/ride.rs` | What both use is made shared; no behaviour changes. |
| `euc_gameplay_replay` `tests/session.rs` (new) | The tests that watch. |
| `euc_gameplay_net` `tests/session_record.rs`, `tests/bench_session_record.rs` (new) | The others, below. |
| Docs | Below, under Changes elsewhere. |

**API.**

```rust
// euc_replication

/// Records a world that has no network. Nothing is sent and nobody can connect.
pub struct ReplicationRecorder { /* a ReplicationServer, and an endpoint that nobody polls */ }

impl ReplicationRecorder {
    pub fn new(registry: Arc<ReplicationRegistry>, config: &ReplicationConfig) -> Result<Self, ReplicationError>;
    /// As [`ReplicationServer::start_replay`]. The file begins with the next tick.
    pub fn start(&mut self, desc: ReplayDesc, out: ReplayOut) -> Result<(), ReplicationError>;
    /// The world as it stands at the end of `tick`. Does nothing while no recording runs.
    pub fn record(&mut self, world: &mut World, tick: u64) -> Result<(), ReplicationError>;
    // is_recording, status and finish: as the server's.
}

/// Records at the end of every `Tick`, and finishes the file when the app exits.
pub struct RecorderPlugin { /* the world, the recorder */ }

impl RecorderPlugin {
    pub fn new(world: Arc<Mutex<World>>, recorder: ReplicationRecorder) -> Self;
    pub fn recorder(&self) -> Arc<Mutex<ReplicationRecorder>>;
}

// euc_gameplay_net

/// Lets a game without a network be recorded. It changes nothing that the game reads.
pub struct SessionRecordPlugin;

impl SessionRecordPlugin {
    /// The same registration as a networked game's, vehicles included, so the viewer's world needs no other.
    pub fn register_replication(builder: &mut ReplicationRegistryBuilder) -> Result<(), RegistryError>;
    /// Refused in a world that has `GameplayNetPlugin`: its server records by itself.
    pub fn install(&self, world: &mut World) -> Result<(), SessionRecordError>;
}

/// From now on `pawn` is in what is recorded. `None` for an entity that is no pawn.
pub fn record_pawn(world: &mut World, pawn: Entity, class: NetClass) -> Option<()>;
pub fn record_vehicle(world: &mut World, vehicle: Entity, class: NetClass) -> Option<()>;
/// Takes it out again. In the file it is gone from here on.
pub fn stop_recording(world: &mut World, entity: Entity);
```

**Steps.**

1. **The recorder.** `ReplicationRecorder` makes a loopback endpoint with `replication_channels` and passes it to
   `send`, which has no clients. `RecorderPlugin` runs in `FramePhase::Tick`, after the game's schedule and every other
   engine callback of that phase. It has no dependency on the transport plugin.
2. **Idle.** While nothing is recorded `record` returns at once, and the mirrors are not written: the system asks a
   resource that `start` and `finish` set through the plugin. The first tick of a recording writes every mirror before
   it is gathered.
3. **Pawns.** `record_pawn` puts on the mirrors, `NetTeleport`, `NetSeat` and `NetReplicate`. It adds no `AimRig` and no
   `ExternalStep`; a pawn without a rig is recorded with the default. Each tick the mirrors follow, as
   `publish_rigs` does for a pawn that nobody owns, each written only when it changed.
4. **Vehicles.** `record_vehicle` puts on `NetVehicle`, `NetVehicleShown`, `NetTeleport` and `NetReplicate`, and no
   `NetworkedSeats`. Each tick: place, model, damage, and at 15 Hz what others see. No wheels and no rules.
5. **Seats.** A seat's change is written as `sync_pawn` writes it, without `LeftSeat`, owners or marks on the vehicle.
   A pawn in a vehicle that has no name yet is recorded on foot until the next tick.
6. **Order.** One system after `RESPAWN`, the vehicles' damage and the second pass over seats. State its reads, and
   check that a world without `GameplayPlugin` or vehicles still builds its schedule.
7. **Ending.** Time `finish`. If it holds the tick for more than 2 ms in the container, let a thread wait for the
   writer and give the result by `status`.
8. The bench, the guide with a whole example, the docs.

**Tests** (each control must fail if the rule is taken out).

| Test | Shows | Control |
|---|---|---|
| `a_game_plays_the_same_while_it_is_recorded` | Two worlds, one input, 1,200 ticks with root motion, seats, a crash, a respawn, a car that comes and one that goes: physics' state hash and every gameplay component equal at each tick | The same world with `GameplayNetPlugin`'s server side differs |
| `a_race_without_a_network_can_be_watched` | Eight cars and their drivers: each within 1 cm of where the game had it, at every tick and after seeks both ways | |
| `every_tick_is_in_the_file` | At 30 frames a second with 60 ticks, and in a frame of four ticks | Recorded in `NetSend` |
| `jumps_are_cut` | A respawn, a placed car and a placed pawn, without tick interpolation: one cut each, and none in a fast drive | No distance rule |
| `getting_in_and_out_is_seen` | Both seats, a change of seat, a vehicle made the same tick | |
| `a_games_own_component_is_recorded` | A car's number, with nothing but its registration | |
| `a_second_recording_starts_clean` | Two files a minute apart, somebody gone and somebody new between them; both play | A new server each time |
| `a_save_does_not_see_the_recording` | The save's bytes are equal with and without | |
| `a_networked_world_is_refused` | `install` says to use the server | |
| `nothing_is_done_while_nothing_is_recorded` | No mirror is written, no allocation | |
| `a_recorded_tick_allocates_nothing` | Once warm, keyframes aside | |

If `a_save_does_not_see_the_recording` fails, the mirrors are kept out of saves where saves choose their components.
Do not change the save format.

**Bench.** `bench_session_record`: what recording adds to a tick with 16 driven cars, their drivers, 40 pawns on
foot and 40 registered component types. Mirrors, gather and encoding together. Target 0.15 ms, limit 0.4 ms. I chose
both from `bench_replay_append`, 0.06 ms for 150 pawns without the mirrors; nobody has measured this.
If the limit is missed, bring the breakdown. Print also the worst tick, a keyframe's, and the size of a minute's file.

**Settings.** `repl.replay.enabled` is the server's and is not read here: a game starts its recording itself.
`headroom_s` and the ring come by `ReplicationConfig`. **Goldens.** None.

**Done when.** The tests pass, the bench is under its limit in release, `docs/guide/replays.md` has the example, and
`cargo run -p xtask -- ci --affected --test-jobs 4` passes.

**Review.** Look above all at the first test, and whether its scene really has each thing that the server side changes;
at the list of components that `record_pawn` and `record_vehicle` insert; at what an idle recorder costs.

**Not in it.** Shots, tracers and effects, and weapons in hand: these need gameplay's weapons mirrored without
prediction, a package of its own when a game asks. Pawns on foot past 1,024 m and vehicles past 8,192 m from the
origin: they are recorded at that edge. Warn once for a pawn too, and put both numbers in the guide.
Browser builds, whose recording cannot start: `start` must say so and not only a log line. Kill-cams.
Watching while the same world plays on.

**Spec.** Item 25; evolution path v1 (P4m).

**Built.** As written, with these differences and results:

- `ReplicationRecorder` has a `begin_tick` too, called before the game's part of a tick. It sets the world's
  `Recording` resource, by which the mirrors' system knows that the tick is recorded and which it is. A file started
  in the middle of a tick begins with the next.
- In a file's first tick `begin_tick` also gives what is to be recorded its `NetId`, so that the first tick shows
  everybody in their seats. A vehicle made during a tick has its name from the next on, and whoever sits in it is on
  foot where their seat is until then.
- `NetPawnMotion` is not put on: only a pawn's owner is sent it, so no file has it. The other mirrors are.
- Getting out of a vehicle is stamped as a jump, as a server stamps it.
- A pawn whose vehicle is despawned during the tick, before `SESSION_RECORD`, is on foot at its seat's place in that
  tick, with a cut. A server waits a tick there. One despawned later in the tick is a known limit: when that tick is a
  keyframe's (one in 600), the file has the pawn on foot where it got in.
- The system is ordered after `race.follow`, by name, and before `anim.evaluate`: a race declares that it writes
  places after the respawns, and mounts and sockets write them after that.
- The vehicles' agreement hash is looked up without taking its resource out of the world, on servers too: that
  allocated for each vehicle in each tick.
- `bench_session_record`, release, in a cloud container and not on the reference machine: 0.145 ms a tick (median of
  three runs; a fourth gave 0.156), 0.04 of it the mirrors. The target is 0.15, so there is no margin; the limit is
  0.4. The worst tick took 0.27 to 0.39 ms, a keyframe's 0.22. A minute's file is 3.0 MB. `finish` takes 0.7 ms with
  the file in memory, under the 2 ms of step 7, so it waits for the writer. The bench checks at its end that every car
  is on the floor, moving, with its driver.
- `a_save_does_not_see_the_recording` passed as it was.

**Rulings.** `reviews/next2-ruling.md`; code review `reviews/game79-review.md`, with the budget row and its baseline entry.

### GAME-84 Races, weapons and vehicles in one world

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | GAME-73, GAME-74 | review |

**Goal.** A world with vehicles, weapons and races, networked or not, builds its schedule, whichever plugin comes
first.

**Found** reviewing GAME-79 (`reviews/game79-review.md`), then shown by a test. A Deterministic world, which is the
default, refuses two systems that write the same with no order between them, and panics at its first tick. Refused
were:

- `VehiclesPlugin` with `WeaponsPlugin` and no network, race or not: `gameplay.weapons` had no order against
  `vehicles.telemetry` and `vehicles.damage`.
- A race with `WeaponsPlugin`: `race.follow` and `gameplay.weapon_loudness`.
- `VehiclesPlugin` with `GameplayNetPlugin` and no `NetVehiclePlugin`, race or not: `publish_rigs` and
  `publish_interest` on a server, `follow_pawns` on a client, and the vehicles' systems.
- A race with `GameplayNetPlugin`, on either side: `race.hold_vehicles` and what hands over or follows pawns and
  vehicles before the step; on a server also `race.before_respawn` and `race.follow` against the records around the
  respawns.

**Change.** `euc_gameplay::order` holds the names of the systems that weapons and races add; those crates re-export
them. `GameplayPlugin`'s own chain has them in the one order of the tick, and `euc_gameplay_net`'s chains have them,
and the vehicles', among its systems. `race.before_respawn` goes before a server's `record_before_respawn`, so that
nothing but the respawns stands between its two records; `race.follow`, which moves nobody, goes after them and before
the noises.

**Tests.** `euc_gameplay_net/tests/race_order.rs`. Eleven sets of plugins (weapons, a recorder, a server and a client
with and without `NetVehiclePlugin`), each without races, with them installed first, and last: each builds and runs
its schedule, has every system it should, and in the order above. A server's world holds a race of a car that is not
networked: grid, countdown, "go" and a reset.

**Built.** As above. What it can change in a game that ran before:

- One that got round the refusal with a chain of its own the other way, such as weapons before `vehicles.telemetry`,
  now has a cycle and panics, naming both. The cure is to take its chain out.
- A world on the parallel executor was never refused, so its order may change: weapons now always see the vehicles'
  damage of the same tick.

**Not in it.** Races of networked racers, which GAME-74 leaves to P6. `start_race` refuses pawns that somebody owns
and networked vehicles (`RaceError::Networked`). It lets in a networked pawn without an owner, such as a bot on foot;
that race works on the server, but nothing tells clients to cut when the grid or a reset places the pawn.

**Review.** `reviews/game84-review.md`.

### GAME-85 Weapon lookups that do not grow with the players

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | GAME-38 | review |


**Goal.** The networked weapon step costs each player the same however many players there are.

**Found** reading the step with a hundred players in mind: whose a weapon is, and which weapon is in a slot, were each
found by going through every pawn or every weapon, for every weapon on every tick.

**Change.** `Weapon::owner` answers the first when its `NetId` is the one named. The second comes from an index of
weapons by owner and slot, filled once a tick into lists that are kept, so a steady tick allocates nothing for it.

**Tests.** The weapon suites in `euc_gameplay_net/tests` are unchanged and pass. The crowd bench (VER-81) has the cost.

**Settings.** None.

**Done when.** No loop over all weapons or pawns is left inside the per-weapon step.

**Built.** As above.

**Review.** No behaviour changes.

### GAME-86 A swing hits what the attacker sees

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | GAME-39, NETC-07 | review |


**Goal.** With a 100 ms round trip, a stab at somebody running past hits whom it was seen to hit, and is seen and heard at
once.

**Read first.** Module specs: projectiles and melee (GAME-09), predicted swings (GAME-39); prediction and lag
compensation, "Lag compensation" and the open question on melee, which names this behaviour as v1's.

**Found.** The server swept a swing in the live world. A runner at 5 m/s is drawn about a metre from where the server has
them, more than a blade's width, so a clean stab missed and a stab at empty ground hit. The client showed nothing until the
server had answered. One target was hit a tick, at most four a swing, and no game could change it.

**Change.**

- **The attacker's view.** While a client's swing is open, the server sweeps it each tick in the world rewound to what
  that client drew on that tick, by the same rule, cap (`netcode.server_rewind_ms`) and history as a hitscan
  shot. What is not rewound, the level, is met live. A server's own players and bots swing in the live world.
- **The cover rule** (`netcode.cover_grace_ms`) holds for swings. Somebody long behind a wall is met and not hurt.
- **Shown at once.** On a tick's first prediction the client sweeps the same blade through the bodies as it draws them and
  sends a `ShotImpact` with no `target`, as a predicted projectile does: for a sound or an effect. It hurts nobody and is
  never repeated when the tick is simulated again. `HitConfirmed` is still the server's word.
- **How many.** `Delivery::Melee { max_targets }`, 1 to 16, 4 when left out. All that the blade meets on one tick are
  hit on that tick, nearest first. The first thing that takes no damage stops that tick's
  sweep, not the swing: a later tick of the window sweeps again. It is reported once a swing.

**API.** `Delivery::Melee::max_targets`, `MAX_SWING_TARGETS`, `SwingHits` (`Unswept`, `Damage`, `Cosmetic`),
`swing_is_open`; `run_swing` takes a `SwingHits` for its flag.

**Tests.** `euc_gameplay_net/tests/melee_view.rs`, over a 100 ms round trip: an attacker and two people running from side to
side in front of it. Swing for swing the client shows whom the server hits, and earlier; `max_targets: 1` stops in
the nearer; a wall stops a swing and is struck once. Without the rewind the first two fail. `cover.rs`,
`a_swing_at_a_target_long_in_cover_does_no_damage`. The crowd test holds a crowd to four in five as shown.

**Settings.** None new.

**Done when.** The tests pass, and the older melee tests pass unchanged.

**Built.** As above. In the crowd scene at 100 players the server gave 498 of 582 hits shown (86%), and 31 that were not. The rest
is the attacker's own position, not the target's: see NETC-63. This is not the 99% that the README asks of shots, and does
not show that met. Swings are not counted in the shot statistics anti-cheat reads. A swing still goes along the look
from the eye, not to what an over-the-shoulder reticle covers.

**Review.** `reviews/crowd-ruling.md`.

### GAME-76 Blind feel tests: motorbike and mount

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | GAME-15 | todo |

**Scope.** Split from GAME-15 (`reviews/veh10-ruling.md`, A; `reviews/input10-ruling.md`, B). People ride the P4 motorbike and `riding`'s mount without being told what changed: at least 4 of 5 each. What an agent can do is the course, the build and the form; the riding takes people. It may move INPUT-10's three defaults.

### GAME-16 Saves with cell deltas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-13 | review |

**Goal.** World-state saves in a streamed world are complete and gated: the file is compressed,
every schema and container format a build reads is pinned by a checked-in corpus, every saved
part round-trips, and saves taken while cells stream load back as they were. Expanded from the
outline (Scope: "World-state saves with world partition's cell deltas. Gate: round trip,
migration corpus, stress") on 2026-12-18 against `main` at `49a8789`. The cell deltas themselves
were built by GAME-45 (done); scope and format ruled by the Decision Maker
(`reviews/p5/game16-ruling.md`).

**Read first.** Module spec: "Save/load in a streamed world", Data formats (`.msav`), Testing
(Save/load, Save stress), Human review required. GAME-31, GAME-43 and GAME-45 above.
`euc_gameplay/src/save.rs`, `tests/save_cells.rs`, `tests/fuzz.rs`; `euc_compress`
(`compress_zstd`, `zstd_frame_content_size`, `BlockDecoder`, the 128 KiB window limit).

**Change.** `euc_gameplay`: `src/save.rs` (format 2), `src/lib.rs` (exports), `Cargo.toml`
(`euc_compress`); tests `tests/save_format.rs` (new), `tests/save_roundtrip.rs` (new),
`tests/save_cells.rs` (the stress test), `tests/fuzz.rs`; the corpus `tests/save_corpus/`. The
module spec, `progress.md`, the ruling.

**API.**

```rust
pub const SAVE_FORMAT: u16 = 2;                       // was 1
pub const SAVE_CHUNK: usize = 64 * 1024;              // payload bytes per frame
pub const MAX_SAVE_PAYLOAD: u64 = 256 * 1024 * 1024;  // decoded-size cap
impl SaveCodec { pub fn encode_payload(&self, schema: u32, payload: &[u8]) -> Result<Vec<u8>, SaveError>; } // now writes format 2
```

**Format 2.** The header as before (magic, format, schema, stored length), then the decoded
length (`u64`), a table of each frame's stored length (`u32`), the frames (the JSON payload cut
into 64 KiB chunks, each one zstd frame at level 3 through `euc_compress`), then blake3 over every
byte before it. The hash is checked first; the decoded length is capped at 256 MiB; every frame
must state its chunk's size (64 KiB, the last the rest) and the table must add up to the frames
before anything is allocated. Anything else is `SaveError::Corrupt`. Format 1 (the JSON stored as
it is) still loads; nothing writes it. `SAVE_SCHEMA` stays 4.

**Tests.** `tests/save_format.rs`: `format_2_writes_one_frame_per_chunk_and_reads_back`,
`format_1_still_loads`, `the_hash_is_checked_before_anything_is_decompressed`,
`a_damaged_frame_table_or_frame_is_refused_as_corrupt` (over the cap, a table cut short, a
shorter decoded length, a sum that does not add up, swapped lengths, a frame cut short, a short
chunk in front of another), `the_corpus_holds_a_file_for_every_schema_and_format` (the guard: a
rise in `SAVE_SCHEMA` or `SAVE_FORMAT` without a corpus file fails; `EUC_BLESS=1` writes a missing
one) and `every_corpus_file_loads_to_what_it_should` (each file against its `.expected.json`,
and saved and loaded again unchanged). `tests/save_roundtrip.rs`:
`every_saved_part_round_trips_through_a_file_and_a_fresh_world` (300 seeded worlds of authored
and minted persistent entities with transforms, movement and respawn points, tombstones and a
participant's blob; captured, written, read, restored into a fresh world and captured again:
equal saves and equal bytes). `tests/save_cells.rs` (feature `world`, run by the existing
pre-merge step): `saves_taken_while_cells_stream_load_back_as_they_were` (120 seeded steps of a
player wandering between two cells, with edits and destroys on live cells and a save every third
step, some with a cell part-way through streaming; each save loads into a fresh world and
partition and, once both cells have streamed back, holds each prop as it was). `tests/fuzz.rs`:
format-1 seeds (so mutations reach the JSON and the migrations) and a three-frame format-2 seed;
the target's allocation bound is 8,192 per input byte (a valid file decodes to under 5,100 times
its length).

**Settings.** None change.

**Done when.** `cargo test -p euc_gameplay`, `cargo test -p euc_gameplay --features world --test
save_cells` and `cargo run -p xtask -- ci` pass.

**Review.** Nothing allocates the stated decoded size before every frame has stated its chunk's
size. No corpus file is rewritten by `EUC_BLESS`. zstd is reached only through `euc_compress`.

**Built (review).** As above. Choices made here and by the ruling:
- **Chunked frames, not one frame.** `euc_compress` refuses frames whose window is over 128 KiB,
  so one level-3 frame of a payload of a few MB would not decode; 64 KiB chunks, as `.mpak` uses,
  keep the window small and let the background-saves WP compress chunks on jobs.
- **One compressed payload, not the spec's zstd sections.** Per-section compression comes with
  the reflect-binary payload (GAME-61).
- **The corpus starts hand-written.** There are no releases, so schemas 1 to 4 in format 1 are
  built by hand from what each earlier build wrote, and schema 4 in format 2 by this build. Each
  future rise in `SAVE_SCHEMA` or `SAVE_FORMAT` adds a file written by the build that made it.
- **Stress is correctness only.** The spec's "no hitch > 2 ms" half needs the save off the main
  thread (GAME-60). Every load is into a fresh world and partition (GAME-45).
- **The round trip covers what a pawn save holds.** A rider's seat (`RideSave`) needs mounts and
  is covered by ANIM-25's tests; cell content round-trips in `tests/save_cells.rs`.

Still open:
- Person check (delegated, Decision Maker, 2026-12-18): met, `reviews/p5/game16-ruling.md` 2.
  The save format change ("Save format and migration changes", Human review required): format 2,
  level 3, 64 KiB chunks, the 256 MiB cap.
- The eucalyptus MCP server did not connect, so the board was not updated.

**Spec.** Task slicing step 8.

### GAME-17 Inventory, items and loot

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | GAME-10 | review |

**Goal.** Items as data, slot inventories changed only by atomic transactions, and seeded loot
tables, so a game can pick up, carry, equip, drop and use items and roll loot that replays the
same, with items never duplicated or lost. Expanded from the outline (Scope: "Items, inventory,
loot tables. Gate: conservation property test") on 2026-12-18 against `main` at `49a8789`; shape
ruled by the Decision Maker (`reviews/p5/game17-ruling.md`).

**Read first.** Module spec: What to build 13 and 14, Inventory transactions, Public API sketch
(Inventory and items), Data formats, Testing (inventory conservation, loot χ²), invariants 2 and
5, Agent surface, GAMEPLAY-D7. GAME-10 (`Carried`, `InteractAction::Pickup`, `in_reach`,
`has_required`); weapons' ammo from `Carried`.

**Change.** `euc_gameplay`: `src/inventory.rs` and `src/loot.rs` (new), `src/interaction.rs`
(pickups into an `Inventory`, the shared `usable` check, the transaction queue after use
requests), `src/scenario.rs` (`validate_gameplay_assets` for the three kinds),
`src/agent_surface.rs` (`gameplay_simulate_loot`), `src/lib.rs`; `tests/inventory.rs` (new);
`euc_engine_mcp_client/catalogue.json` regenerated. Docs: the module spec, `progress.md`,
`docs/guide/items.md` (new) and the guide index, `docs/what-to-use.md`, `docs/agents.md`, the
make-a-game skill's description, the ruling.

**API.**

```rust
pub const ITEM_EXTENSION: &str = ".item.ron";  pub const INVENTORY_LAYOUT_EXTENSION: &str = ".inventory.ron";
pub const LOOT_EXTENSION: &str = ".loot.ron";  pub const MAX_LOOT_DEPTH: usize = 8;  pub const MAX_LOOT_ROLLS: u32 = 64;
pub const DROP_RANGE_M: f32 = 2.5;             pub const DROP_PROMPT: LocKey;
pub struct ItemDef { pub id: String, pub name: LocKey, pub category: Option<String>, pub max_stack: u32,
    pub weight_kg: f32, pub equip: Option<String> }            // from_ron, validate
pub struct ItemId(pub u32);                                    // runtime only
pub struct ItemCatalog;  // Resource: new(Vec<ItemDef>), id(&str), def, weight_g, defs, len, content_hash
pub enum SlotKind { General, Equipment(String) }
pub struct InventoryLayout { pub name: String, pub slots: Vec<SlotKind>, pub max_weight_kg: Option<f32> }
pub struct Stack { pub item: ItemId, pub count: u32 }
pub struct Inventory;    // Component: new(Arc<InventoryLayout>), layout, slots, slot, count, weight_g
pub enum InventoryOp { Move { from, to, count }, Split { from, to, count }, Equip { from, to },
    Drop { slot, count }, Consume { slot, count }, Pickup { source: Entity } }
pub struct InventoryTxn { pub txn_id: u32, pub ops: Vec<InventoryOp> }   // MAX_OPS = 16
pub enum InventoryError { NoInventory, NoCatalog, TooManyOps, BadSlot, EmptySlot, BadCount, NoRoom,
    WrongSlot, OutOfReach, NothingTaken, UnknownItem, NoPlace }
pub struct TxnApplied { pub dropped: Vec<Entity>, pub picked_up: Vec<(ItemId, u32)>, pub consumed: Vec<(ItemId, u32)> }
pub struct InventoryTxnResult { owner, txn_id, result }   // events
pub struct ItemEquipped { owner, slot, item }  pub struct ItemConsumed { owner, item, count }
pub fn apply_txn(&mut World, Entity, &InventoryTxn) -> Result<TxnApplied, InventoryError>;
pub fn submit_txn(&mut World, Entity, InventoryTxn);  pub fn apply_queued_txns(&mut World);
pub fn give(&mut World, Entity, &str, u32) -> Result<u32, InventoryError>;   // and take
pub enum LootKind { Item { id, min, max }, Table(String), Nothing }
pub struct LootEntryDef { pub weight: u32, pub kind: LootKind, pub rarity: u8, pub required_tags: Vec<String> }
pub struct LootTableDef { pub id: String, pub rolls: (u32, u32), pub entries: Vec<LootEntryDef> }
pub struct LootTables;   // Resource: new(Vec<LootTableDef>, &ItemCatalog), table(&str), roll(..)
pub struct LootCtx<'a> { pub tags: Option<&'a TagSet>, pub registry: Option<&'a TagRegistry> }
pub struct LootDrop { pub item: ItemId, pub count: u32, pub rarity: u8 }
pub fn loot_rng(world_seed: u64, container: EntityGuid, roll_index: u64) -> Rng;
pub fn simulate_loot(&LootTables, &ItemCatalog, table: usize, rolls: u32, seed: u64) -> BTreeMap<String, u64>;
```

**Tests.** `tests/inventory.rs`: `give_stacks_then_fills_general_slots_within_weight`,
`weight_capacity_is_exact_in_grams`, `a_transaction_is_all_or_nothing`,
`equip_needs_a_matching_slot_and_sends_an_event`, `consume_removes_and_tells_the_game`,
`pickups_need_reach_and_leave_what_does_not_fit`,
`using_a_pickup_fills_the_inventory_and_queued_txns_run_in_owner_order`, the gate
`random_transactions_conserve_items_and_respect_limits` (500 seeded worlds × 100 transactions of
one to four random ops, with gives and takes between: the owner's inventory plus every pickup
holds exactly what was there plus gives less takes and consumes; no stack past `max_stack`, no
wrong item in an equipment slot, no weight past capacity; a refused transaction changes neither
the inventory nor any pickup; over 10,000 applied and 10,000 refused),
`loot_tables_are_checked_against_items_and_each_other`, `loot_rolls_follow_the_declared_weights`
(1M rolls, χ² < 11.345 for 3 degrees of freedom, through a nested table),
`loot_is_the_same_for_the_same_container_and_roll` (and required tags, rarity),
`gameplay_assets_include_items_layouts_and_loot`. Unit: the catalog's sorting, ids and hash;
items and layouts from RON; `simulate_loot_rolls_the_projects_table_the_same_way_twice` (tool).

**Settings.** None change.

**Done when.** `cargo test -p euc_gameplay` (with `--features tools` for the surface),
`cargo test -p euc_engine_mcp_client` and `cargo run -p xtask -- ci` pass.

**Review.** No float in a capacity check or a loot pick. Nothing outside a committed transaction
changes an inventory but `give`, `take` and a pickup's use. `ItemId` is in no save or wire type.

**Built (review).** As above, per the ruling. Choices made here:
- **A module, not a crate**, so no `layers.ron` change; `Carried` stays for games without slots.
- **Authority-side only.** The commit path has no client notion, like damage. Prediction by
  `txn_id`, replication, decode fuzzing of `InventoryTxn` and the anti-dupe server path are GAME-62.
- **A swap is a `Move` of a whole stack onto another item**, checked both ways for equipment slots;
  a `Move` into an equipment slot is checked as an `Equip` is but sends no event.
- **A `Pickup` op takes what fits and fails only when nothing fits**, as using a pickup does.
- **`bench_inventory_txn`** (5 µs target) is not built: gameplay has no `euc_verify` bench rows
  yet, so it is listed below rather than registered.

Still open:
- `bench_inventory_txn` as an ignored release bench with its baseline.
- The eucalyptus MCP server did not connect, so the board was not updated.

**Spec.** Task slicing step 6.

### GAME-18 Abilities

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | GAME-05 | review |

**Goal.** Abilities as data: tag conditions, a cost, a cooldown and a linear list of resumable
tasks, with optional Rust logic, so a game can cast, dash and drink potions without writing a
state machine, and an item's `use_ability` that activates one. Expanded from the outline (Scope:
"`euc_gameplay_abilities` with data tasks, costs, cooldowns", plus an item's `use_ability` from
the GAME-17 ruling) on 2026-12-18 against `main` at `49a8789`; shape ruled by the Decision Maker
(`reviews/p5/game18-ruling.md`).

**Read first.** Module spec: Abilities, effects and attributes; Public API sketch (Abilities);
Data formats (`.ability`); invariants 1, 2 and 6; GAMEPLAY-D2, D3, D8; the open question on
`GraphProgram` (stays Open). GAME-05 (`apply_effect`, `remove_effect`, `EffectLibrary`,
`GameplayClock`), GAME-17 (`InventoryTxn`), `euc_gameplay_net`'s `PredictionKey`.

**Change.** `euc_gameplay`: `src/abilities.rs` (new), `src/combat.rs` (`gameplay.abilities`
between `gameplay.effects` and `gameplay.damage`), `src/inventory.rs` (`ItemDef.use_ability`,
`InventoryOp::Use`, `ItemUsed`), `src/scenario.rs` (`.effect.ron`, `.ability.ron` and `tags.ron`
in `validate_gameplay_assets`, with cross-checks), `src/agent_surface.rs` (the new kinds),
`src/lib.rs`, `Cargo.toml` (`abilities_alloc`); `tests/abilities.rs` and
`tests/abilities_alloc.rs` (new), `tests/inventory.rs` (`Use` in the conservation gate);
`euc_engine_mcp_client/catalogue.json` regenerated. Docs: the module spec, `progress.md`,
`docs/guide/abilities.md` (new), `docs/guide/items.md` and the guide index, `docs/what-to-use.md`,
the make-a-game skill's description, this build spec (GAME-64 amended, GAME-65 and GAME-66
filed), the ruling.

**API.**

```rust
pub const ABILITY_EXTENSION: &str = ".ability.ron";   pub const MAX_GRANTED_ABILITIES: usize = 32;
pub const MAX_ACTIVE_ABILITIES: usize = 8;            pub const MAX_ABILITY_EFFECTS: usize = 8;
pub const MAX_ABILITY_TASKS: usize = 64;
pub enum AbilityNetPolicy { LocalPredicted, ServerInitiated, ServerOnly, LocalOnly }  // stored only
pub enum EffectTarget { Owner, Target }
pub enum AbilityTask { WaitSecs { secs }, WaitSignal { tag, timeout_secs }, ApplyEffect { effect, to, until_end },
    RemoveEffect { effect }, End }
pub struct AbilityDef { pub id, pub ability_tags, pub required_tags, pub blocked_by_tags, pub cost: Option<String>,
    pub cooldown: Option<String>, pub granted_tags_while_active, pub cancel_abilities_with_tags,
    pub net_policy, pub tasks }                                   // from_ron, validate
pub struct AbilityId(pub u16);                                    // runtime only
pub struct ActivationKey { pub tick: u64, pub slot: u8 }
pub struct AbilityLibrary;  // Resource: build(defs, &TagRegistry, &mut EffectLibrary), check, id, get, len
pub struct AbilitySystem;   // Component: granted, active, is_granted, is_active, instance
pub struct ActiveAbility { ability, key, target, task, wait: AbilityWait, while_active, applied: [Option<AppliedEffect>; 8] }
pub enum ActivationFailure { NotGranted, AlreadyActive, TooManyActive, MissingTags, BlockedByTags, OnCooldown, CannotAfford }
pub enum AbilityEndReason { Completed, Cancelled, Interrupted }
pub struct AbilityActivated { owner, ability, key }  pub struct AbilityEnded { owner, ability, key, reason }
pub struct AbilitySignal { owner, tag: TagId }       // events
pub enum AbilityTaskEvent { Waited, Signalled(TagId), TimedOut(TagId), EffectApplied { .. }, EffectRefused { .. } }
pub trait AbilityLogic { fn on_activate(&self, &mut AbilityCtx); fn on_task_event(..); fn on_end(..) }
pub struct AbilityLogicRegistry;  // Resource: register(&AbilityLibrary, id, logic)
pub struct AbilityCtx<'w> { pub world, pub owner, pub ability, pub target, pub key }  // end, cancel, activate, cancel_ability
pub struct AbilityRunner;         // the gameplay.abilities system
pub fn install_abilities(&mut World, Vec<AbilityDef>) -> Result<(), GameplayError>;
pub fn grant_ability(&mut World, Entity, AbilityId) -> Result<u8, GameplayError>;   // and revoke_ability
pub fn try_activate(&mut World, Entity, AbilityId, Option<Entity>) -> Result<ActivationKey, ActivationFailure>;
pub fn can_activate(&World, Entity, AbilityId) -> Result<(), ActivationFailure>;
pub fn cancel_ability(&mut World, Entity, AbilityId) -> bool;
// inventory
pub struct ItemDef { .., pub use_ability: Option<String> }
pub enum InventoryOp { .., Use { slot: u16 } }
pub enum InventoryError { .., NotUsable { op }, OneUsePerTxn { op }, UnknownAbility(String), Activation { op, failure } }
pub struct TxnApplied { .., pub used: Option<(ItemId, ActivationKey)> }
pub struct ItemUsed { owner, item, key }   // event
```

**Tests.** `tests/abilities.rs`: `every_activation_failure_in_its_order`,
`too_many_active_is_refused_at_eight`,
`the_cost_is_a_base_change_even_on_health_with_a_damage_taker`,
`while_active_tags_cooldown_and_wait_secs_run_on_the_tick`,
`a_signal_resumes_a_wait_and_until_end_effects_go_at_the_end`,
`a_timeout_moves_on_and_remove_effect_takes_what_the_ability_applied`, `every_way_to_cancel`,
`a_missing_target_or_a_lost_system_interrupts`,
`logic_sees_activation_task_events_and_its_end_requests_run_after`, `load_errors`,
`using_an_item_activates_its_ability_or_refuses_the_whole_transaction`, the determinism gate
`seeded_runs_are_the_same_twice` (500 seeds of three pawns with four abilities each, random
activations, cancels and signals over 60 ticks: the same event log and the same `AbilitySystem`,
`AttributeSet` and `TagSet` twice; `EUC_GAME18_RUNS` changes the count), the snapshot gate
`restoring_the_components_mid_ability_replays_the_same` (restores `AbilitySystem`,
`ActiveEffects`, `AttributeSet`, `TagSet` and `GameplayClock` only), and
`the_validator_cross_checks_abilities_effects_tags_and_items`. `tests/abilities_alloc.rs`: 120
runs of `gameplay.abilities` over 64 owners with three waiting abilities each allocate nothing.
`tests/inventory.rs`: the conservation gate draws `Use` too (a note's `read` ability costs one
focus, so uses are both applied and refused; a refused one loses nothing; over 150 applied).

**Settings.** None change: the caps are format constants (ruling 5), and
`gameplay.abilities.max_pending_predictions` stays without `live: true` until GAME-65.

**Done when.** `cargo test -p euc_gameplay` (with `--features tools` for the surface),
`cargo test -p euc_engine_mcp_client` and `cargo run -p xtask -- ci` pass.

**Review.** Nothing in `gameplay.abilities` iterates a hash map; libraries are sorted by id.
`AbilityId` is in no save or wire type. A cost never goes through the damage pipeline.

**Built (review).** As above, per the ruling (`reviews/p5/game18-ruling.md`). Choices made here:
- **A module, not the spec's `euc_gameplay_abilities` crate** (ruling 1), so no `layers.ron`
  change; the split is deferred and stays mechanical: the module uses only the public API of
  effects, tags and attributes, and inventory reaches it through `can_activate` and
  `try_activate`.
- **A signal reaches the abilities on the run after it is sent**, because events flip at the end
  of a run; a signal matches a wait on its tag or any tag above it.
- **An `ActiveAbility` is `Copy`, not serde:** `Entity` has no serde form, and active abilities
  in saves need string ids anyway. Saving them is listed below.
- **An owner that loses its `AbilitySystem`** has its abilities ended as `Interrupted` on the next
  run, which remembers what was active; one activated and lost within the same run is not seen.
- **A cooldown its own tags refuse is skipped**; the ability still runs.
- **`bench_ability_activate`** (2 µs target, 5 µs limit) is not built: gameplay has no
  `euc_verify` bench rows yet (as for GAME-17), so it is listed below.

Still open:
- `bench_ability_activate` as an ignored release bench with its baseline.
- Active abilities in saves (with GAME-63's schema).
- The eucalyptus MCP server did not connect, so the board was not updated.

**Spec.** Task slicing step 5.

### GAME-19 Spawn system and wanted heat

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-17, POP-07, VEH-24, VEH-29 | todo |

**Scope.** Spawn selection, crime and wanted heat, the NPC pawn bridge at city scale,
which maps behaviour's chase request to a `PursuitGoal`, calls `euc_vehicles::pursue` and writes the `VehicleInput`. When
expanding, read the 2D recommendations record (`reviews/2d-engine-recommendations-decision.md` on
the project mount) for a game-side reference of wanted levels.

**Spec.** Evolution path v2.

### GAME-20 Session join and spectating

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | GAME-19, REPL-13 | todo |

**Scope.** Join and leave mid-session, crew seats, spectating a race, population replication.

**Spec.** Evolution path v2 (P6).

### GAME-21 v3: batched movement and live balance

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | GAME-20 | todo |

**Scope.** SIMD movement for pawn crowds, server batch hit validation, online persistence, remote
weapon balance through telemetry's remote config.

**Spec.** Evolution path v3.

### GAME-25 Move the `gameplay_*` agent surface into `euc_gameplay`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | done |

**Scope.** The `gameplay_*` tools live in `euc_engine_mcp/src/gameplay.rs` today. Move them into `euc_gameplay`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_gameplay --features tools`; `cargo test -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-a.md` A5, with the qa-lead sign-off (delegated) for `engine/ci/nightly.ron` and `verify/gates/engine.ron`, changed by VER-01's 73e48a75 in the shared commit; GAME-50 filed; the Done when line added; record `reviews/done-sweep/GAME-25.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### GAME-26 One eye for the camera, the shot and bots' aim

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | GAME-07, GAME-12, VER-04 | done |

**Goal.** A pawn has one eye, a pure function of its replicated state, and the first-person camera,
every weapon delivery and bots' aim start from it, standing or crouched. Today the camera's eye is
`feet + CameraParams::eye_height (1.65) − AimRig::crouch_drop` when crouched (`frame_rig`, then
`gameplay.camera`), weapons' `look_from_eye` uses `feet + AimOrigin::eye_height_m (1.6)` with no crouch drop, and bots
aim from `Perception::eye_height_m` (`bots.rs`). Standing, a first-person shot lands 5 cm under the
crosshair; crouched, it leaves 65 cm above the camera and can clear cover that hides the pawn.

**Read first.** This module's spec: Implementation status (the GAME-07, GAME-09 and GAME-12
paragraphs) and the Decided aim item under Risks and open questions. `euc_gameplay/src/aim.rs`,
`src/plugin.rs` (`gameplay.camera`), `src/bots.rs`; `euc_gameplay_weapons/src/weapon.rs`
(`AimOrigin`, `look_from_eye`, `aim_of`); `euc_gameplay_camera/src/lib.rs` (`CameraParams`,
`CameraPose`); `euc_verify_bots/src/hitreg.rs` and `tests/hitreg.rs`; the `peers` in
`engine/layers.ron` (`euc_gameplay_weapons → euc_gameplay`, `euc_gameplay → euc_gameplay_camera`);
prediction-lag-compensation spec, What to build item 15 (the server reruns the aim solve).

**Change.**
- `euc_gameplay/src/aim.rs`: `PawnEye` and `eye_of`, re-exported at the crate root; the module doc
  names `PawnEye` where it names `AimOrigin`. `GameplayPlugin` registers `PawnEye` reflected as
  `euc_gameplay::PawnEye`, beside `AimRig`.
- `euc_gameplay/src/plugin.rs`: `frame_rig` (which `gameplay.camera` and GAME-24's `present_cameras`
  share) takes `CameraPose::eye` from `eye_of(target)`
  when the target has a `Pawn`; `CameraParams::eye_height` only for a target that is not a pawn.
- `euc_gameplay/src/bots.rs`: the eye passed to `look_angles_to` is `eye_of(pawn)`. Perception's
  sight eye is unchanged (GAME-27).
- `euc_gameplay_camera/src/lib.rs`: the doc comment of `CameraParams::eye_height` says it applies
  only to targets that are not pawns, whose eye is `euc_gameplay::PawnEye`. Its default stays 1.65.
- `euc_gameplay_weapons/src/weapon.rs`, `src/lib.rs`: `look_from_eye` takes its eye from `eye_of`;
  the `AimOrigin` struct becomes the deprecated alias below and stays exported.
- `euc_verify_bots/src/hitreg.rs`, `tests/hitreg.rs`: the eye override inserts `PawnEye` instead of
  `AimOrigin`; `run_case` computes the look from `eye_of`, not from the `EYE` constant; `HitCase`
  gains `crouched: bool` (`#[serde(default)]`, so existing RON cases load); one new case.
- `euc_gameplay/tests/framework.rs`: the first-person camera assertion expects
  `PawnEye::default().eye_height_m` (1.6) instead of 1.65. This is the one intended behaviour
  change: a pawn's first-person view drops 5 cm by default.

**API.**

```rust
// euc_gameplay (src/aim.rs, re-exported at the root)
/// On a pawn: its standing eye height above the feet. The camera, every weapon delivery and
/// bots' aim read it through `eye_of`. A pawn without one has the default.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PawnEye {
    pub eye_height_m: f32, // Default: 1.6
}
impl Default for PawnEye { /* 1.6 */ }
impl Component for PawnEye {}

/// `pawn`'s eye: its feet plus `PawnEye` (or the default), less `AimRig::crouch_drop` (or the
/// default rig's) while `CharacterMovement::crouched`. `None` without a `WorldTransform`.
pub fn eye_of(world: &World, pawn: Entity) -> Option<WorldPos>;

// euc_gameplay_weapons
#[deprecated(note = "use euc_gameplay::PawnEye, which the camera reads too")]
pub type AimOrigin = euc_gameplay::PawnEye;
```

`look_from_eye`, `aim_of` and `solve_aim` keep their signatures.

**Steps.**
1. `PawnEye` and `eye_of`. The crouch drop is the one the camera uses today (`AimRig::crouch_drop`,
   the default rig's when absent), so the eye, the shoulder pivot and the 0.7 m the capsule loses
   drop together.
2. `frame_rig` (so both `gameplay.camera` and `present_cameras`) reads `eye_of` for pawns.
3. Weapons: `look_from_eye` reads `eye_of`; `AimOrigin` becomes the alias. Because it is the same
   type, a game that inserts `AimOrigin { eye_height_m }` sets the eye the camera reads too, with a
   deprecation warning. There is no fallback path and no second component. Engine crates stop
   naming `AimOrigin`, so `clippy -D warnings` stays clean.
4. `bots.rs` reads `eye_of`.
5. `hitreg`: the override goes through `PawnEye`, so `EYE` (0, 1.6, 0) and every hand derivation
   stay as they are; add the crouched case.
6. Docs (under Done when).

Decisions made: the default is 1.6 m (as `AimRig::pivot_height`, `Perception`, `Interactor` and the
old `AimOrigin`; only the camera's 1.65 moves). The camera stays cosmetic: it reads `eye_of` and
writes nothing. The eye is per-pawn data a game sets on its pawn, like `AimRig`, not a setting.
`Interactor` and `Perception` keep their own heights here (GAME-27).

**Tests.**
- `first_person_shot_lands_on_the_crosshair` (`euc_gameplay_weapons`, harness world; a weapon with
  no recoil or spread; a pawn without `AimRig`; a first-person `CameraRig` on its controller): a
  wall at 10 m, pitches −30°, 0° and +30°, standing and crouched, with the default eye and with
  `PawnEye { eye_height_m: 1.75 }`. The camera view's centre-ray hit and the hitscan `ShotHit`
  position agree within 1 mm. Today they are 5 cm apart standing and about 65 cm crouched.
- `crouched_third_person_shot_leaves_the_crouched_eye` (`euc_gameplay_weapons`): a pawn with an
  `AimRig`, crouched, fires at a wall 10 m away. `WeaponFired::origin` equals `eye_of` (feet + 0.9)
  within 1e-5, and the hit is within 1 mm of the aim solve's target point.
- `eye_of_follows_crouch_and_pawn_eye` (`euc_gameplay/tests/aim.rs`): the default is 1.6; a
  `PawnEye` overrides it; crouched drops `AimRig::crouch_drop`, or 0.7 without a rig; two worlds
  built from the same pawn state give bit-equal eyes (the rewound server gets the same origin).
- `crouched_bot_hits_what_it_looks_at` (`euc_gameplay_weapons`): a crouched bot without `AimRig`
  with `look_at` on a target box's chest 5 m away; its hitscan hit is within 1 cm of that point.
  This guards `bots.rs`: it fails if bots still aim from `Perception`'s 1.6 m.
- `aim_origin_alias_is_the_pawn_eye` (`euc_gameplay_weapons`, `#[allow(deprecated)]`): inserting
  `AimOrigin { eye_height_m: 1.75 }` moves both the first-person `CameraView` and the shot origin
  to 1.75 m above the feet.
- Existing: the third-person convergence tests in `euc_gameplay/tests/aim.rs` and the camera rig
  goldens pass unchanged; the first-person assertion in `framework.rs` changes as listed in Change.
- VER-04 (`euc_verify_bots/tests/hitreg.rs`): every existing case passes with its expected outcome
  unchanged, bit-equal over two runs. After settling, `eye_of(pawn)` equals `EYE` within 1e-5. New
  case `crouched_head`: the shooter crouched (eye at 0.9 m), the target still as in `still_head`,
  aimed at (9.85, 1.95, 0). The slope is 1.05 / 9.85 = 0.1066, so the ray is at 1.934 at the body
  face (13 cm over the 1.8 top) and at 1.95 at the head face: tick 10, Head, 50. From today's
  standing eye the same line is at 2.63 at the body face and misses, so the case fails without
  the change.

**Settings.** None.

**Done when.**
- `cargo test -p euc_gameplay -p euc_gameplay_camera -p euc_gameplay_weapons -p euc_verify_bots`;
  `cargo run -p xtask -- check-deps` (no new edge; `layers.ron` untouched); `cargo run -p xtask -- ci`.
- `git grep AimOrigin engine/crates` finds only the alias, its re-export and the alias test.
- Module spec: Implementation status gains "Done (one pawn eye, GAME-26, review)", and the GAME-07
  paragraph's `AimOrigin` reads `PawnEye`. In the Decided aim item, both mentions of `AimOrigin` read
  "the pawn's eye (`PawnEye`)". This is a rename only; the decision does not change.
- Verification spec, VER-04 paragraph: the eye is set through `PawnEye`; the crouched case; the case
  count. `progress.md`'s gameplay row; this build spec's "Where the code stands"; status `review`.

**Review.**
- One eye reaches the camera, hitscan, projectiles, melee and bots' aim; nothing on the shot path
  adds its own eye height.
- `eye_of` reads only replicated pawn state (transform, `crouched`, `PawnEye`, `AimRig`), never
  `CameraView`, `CameraRig` or a setting, so the rewound server's hit registration (NETC-06) gets
  the client's origin.
- The camera reads the eye and never writes it. `AimOrigin` is the same type, not a fallback.
- No game numbers in the engine.

**Built.** `PawnEye` and `eye_of` in `euc_gameplay/src/aim.rs`, registered reflected. `frame_rig`
(shared by `gameplay.camera` and GAME-24's `present_cameras`, so both presentations get the one
eye) takes the eye from `eye_of` for a pawn, `CameraParams::eye_height` otherwise. `look_from_eye`
and bots' `look_at` read `eye_of`. `AimOrigin` is `#[deprecated(since = "0.1.0")]` and still exported;
every old use of it builds and warns (a `compile_fail` doctest checks from outside the crate), so
nothing breaks at compile time. Its behaviour changes without a warning, so a game that used it or
the camera's eye should check: `AimOrigin` now moves the first-person camera too and drops by
`AimRig::crouch_drop` when crouched; `CameraParams::eye_height` no longer applies to pawns (set
`PawnEye`); bots aim from `PawnEye`, not `Perception::eye_height_m`; and `PawnEye` is reflected, so it
is in snapshots and state hashes. The alias goes in a later release. VER-04's runner sets the eye
through `PawnEye`, looks from `eye_of`, reports the eye (`CaseRun::eye`) and has a `crouched` flag;
`crouched_head` is the 23rd case. Tests: `euc_gameplay_weapons/tests/eye.rs`
(`first_person_shot_lands_on_the_crosshair` in Tick presentation over 12 combinations,
`frame_presentation_looks_from_the_pawn_eye`, `crouched_third_person_shot_leaves_the_crouched_eye`,
`crouched_bot_hits_what_it_looks_at` with a 1.75 m eye, `aim_origin_alias_is_the_pawn_eye`),
`eye_of_reads_only_pawn_state` and `eye_of_follows_crouch_and_pawn_eye` in `euc_gameplay/tests/aim.rs`,
and VER-04 checking every case's eye. Mutations caught: `eye_of` without the crouch drop, bots
aiming from a fixed 1.6 m or ignoring `PawnEye`, the camera ignoring `PawnEye` on either
presentation path, `eye_of` falling back to the camera's eye height, and shots from a fixed 1.6 m.
The NETC-06 Review and GAME-13 Goal (pawn; its fire claims are GAME-38) now require the server to use `aim_of` on replicated pawn state
and `PawnEye` to be replicated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-c.md` C7; record `reviews/done-sweep/GAME-26.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### GAME-27 Interaction and bots' sight from the pawn's eye

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | GAME-26 | done |

**Scope.** `Interactor::eye_height_m` (focus) and bots' `Perception::eye_height_m` (sight) keep
their own standing heights after GAME-26, so a crouched pawn focuses, and a crouched bot sees, from
1.6 m. Interaction focus starts at `eye_of`, and `Interactor::eye_height_m` is deprecated.
`euc_behavior` sits below gameplay and cannot read `PawnEye`, so gameplay keeps each bot pawn's
perception eye in step with `eye_of` before `ai.perceive`, or passes the eye in. Tests: a crouched
pawn focuses the interactable under its crosshair; a crouched bot behind a 1.2 m wall does not see
a target beyond it.

**Spec.** This module's spec, interaction; [behavior](../../modules/game-ai/behavior.md), perception.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Built.** `find_focus` and the reach check look from `eye_of`; `Interactor::eye_height_m` is
`#[deprecated]` and not read. `BotsPlugin` runs `gameplay.bot_eyes` (`sync_bot_eyes`) before
`ai.perceive`, setting each perceiving `Pawn`'s `Perception::eye_height_m` to `eye_of` less its
feet; other perceivers keep theirs. Where behaviour's perceive runs before gameplay's movement in a
schedule, the eye is the one from last tick's crouch state. Tests: in `tests/interaction.rs`
`a_crouched_pawn_focuses_what_its_crosshair_is_on` (two interactables, one ahead of each eye);
`tests/bot_eye.rs` `a_crouched_bot_behind_a_low_wall_does_not_see_beyond_it` (the standing bot
sees over the same wall) and `a_perceiver_that_is_not_a_pawn_keeps_its_eye`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-b.md` B3 (sample, passed), with the Done when line added; record `reviews/done-sweep/GAME-27.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### GAME-28 Interpolated follow target for frame presentation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | GAME-24, REND-17 | done |

**Scope.** With `CameraPresentation::Frame`, the rigs frame the pawn where the renderer draws it:
`frame_rig` takes the pawn's position, its eye (`eye_of` at both ticks) and `AimStance` blends
(aim fraction and shoulder side) between the last two ticks at the tick alpha REND-17 publishes, from the same
previous-tick state the pawn mesh uses, so camera and pawn move together at the frame rate and the
zoom and shoulder swap no longer step at tick rate. A discontinuity (teleport, respawn, possession
change) does not interpolate. The tick path, `PawnInput` and every authoritative read are
unchanged. The cosmetic third-person reticle is projected from `solve_aim` on the latched look, so
it stays on the screen centre between ticks. Tests: at a 60 Hz tick and 240 Hz presents, a
sprinting pawn's offset from the camera is constant within 1 mm across the frames of a tick; at
alpha 1, and with no `TickAlpha`, the view equals today's bit for bit; at alpha 0 the follow target
is built from the previous tick's values; a respawn does not sweep the camera across the map;
`presentation_never_feeds_back_into_simulation` still passes. REND-17 (review) publishes the
state: `euc_physics::TickAlpha` and `PreviousTransform`. Under `CameraPresentation::Tick` the
camera steps while a tracked pawn is drawn smoothly, so `TickInterpolationPlugin` is installed
only together with `Frame` presentation (GAME-29).

Resolution (delegated review, 2026-11-13): the outline's "alpha 0 gives today's view bit for bit" is read under REND-17's convention, where alpha 1 draws the current tick; it now reads alpha 1 and no `TickAlpha` (reviews/game28-29-plan-review.md).

**Spec.** This module's spec (camera, the Decided aim item); renderer spec `FrameContext::tick_alpha`;
runtime-kernel `TickClock::alpha`.

**Built.** Plan and ruling: `reviews/game28-29-plan.md`, `reviews/game28-29-plan-review.md` (G1 to
G5, G10, G11).
- **The blend.** `frame_rig` builds its pose through `follow_pose`. With a `TickAlpha` below 1
  and a `PreviousAimPose` on the target it blends the crouch drop, `AimStance::aim_blend` and
  `AimStance::side` linearly from the recorded values to the tick's and builds the shoulder and
  eye from them (`shoulder_pose_dropped`); the position is REND-17's `drawn_transform`, so the
  camera and the mesh share one blend. At alpha 1 or above, or with no record, the pose is
  the tick's, bit for bit; with no `TickAlpha` nothing differs from before. Wherever a
  `TickAlpha` exists, a teleport or a target change cuts the rig at any alpha, alpha 1
  included, and the rig keeps its last target (`CameraLastTarget`) (G1).
- **The record (G2).** `record_presentation` keeps `PreviousAimPose { drop_m, aim_blend, side }`
  on every pawn a rig follows. It is not a schedule system: it runs from a kernel `Tick`
  callback at `RECORD_PRESENTATION_ORDER` (`RECORD_PREVIOUS_ORDER + 1`, -99), before netcode's
  prediction steps the local pawn at -10, and `euc_gameplay_net` asserts that order at compile
  time. A world stepped by hand calls it right after `TickRecorder::record`. GAME-29's plugin
  registers the callback.
- **Cosmetic storage (G3).** `PreviousAimPose` and the rig's private last target are sparse,
  never reflected and never replicated: in no snapshot and no state hash. Only the camera
  reads them (`frame_rig` and `camera_follow_pose`); the reticle reads neither.
- **Discontinuities (G4).** `gameplay.respawn` now calls `PreviousTransform::snap` after it
  moves the pawn. While the target's `PreviousTransform::teleport` is set, or the rig's target
  is not the one it framed last, `frame_rig` uses the tick's values and cuts
  (`started = false`); both only in a world that draws between ticks. After a change of
  target the rig frames the tick's values until the next record, since the new target's
  `PreviousAimPose` may be from the last time a rig followed it (a spectator switching back);
  the lag is reset on the frame of the change only (#420 review, R2). On a client a respawn
  arrives as a correction past `netcode.snap_distance_m`, which netcode marks with
  `PreviousTransform::shift(.., teleport)`; the same flag cuts the camera (R1).
- **Reticle (G5).** `reticle(world, rig, latched)` solves the aim from the pawn's simulated eye
  along the latched look. It is a pure read. Shots and claims still use `eye_of`, `PawnInput`
  and the simulated world. Its tolerance: the camera follows the drawn pawn, up to a tick of
  motion behind the simulated eye, so at short range the projected point shows that parallax;
  standing still the target is on the camera's axis within 1 cm beyond the shoulder offset.
- **Tests.** `euc_gameplay/tests/present_between_ticks.rs`:
  `alpha_one_and_no_alpha_are_the_ticks_view_bit_for_bit` (three rigs, 120 ticks of sprint,
  crouch, aim and turns, four frames a tick, against a world with none of this),
  `at_alpha_zero_the_pose_is_the_previous_ticks`, `crouch_aim_and_shoulder_move_on_every_frame`,
  `the_camera_keeps_its_offset_from_the_drawn_pawn` (within 1 mm),
  `a_teleport_and_a_new_target_cut`, `a_respawn_is_drawn_at_once`,
  `the_reticle_reads_the_frames_look_and_writes_nothing`,
  `the_records_never_reach_simulation_or_a_snapshot`. `euc_gameplay_net/tests/frame_present.rs`:
  `a_predicted_pawns_crouch_and_aim_move_on_every_frame` (a networked client at four frames a
  tick). `tests/tick_interp.rs`: `a_lossy_run_is_the_same_with_tick_interpolation` now also runs
  with every client presenting each frame, at one frame a tick, and gets the same verdicts,
  states and rollbacks. After the #420 review: `at_alpha_one_the_blend_is_not_entered` (200
  value pairs whose blend at alpha 1 does not round back),
  `a_switch_back_to_an_earlier_target_frames_what_it_has_now` (R2), and in `frame_present.rs`
  `a_correction_past_the_snap_distance_cuts_the_camera` (R1: a 30 m server warp of a predicted
  pawn under a turning, lagged rig at four frames a tick; no frame's pawn, eye or shoulder
  lies between the two places, and the rig's yaw equals the look on the correction's frames
  and trails it before and after).
  `presentation_never_feeds_back_into_simulation` is unchanged and passes.
- **Mutations, each with the test that failed.**
  - The blend skipped: `at_alpha_zero_the_pose_is_the_previous_ticks`,
    `crouch_aim_and_shoulder_move_on_every_frame`.
  - The blend from the wrong end: the same two, and
    `a_switch_back_to_an_earlier_target_frames_what_it_has_now`.
  - G1's guard, the blend entered at alpha 1 (`alpha <= 1.0`): it survived the first test
    set, as the review expected; `at_alpha_one_the_blend_is_not_entered` was added and fails
    under it.
  - The teleport ignored: `a_teleport_and_a_new_target_cut`, and on a client
    `a_correction_past_the_snap_distance_cuts_the_camera`.
  - The target change ignored: `a_teleport_and_a_new_target_cut`.
  - The changed-target flag ignored (R2): `a_switch_back_to_an_earlier_target_frames_what_it_has_now`.
  - The respawn's snap removed: `a_respawn_is_drawn_at_once`.
  - The record after prediction (callback order -5, with the compile-time assertion's
    constant left alone): `a_predicted_pawns_crouch_and_aim_move_on_every_frame`.
  - G2's, the record moved into the world's schedule: the same test (the whole 0.700 m drop
    lands in one frame).
- **Deviations, accepted in the #420 review.**
  - G1 asks for golden values taken on main for the alpha 1 view. The test instead runs a
    second world with none of the records or alpha beside it and compares every frame bit for
    bit, which also covers the scripts' crouch, aim and turns; no golden file is added.
  - The plan said the aim fraction and side are blended after easing. They are blended
    before it, as raw `aim_blend` and `side` passed through `aim_t` and `smooth`, which
    samples the eased curve at sub-tick times.
- **Follow-up.** A discontinuity on a remote, interpolated pawn is not marked: NETC-26.
- Provisional on: GAME-24 (review).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-b.md` B10; record `reviews/done-sweep/GAME-28.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### GAME-29 Engine-driven frame presentation for windowed clients

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | GAME-24, GAME-28, KERN-07 | done |

**Scope.** The engine, not each game, calls `present_cameras`. A driver registered by the windowed
client (in `euc_client`, L5, which may depend on `euc_gameplay`; or a client feature of
`euc_gameplay`; the expansion chooses) runs in `FramePhase::LateLatch` after `input.late_latch`,
reads `LookLatch::latched` for the look player, maps its `PlayerSlot` to that controller's rig, and
calls `present_cameras` with the unscaled frame `dt`. Installing the driver sets
`CameraPresentation::Frame`, so the mode follows from whether a frame driver exists: windowed
clients present per frame, while headless, server, bot, scenario and determinism runs stay on
`Tick` with nothing to forget. A dev warning fires when `Frame` is set and no present has run for a
second. The expansion also settles N5 of the GAME-24 review: either presentation state is left out
of `snapshot_ron` state hashes, or determinism runs are documented as `Tick`-only. Tests: a
headless client run gets per-frame views without game code; a headless world without the driver
still gets tick views; the determinism double run is unchanged. The driver installs `TickInterpolationPlugin` (REND-17).

**Spec.** This module's spec; input spec item 11 and "Late-latch look"; runtime-kernel "Game client".

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_gameplay -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Built.** Plan and ruling: `reviews/game28-29-plan.md`, `reviews/game28-29-plan-review.md` (G6 to
G11).
- **Placement (G6).** `FramePresentationPlugin` and the per-frame function `present_frame` are in
  `euc_gameplay` (`frame_plugin.rs`). `euc_client` is unchanged and no crate gains a normal
  dependency or a feature. `euc_gameplay` gains a dev-dependency on `euc_memory` and a test
  target without libtest's harness (`present_record_alloc`), for the allocation count. The client's frame is still the window's redraw (runtime-kernel "Still to do"):
  when `euc_client` runs the kernel's `FrameLoop`, the window installs the plugin; until then a
  client with a frame loop of its own calls `present_frame` once a frame, after input's late
  latch. A server never installs it.
- **Wiring (G7).** `build` installs `euc_physics::TickInterpolationPlugin` only when the app does
  not have it, sets `CameraPresentation::Frame`, registers `record_presentation` on `Tick` at
  `RECORD_PRESENTATION_ORDER` (GAME-28's record) and `gameplay.present_cameras` on `LateLatch` at
  `PRESENT_ORDER` (100, after `input.late_latch` at 0). The callback locks the input runtime,
  copies `LookLatch::player` and `LookLatch::latched`, releases it, and only then locks the
  world; the plugin's doc states the order. The frame `dt` is the kernel's `FrameTime::dt`.
- **Slot to rig.** `look_rig(world, slot)`: the local human controllers in `PlayerId` order, slot
  `n` being the `n`th; the rig is that controller's `camera_rig`, or the controller itself when
  it carries the `CameraRig`. No rig, no latched look: every rig follows its pawn's tick view.
- **N5 (G8).** Resolution (delegated review, 2026-11-13): option two. `CameraRig` and
  `CameraView` stay reflected, so they stay in `snapshot_ron`, hot reload and agent inspection;
  state hashes and determinism checks are taken from worlds without the frame driver, which are
  on `Tick` because nothing there installs it. The determinism double run steps `euc_ecs`'s
  headless world, a layer below this crate, so it cannot hold the resource at all. The proper
  fix, a cosmetic codec flag that keeps a component in snapshots and out of a state-hash view,
  is filed as ECS-24.
- **The dev warning (G9).** `PresentWatch`, a resource that is never reflected, counts the ticks
  `gameplay.camera` runs under `Frame`; `present_cameras` clears it. After one second of ticks
  (the physics tick rate) with no present it logs one `tracing` warning, once in a world's
  life. No wall clock.
- **The networked harness.** `Setup::frame_presentation` now installs the plugin and nothing
  else for presentation; GAME-28's networked test and the lossy tick-interpolation run pass
  through it unchanged, as does GAME-28's snap-distance correction test with its lagged rig
  (`Setup::camera`).
- **The record allocates nothing (O1 of the #420 review).** `PresentationRecorder` keeps the
  rig query and its scratch across ticks; the plugin owns one. `record_presentation(world)`
  stays for a caller without a recorder and builds one each call.
  `tests/present_record_alloc.rs` (its own binary, counting allocator): 120 records over 64
  rigs, with a pawn's aim changing each tick, allocate nothing.
- **Tests.** `euc_gameplay/tests/frame_plugin.rs`:
  `the_plugin_alone_presents_every_frame_with_the_latched_look` (an app's frames with no game
  code; the pawn's view is untouched), `without_an_input_runtime_the_rigs_follow_the_tick_view`,
  `a_game_that_already_has_tick_interpolation_records_once` (both install orders),
  `slot_n_looks_through_the_nth_local_humans_rig`, `headless_worlds_stay_on_tick_presentation`
  (the world `gameplay_run_scenario` steps), `frame_mode_with_no_presenter_warns_once_after_a_second`,
  `a_presenting_client_never_warns`. `euc_engine_mcp`:
  `a_session_world_is_on_tick_presentation`. The determinism double run is unchanged.
- **Mutations, each run, with the tests that fail** (`euc_gameplay`'s `frame_plugin` and
  `present_between_ticks`, and `euc_gameplay_net`'s `frame_present`, run under each):
  - the present's clear of the count removed: `frame_mode_with_no_presenter_warns_once_after_a_second`,
    `a_presenting_client_never_warns`;
  - the latched look dropped: `the_plugin_alone_presents_every_frame_with_the_latched_look`;
  - `Frame` not set: `the_plugin_alone_presents_every_frame_with_the_latched_look`,
    `a_correction_past_the_snap_distance_cuts_the_camera`;
  - the warning at two seconds: `frame_mode_with_no_presenter_warns_once_after_a_second`;
  - the plugin not registering the record (#422 review, R3):
    `a_game_that_already_has_tick_interpolation_records_once`,
    `a_predicted_pawns_crouch_and_aim_move_on_every_frame`;
  - the recorder collecting its rigs into a new list each tick: `present_record_alloc`
    (600 allocations).
- **Deviation.** G8 asks for a test that the determinism double run's world has no `Frame`.
  That world is `euc_ecs`'s, which cannot name `CameraPresentation`; the tests cover the
  gameplay harness world and an agent session world instead.
- **Still open.**
  - Carried to VER-23 (batch5-ruling-a A3; `verification.md`, "Person check: KERN-07"): KERN-07's person check: in the studio, Play a game in Standalone; Pause
    stops its fixed ticks while the window keeps drawing and responding, Step advances
    exactly one step, Resume carries on, and Stop closes the window.
  - Filed as GAME-52 (delegated review, Decision Maker, 2026-11-22). Per-frame allocations (#422 review, optional): `PresentWatch` boxes a new value each tick
    it counts, and `look_rig` and `present_cameras` collect into new lists each frame. They
    are small and bounded by the rig count; a cached query and scratch, as the record has,
    removes them.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-b.md` B5 and B6, with KERN-07's check carried to VER-23, GAME-52 filed and the Done when line added; record `reviews/done-sweep/GAME-29.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### GAME-30 Camera shake as a frame-rate cosmetic layer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | GAME-24 | done |

**Scope.** `euc_gameplay_camera` gains additive shake (rotation, plus translation kept inside the
collision sweep), as data on the rig: amplitude, frequency and decay per shake. Gameplay's
`Output` events start shakes through a mapping the game registers; the engine names no game event.
Each shake is a seeded continuous function of the time since it started, evaluated in `frame_rig`,
so 60 Hz and 240 Hz presents show the same offset at the same moment and replays match. Shake never
reaches aim or `PawnInput`. A player scale (a new `gameplay.camera.shake_scale` row in
`gameplay-framework.settings.ron`, `live: true` only once the rig reads it) and the reduced-motion
profile turn it down or off. Tests: offsets agree within 1e-5 at 60 and 240 Hz presents at the same
times; movement traces and `PawnInput` are bit-identical with and without shake; scale 0 gives none.

**Spec.** This module's spec (camera cosmetic layers, the Decided aim item); post-upscaling's
reduced-motion profile; player-settings.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_gameplay -p euc_gameplay_camera`; `cargo run -p xtask -- ci`.

**Built.** `euc_gameplay_camera::shake`: `Shake`, `RunningShake`, `ShakeOffset`, `shake_offset`
(a pure function of presentation time: two seeded sines per channel under an exponential decay,
with a fade over the last tenth so the end is continuous), and `ShakeSettings` (`from_resolved`,
`effective`: 0 under reduced motion). `CameraRig::shakes`, `start_shake`, `shake_at` (drops
finished shakes) and `update_shaken`; `update` is `update_shaken` with no shake. In `euc_gameplay`:
`CameraClock`, advanced by `gameplay.camera` per tick or by `present_cameras` per frame;
`ShakeTriggers::on::<E>` and `ShakeAt`; the `gameplay.camera_shake` system (`CAMERA_SHAKE`), before
`gameplay.camera`, which starts last tick's mapped shakes on the rigs they name. `frame_rig` draws
each rig's shakes at the clock. The `gameplay.camera.shake_scale` row (Game scope, player
profile, 0 to 2, live). `euc_gameplay_camera` now depends on `euc_reflect` for the settings
values. Tests: `tests/shake.rs` (60 vs 240 Hz within 1e-5; traces and `PawnInput` bit-identical
with and without shake; scale 0 and reduced motion give none; targeting by pawn) and the unit
tests in `shake.rs`.

Still open (filed as GAME-52, delegated review, Decision Maker, 2026-11-22): `ShakeSettings` is a resource the game refreshes from its resolved settings; nothing
in the engine pushes a settings change into it yet.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-b.md` B5 and B6, with GAME-52 filed and the Done when line added; record `reviews/done-sweep/GAME-30.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### GAME-31 Saves key persistent entities by `EntityGuid`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | ECS-09, ECS-18 | done |

**Scope.** `Persistent` becomes a marker and its `save_id: u64` is retired. `build_save` writes
each persistent entity's `EntityGuid`, and `restore_save` matches with `World::guid_entity`
instead of building its own map, patching matched entities and spawning missing ones with their
saved guid. Persistent entities spawned in play get guids from `GuidMinter`, and the save's global
section stores the minter state. Bump the save version, with a migration that maps an old
`save_id` to `EntityGuid(save_id)`; a 0 is refused as damaged. Tests:
`old_save_ids_migrate_to_guids`, `load_patches_live_entity_by_guid`,
`spawned_persistent_entity_round_trips_with_minted_guid`,
`minter_resumes_after_load_without_reuse`. The save owns minter id 0 and writes
`GuidMinter::state()` in the same save as the entities (ECS-18); the migration refuses an old
`save_id` with bit 63 set as damaged.

**Spec.** Gameplay-framework "Save/load in a streamed world"; `reviews/ecs09-design-decision.md` 7
and 10.6.

**Built (2026-11-09).** `src/save.rs`: `Persistent` is a unit marker; `PawnSave.guid` (an `EntityGuid`, written as its bits, 0 refused) replaces `save_id`; `GlobalSave.minter` holds `GuidMinter::state()`. `capture_save` refuses a guidless persistent entity with `SaveError::NoGuid`; `restore_save` matches with `World::guid_entity`, spawns missing entities with their saved guid, despawns live persistent entities minted by the save's minter that the save does not hold (a quickload removes what was spawned after the save; authored and derived guids stay), and returns `Restored { patched, spawned, despawned }`, and resumes the minter from the saved state or the live one when that is further on (a damaged state is `Corrupt`). `persist` mints from minter `SAVE_MINTER_ID` (0) and `persist_unidentified` runs before each save in the saves system. `SAVE_SCHEMA` is 2 with `MIGRATE_SAVE_IDS_TO_GUIDS` in `engine_migrations()`, which `SaveCodec::default` carries; a game building its own codec passes them first. The four named tests and `quickload_removes_entities_spawned_after_the_save` are in `tests/save_guids.rs`. The new public API (`persist`, `persist_unidentified`, `Restored`, `engine_migrations`, `SaveError::NoGuid`, `SaveError::Minter`) is for a person's review. Provisional on ECS-09 (review).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-b.md` B7 (doubled sample, read in full); record `reviews/done-sweep/GAME-31.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### GAME-32 Sight-blocking volumes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | VFX-11 | done |

**Scope.** The gameplay authority VFX-11 draws (VFX-D6). A `SightBlocker` component holds an
`euc_math::SightVolume` computed from replicated spawn data and the tick by one function the
server and clients share, so a client's volume at a tick equals the server's without replicating
its size. Server line of sight and bots' perception treat a segment as blocked when
`optical_depth` reaches a threshold (`euc_behavior` takes the volumes as plain data, since it
sits below gameplay). In client builds the blocker entity carries an `Occluding` `Emitter` whose
`occluder` follows the volume each frame. Tests: a bot behind smoke does not see its target and
does see it once the volume thins; the server's and a client's volume are bit-equal at a tick;
the threshold line matches the opacity VFX draws at floor 1.

**Spec.** This module's spec (sight and perception); [vfx](../../modules/rendering/vfx.md), Smoke
grenades and competitive fairness; [behavior](../../modules/game-ai/behavior.md), perception.

**Built (2026-11-09).** `euc_gameplay/src/sight.rs`: `SmokeSpawn`, `SmokeShape`, `SightBlocker`, `smoke_volume`, `SightBlocking` (`gameplay.sight_block_opacity`, live, 0.9), `sight_blockers_at`, `sight_blocked` and `smoke_volumes_at`, and the `gameplay.sight_blockers` system, which `GameplayPlugin` or `BotsPlugin` adds before `ai.perceive`.

The Scope's client emitter is only half built. `euc_gameplay` is `shared`, and the side check (`xtask/src/sides.rs`) refuses even an optional dependency on the client-only `euc_vfx`. No client crate depends on gameplay either. So gameplay gives `smoke_volumes_at`, and a client sets each `Occluding` emitter's occluder from it every frame; `a_smoke_emitter_follows_its_volume` does this through a dev-dependency. The engine-side system is GAME-44: `euc_client` (L5, client) already assembles the layers below it and has an optional `euc_vfx`, so it can carry the bridge with no new crate and no `layers.ron` change (`reviews/game32-pr399-review.md` F1).

`euc_behavior/src/sight.rs` adds `SightBlockers` (volumes and a blocking depth). It is read in `perceive` per sight point and in the EQS `LineOfSight` test through the new `EqsEnv::sight_blockers`.

`euc_gameplay_net/src/sight.rs` adds `NetSightBlocker`, a snapshot component for all clients. Its centre is `f64` bits and its start tick an `i64`, since reflection has no `u64`; everything else is raw `f32` and `u32`. It also adds `make_networked_smoke` and the client's `gameplay_net.follow_sight_blockers`.

In the bot test, the bot first sees its target at tick 78, the 38th tick of the 60-tick fade. That is the first tick at which the core line's depth, 6 × (ticks left) / 60, falls below −ln(0.1) ≈ 2.303. The gameplay tests (`a_bot_behind_smoke_does_not_see_its_target_until_it_thins`, `the_threshold_line_matches_the_opacity_vfx_draws_at_floor_one`, `a_volume_grows_holds_and_thins_by_tick`, `a_smoke_emitter_follows_its_volume`), `server_and_client_volumes_are_bit_equal_at_a_tick` (a sphere and a rotated box, every tick of their lives) and `smoke_spawn_data_round_trips_exactly` pass. The new public API (`SightBlocker`, `SmokeSpawn`, `SightBlocking`, `SightBlockers`, `EqsEnv::sight_blockers`, `NetSightBlocker`) is for a person's review.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-c.md` C3 (sample, passed), with the API the Built paragraph names reviewed (delegated) and GAME-47 filed; both `sight` binaries pass on the efaf3d8f log; record `reviews/done-sweep/GAME-32.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### GAME-33 Top-down movement crate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | L | TILE-06, NAV-14 | done |

**Goal.** A 2D game seen from above gets free movement in world metres (x right, y down) without
writing its own: a walker that accelerates, brakes, slows on slow ground and faces one of eight
directions; a kinematic arcade car that drifts; a follow camera with a dead zone that hands the
canvas a pixel-snapped origin; and a follower that walks NAV-14's smoothed grid paths and slides
off what blocks it. Everything but the camera steps on the fixed tick, deterministically, and is
tested without a GPU.

**Read first.** `euc_gameplay_grid/src/lib.rs` (the genre crate this sits beside, its `Dir4` and
its tests); `euc_tilemap/src/collision.rs` (`CollisionWorld`, `move_circle`, `class_at`,
`path_cost`, `Moved`, and why `line_of_sight` is not a walkability test: it has no width and
ignores solid cells that let rays through); `euc_nav/src/grid.rs` (`find_grid_path`,
`smooth_grid_path`, `GridPath`); `euc_math::det` (`sin`, `cos`, `set_strict`); `euc_kernel`'s
`TickClock::alpha`; the math spec's 2D convention (resolution note: angles in radians from +x
toward +y); the gameplay framework spec's crate list. Background (optional, outside this
repository): 2D note 05; this WP is complete without it.

**Change.** New crate `crates/gameplay/euc_gameplay_topdown` (L4, `side = "shared"`, `ships =
true`, the determinism lints denied as in `euc_gameplay_grid`), depending on `euc_math`,
`euc_tilemap`, `euc_nav` and `serde` (all lower layers, no peer edge). Its crate doc says in one
line how it differs from `euc_gameplay_grid`: free movement in metres, not stepping one cell at a
time. Its row in `engine/layers.ron` (protected: architect; signed off in
`reviews/game33-expansion-review.md`, void if the crate gains an L4 or higher `euc_*` dependency,
a client crate or a `peers` entry), directly after `euc_gameplay_grid`:

```ron
        // Free top-down movement for 2D games, in metres, over euc_tilemap's collision grid and
        // euc_nav's grid paths; a genre crate beside euc_gameplay_grid (gameplay framework spec,
        // Crate(s); GAME-33).
        "euc_gameplay_topdown": 4,
```

`engine/Cargo.toml` (member and `[workspace.dependencies]`); a row in `engine/README.md`'s crate
table. The gameplay framework spec: the Crate(s) field names `euc_gameplay_topdown`, Depends on
gains [tilemap](../world/tilemap.md), What to build gains one item, and Implementation status. The
tilemap spec's Used by also names the gameplay framework (`euc_gameplay_topdown`, a crate edge).
`progress.md` gameplay framework row. No settings: speeds, grip and camera tuning are per-instance
game data, passed in parameter structs.

**API.**

```rust
/// Eight facings, clockwise on screen from east (y down: `S` is +y).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Dir8 { E, SE, S, SW, W, NW, N, NE }
impl Dir8 {
    pub const ALL: [Dir8; 8]; // E first, clockwise
    /// The nearest facing, by comparisons against tan 22.5° (no `atan2`); `None` for zero or a
    /// vector that is not finite.
    pub fn from_vector(v: Vec2) -> Option<Dir8>;
    /// The facing nearest a heading in radians from +x toward +y (any finite angle, wrapped),
    /// through `det::{sin, cos}`; a heading that is not finite gives `E`.
    pub fn from_heading(angle: f32) -> Dir8;
    pub fn vector(self) -> Vec2;  // unit length
    pub fn heading(self) -> f32;  // E 0, S π/2, W π, N -π/2
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WalkerParams { pub max_speed: f32, pub accel: f32, pub brake: f32, pub radius: f32 }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walker { pub pos: Vec2, pub vel: Vec2, pub facing: Dir8, pub aim: Vec2 }
impl Walker {
    /// `aim` starts as `facing.vector()`.
    pub fn new(pos: Vec2, facing: Dir8) -> Self;
    /// One tick; `dt` is the fixed tick's `dt`, never a frame `dt`. `wish` is an `axis2d` value
    /// (clamped to length 1). The target velocity is `wish` times `max_speed` times the ground's
    /// `speed` under the walker; velocity moves toward it by at most `accel * dt`, or
    /// `brake * dt` when the wish is zero or opposes the velocity (negative dot product). The
    /// move goes through `move_circle`; when blocked, the velocity into the contact is removed
    /// and the velocity is clamped to the displacement actually made over `dt`, so a walker
    /// pressed into a corner comes to rest. Facing follows a non-zero wish, snapped to eight
    /// directions; movement never changes `aim`.
    pub fn step(&mut self, params: &WalkerParams, wish: Vec2, dt: f32, world: &CollisionWorld) -> Moved;
    /// Normalises `dir`; zero or a vector that is not finite keeps the last aim.
    pub fn set_aim(&mut self, dir: Vec2);
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CarInput { pub throttle: f32, pub steer: f32, pub handbrake: bool } // -1..=1 each

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CarParams {
    pub max_speed: f32, pub reverse_speed: f32, pub accel: f32, pub brake: f32,
    /// Rate a second at which forward speed decays while the throttle is zero (linear per tick,
    /// clamped at zero).
    pub drag: f32,
    /// Yaw rate at full steer once forward speed reaches `turn_speed`, radians a second.
    pub turn_rate: f32, pub turn_speed: f32,
    /// Rate a second at which lateral velocity decays (linear per tick, clamped at zero);
    /// `handbrake_grip` while the handbrake is held.
    pub grip: f32, pub handbrake_grip: f32,
    pub radius: f32,
}

/// A kinematic genre car: heading apart from velocity, so it drifts. Not the vehicles module.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArcadeCar { pub pos: Vec2, pub vel: Vec2, pub heading: f32 }
impl ArcadeCar {
    /// The heading is normalised into (-π, π].
    pub fn new(pos: Vec2, heading: f32) -> Self;
    pub fn forward(&self) -> Vec2; // det::cos, det::sin of the heading
    /// One tick; `dt` is the fixed tick's `dt`, never a frame `dt`. Longitudinal and steering
    /// rules are Steps 3; then `move_circle`, and velocity into a contact is removed. The
    /// heading stays in (-π, π].
    pub fn step(&mut self, params: &CarParams, input: CarInput, dt: f32, world: &CollisionWorld) -> Moved;
}

/// Cosmetic: steps on the frame clock, never the tick, and nothing reads it back into
/// simulation. Setting `center` directly is a cut (after a respawn or teleport).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FollowCamera2d {
    pub center: Vec2,
    /// Half size, metres, of the box the target moves in without the camera following.
    pub dead_zone: Vec2,
    /// Exponential smoothing rate a second; 0 snaps.
    pub smoothing: f32,
    /// The view's size in metres, and the map's bounds the view stays inside.
    pub view: Vec2,
    pub bounds: Option<(Vec2, Vec2)>,
}
impl FollowCamera2d {
    /// `target` is the position as presented: interpolated by the caller between the last two
    /// ticks with `TickClock::alpha`. The raw tick position judders when frames outnumber
    /// ticks. A `dt` that is not positive and finite changes nothing.
    pub fn update(&mut self, target: Vec2, dt: f64);
    /// The view's top-left corner in whole pixels, for the canvas (floored, also below zero).
    pub fn origin_px(&self, pixels_per_metre: f32) -> [i32; 2];
}

/// A world position in whole pixels by the same floor rule as `origin_px`, so sprites,
/// particles and the camera snap alike.
pub fn world_to_px(pos: Vec2, pixels_per_metre: f32) -> [i32; 2];

/// Walks a smoothed grid path and asks for a new one on a cadence. Bodies do not collide with
/// one another in this crate: a follower slides only off cells and blockers. Not
/// `euc_gameplay_grid::PathFollower`, which steps a grid mover cell by cell.
#[derive(Clone, Debug, PartialEq)]
pub struct GridPathFollower { /* points, next index, ticks since plan, cadence, pinned flag */ }
impl GridPathFollower {
    pub fn new(replan_ticks: u32) -> Self;
    /// Plans from `from` to `to` over the world's cells with NAV-14's `find_grid_path`, with
    /// the rules in Steps 5, and smooths with a sight test that is true only when a circle of
    /// `radius` can travel the straight segment without touching a `solid` cell or any blocker
    /// (whatever its `blocks_rays`), and is never clear when the body would be blocked. Keeps
    /// the old path when the new one is `Unreachable`. Returns the search's answer.
    pub fn plan(&mut self, world: &CollisionWorld, from: Vec2, to: Vec2, radius: f32,
                max_expansions: u32) -> GridPath;
    /// `from`, the smoothed interior points, then `to` when the path reaches the goal cell
    /// (otherwise the last cell's centre); empty before the first path.
    pub fn points(&self) -> &[Vec2];
    /// Counts one tick; true when `replan_ticks` have passed since the last plan, or on the
    /// first call after `steer` found the follower pinned (at most one early re-plan per
    /// cadence, so a follower stuck on a thin blocker does not search every tick).
    pub fn tick(&mut self) -> bool;
    /// The wish (length at most 1) toward the next point; zero with no path or at the end. A
    /// point is passed within `reach`, or once overshot (the offset from it has a positive dot
    /// product with the segment toward it). After a blocked move, the part of the wish into
    /// the contact normal is removed, so the body slides off the cell or blocker that blocked
    /// it; when what is left is shorter than 0.1 of the wish's length, the follower is pinned
    /// and re-plans early.
    pub fn steer(&mut self, pos: Vec2, reach: f32, last: Option<&Moved>) -> Vec2;
}
```

**Steps.**
1. The crate, its layers row and workspace entries; `Dir8` with `from_vector` comparing
   `|y| <= |x| * TAN_22_5` and `|x| <= |y| * TAN_22_5` (a constant, 0.414_213_57), ties at exact
   boundaries going to the cardinal; `from_heading` builds the vector with `det::{cos, sin}`.
2. Guards, shared by every step: negative or non-finite speeds, rates, grip, drag and
   `turn_rate` count as 0, and so does a negative ground speed; a wish or input that is not
   finite counts as zero; a `dt` that is not positive and finite (`!(dt > 0.0) || !dt.is_finite()`)
   changes nothing, for the camera too; `radius <= 0` asserts in debug builds and
   is clamped to 1e-3 in release; debug builds assert on non-finite parameters. A tick's move
   longer than 16 × `radius` goes through `move_circle` in pieces of at most that length,
   joining their `blocked` and last `normal`, so no parameter trips `move_circle`'s debug
   assert. Vector move-toward never overshoots its target.
3. `Walker` as its doc says. `ArcadeCar` yaws first (below), then splits the velocity on the
   new heading into `f`, the forward speed (velocity · `forward()`), and `l`, the lateral; so the
   velocity does not turn with the car, and slip builds until grip removes it. `g` is the
   ground speed under the car:
   - throttle above 0: `f += accel × throttle × dt`, at most `max_speed × g`; above that cap
     (on slower ground) throttle adds nothing and `f` falls to the cap at `brake × dt`, as it does
     to `-reverse_speed × g` in reverse;
   - throttle below 0 while `f > 0`: `f -= brake × |throttle| × dt`, not below 0;
   - throttle below 0 while `f <= 0`: `f -= accel × |throttle| × dt`, not below
     `-reverse_speed × g`;
   - throttle 0: `f *= (1 − drag × dt).max(0)`;
   - lateral: `l *= (1 − grip × dt).max(0)`, with `handbrake_grip` while the handbrake is held;
     the handbrake does not brake on its own;
   - yaw: `steer × turn_rate × dt × k`, with `k = (f / turn_speed).clamp(−1, 1)`, or
     `k = sign(f)` (0 at rest) when `turn_speed <= 0`, so it never turns standing still,
     steers the other way in reverse, and never divides by zero (`f` here is the forward speed
     on the old heading); one tick's yaw is clamped to π, then the heading wraps by one ±2π
     (above π subtract, at or below −π add);
   - the new velocity is `f × forward + l × side` on that same new heading, then the move.
4. `FollowCamera2d`: move the centre only by the amount the target is outside the dead zone,
   smoothed by `1 − exp(−smoothing × dt)` (platform `exp` is fine: frame clock, cosmetic; 0
   smoothing snaps), then clamp the view inside the bounds (centred when the map is smaller than
   the view); `origin_px` and `world_to_px` floor `pos × ppm` (the origin is
   `center − view / 2`).
5. `GridPathFollower::plan`:
   - cells and centres from `CollisionWorld::cell_at` and `cell_center`; `min_cost` is the
     cheapest finite, non-negative path cost in the class table (256 classes, scanned in order);
   - the start cell is always enterable, whatever `path_cost` says, so a body in a cell whose
     centre a blocker covers can still plan out;
   - when the goal cell is not enterable, plan to the enterable cell of its eight neighbours
     whose centre is nearest `to`, ties going by NAV-14's step order; `Unreachable` only when
     none is;
   - smoothing replaces the first cell's centre with `from` and, for a `Found` path to the goal
     cell itself, the last with `to`; the sight test is `move_circle` from `a` toward `b` in
     pieces of at most 16 × `radius`, clear when no piece is blocked (`line_of_sight` is not
     used);
   - a path of one cell (start and goal in the same cell) gives the points `[from, to]`;
   - after a plan the next point is index 1, so a re-plan never steers back to the start
     cell's centre; `Partial` paths are followed like `Found` ones; with no path yet,
     `points()` is empty and `steer` returns zero.
6. Docs: the gameplay framework and tilemap specs, `engine/README.md` and `progress.md`.

**Tests.** Generated worlds only.

- Dir8: `dir8_round_trips_headings` (every `Dir8`'s heading and vector give it back);
  `dir8_from_vector_uses_tan_22_5` (vectors just inside and outside each boundary, and zero);
  `dir8_rejects_non_finite_and_wraps_headings` (`from_vector` with NaN or infinity is `None`;
  `from_heading` at ±π, 2π + 0.1 and −3π/2).
- Walker: `walker_accelerates_and_brakes_to_rest`; `walker_brakes_when_the_wish_opposes_its_velocity`;
  `walker_slows_on_slow_ground`; `walker_faces_eight_ways_and_keeps_its_aim`;
  `walker_slides_along_walls_without_tunnelling`; `walker_comes_to_rest_in_a_concave_corner`.
- Car: `car_does_not_turn_standing_still`; `car_steers_with_speed_and_reverses_steering_backwards`;
  `handbrake_lowers_grip_and_drifts` (turning at speed with the handbrake held, lateral speed on
  the car's own axes builds above a bound, and stays lower without it); `car_hits_a_wall_without_tunnelling_and_loses_speed_into_it`;
  `car_brakes_then_reverses_up_to_reverse_speed_and_coasts_under_drag`; `car_obeys_ground_speed`;
  `car_heading_wraps_at_pi` (a full circle: the heading stays in (−π, π], `forward()` never
  jumps).
- Guards: `bad_parameters_never_run_away_or_go_nan` (walker and car: negative and zero speeds and
  rates, `turn_speed` 0, `dt` 0 and NaN, negative ground speed, a NaN wish; state stays finite and
  bounded); `long_steps_split_instead_of_asserting`.
- Camera: `camera_holds_inside_the_dead_zone`; `camera_clamps_to_map_bounds` (and centres a small
  map); `camera_origin_is_pixel_snapped` (a negative centre included, so floor is checked
  against truncation, and `world_to_px` agrees); `camera_snaps_with_zero_smoothing_and_holds_with_zero_dt`.
- Follower: `follower_walks_a_corridor_to_the_goal`; `follower_replans_on_its_cadence`;
  `follower_slides_off_a_blocked_corner`; `follower_smoothing_respects_solid_see_through_cells`;
  `follower_smoothing_keeps_the_radius_off_corners`; `follower_plans_from_and_to_cells_under_a_blocker`;
  `follower_keeps_its_path_when_unreachable_and_is_still_with_none`;
  `follower_replans_toward_a_moving_target_without_stepping_back` (at every re-plan the wish has a
  non-negative component along the previous wish); `follower_does_not_orbit_an_overshot_point`;
  `follower_replans_early_when_pinned` (a blocker added head-on across its path after planning:
  it re-plans and reaches the goal).
- Determinism: `ticks_repeat_exactly` under `det::set_strict(true)`: a walker, a car and a
  follower driven by the same inputs twice give bit-identical states, and their final position
  and velocity bits match constants recorded in the test.

**Settings.** None.

**Done when.** `cargo test -p euc_gameplay_topdown`; `cargo clippy -p euc_gameplay_topdown
--all-targets -- -D warnings`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask --
check-server`; `cargo run -p xtask -- ci`.

**Review.** No renderer, input or ECS dependency (the client turns `axis2d` into `wish` and a
heading into a sheet row with REND-22's `SpriteSheet::direction_for`); no `atan2` or platform trig
on the tick; `ArcadeCar` takes no `VehicleInput`, and seats, damage, traffic, enter/exit and
anything driven by `VehicleDesc` are not added to it: they go through the vehicles module. Game
rules (wanted levels, spawns, chase directors) stay out; y-down throughout. A plan costs about
`max_expansions` × the neighbour count × the number of blockers in cost calls, because
`path_cost` scans blockers linearly; stagger followers' cadences when many plan together.

**Built.** The crate `euc_gameplay_topdown` (layer 4, shared, ships): `Dir8` in `dir8.rs`,
`Walker` and `WalkerParams` in `walker.rs`, `ArcadeCar`, `CarParams` and `CarInput` in `car.rs`,
`FollowCamera2d` in `camera.rs` and `GridPathFollower` in `follower.rs`, with the shared guards and
`move_body` in `lib.rs`. Sim trig is `euc_math::det` only; the camera alone uses platform `exp`, on
the frame clock. `tests.rs` covers each step rule, the guards, the follower's planning, smoothing
and early re-plan limit, and `ticks_repeat_exactly` against bits recorded in strict mode.

**Follow-ups.** `move_body` and the follower's sight sweep stop splitting at 1024 pieces, so a move
longer than 1024 × 16 radii in one tick can still reach `move_circle`'s debug assert (release
truncates it and reports it blocked): clamp the delta there and document it, or document the limit.
Add cheap asserts for three guards no test pins yet: fallback ties go to the earlier neighbour in
STEPS order, grip and drag clamp at zero when `rate × dt > 1`, and the walker's wish is clamped to
length 1.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-b.md` B9, with the architect's sign-off for its `engine/layers.ron` row cited from `reviews/game33-expansion-review.md`; record `reviews/done-sweep/GAME-33.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### GAME-34 Top-down movement over any collision

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | GAME-33, TILE-06 | done |

**Scope.** `Walker`, `ArcadeCar` and `GridPathFollower` take `&euc_tilemap::CollisionWorld`, so a
top-down game that collides another way (free polygons, a physics world, a hex grid) cannot reuse
them. Add a trait in `euc_gameplay_topdown`, `TopDownWorld`, with the queries movement uses:
`move_circle`, the ground speed at a point, a swept sight test for a radius, and what the follower
needs to plan (the cell size and a cell's path cost). `CollisionWorld` implements it in the same
crate, and the three movers take `&impl TopDownWorld`, so today's callers compile unchanged.
`euc_tilemap` stays a dependency for that impl; the follower keeps `euc_nav`'s grid paths, which
already take closures. A game or starter outside this repository that calls the movers keeps
compiling, since `CollisionWorld` still fits. Tests: the existing `tests.rs` passes as is, and one test moves a walker through a stub
world that is not a `CollisionWorld`. Bodies stay circles; an oriented-box body is a later TILE WP
when a game asks.

**Spec.** The gameplay-framework spec's top-down section; the tilemap spec's collision queries;
GAME-33's Review (no renderer, input or ECS dependency still holds).

**Built.** In `world.rs`: `TopDownWorld` (`move_circle`, with its contract documented, and
`ground_speed`) for the movers, and `TopDownGrid: TopDownWorld` (`cell_at`, `cell_center`,
`path_cost`, `min_path_cost`) for the planner, both implemented for `CollisionWorld` in the same
file. `Walker::step`, `ArcadeCar::step` and `move_body` take `&(impl TopDownWorld + ?Sized)` and
`GridPathFollower::plan` takes `&(impl TopDownGrid + ?Sized)`, so a `CollisionWorld` and a `&dyn`
world both work and callers compile unchanged. The crate re-exports `Moved` and `GridCell`, so an
implementation needs no direct dependency on the tilemap or navigation crates. The sight
sweep the follower smooths with is `move_circle` in pieces, so the trait needs no ray query.
`movers_take_any_top_down_world` moves a walker, a car and a plan through a half-plane world that
is not a `CollisionWorld`; the existing tests pass unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-b.md` B10 and B14 (full read); record `reviews/done-sweep/GAME-34.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### GAME-35 Plan to the nearest reachable cell

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | GAME-34 | done |

**Scope.** When the goal cell is blocked, `GridPathFollower::plan` tries only its eight
neighbours, so a goal in the middle of anything wider than a cell (a crate, a car, a building
door set into a wall) returns `Unreachable`. Search rings outward from the goal cell, up to a
radius in cells (a new `plan_near(.., max_ring)`; `plan` keeps its behaviour with a ring of 1),
and pick the enterable cell nearest the goal point, ties going to the one nearest the walker.
Tests: a goal at the centre of a 3×3 blocked block is reached at its edge; a goal with no
enterable cell within the radius is `Unreachable`; ties are deterministic.

**Spec.** The gameplay-framework spec's top-down section; `follower.rs`.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_gameplay_topdown`; `cargo run -p xtask -- ci`.

**Built (review).** `plan_near` and a `nearest_enterable` helper in `follower.rs`. Ring `k`'s
cells come out in a fixed order: the eight NAV-14 step directions scaled by `k` first, so ring 1
is the old neighbour order, then the rest of each side. Cells compare by squared distance to
`to`, then to `from`, then by ring order. There is one deliberate change for `plan`: where two
neighbours tie on distance to `to` (a goal at a blocked cell's centre ties all four sides), the
old code took the first in step order and now takes the one nearest the walker, as this WP asks.
The existing follower tests pass unchanged. New tests:
- the centre of a 3×3 crate is `Unreachable` with `plan` and is reached at the side facing each
  of four walkers with two rings;
- an off-centre goal goes to its own side;
- a 7×7 block whose open ring-3 corner (4.24) loses to a ring-4 side (4.0), and wins when held
  to three rings (this catches a search that stops at the first ring with a candidate);
- `Unreachable` for rings 0 to 2 round a 5×5 block, and `Found` at 3.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B5, with the Done when line added; record `reviews/done-sweep/GAME-35.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### GAME-36 Shared stamina and a top-down sprint

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | GAME-34 | done |

**Scope.** `euc_gameplay` has sprint with stamina for 3D pawns; the top-down `Walker` has
neither, so a game swaps two `WalkerParams` per tick and writes its own meter. Move stamina into
a small deterministic `Stamina` type both can use (drain a second, regen a second, regen delay,
an exhausted state until a recovery fraction), with the 3D movement reading it unchanged, and
give `Walker::step` an optional speed multiplier. Tests: drain, delay and regen over fixed ticks;
exhaustion holds until the threshold; the 3D movement tests pass unchanged.

**Spec.** The gameplay-framework spec's movement and attributes sections, and its top-down
section.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_gameplay_topdown`; `cargo run -p xtask -- ci`.

**Built (review).** Moved from P4 to P3c after the second round of feedback from a 2D game
(2026-11-07). In `euc_gameplay_topdown`:
- **`Stamina` and `StaminaParams`** (`stamina.rs`): `max`, `drain` and `regen` a second, a
  `regen_delay_s` after the last use, and an exhausted state from empty until the meter refills
  to `recover_fraction`. `Stamina::step(params, using, dt) -> bool` drains and grants the action
  while it can be used and refills otherwise (holding the button while exhausted refills as if
  at rest); `spend(amount)` takes a one-off cost such as a dodge. Plain arithmetic, serde, no
  allocation.
- **`Walker::step_scaled(params, wish, speed_scale, dt, world)`**: `step` with the top speed
  scaled, for a sprint or a slow; `step` is `step_scaled` with 1.
- **Not done: sharing with the 3D movement.** `euc_gameplay`'s stamina is climb stamina (hang
  when empty, resume at `stamina_resume`, ladder drain), a different model, and the top-down
  crate cannot depend on `euc_gameplay` without pulling physics into the lean 2D client. The 3D
  movement is unchanged; moving it onto `Stamina` would change its goldens and is left for when
  3D sprint stamina is built.

Tests (`tests.rs`): `stamina_drains_waits_then_refills`,
`stamina_exhaustion_holds_until_the_recovery_fraction`, `stamina_spend_and_bad_input`,
`walker_step_scaled_by_one_is_step_and_a_sprint_is_faster`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B5, with GAME-51 filed and the Done when line added; record `reviews/done-sweep/GAME-36.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### GAME-37 Top-down perception

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | GAME-34, TILE-06 | done |

**Scope.** Top-down NPCs in every 2D game ask the same questions: can this guard see the player
(range, a view cone, line of sight), who heard that shot (a radius), and how long before it
reacts. `euc_behavior`'s perception is for 3D brains over physics. Add a small per-target
`Perception` to `euc_gameplay_topdown`: sight by range, cone and the world's line of sight, a
near ring noticed in any direction, hearing events with a radius, a reaction delay before
awareness, and a last-known position that fades. Tests: range, cone and wall cases; the reaction
delay and the memory fade over fixed ticks; hearing through walls; deterministic order.

**Spec.** The gameplay-framework spec's top-down section; the behaviour spec's perception (for
the 3D model it does not replace).

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_gameplay_topdown`; `cargo run -p xtask -- ci`.

**Built (review).** `perception.rs`:
- **`TopDownSight`**, the one query perception needs (`line_of_sight`), implemented for
  `CollisionWorld`.
- **`PerceptionParams`** (sight range and half angle, near range, reaction and memory seconds)
  and **`SoundEvent { pos, radius }`**.
- **`Perception`** for one NPC and one target: `can_see(params, world, eye, facing, target)`
  (cone by a dot product against `det::cos`, then line of sight), and `step(params, world, eye,
  facing, target, sounds, dt) -> Awareness`. Sight raises `Noticing` to `Aware` after
  `reaction_s` in view (a glimpse restarts it); a heard sound (the nearest) moves the
  last-known point and makes an unaware NPC `Noticing`; with nothing sensed for `memory_s` the
  NPC forgets. `last_known`, `confidence` (1 falling to 0 over the memory), `sees`, `alert` and
  `forget`.
- **`heard_by(sound, listeners, out)`** lists the listeners in earshot, in slice order.

Tests (`tests.rs`): `sight_needs_range_cone_and_line_of_sight`,
`awareness_waits_for_the_reaction_then_fades_from_memory`,
`sounds_are_heard_within_their_radius_through_walls`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B3 (sample, passed; built in f825b5e5), with the Done when line added; record `reviews/done-sweep/GAME-37.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### GAME-43 Saves remember destroyed authored entities

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | GAME-31 | done |

**Scope.** A save holds a tombstone list: the guids of authored or derived persistent entities
destroyed before it was taken. When the level, or a streamed cell, loads, the entities on the
list are despawned before the cell activates, so destroyed content does not come back on a
reload. Runtime guids never go on the list: a load despawns those itself (GAME-31). Bump the save
schema, with a migration that adds an empty list. Tests: `destroyed_authored_entity_stays_gone_after_reload`,
`tombstones_skip_runtime_guids`, `old_saves_load_with_no_tombstones`.

**Spec.** Gameplay-framework "Save/load in a streamed world" (destroyed authored entities in
`CellDelta`); `reviews/game31-pr397-review.md` F1.

**Built.** In `save.rs`:
- The `Tombstones` resource (a sorted set that refuses runtime guids).
- `destroy(world, entity)`, which records a tombstone for a `Persistent` entity with an authored or
  derived guid, then despawns it.
- `apply_tombstones(world)`, for the level or cell loader to call before content activates.
- `GlobalSave.tombstones`, written by `capture_save` as guid bits. A file with 0 or a runtime guid
  in it is refused as damaged.
- `restore_save` replaces the world's tombstones with the save's and despawns what they name, counted
  in `Restored::tombstoned`.
- `SAVE_SCHEMA` is 3, and `MIGRATE_ADD_TOMBSTONES` adds the empty list to a schema 2 save.

The list is global, not per `CellDelta`, because cells stay empty until world partition records
them. No level or cell loader exists yet to call `apply_tombstones`.

Tests in `tests/save_tombstones.rs`:
- `destroyed_authored_entity_stays_gone_after_reload`: reloads into a fresh copy of the level, then
  clears a late-loaded cell entity and carries the list into the next save.
- `tombstones_skip_runtime_guids`: covers a minted guid, a non-persistent entity, and a file naming a
  runtime guid.
- `old_saves_load_with_no_tombstones`.

After review (`reviews/game43-pr402-review.md`):
- `restore_save` documents the canonical load: reload the level, then the save.
- `Restored::dropped_tombstones` counts the live tombstones the save does not hold, and a load
  that drops any warns once (`euc.gameplay`). Loading in place brings such an entity back only as
  the save holds it, not as the level authored it. This is tested by
  `an_in_place_load_reports_entities_destroyed_after_the_save`.
- WPART-13 now depends on GAME-43, because its cell deltas take the tombstones over.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-b.md` B2; record `reviews/done-sweep/GAME-43.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### GAME-44 Client smoke follows its gameplay volume

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | GAME-32 | done |

**Scope.** A `gameplay-vfx` feature on `euc_client` turns on `euc_vfx` and an optional
`euc_gameplay` dependency (downward, so no `layers.ron` change). With it, a client system sets
the occluder volume of the `Occluding` `euc_vfx::Emitter` on each `SightBlocker`'s entity from
`smoke_volumes_at(world, drawn_tick)` every frame, keeping its colour; a finished volume draws
nothing. Test: `client_smoke_occluder_matches_the_server_volume_at_the_drawn_tick`, with a
networked smoke from `euc_gameplay_net` and the occluder compared bit for bit with the server's
`smoke_volume` at the tick the client draws.

**Spec.** Gameplay-framework "Done (sight-blocking volumes, GAME-32)"; VFX-11 (VFX-D6);
`reviews/game32-pr399-review.md` F1.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo clippy -p euc_client --features gameplay-vfx --all-targets -- -D warnings`; `cargo test -p euc_client --features gameplay-vfx --test client_smoke`; `cargo run -p xtask -- ci`.

**Built.** `euc_client`'s `gameplay-vfx` feature (off by default) turns on `euc_vfx`, `euc_gameplay`
and `euc_ecs`. `src/smoke.rs` has `draw_smoke(world, tick)`, which sets the occluder volume of the
`Occluding` emitter on each blocker's entity from `smoke_volumes_at`, keeping its colour and
writing only when the volume changed. `install_smoke_occluders` adds it as the `Frame` system
`client.smoke_occluders` at `euc_gameplay::sight_tick`, the physics tick gameplay reads sight
at, which `euc_gameplay` now exports. No `layers.ron` change: every edge is downward from L5.
Test: `tests/client_smoke.rs` `client_smoke_occluder_matches_the_server_volume_at_the_drawn_tick`, on
`euc_gameplay_net`'s harness scene. A networked smoke spawned on the server is drawn on the
client every 10 frames from before it starts to after it ends, and the occluder is the server's
`smoke_volume` at the client's tick bit for bit while it lives, and empty otherwise. No
workspace crate turns `gameplay-vfx` on, so only two `ci/pre-merge.ron` steps cover the feature:
`clippy client gameplay-vfx` and `test client gameplay-vfx` (`reviews/game44-ci-ruling.md`).
After review (`reviews/game44-pr401-review.md`): `draw_smoke` writes the occluder through
`get_mut` instead of cloning the emitter. #401 left this WP's status at todo, and that is fixed
here too.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-a.md` A3, with the qa-lead sign-off for `engine/ci/pre-merge.ron` (`reviews/game44-ci-ruling.md`:3), with the Done when line added; record `reviews/done-sweep/GAME-44.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### GAME-45 Cell deltas in save files

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-13, GAME-43 | done |

**Goal.** A save of a streamed world holds what the player changed in each cell, and a load
hands it back to world partition, which applies it as each cell streams in. The save side of
world partition's persistence hooks: WPART-13 built the `euc_world` half (`CellDelta`,
`CellDeltas`, `capture_deltas`, `load_deltas`, the `unplaced` intake) and left `euc_gameplay`
unchanged. Destroyed authored entities that a cell's delta holds leave the save's global
tombstone list, and a schema 3 save's list goes into `unplaced`, so its entities stay gone cell
by cell.

**Read first.** Gameplay-framework spec: "Save/load in a streamed world", Implementation status
(GAME-31, GAME-43). World-partition spec: "Done (persistence hooks, WPART-13)"; WPART-13's
**Built** paragraph in its build spec (load needs an unloaded world; destroyed means despawned;
released and adopted entities). `euc_gameplay/src/save.rs` (`SaveGame`, `GlobalSave`,
`CellDelta { cell, data }`, `Tombstones`, `capture_save`, `restore_save`, `Saves`, the
migrations); `euc_world/src/activate/persist.rs` (the public calls), `src/partition.rs`,
`src/plugin.rs` (the lock order: partition, IO, world).

**Change.** `euc_gameplay`: `src/save.rs` (the hook, `SavedCells`, `capture_save_with`,
`restore_save_with`, `Saves::cells`, `SaveError::Cells`, schema 4 and its migration); a new
`src/save_world.rs` (`euc_gameplay::save_world`), compiled only with a new `world` feature that turns on an optional
dependency on `euc_world` (L4 to L3, a lower layer: no `layers.ron` change); `tests/save_cells.rs`
(needs the feature). `euc_world`: `Activation::owned_entities` in `src/activate.rs`, read-only.
`engine/ci/pre-merge.ron`: a clippy and a test step with the feature, which no workspace crate
turns on.

**Where the join lives.** The saves run as a system inside the world; the partition is held
beside it (it is not a resource, because its update takes the world). `euc_gameplay` names no
`euc_world` type in its core: it defines a hook, `CellStore`, that the game registers on `Saves`
as it registers participants. The engine's implementation over a `WorldPartition`
(`PartitionCells`) lives behind the `world` feature, so a 2D game that links `euc_gameplay`
links no world partition, and an open-world game turns the feature on instead of writing the
glue itself.

**API.**

```rust
// euc_gameplay, always
pub const SAVE_SCHEMA: u32 = 4;
pub const MIGRATE_CELL_TOMBSTONES: Migration;      // from 3: the payload is unchanged
pub enum SaveError { /* … */ Cells(String) }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedCells {
    pub cells: Vec<CellDelta>,            // ascending by cell, none empty
    pub tombstones: Vec<EntityGuid>,      // the save's global list, sorted
    pub owned: BTreeSet<EntityGuid>,      // saved in their cell, so not in global.pawns
}
pub trait CellStore: Send + Sync + 'static {
    fn save_cells(&self, world: &World, tombstones: &BTreeSet<EntityGuid>)
        -> Result<SavedCells, SaveError>;
    fn load_cells(&self, world: &mut World, cells: &[CellDelta], tombstones: &[EntityGuid])
        -> Result<(), SaveError>;
}
pub fn capture_save_with(world: &World, participants: &[Arc<dyn SaveParticipant>],
    cells: Option<&dyn CellStore>, header: SaveHeader) -> Result<SaveGame, SaveError>;
pub fn restore_save_with(world: &mut World, game: &SaveGame,
    participants: &[Arc<dyn SaveParticipant>], cells: Option<&dyn CellStore>)
    -> Result<Restored, SaveError>;
pub struct Saves { /* … */ pub cells: Option<Arc<dyn CellStore>> }

// euc_gameplay::save_world, feature `world`
pub fn save_partition_cells<B: AsRef<[u8]>>(partition: &WorldPartition<B>, world: &World,
    tombstones: &BTreeSet<EntityGuid>) -> Result<SavedCells, SaveError>;
pub fn load_partition_cells<B: AsRef<[u8]>>(partition: &mut WorldPartition<B>,
    cells: &[CellDelta], tombstones: &[EntityGuid]) -> Result<(), SaveError>;
pub struct PartitionCells<B = Vec<u8>> { /* Arc<Mutex<WorldPartition<B>>> */ }
impl<B: AsRef<[u8]>> PartitionCells<B> {
    pub fn new(partition: Arc<Mutex<WorldPartition<B>>>) -> Result<Self, SaveError>;
}
impl<B: AsRef<[u8]> + Send + 'static> CellStore for PartitionCells<B> { /* … */ }

// euc_world
impl Activation {
    pub fn owned_entities(&self) -> impl Iterator<Item = (CellId, Entity)> + '_;
}
```

**Steps.**
1. Save. `capture_save_with` asks the store first, with the world's `Tombstones`.
   `save_partition_cells` takes `capture_deltas` (the stored deltas and every live cell read in
   full), writes each as `CellDelta { cell: CellId::to_bits(), data: euc_world::CellDelta::encode() }`
   ascending by cell, and makes the global list the world's tombstones plus the deltas' unplaced
   ones, less every guid a cell's delta lists as removed. It is refused while persistence is off.
2. Owned entities are saved in their cell. A persistent entity a live cell spawned or adopted
   is in the cell's delta (changed components, or whole when adopted), so `global.pawns` leaves
   it out: a load into a fresh world would otherwise spawn it bare before its cell, and the
   cell keeps a live guid and skips its authored copy. A released entity belongs to no cell and
   is a pawn again.
3. Load. `restore_save_with` hands the cells and the global list to the store before it changes
   the world, so a refusal leaves the world as it was. `load_partition_cells` decodes every delta
   (a malformed one, a newer one or a cell twice is `Corrupt`), puts the global list in
   `unplaced`, and calls `load_deltas`, which is refused while cells are live (`SaveError::Cells`).
   So a streamed world loads into a partition with no live cells: a fresh one, made with the
   fresh world (the canonical load of GAME-43, reload the level then restore, for a streamed
   world). The tombstones resource is the global list as before; cell content's tombstones live
   in the cells.
4. No store. Without one, `cells` is written empty and a save's cells are not applied; a load
   that ignores cells warns once with the count.
5. The lock. `PartitionCells` holds the partition the stream plugin holds. The saves system runs
   with the world held, and the plugin takes the partition before the world, so the store takes
   the partition with `try_lock`: a busy partition fails that save or load with
   `SaveError::Cells` and never waits.
6. Schema 4. The payload's shape does not change, but `global.tombstones` now leaves out what the
   cells hold, and `global.pawns` what the cells own. A schema 3 build reading a schema 4 file
   would bring back every destroyed entity a cell holds, so the schema goes to 4 and a build
   that reads 3 refuses it. `MIGRATE_CELL_TOMBSTONES` (3 to 4) leaves the payload as it is: a
   schema 3 list is all unplaced, which is correct, and its `cells` were always empty (no
   migration can place a guid in its cell: it sees only the save, not the manifest).

**Tests.** `tests/save_cells.rs` (feature `world`), on `ScriptedIo` with a real `World` and
`WorldPartition`: `a_streamed_save_keeps_changes_in_live_and_unloaded_cells` (a change and a
destroy in a cell that has unloaded and in one that is live, saved through `Saves` to bytes,
loaded into a fresh world and partition and streamed back),
`a_tombstone_a_cell_holds_leaves_the_global_list`,
`a_persistent_entity_a_cell_owns_is_saved_in_its_cell_not_as_a_pawn`,
`a_schema_3_save_with_tombstones_stays_gone_cell_by_cell` (the migration fixture: a schema 3
file with tombstones from two cells loads, each cell takes its own as it streams in, and a save
between the two keeps only the unplaced one global), `a_schema_4_save_is_refused_by_a_schema_3_build` (now `a_save_with_cells_is_refused_by_a_schema_3_build`),
`loading_into_live_cells_is_refused_and_leaves_the_world_alone`,
`a_damaged_cell_delta_is_refused`, `a_busy_partition_fails_the_save_without_waiting`,
`the_same_play_gives_the_same_save_bytes`, `without_a_store_cells_are_written_empty`.

**Settings.** None. Persistence is turned on by registering the store.

**Done when.** `cargo test -p euc_gameplay`, `cargo test -p euc_gameplay --features world --test save_cells`,
`cargo test -p euc_world` and `cargo run -p xtask -- ci` pass.

**Review.** `euc_gameplay` without the feature does not link `euc_world`. Nothing in the save
path reads a clock or iterates a default-hasher container; the same play gives the same bytes.
The store never blocks on the partition's lock. A refused load changes neither the world nor
the partition.

**Built (review).** As above. Provisional on: nothing (WPART-13 and GAME-43 are `done`).
Choices made here:
- **A hook in the core, the partition behind a feature.** `CellStore` is plain `euc_gameplay`
  (it names no `euc_world` type); `save_world::PartitionCells` and the two free functions are
  behind the `world` feature, an optional dependency one layer down. A 2D game links no
  partition and an open-world game writes no glue. The free functions serve a game that holds
  its partition some other way. No `layers.ron` change: L4 to L3 needs no peer edge.
- **Cell content is saved in its cell.** The global tombstones leave out what a cell's delta
  holds, and the pawns leave out persistent entities a live cell owns (new read-only
  `Activation::owned_entities` in `euc_world`). Without the second rule a load into a fresh world
  spawns such an entity bare before its cell streams in, and the cell then keeps the bare one
  (a live guid wins) and loses the authored entity. A released entity is a pawn again.
- **A streamed load is into a fresh partition.** The store hands the deltas over before the world
  changes, and live cells refuse the load; the world, its tombstones and the partition are left
  as they were. This is GAME-43's canonical load (fresh level, then restore) for a streamed
  world. Loading in place into live cells would need an unload-everything step in world
  partition; not built.
- **The store never waits for the lock.** The saves system holds the world and the stream plugin
  takes the partition first, so `PartitionCells` uses `try_lock`; a busy partition fails that
  save or load with `SaveError::Cells` (in the single-threaded frame loop it is never busy).
- **Schema 4 with a migration that changes nothing.** The JSON shape is the same; the meaning of
  `global.tombstones` and `global.pawns` narrows, and a schema 3 build must refuse a file it
  would load with destroyed cell content back. The migration checks the tombstones list is there.
  A schema 3 list loads into `unplaced`, and each cell takes its own (tested with a schema 3
  fixture across two cells, saved between them).
- **Without a store** saves write `cells` empty as before, and a load that ignores cells warns.
- **The bytes are not compressed** and `data` is still a JSON array of numbers inside the JSON
  payload: the spec's zstd sections and binary payload are their own work.
- **CI.** Two pre-merge steps (clippy, and `tests/save_cells.rs`) with the feature, which no
  workspace crate turns on.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): met, `reviews/done-sweep/batch26-ruling.md` P7. The save format: `SAVE_SCHEMA` 4 with `MIGRATE_CELL_TOMBSTONES` (3 to 4, payload
  unchanged), `global.tombstones` without the guids cells hold, `global.pawns` without the
  persistent entities live cells own, and `cells` filled with each cell's `euc_world::CellDelta`
  bytes ascending by cell.
- Person check (delegated, Decision Maker, 2026-11-28): met, `reviews/done-sweep/batch26-ruling.md` P8; the protected `pre-merge.ron` change is approved. The new optional dependency `euc_gameplay` → `euc_world` behind the `world`
  feature (a lower layer, so `layers.ron` is unchanged), and the two pre-merge CI steps.
- A schema 3 save whose pawns include persistent cell content loads that entity bare, as before
  this WP; no migration can tell cell content from other content.
- Loading into a running streamed world (unload every cell, load, stream again) needs a reset in
  world partition; until then a game loads into a fresh world and partition.
- A released entity is saved as a bare pawn (guid, transform, movement, respawn point); one that
  should come back whole is adopted by the cell it parks in.
- Compression of the save (zstd through `euc_compress`) and the spec's background save of the
  dirty set: not built.

**Spec.** Gameplay-framework "Save/load in a streamed world"; world-partition "Done
(persistence hooks, WPART-13)".

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch26-ruling.md` #5, with #670 retro-reviewed and clear (`reviews/done-sweep/retro-670.md`) and its protected `engine/ci/pre-merge.ron` change approved; person checks met (P7, P8); record `reviews/done-sweep/GAME-45.md`, on the ci at 488f5297 that batch 25 accepted (`ci-logs/done-sweep/main-ci-488f5297.log` and `-tail.log`; no file of its crates changed up to df3cce6e). Every dependency is `done`.

### GAME-46 Effects deal damage through the damage pipeline

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | GAME-06 | done |

**Goal.** Off the P3b → P4 gate. Filed by the GAME-06 done ruling (`reviews/done-sweep/batch9-ruling-b.md` B3). A periodic or instant
effect on a damageable attribute sends a `DamageRequest` with `DamageSource::Effect`, not a base
change, so resistance, armour, `Damaged`, `Killed` and the `DamageLog` apply to it.

**Tests.** A burning effect against a fire resistance of 0.5 halves the damage and logs `Damaged`.

**Spec.** [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md) (damage).

**Built.** `GameplayEffect` has an optional `damage_type` (a tag name, `#[serde(default)]`, so existing `.effect.ron` assets load unchanged), resolved by `EffectLibrary::add`, which refuses a name that is not a tag. In `effects.rs`, `execute` (an instant effect, or one period) skips an `Add` modifier that would lower the health attribute named by the target's `DamageTaker` and `send_effect_damage` queues a `DamageRequest` for its amount instead: `DamageSource::Effect`, the `EffectContext`'s instigator, `HitZone::Body`, no impulse, one request per such modifier. Untyped effect damage carries the new `TagId::NONE` (`u16::MAX`, never a registered id), which no resistance matches. Tests in `tests/damage.rs`: `a_burning_effect_is_halved_by_fire_resistance_and_logged` (the WP's test: 10 per period against 0.5 fire resistance applies 5, logs `Damaged` with the instigator, the type and `DamageSource::Effect`), `an_instant_effect_damages_through_armour_and_kills`, `an_untyped_effect_ignores_resistances`, `heals_and_targets_without_a_damage_taker_change_the_base`, `an_effect_with_an_unknown_damage_type_is_refused`; the GAME-06 test comment at `effects_and_damage_share_the_tick` now points at them.

Provisional on: GAME-06's pipeline order and `DamageSource::Effect` as they are; no change to saved or replicated bytes (effects and the damage log are neither saved nor replicated, and `GameplayEffect` is an asset, not save data).

Choices:
- Only an `Add` that lowers the damage taker's health is damage. A heal, a `Multiply` or `Override` on health (a "halve health" effect), lasting modifiers (a `Duration` or `Infinite` effect's modifiers are aggregated, not dealt) and other attributes change attributes as before, so GAME-05's behaviour is kept wherever there is no damage taker.
- The damage type lives on the effect, not on each modifier: one effect is one kind of harm, and it keeps the asset small. Untyped damage is a named sentinel (`TagId::NONE`) rather than an `Option` on `DamageRequest`, so the request, `Damaged` and the log keep their shape for the weapons and netcode crates.
- An instant effect's damage is queued, not applied at once, so every damage takes the same ordered pass (`(target, instigator, shot)`) whoever sent it. A period's damage lands in the same tick because `gameplay.damage` runs after `gameplay.effects`.
- Stacks and `EffectContext::scale` scale the amount before mitigation, as they scaled the base change before.

Still open:
- A dead target ignores effect damage (the pipeline drops it), but its periodic effects keep running and a heal still raises a dead target's health base; whether effects end on death is not decided.
- Predicted effects (P4m): when effects are predicted on a client, their damage requests must stay server-side like weapon damage; nothing networked changed here.
- A per-modifier damage type, if a game needs one effect to deal two kinds.

Person check:
- (Delegated, Decision Maker, 2026-12-08: decided, reviews/done-sweep/batch37-ruling.md P8.) `TagId::NONE` as the untyped damage type, visible in `Damaged` and the `DamageLog`.
- (Delegated, Decision Maker, 2026-12-08: decided, reviews/done-sweep/batch37-ruling.md P8.) A game whose effects lowered a damage taker's health now sees resistances, armour, the `Body` zone multiplier and death events apply to them (the intended change, but it changes balance).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 11; record `reviews/done-sweep/GAME-46.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`.

### GAME-47 Smoke spawns share VFX's validity rule; the blocking depth through `det::ln`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | GAME-32 | done |

**Goal.** Off the P3b → P4 gate. Filed by the GAME-32 done ruling (`reviews/done-sweep/batch13-ruling-c.md` C3). Add one predicate in
`euc_math` (for example `SightVolume::is_valid`): finite centre, size and `core_depth`, no
negative size, and a unit rotation within a stated tolerance. `smoke_volume` returns `None` for a
spawn whose volume fails it, so the volume neither blocks sight nor draws, and
`NetSightBlocker::spawn` returns `None` for such a spawn. `SightBlocking::blocking_depth` uses
`euc_math::det::ln`, not the platform's `f32::ln`, so a replay on another OS keeps its boundary
ticks. Optional: `sight_blocked` reads the tick's `SightBlockers` resource instead of collecting
and sorting the blockers again on every call. VFX-22 refuses with the same predicate.

**Tests.** A spawn with an infinite `core_depth`, and one with a non-unit rotation, blocks nothing
in `perceive`, the EQS test or `sight_blocked`, and `smoke_volumes_at` gives it empty;
`blocking_depth` equals `-det::ln(1 − opacity)` to the bit in strict mode.

**Spec.** [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md) (sight blockers).

**Built (review).** `euc_math::SightVolume::is_valid` (finite centre, size and `core_depth` from 0 to `SIGHT_MAX_SIZE` (100 km, added in review so no size squared overflows to infinity or NaN), unit rotation within `SIGHT_ROTATION_TOLERANCE` 1e-3) is the one rule. `smoke_volume` returns `None` for a spawn that fails it (`SmokeSpawn::is_valid`), and `NetSightBlocker::spawn` too. `blocking_depth` uses `det::ln`. VFX-22 uses the same predicate. Tests: `tests/sight.rs::an_invalid_spawn_blocks_nothing_and_draws_nothing` (an infinite depth, a skewed box, a radius of 2e19 and a depth past the bound), `tests/sight_strict.rs::the_blocking_depth_goes_through_det_ln` (fails on the old code), and the net round trip.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, clear in `reviews/p4m-b2-pr589-review.md`, with its protected `euc_rhi/src/queue.rs` change (`5102dee6`) approved; that review wrongly said no protected path was touched; record `reviews/done-sweep/GAME-47.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### GAME-48 Movement on the tick through `euc_math::det`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | GAME-03 | done |

**Goal.** Off the P3b → P4 gate. Filed by the GAME-03 done ruling (`reviews/done-sweep/batch16-ruling-c.md` C10). Movement is
predicted on the client and simulated on the server, but uses platform transcendentals:
`intent.rs` `forward`/`right` (`look_yaw.sin/cos`), `movement.rs` `yaw_of` (`atan2`) and the slope
cosine, `look_angles`, and `interaction.rs`:201 to :203. Route them through `euc_math::det`, and then
the `gameplay_run_scenario` description can drop "on this machine".

**Tests.** In strict mode a scenario's trace hash is pinned and equals the `det::` formula.

**Spec.** [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md) (movement).

**Built.** `MoveIntent::forward` and `right` use `det::sin` and `det::cos`; `look_angles`
and movement's `yaw_of` use `det::atan2`; the ledge check's slope cosine uses `det::cos`; and
interaction's view direction is `look_dir` (already on `det`), the same formula. Rotations the tick
writes from a yaw (the pawn's `WorldTransform` after each step and on respawn and spawn, the
course's colliders, the animation parameters' local velocity, `look_rotation`) go through a
crate-private `rotation_about`, which is `Quat::from_axis_angle` operation for operation with its
sine and cosine on `det`. Effects' `Multiply` stacking (`magnitude^stacks`) uses `det::pow`. The
scenario report's `EndsNear` distance squares by multiplying, not `powi`. The `gameplay_run_scenario`
description (in this crate's agent surface, not the MCP crate) now says the trace hash is the same on
every run and, with strict maths (`math.strict`), on every platform.

Choices. Outside strict mode every `det::` function calls the platform's own, so every value is the
same bits as before (no golden changed, and no replicated byte changes shape or value); in strict mode
predicted and simulated movement values change by the soft functions' at most 1 ulp, the same on
client and server. `rotation_about` lives in `euc_gameplay` rather than changing
`Quat::from_axis_angle` in `euc_math`, which every module calls and whose strict-mode bits other
crates' goldens may hold; that change is listed below. Effects keep `pow` rather than a multiply loop
so the non-strict bits stay put.

Tests. `tests/movement_strict.rs` (its own binary, as strict mode is process-wide):
`a_scenarios_trace_hash_is_pinned_in_strict_mode` runs a slanted, strafing vault scenario twice in
strict mode and pins its trace hash (`0x66a669934b5a0fb2`); `movement_trig_equals_the_det_formulas`
checks `forward`, `right`, `look_dir` and `look_angles` bit for bit against the `det::` formulas
over 20,001 yaws and pitches; `no_platform_transcendentals_in_the_crate` fails on any platform
`sin`, `cos`, `atan2`, `exp`, `ln`, `powf`, `powi` (and the rest) or `Quat::from_axis_angle` in
`euc_gameplay/src` (since VER-41, #899, `xtask check-det-math` checks this for every shared crate,
`euc_gameplay` among them, and the crate's own scan was removed; since MATH-14,
`from_axis_angle` is on `det` and `rotation_about` is gone; batch37-ruling.md D1).

Provisional on: nothing (GAME-03 is `done`).

Still open:
- `euc_math::Quat::from_axis_angle` still calls the platform's `sin` and `cos`. Routing it through
  `det` (as `Vec2::from_angle` and `Quat::slerp` are) would cover every caller, and would let
  `rotation_about` go; it is a math change whose strict-mode bits other crates' tests may pin, so it
  belongs in a MATH WP. Built as MATH-14 (done, math build spec): `from_axis_angle` is on `det`,
  `rotation_about` is gone, and the guard no longer bans `from_axis_angle(`; the pinned hash is
  unchanged.
- `euc_gameplay_net`'s hit-registration scenes (`hitreg.rs` `aim_at`, a scripted target's turn) and
  its animation fixture (`anim.rs`, a keyed turn and a scripted speed) call `f32::sin`; they are test
  scripts and fixtures, not the tick, and that crate is networking work (P4m).
- `euc_gameplay_camera`'s rotation lag (`exp`) and its rig rotation (`from_axis_angle`), and
  `euc_gameplay_topdown`'s follow camera (`exp`), are cosmetic and run on the frame clock, not the
  tick.
- (Carried to VER-23, batch37-ruling.md P1.) Person check: the pinned hash also depends on physics' queries being the same bits across
  platforms, and was pinned on x86-64 Linux; run `cargo test -p euc_gameplay --test movement_strict`
  on an ARM machine and on Windows (VER-23's cross-platform run) and see the same hash.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 12; record `reviews/done-sweep/GAME-48.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`. Carried to VER-23: see its Person-check lines.

### GAME-49 Check the checkpoint save before a mission retry loads it

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | GAME-11 | done |

**Goal.** Off the P3b → P4 gate. Filed by the GAME-11 done ruling (`reviews/done-sweep/batch19-ruling-b.md` B2). `load_checkpoint_save`
applies the slot before it looks at the journal inside, and checkpoint saves are written on a later
tick and can be turned off, so the slot can hold another mission (the world rolls back to it while
the failed journal is put back) or an older run of this one (accepted). Decode the save and check
the mission and checkpoint before restoring it.

**Tests.** A retry when the slot holds another mission's save, and a retry when the checkpoint save
is still pending.

**Spec.** [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md) (missions).

**Built.** `retry_mission` reads and decodes the checkpoint slot and checks its journal (this mission, under way, at the checkpoint the failed journal last reached) before restoring it; otherwise the world stays and the journal rewinds as without a save. Tests: `euc_narrative/tests/mission.rs::a_retry_ignores_a_checkpoint_save_of_another_mission`, `a_retry_ignores_a_checkpoint_save_from_before_the_checkpoint` (both fail on the old code).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row GAME-49; record `reviews/done-sweep/GAME-49.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### GAME-50 gameplay_* reads are capped and skip linked folders

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | — | done |

**Goal.** Off the P3b → P4 gate. Filed by the GAME-25 done ruling (`reviews/done-sweep/batch19-ruling-a.md` A5, F2). `read` reads any
project file whole, with no size cap or extension check, and reads `full` after checking `real`;
`walk` follows directory links to depth 16. Read `real`; accept only `.move.ron` and
`.scenario.ron`; cap a read (for example 1 MiB); do not descend into symlinked directories.

**Tests.** An oversize file and a link loop are refused or skipped.

**Spec.** [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md) (agent surface).

**Built.** `GameplaySurface::read` accepts only `.move.ron` and `.scenario.ron` (checked on the argument and on the canonical path, so a link named like an asset cannot read another file), reads the canonical path it checked, and refuses a file over `MAX_GAMEPLAY_ASSET_BYTES` (1 MiB) through a `take` read. The asset walk uses `DirEntry::file_type`, so it never descends into a linked folder. Test: `agent_surface::tests::oversize_assets_other_files_and_linked_folders_are_refused_or_skipped` (oversize scenario, a `.txt`, a link loop, a link out of `content/`, a `.scenario.ron` link to a `.txt`).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row GAME-50; record `reviews/done-sweep/GAME-50.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### GAME-51 3D sprint stamina on the shared `Stamina`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | GAME-36 | done |

**Goal.** Off the P3b → P4 gate. Filed by the GAME-36 done ruling (`reviews/done-sweep/batch21-ruling-b.md` B5): GAME-36's Scope said
"with the 3D movement reading it unchanged", which was not done (`euc_gameplay`'s stamina is climb
stamina; 3D sprint stamina is not built). When the 3D pawn gets sprint stamina, it uses one shared
`Stamina` type, in a crate both `euc_gameplay` and `euc_gameplay_topdown` may depend on without
pulling physics into the lean 2D client.

**Tests.** The 3D movement goldens are unchanged with stamina off; drain and regen over fixed ticks
match `euc_gameplay_topdown`'s.

**Spec.** [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md) (movement).

**Built (review).** `Stamina` and `StaminaParams` moved, unchanged, from `euc_gameplay_topdown` into a new crate, `euc_gameplay_stamina` (serde only, layer 3, below both gameplay crates, so neither needs a peer edge and the 2D client links no physics through it); `euc_gameplay_topdown` and `euc_gameplay` re-export it. The meter's tests (`stamina_drains_waits_then_refills`, `stamina_exhaustion_holds_until_the_recovery_fraction`, `stamina_spend_and_bad_input`) moved with it into `euc_gameplay_stamina/src/tests.rs`, so the crate tests alone (review N7). No existing crate fitted: `euc_math`, the only lower crate both already use, has no dependencies by design (its spec), and the type derives serde. The new crate needed a row in the protected `engine/layers.ron`, which is in its own commit for the architect. `euc_gameplay` gains the optional `SprintStamina` component (`params`, `meter`): `gameplay.movement` steps it through `SprintStamina::gate` before `step_movement`, using it while the intent would sprint on the ground (sprint held, moving, standing, walking or sprinting) and clearing `sprint` when the meter refuses. A pawn without it moves exactly as before, and climb stamina is untouched. Tests (`tests/sprint_stamina.rs`): `sprint_drains_the_shared_meter_then_walks_until_it_recovers` (the pawn's meter equals a bare `Stamina` stepped with the same input on every tick; sprint for 60 ticks, walk 30 while it refills to half, sprint again; released, it refills) and `a_meter_that_never_empties_leaves_movement_unchanged` (a scripted run's trace is bit-identical with and without the component); every existing `euc_gameplay` test, the replay and movement hashes included, passes unchanged. Not built: `SprintStamina` is not registered for snapshots (a registered column would change every world's snapshot bytes), and networked prediction (`euc_gameplay_net`) does not step it. Predicted pawns carry `ExternalStep` on both sides and the pawn step never reads the meter, so the server and the owner agree and nothing mispredicts, but sprint is unlimited online: the owner's pawn sprints freely and its meter is frozen, an unowned server bot (stepped by `gameplay.movement`) is limited by its meter, and a pawn handed from a bot to a player keeps a meter that no longer moves. Review B-S3 made the gap visible: `gameplay_net.stamina_unpredicted`, on both sides, logs one warning and marks the pawn with `SprintStaminaUnpredicted` the first time a pawn carrying `SprintStamina` is predicted (on the server, owned and stepped by prediction; on a client, `Predicted`), once in the pawn's life; test `a_predicted_pawn_with_sprint_stamina_warns_once_on_each_side` (`euc_gameplay_net`). Predicting the meter is GAME-53.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #10; predicting sprint stamina is GAME-53's; record `reviews/done-sweep/GAME-51.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### GAME-52 Frame presentation follow-ups

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | GAME-29, GAME-30 | done |

**Goal.** Off the P3b → P4 gate. Filed by the GAME-29 and GAME-30 done ruling (`reviews/done-sweep/batch22-ruling-b.md` B6), from
their Still open items.
- Remove the per-tick and per-frame allocations: `PresentWatch`'s box, and the lists built by
  `look_rig` and `present_cameras`. Use a cached query and scratch buffers, and add them to the
  `present_record_alloc` count.
- Push resolved-setting changes into `ShakeSettings` without the game refreshing it.

**Tests.** Zero allocations over 600 presented frames; a settings change reaches the shake in the
next frame.

**Spec.** [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md) (camera).

**Built (review).** Allocations: `PresentWatch` is inserted once and counted in place (`PresentWatch::count_tick`, what `gameplay.camera` does each tick under `Frame`), and `CameraClock` is advanced in place. A new `FramePresenter` keeps cached queries for the rigs and the controllers plus scratch lists, and does what `present_frame` does (`FramePresenter::present`, `FramePresenter::look_rig`); the plugin's `LateLatch` callback owns one. `present_frame`, `present_cameras` and `look_rig` keep their signatures for a client with its own frame loop. One more allocation was in the camera collision sweep and the aim probe: `SceneQuery::sweep` built a shared (reference-counted) sphere on every call. It now builds a sphere on the stack, the same ball, so results are unchanged; this is an `euc_physics` change. Settings: `ShakeSettingsFeed` is a lock-free handle (one atomic) that holds the shake settings published last. `FramePresentationPlugin::shake_settings` hands it out. Before each present the driver writes a changed value into `ShakeSettings`, in place after the first insert. Until something is published the driver leaves the resource alone, so a game that writes it keeps working. The feed takes the player's settings from `euc_client`'s new `Client::on_settings_applied(listener)`, which calls the listener with the player's values when it is added and after every `apply_settings` (at start and after each Settings-screen change): `client.on_settings_applied(move |get| feed.publish_from(get))`. Tests:
- `present_record_alloc` (harness off, counting allocator): 600 presented frames over the traversal course allocate nothing. Each frame runs the tick's watch every fourth frame, the feed apply with six mid-run publishes, the look rig and the present. The frames did present.
- `tests/frame_plugin.rs` `a_published_shake_setting_reaches_the_next_frame`: twin worlds under the plugin, one with a running shake. A published scale 0, and later reduced motion through `publish_from`, makes the next frame's view equal the unshaken twin's.
- `euc_client` `tests/client.rs` `a_settings_listener_hears_every_apply`.

Decided for a person (delegated review, Decision Maker, 2026-11-28; `reviews/done-sweep/batch25-ruling.md` C2, the frame clone owned by GAME-54): the client does not connect the feed by itself, because `euc_client` does not own the gameplay world. A game that installs the plugin adds the one-line listener once at start. `CameraRig` is cloned per frame in `frame_rig`, so a rig with running shakes copies its shake list each frame; the zero-allocation run has no running shake.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #11, with its "Still open for a person" paragraph decided (C2); the frame clone is GAME-54's; record `reviews/done-sweep/GAME-52.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### GAME-53 Predict sprint stamina

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | GAME-51 | done |

**Goal.** Filed by the delegated review of PR #695 (`reviews/p4m-b5-pr695-review-b.md` S3). GAME-51's `SprintStamina` gates only pawns the movement step steps; predicted pawns carry `ExternalStep` on both sides and `euc_gameplay_net`'s pawn step never reads it. So a player's pawn sprints without limit online with a frozen meter, an unowned server bot is limited, and a pawn handed from a bot to a player keeps a meter that no longer moves. Predict the meter: carry it in the pawn's predicted mirrors on a grid both sides share, step it in the pawn step, and drop GAME-51's one-time warning.

**Tests.** A sprinting owned pawn drains and recovers the same on server and client with no rollbacks on a clean link; a correction restores the meter; bot to player hand-over keeps the meter moving.

**Built.** `NetSprintParams` (sent on a change) and `NetSprint` (the meter, lossless), both predicted and `OwnerOnly`, in `euc_gameplay_net`; `gameplay_net.pawn` gates the intent through `SprintStamina::gate` at the point `gameplay.movement` does offline and stores the meter in both; `gameplay_net.hand_over` captures `NetSprint` on every hand-over to prediction and removes it on every hand-back. `Stamina::from_parts` and `parts` in `euc_gameplay_stamina`. The GAME-51 warning, `STAMINA_UNPREDICTED` and the public `SprintStaminaUnpredicted` are removed. The new types move the gameplay registry's `schema_hash` from `0x97c362d6996e446e` to `0xd0643df1100146b2`, so builds before and after refuse each other's `Hello` (`the_sprint_mirrors_move_the_schema_hash`); no pinned hash, golden or recorded replay names these types. At most 71 bits per owned pawn per tick on the owner's snapshot (spec, movement). Tests: `tests/sprint_stamina.rs`.

**Spec.** [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md) (movement).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 17, reviewed in `reviews/p4m-b14b-pr836-review.md` (APPROVE); its `schema_hash` approval G4 stands (Q5); record `reviews/done-sweep/GAME-53.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### GAME-54 A camera frame with a running shake allocates nothing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | GAME-52 | done |

**Goal.** Filed by the delegated review of PR #695 (`reviews/p4m-b5-pr695-review-b.md` N6). GAME-52 made presentation allocation-free, but `frame_rig` still clones `CameraRig` every frame, so a frame with a running shake allocates, and shakes are when frames matter. Evaluate the rig in place or into scratch storage.

**Tests.** `present_record_alloc` with shakes running throughout 600 presented frames counts zero allocations.

**Spec.** [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md) (camera).

**Built.** Plan `plans/p4m-b15-plan.md` PR A as amended by `reviews/p4m-b15-plan-ruling.md` G1 to G3. `frame_rig` (`euc_gameplay/src/plugin.rs`) no longer clones the `CameraRig`: it computes the follow pose from the rig borrowed in the world, and only after its last early return (no physics, no rig, `follow_pose` returning `None`) takes the rig out with `std::mem::take` (the default rig's empty shake list holds no allocation), so a frame whose follow fails leaves the rig in the world untouched (G1). Nothing called while the rig is out reads this entity's `CameraRig`; `note_followed` may insert `RigFollowed`, which moves the entity to another archetype, so the rig goes back through a fresh `get_mut` (G2). The rig's output is unchanged: every existing camera, presentation and replay test passes as it was. Tests: `present_record_alloc` gains a case with two shakes that outlast the 600 presented frames (one started in the warm-up) and one that ends about a second into them, so the frame that drops a finished shake is counted (G3): zero allocations, and afterwards two shakes run and still offset the view. `a_rig_whose_target_is_gone_keeps_its_shakes` (`tests/shake.rs`): after the rig's follow target is despawned, ticks and presented frames leave the rig, its running shake and its state, equal to what it was.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row GAME-54; record `reviews/done-sweep/GAME-54.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### GAME-55 Set a predicted pawn's sprint meter from the server

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | GAME-53 | done |

**Goal.** Filed by the review of PR #836 (`reviews/p4m-b14b-pr836-review.md` N2). While a pawn is predicted, the server's `NetSprint` is its meter's source and the pawn step overwrites `SprintStamina.meter` every tick, so a game that refills the meter directly (a pickup, say) has no effect until prediction hands the pawn back; the params, by contrast, follow `SprintStamina` live. Give a game a server-side way to set a predicted pawn's meter (for example a component or call the server's pawn step reads into `NetSprint` before it steps the meter), so the change reaches the owner as a correction like any other server state. Until then `SprintStamina`'s docs state the limit.

**Tests.** A server-side refill of an owned pawn's meter reaches the owner's prediction within one round trip on a clean link, with one correction at most, and the meters agree afterwards; an unowned pawn's refill keeps working as today.

**Built.** `SetSprintMeter(Stamina)` in `euc_gameplay`: the server (or `gameplay.movement` offline) reads it once before the step gates, puts it in `SprintStamina` and, on a predicted pawn, in `NetSprint`, so the owner gets it as a correction. Tests in both crates' `tests/sprint_stamina.rs`. After the #925 review (S3): a request inserted on a client was put in the owner's meter by `gameplay.movement` (a misprediction the next correction fixed); `gameplay_net.drop_sprint_requests` now removes it unread before movement, tested by `a_client_refill_request_is_dropped_unread`.

**Spec.** [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md) (movement).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-a.md` A1, #925 (`acf1285b`): merged tree 4633ce13 = the approved head ab7c234f (`reviews/p4m-pr925-review.md` addendum); follow-ups met in #926; record `reviews/done-sweep/GAME-55.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### GAME-56 No offline LOD viewer on a networked world, whatever the install order

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | ANIM-22 | done |

**Goal.** Filed by the review of PR #845 (`reviews/p4m-b15b-pr845-review.md`). ANIM-22 has `GameplayPlugin` insert a `CameraLodViewer` in every world, and a server's `GameplayNetPlugin`, installed after it, removes it again. Make `GameplayPlugin` skip the viewer (and `gameplay.anim_lod_pin` stand down) whenever `NetworkedAnimLod` is present, so an install order with `GameplayNetPlugin` first cannot leave a server with a viewer.

**Tests.** A server world built with `GameplayNetPlugin` installed before `GameplayPlugin` has no `CameraLodViewer` and no `AnimLodViewer`; an allocation test that runs `gameplay.anim_lod_pin` over steady offline ticks with pinned and cosmetic characters counts zero allocations after warm-up.

**Built.** `GameplayPlugin` inserts its `CameraLodViewer` only in a world without `NetworkedAnimLod`, so a server that installed `GameplayNetPlugin` first never gets one and nothing writes an `AnimLodViewer` from its camera; a server that installs `GameplayPlugin` first still has the viewer taken away by `GameplayNetPlugin`, and a client's viewer is `GameplayNetPlugin`'s, in either order. `gameplay.anim_lod_pin` already reads `NetworkedAnimLod` every tick, so it stands down whichever plugin came first; its doc comments now say so. Provisional on: ANIM-22 (done). Tests: `a_server_world_that_installs_gameplay_net_first_gets_no_viewer` (`euc_gameplay_net/tests/anim_lod.rs`: physics, then `GameplayNetPlugin` for a server, then `GameplayPlugin` and `AnimationPlugin`; with a camera rig 20 m above an animated pawn, after six ticks the world has no `CameraLodViewer`, no `AnimLodViewer` and no offline pin) and `anim_lod_pin_alloc` (`euc_gameplay/tests/anim_lod_pin_alloc.rs`, its own binary with `harness = false` and `euc_memory::CountingAllocator`: probes placed with `add_system_between` either side of `gameplay.anim_lod_pin` count its own allocations over 300 steady offline ticks after a 60-tick warm-up, with the stepped pawn and a hit-zone box pinned at Full, a game's own Half pin, and eight cosmetic characters below Full under a camera 20 m up; 300 runs, 0 allocations).

**Spec.** [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md) (camera), [animation.md](../../modules/simulation/animation.md) (LOD update rates).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-a.md` A8, #928 (`01d3b665`): merged tree = the final head 31e2b4e3, full ci with both tests; approved at `reviews/p4m-pr928-review.md` (228befa5); record `reviews/done-sweep/GAME-56.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### GAME-57 Walk to a point: arrival and giving up

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | — | done |

**Goal.** Tap-to-walk is a few lines: `GridPathFollower` already plans, steers and re-plans when
pinned; it also says when the body has arrived and when it has given up, so a game stops the
walk and shows the player. Asked for by a game that wrote its own steering and stuck test.

**Read first.** `euc_gameplay_topdown/src/follower.rs`; `docs/what-to-use.md`.

**Change.** `follower.rs`, `docs/what-to-use.md`.

**API.**

```rust
pub enum FollowStatus { Idle, Walking, Arrived, Stuck }
impl GridPathFollower {
    pub fn with_give_up(self, pinned_steers: u32) -> Self;
    pub fn status(&self) -> FollowStatus;
}
```

**Steps.** `Arrived` once `steer` passes the last point; `Stuck` after `pinned_replans` early
re-plans in a row that leave the body pinned, or when the plan is `Unreachable`; `Idle` before a
plan. A new `plan` resets it. `what-to-use.md` gets a row: tap to walk is `cursor_canvas`,
`screen_to_plane` (or the 2D camera's inverse), `plan`, `steer`, `status`.

**Tests.** `a_walk_arrives`; `a_walled_in_goal_is_stuck_after_the_replans`;
`a_new_plan_resets_the_status`.

**Settings.** None.

**Done when.** `cargo test -p euc_gameplay_topdown`, clippy and fmt.

**Review.** Deterministic: counts in ticks, no clock.

**Built.** As above, with one change: the give-up count is of `steer` calls in a row
that leave the body pinned (re-plans toward the same goal keep the count; a plan toward a new
goal, or a free step, resets it), since the early re-plan already fires on the first pinned
steer. `Partial` plans keep walking (the cadence re-plans); `Arrived` needs a `Found` plan.
Tests: `a_walk_arrives`, `a_walled_in_goal_is_stuck_and_a_pinned_body_gives_up`,
`a_new_plan_resets_the_status` (`tests.rs`).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-b-ruling.md` row 8: MARK; built in #1045 (`e7c870d2f`); its module-spec and progress.md lines added in the marking change; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### GAME-58 Places and moving between them

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | GAME-57, ISO-06 | done |

**Goal.** A game with several places (outdoor areas and rooms) keeps each one apart: its own
collision, its own chunk cache and ground, and a transition between them, instead of laying them
side by side in one world and clearing the cache on every change. Asked for by a game with three
outdoor places and three rooms whose ground showed a neighbour's sea past its edge.

**Read first.** `euc_gameplay_topdown`'s `TopDownWorld`; `euc_tilemap`'s `CollisionWorld`;
`euc_iso`'s `ChunkCache` (ISO-06); the canvas grade in `euc_renderer`.

**Change.** `euc_gameplay_topdown/src/places.rs` (new), `docs/what-to-use.md`, the iso module
spec's camera section.

**API.**

```rust
pub struct PlaceId(pub u16);
pub struct Places<P> { /* one P per place, the active one, and a transition */ }
impl<P> Places<P> {
    pub fn add(&mut self, place: P) -> PlaceId;
    pub fn active(&self) -> PlaceId;
    pub fn get(&self, id: PlaceId) -> Option<&P>;
    pub fn get_mut(&mut self, id: PlaceId) -> Option<&mut P>;
    pub fn go(&mut self, to: PlaceId, secs: f32);
    pub fn tick(&mut self, dt: f32) -> Option<PlaceChange>;
    pub fn fade(&self) -> f32; // 0 to 1 to 0 over the transition
}
pub struct ExitZone { pub min: Vec2, pub max: Vec2, pub to: PlaceId, pub arrive: Vec2 }
```

**Steps.** `P` is the game's (typically a `CollisionWorld`, a `ChunkCache` and its draw and
ground functions). `go` starts a transition; `tick` reports the switch at its midpoint so the game
moves the player and the camera then; `fade` gives the level a canvas grade or a dither dissolve
reads. Exit zones are rectangles the game tests the player's position against. Sim-safe: ticks,
no clock.

**Tests.** `a_transition_switches_at_its_midpoint`; `fade_rises_and_falls`; `going_to_the_active_place_does_nothing`;
`exit_zones_send_to_their_place`.

**Settings.** None.

**Done when.** `cargo test -p euc_gameplay_topdown`, clippy and fmt.

**Review.** Generic over the place type: no renderer or iso dependency in a sim crate.

**Built.** As above, with these additions. `Places::new(first)` takes the first place,
so there is always an active one (`PlaceId(0)`); `add` panics past 65,536 places. `go` returns
`bool` (false, and nothing starts, for the active place, an unknown id, or while a transition
runs, so an exit zone tested every tick starts one transition). `take_exit(&ExitZone, secs)` is
`go` that carries the zone's `arrive` in the `PlaceChange { from, to, arrive }`, since the game
needs it at the midpoint, not when the player stepped in. A `secs` of 0 switches at the next
tick; a `dt` past the end switches and ends at once; bad `dt`s count as 0. The midpoint is met
with 0.1 ms of slack so 30 ticks of 1/60 s switch a 1 s transition on tick 30. Also `current`,
`current_mut`, `iter`, `len`, `is_moving`, `ExitZone::contains` and `ExitZone::find`. Docs:
`what-to-use.md`, the iso spec's integration points (a cache and camera per place, the fade into
a `SceneGrade`), the framework spec and `progress.md`. Tests (`tests.rs`):
`a_transition_switches_at_its_midpoint`, `fade_rises_and_falls`,
`going_to_the_active_place_does_nothing`, `exit_zones_send_to_their_place`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-b-ruling.md` row 9: MARK; built in #1045 (`e7c870d2f`); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### GAME-59 Places: set the place, hop, fade in, cancel, and an exit's facing and tag

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | GAME-58 | done |

**Goal.** A game built on GAME-58's `Places` hit five gaps. It could not put the player in a
place without a transition (a loaded save, waking up somewhere, a test), so it called `go(id, 0.0)`
then `tick(0.0)`. `go` refuses the active place, so a teleport that lands in the same area needed
the game's own jump. There was no fade-in alone for a first frame or the start of a day.
`ExitZone` carries `arrive` but no facing, so the game looked the heading up again. A move could
not be cancelled.

**Read first.** GAME-58; `euc_gameplay_topdown/src/places.rs`; `Dir8::from_heading`.

**Change.** `places.rs`, `lib.rs` (export `Arrival`), `tests.rs`; the framework spec,
`progress.md`, `what-to-use.md`, the guide's places page and the make-a-game skill.

**API.**

```rust
pub struct Arrival { pub at: Option<Vec2>, pub facing: Option<f32>, pub tag: u32 }
impl Arrival { pub fn at(pos: Vec2) -> Self; pub fn facing(self, heading: f32) -> Self; pub fn tag(self, tag: u32) -> Self }
impl From<&ExitZone> for Arrival;
pub struct ExitZone { pub min: Vec2, pub max: Vec2, pub to: PlaceId, pub arrive: Vec2,
                      pub facing: Option<f32>, pub tag: u32 }
impl ExitZone { pub fn new(min: Vec2, max: Vec2, to: PlaceId, arrive: Vec2) -> Self;
                pub fn with_facing(self, heading: f32) -> Self; pub fn with_tag(self, tag: u32) -> Self }
pub struct PlaceChange { pub from: PlaceId, pub to: PlaceId, pub arrive: Option<Vec2>,
                         pub facing: Option<f32>, pub tag: u32 }
impl PlaceChange { pub fn is_hop(&self) -> bool }
impl<P> Places<P> {
    pub fn set_active(&mut self, id: PlaceId) -> bool;
    pub fn go_to(&mut self, to: PlaceId, secs: f32, arrival: Arrival) -> bool;
    pub fn hop(&mut self, secs: f32, arrive: Vec2) -> bool;
    pub fn fade_in(&mut self, secs: f32) -> bool;
    pub fn cancel(&mut self) -> bool;
}
```

**Steps.** `set_active` switches at once with no `PlaceChange` and drops a running transition
(its switch never comes; `fade()` is 0). `go_to` is `go` with an `Arrival`, and its `to` may be
the active place: a hop still fades and still reports a `PlaceChange` (from == to) at its
midpoint. `go` and `take_exit` keep refusing the active place. `fade_in(secs)` is the second half
of a transition already switched: `fade()` falls from 1 to 0, nothing is reported, and it counts
as a transition (`is_moving`, no `go` meanwhile). `cancel()` before the midpoint mirrors the time
run so far into a fade back with no change and returns true; from the midpoint on it returns
false and the move runs on, since the place has changed and the game has had its `PlaceChange`.
Facing is a heading in radians from +x toward +y; the tag is a game's own `u32`, carried only.

**Tests.** `set_active_moves_at_once_and_drops_a_transition`,
`a_hop_stays_in_the_place_and_reports_at_its_midpoint`, `fade_in_falls_from_one_with_no_change`,
`cancel_before_the_midpoint_fades_back_with_no_change`; GAME-58's tests with the new fields.

**Settings.** None.

**Done when.** `cargo test -p euc_gameplay_topdown`, clippy and fmt.

**Review.** Ticks only, no clock; still no renderer or iso type. Adding `facing` and `tag` breaks a
struct literal of `ExitZone` or `PlaceChange` in a game: `ExitZone::new` builds one without them.

**Built.** As above. The tag is a `u32`, not a type parameter, so `Places<P>`,
`ExitZone` and `PlaceChange` keep one parameter and stay `Copy`. A same-place exit zone is taken
with `go_to(exit.to, secs, (&exit).into())`; `take_exit` still refuses it. `set_active` of the
active place returns true and still drops a transition; an unknown id returns false and changes
nothing. A cancelled move, a fade-in and a move past its midpoint all return false from
`cancel`. Tests: the four above (52 in the crate).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-d-ruling.md` row 1: MARK; built in #1052 (`15e8fcc03`); no PR review on record: retro read in that ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

## Module rules for implementers

1. Players, bots and NPCs share one path for movement, weapons and damage.
2. Every gameplay random draw is seeded; client and server agree.
3. Game rules and content are data in the game; the engine ships neutral examples.

### GAME-60 Background saves

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-16, GAME-61, GAME-49 | review |

**Goal.** A requested save costs the tick only its capture. Encoding, compressing and writing happen on a thread of
their own. No save is lost, reordered within its slot, or read before it is written.

**Read first.** `reviews/game60-ruling.md`. Module spec: "Save/load in a streamed world", Performance budgets.
`euc_gameplay/src/save.rs` from `SaveStorage` and `Saves` on, `src/save_world.rs`, `saves` in `src/plugin.rs`.
`euc_narrative/src/mission.rs`: `retry_mission`, `load_checkpoint_save`. `euc_kernel`: `JobHandle::wait`, `help`.

**Change.**
- `euc_gameplay/src/save_writer.rs` (new, private): `SaveWriter`, the queue, the thread, the waits.
- `euc_gameplay/src/save.rs`: `Saves::storage` becomes `Arc<dyn SaveStorage>`; `capture`, `read_slot`, `finish`,
  `is_saving`; `save_now`, `load_now`, `run` and `take_outcomes` use the writer. Correct the note on
  `DirSaveStorage` that `euc_platform` has no `write_atomic`; the storage itself stays as it is.
- `euc_gameplay/Cargo.toml`: `euc_platform` moves from the dev-dependencies to the dependencies, for `spawn_guarded`.
- `euc_narrative/src/mission.rs`: `load_checkpoint_save` calls `saves.read_slot`.
- `euc_gameplay/tests/background_saves.rs` and `tests/bench_save.rs` (new), `euc_narrative/tests/mission.rs`.
- `docs/guide/`: a short page or section, "How do I save without a hitch, and quit safely".

**API.**

```rust
pub struct Saves {
    /// Shared with the save thread. A direct `write` here is not ordered with the saves asked for; to read a slot,
    /// use [`Saves::read_slot`].
    pub storage: Arc<dyn SaveStorage>,
    // the other public fields as now
}

impl Saves {
    /// The world as a save holds it now, with nothing encoded or written.
    pub fn capture(world: &World, kind: SaveKind) -> Result<SaveGame, SaveError>;
    /// The file in `slot`, after every save asked for it has ended.
    pub fn read_slot(&self, slot: &str) -> Result<Vec<u8>, SaveError>;
    /// Waits until every captured save has ended. A request no tick has handled yet is not captured.
    pub fn finish(&mut self);
    /// Whether a save of `slot` waits or runs. For a "saving" sign; the simulation must not read it.
    pub fn is_saving(&self, slot: &str) -> bool;
}

// src/save_writer.rs
pub(crate) struct Captured {
    pub ticket: SaveTicket,
    pub slot: String,
    pub kind: SaveKind,
    /// A capture that failed goes through the queue too, so its outcome keeps its place.
    pub game: Result<SaveGame, SaveError>,
    pub codec: SaveCodec,
    pub storage: Arc<dyn SaveStorage>,
}

impl SaveWriter {
    /// Queues `save`, or does it on this thread when `background` is false or no thread starts.
    pub fn submit(&mut self, save: Captured, background: bool);
    pub fn wait_slot(&self, slot: &str);
    pub fn wait_all(&self);
    pub fn is_saving(&self, slot: &str) -> bool;
    /// The outcomes since the last call, in the order they finished.
    pub fn collect(&self) -> Vec<SaveOutcome>;
}
```

**Steps.**
1. `SaveWriter`: one mutex over the queue, the slot under way, the finished outcomes and a shutdown flag; one condition
   variable for new work and one for finished work. The lock is never held while a save is encoded or written. A
   save leaves "under way" and its outcome is added under one lock, so a waiter that wakes can collect it.
2. The body of the thread and of an inline save is one function: `game?`, `codec.encode`, `storage.write`, in
   `catch_unwind`.
3. An inline save first waits for what is queued, so that a pool swapped in play cannot reorder a slot.
4. `Saves::run`: collect; count time; ask for the autosave and the checkpoint save; then the requests in order. A
   save: `persist_unidentified`, `capture`, `submit`. A load: `load_now`, collect, then its own outcome.
5. `save_now`: `wait_slot`, `capture`, encode, write. `load_now`: `read_slot`, then as now.
6. `Drop` of the writer: set the flag, wake the thread, let it empty the queue, join it.
7. The thread's memory tag and counter flush: as the other engine threads do (`euc_kernel`'s worker loop). If that
   needs `euc_memory`, it is L0 and already linked.

**Tests.** A storage that keeps a log of its calls with their threads, and holds a write until the test lets it go. No
sleeps. Those that need to see a thread waiting are unit tests in `save_writer.rs`, with a count of waiters.
- `a_background_save_is_the_inline_save`: the same world on pools with 0 and 2 workers. Equal bytes. The write ran on
  the tick's thread in the first and on another in the second.
- `a_tick_does_not_wait_for_a_save`: 60 ticks pass while the write is held, with no outcome. Then `finish`, and
  `take_outcomes` gives it.
- `a_save_holds_the_world_as_it_was`: the write is held, the pawn moves 10 m and a participant's value changes. The
  file has the old values. Control: a second save has the new ones.
- `saves_of_a_slot_finish_in_the_order_asked`: A, B, A, A, with the third's capture made to fail. Outcomes in that
  order; slot A holds the last save.
- `a_load_waits_for_its_slot`: a requested load, `load_now` and `read_slot`, each while a write of that slot is
  held. The helper lets the write go once a waiter is counted, or when a read comes first, which fails the test.
  A load of another slot does not wait.
- `save_now_waits_and_then_writes`: the slot ends with the `save_now` one.
- `a_failed_write_is_reported_and_the_old_file_stays`, with `DirSaveStorage` in a scratch folder. The next save
  succeeds.
- `a_panic_in_the_storage_is_an_outcome`: `Io`; the next save succeeds; a wait on the slot ends.
- `dropping_the_world_finishes_its_saves`: three queued, the world dropped, all three slots readable.
- `a_fifth_save_waits_for_the_first`: never more than four held.
- `with_no_workers_the_outcome_is_in_the_same_tick`, and the same for `JobMode::Deterministic` and `Shuffle`.
- `a_background_save_changes_no_state`: 300 ticks with an autosave each second on 0 and 4 workers. Equal physics state
  hashes and pawn states at every tick.
- In `euc_narrative/tests/mission.rs`, `a_retry_waits_for_the_checkpoint_save`: the checkpoint's write is held when the
  mission fails; the retry applies that save, shown by its playtime. Control: reading `storage` directly does not
  find it. GAME-49's tests pass unchanged.
- Existing: `framework`, `save_format`, `save_cells`, `save_items`, `save_roundtrip`, `fuzz` pass unchanged.

**Bench.** `bench_save_snapshot` in `tests/bench_save.rs`, `#[ignore]`, with `exclusive()` and `measure`, and
`required-features = ["world"]`. It times `Saves::capture`, which is all a save does on the tick. The scene: a pawn
with 32 item stacks, 25 live cells of 40 entities with a field changed in each, and 1,000 stored cells of 40
changed entities. Print beside it, without recording: the same with no stored cells, and the time of `encode`
with the file's size.

**Settings.** None. **Goldens.** None move.

**Done when.**
- `cargo test -p euc_gameplay --features world` and `cargo test -p euc_narrative`, with `background_saves` 20 times.
- Clippy on both with all targets, with and without `world`; a wasm32 check of `euc_gameplay`.
- The bench in release, its figures and machine in **Built**. If the median is over 4 ms, the WP still goes to
  `review`; **Built** begins "Built (review; the snapshot row is not met)", and **Still open** has "Person check:
  `bench_save_snapshot` is over its 4 ms limit. GAME-83 brings it down, or a person accepts it."
- `cargo run -p xtask -- ci --affected --test-jobs 4`.
- Implementation status and "Still to do" in the module spec, and `progress.md`, say what is built.

**Review.** The lock order and the drop in `save_writer.rs`; that nothing in the tick reads an outcome.

**Built (review; the snapshot row is not met).** On a 4-core container in release, medians of 15:

| What | Time |
|---|---|
| `bench_save_snapshot`: 25 live cells, 1,000 stored ones, 40 changed entities each | 85 ms, for a target of 2 ms and a limit of 4 |
| The same with no stored cells | 2.1 ms |
| Encoding that save, now off the tick (a file of 118 kB) | 6.6 ms |

So a game with a long history still hitches at a save, and GAME-83 is what mends it. The reference runner has not
measured the row. As specified, and:
- `Saves::is_saving` also counts a request that no tick has taken yet, so that a "saving" sign shows at once.
- `Saves::finish` collects too, so `outcomes` has what it waited for.
- The tests that need to see a thread wait are in `src/save_writer.rs`, the others in `tests/background_saves.rs`.
  `an_inline_save_comes_after_what_is_queued` covers step 3. A second scene test, `the_scene_is_saved_whole`, holds
  the bench to what it says it saves.
- With `retry_mission` reading `storage` directly, `a_retry_waits_for_the_checkpoint_save` fails.

Still open:
- `bench_save_snapshot` was over its 4 ms limit here. GAME-83 has brought it down to 0.35 ms.
- The nightly `gate.perf` does not run `bench_save_snapshot`, because it turns no feature on. Since GAME-83,
  `gate.perf_save` runs it.
- `retry_mission` calls `restore_save` with no `CellStore`, as before, so a retry in a streamed world leaves its cells
  as they are.

**Not in scope.** What capture costs, and compressed deltas in memory (GAME-83). Loads off the tick. Saves split over
several jobs. A thumbnail. Handing streamed cells back on a mission retry (**Still open**).

**Spec.** Gameplay-framework "Save/load in a streamed world", Performance budgets.

### GAME-83 A save's cost does not grow with the world's history

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-60, GAME-45, WPART-13 | review |

**Goal.** An autosave in a streamed world cannot be seen, however long the game has been played.

**Read first.** `reviews/game83-ruling.md`, `reviews/game60-ruling.md`; `euc_world`'s `src/activate/persist.rs`;
`euc_gameplay`'s `src/save_world.rs`, `src/save_writer.rs`, and `CellStore`, `capture_save_with` and `Saves` in
`src/save.rs`; `tests/bench_save.rs`.

**Change.**

| File | Change |
|---|---|
| `euc_world` `src/activate/persist.rs` | `SharedDelta`, `EntityRead`, `DeltaRead`, `read_deltas`; the store shares. |
| `euc_world` `src/activate.rs`, `src/lib.rs` | Exports; the module docs. |
| `euc_gameplay` `src/save.rs` | `ReadCells`, `CellStore::read_cells`, `CapturedSave`; `Saves::capture` gives one. |
| `euc_gameplay` `src/save_world.rs` | `read_partition_cells`; loads hand their bytes on. |
| `euc_gameplay` `src/save_writer.rs` | `Captured::game` is a `CapturedSave`, finished inside the catch. |
| `euc_world` `tests/persistence.rs`, `euc_gameplay` `tests/save_cells.rs`, `tests/bench_save.rs` | Below. |
| Docs | "Changes elsewhere" in the ruling. |

If `persist.rs` grows too long, the new types go into `src/activate/persist/shared.rs`.

**API.**

```rust
// euc_world

/// A cell's delta that is shared and not copied, with its bytes once somebody has asked for them.
#[derive(Clone, Debug)]
pub struct SharedDelta(/* Arc of the CellDelta and a OnceLock of its bytes */);

impl SharedDelta {
    pub fn new(delta: CellDelta) -> Self;
    /// [`CellDelta::decode`], keeping `bytes` when they are this build's encoding of the delta.
    pub fn decode(bytes: &[u8]) -> Result<Self, WorldError>;
    /// The delta's encoding, made the first time. A failure is not kept.
    pub fn encoded(&self) -> Result<&[u8], WorldError>;
    /// Whether the bytes are there already.
    pub fn is_encoded(&self) -> bool;
}
// Deref to CellDelta. PartialEq compares the deltas, not the bytes.

impl CellDeltas {
    // get, set, take, iter, len, is_empty: as today, and:
    pub fn set_shared(&mut self, cell: CellId, delta: SharedDelta);
    pub fn iter_shared(&self) -> impl Iterator<Item = (CellId, &SharedDelta)> + '_;
}

/// Every cell's delta as of one tick, read but not yet compared. Owned and `Send`: finish it anywhere.
pub struct DeltaRead { /* stored: Vec<(CellId, SharedDelta)>, live: the reads, unplaced */ }

impl DeltaRead {
    /// What `Activation::capture_deltas` gives.
    pub fn finish(self) -> CellDeltas;
}

impl Activation {
    /// The part of [`Self::capture_deltas`] that needs the world.
    pub fn read_deltas(&self, world: &World) -> DeltaRead;
}
// And on WorldPartition. `capture_deltas` stays: `self.read_deltas(world).finish()`.

// euc_gameplay

/// What a [`CellStore`] read on the tick, and what is left to do with it.
pub struct ReadCells {
    /// As [`SavedCells::owned`]: needed at once, to leave these out of the pawns.
    pub owned: BTreeSet<EntityGuid>,
    /// The cells, ascending, and the global tombstones, sorted. Runs where the save is encoded.
    pub rest: Box<dyn FnOnce() -> Result<(Vec<CellDelta>, Vec<EntityGuid>), SaveError> + Send>,
}

pub trait CellStore: Send + Sync + 'static {
    // save_cells and load_cells as today, and:
    /// [`Self::save_cells`] in two parts, so that a save costs the tick only the first. The default does it all.
    fn read_cells(&self, world: &World, tombstones: &BTreeSet<EntityGuid>) -> Result<ReadCells, SaveError>;
}

/// A save as the tick took it.
pub struct CapturedSave { /* private: the SaveGame without its cells, and the ReadCells */ }

impl CapturedSave {
    /// Compares and encodes what the tick read.
    pub fn finish(self) -> Result<SaveGame, SaveError>;
}

impl Saves {
    pub fn capture(world: &World, kind: SaveKind) -> Result<CapturedSave, SaveError>;
}
```

`capture_save`, `capture_save_with`, `save_partition_cells` and `load_partition_cells` keep their signatures and
results. `Saves::capture` changes its result; only GAME-60's bench and `Saves` itself call it.

**Steps.**

1. **Split the capture.** `TrackedSet::read(shared, world, guid) -> Option<EntityRead>`, where `EntityRead` is one of:
   dead (authored or adopted); adopted, with its values; authored, with the baseline, the value now of each baseline
   path, and the values of the `always` paths. A path in the baseline has three outcomes, a value, none, or
   unreadable, and all three must survive the split. `EntityRead::apply(self, id, &mut CellDelta, &mut
   PersistCounters)` does the rest, word for word as `capture` does it. `before_write` calls both. No test changes.
2. **Share.** `Tracked::baseline` becomes an `Arc`, changed through `Arc::make_mut`. The store holds `SharedDelta`.
   `CellPersist::delta` is a `SharedDelta` with one way to change it, which makes it its own first and forgets its
   bytes. No other code may reach the delta mutably.
3. **`read_deltas`.** The stored ones into a `Vec`, a clone of the `Arc` each. For each live cell: its delta's `Arc` and
   the `EntityRead` of every entity it follows. `finish` applies the reads in guid order and drops empty deltas.
4. **Loads.** `load_partition_cells` uses `SharedDelta::decode` and `set_shared`, with the same errors as now.
5. **`read_partition_cells`.** On the tick, with the partition's lock: the check that persistence is on,
   `read_deltas`, `owned`, and `tombstones` copied once into a `Vec`. In `rest`: `finish`, the claimed guids, the
   bytes of each cell through `encoded`, the global list. `save_partition_cells` calls it and runs `rest`.
   `capture_save_with` passes the world's `Tombstones` by reference and does not clone them.
6. **`CapturedSave`.** Everything in `capture_save_with` but `rest`. `Captured::finish` calls `CapturedSave::finish`
   inside its `catch_unwind`, before `codec.encode`. `save_now` finishes on its own thread, as today.
7. **Measure.** If the case with no stored cells is over 1 ms in the container, resolve each component's name once per
   `read_deltas` and not once per entity: add `World::value_reader(&self, name: &str) -> Result<ValueReader,
   EcsError>` to `euc_ecs`, a `Copy` handle with `read(&self, world, entity) -> Option<Value>`. Give the figure
   before and after. Otherwise leave `euc_ecs` alone.
8. The nightly run: a perf gate of its own for `-p euc_gameplay --features world --test bench_save`, or a way to run the
   bench without the feature (`reviews/ci-rows-ruling.md`). The edit to `verify/gates/engine.ron` needs a ruling, as do
   the code-pin rows that `ReadCells.rest` will need.
9. The bench, the docs.

**Tests** (each control must fail if the rule is taken out).

| Test | Shows | Control |
|---|---|---|
| `a_read_finished_later_is_the_world_of_its_tick` | Changes after the read are not in it | A later read |
| `a_cell_that_activates_under_a_save_does_not_change_it` | D5, for a stored delta and for a live baseline | |
| `a_stored_cell_is_encoded_once` | Two saves: one slice, by address | A cell visited between: new bytes |
| `a_loaded_save_brings_its_bytes` | `is_encoded` right after a load | An older header: not until a save |
| `an_unload_and_a_read_agree` | 200 seeded runs: `finish` gives what the store holds after unloading | |
| `the_tick_encodes_nothing` | None encoded after `Saves::capture`, all after `finish` | |
| `cells_are_finished_on_the_save_thread` | `rest` notes its thread: `euc-saves` | No workers: the caller's |
| `a_delta_that_does_not_encode_fails_its_save_only` | `SaveError::Cells`, the old file whole | The next save |
| `a_store_without_read_cells_still_works` | The default, with the same bytes as `PartitionCells` | |
| `a_tombstone_a_cell_took_is_not_global` | A guid in a stored cell, one in a live cell, one in neither | |

- `the_scene_is_saved_whole` finishes its capture and expects what it does now.
- Every existing test of `euc_world`, `euc_terrain_cook`, `euc_voxel` and `euc_gameplay` passes with its expectations
  unchanged. `a_busy_partition_fails_the_save_without_waiting` still fails at the capture.
- **The bytes.** Once, by hand: write the save of `play()` in `tests/save_cells.rs` and of the bench's scene with this
  change and at `25b1f9d6`, and compare the files. They must be equal. Built says so, with their hashes. Do not
  add them as goldens.

**Bench.** `bench_save_snapshot` keeps its name, scene and row, and times `Saves::capture`, dropping the result outside
the timed part if the harness allows it, and saying so if not. Printed for the record, medians of 15:

- the capture with no stored cells, with 1,000 and with 10,000;
- the first `finish` with 1,000 stored cells, and the second;
- the bytes that the stored cells keep encoded;
- the longest tick while a source moves at 300 km/h through cells that are changed as they load, with a save every
  second and with none. This is the timing half of the "Save stress" row.

**Settings.** None. **Goldens.** None.

**Done when.**

- `cargo test -p euc_world`, `-p euc_terrain_cook`, `-p euc_voxel`, `-p euc_gameplay` with and without `world`, and
  `-p euc_narrative`; clippy with and without `world`; the wasm32 check; `check-plan`; `doc_freshness`.
- `bench_save_snapshot` in release in the container: at most 4 ms, with 2 ms the target. The case with 1,000 stored
  cells is at most 0.5 ms above the case with none.
- If a figure is missed, the WP still goes to `review`, and Built begins "Built (review; the snapshot row is not met)"
  with the parts of the capture timed one by one.
- "Person check:" the reference runner gives the row and the "Save stress" row. If the row is met there, GAME-60's
  `Person check:` line is answered too.
- The merge gate of `AGENTS.md`.

**Review.** Look hardest at: `EntityRead::apply` against the old `capture`, line by line; that nothing changes a
`SharedDelta` and leaves its bytes; what happens to the counters.

**Not in scope.** Compressing stored deltas in memory. Skipping live components whose change stamp has not moved,
which is the next step if a game has so many live entities that reading them is too slow. Loads off the tick.
Slicing. Items of streamed entities (GAME-82). A mission retry that hands cells back.

**Spec.** Gameplay-framework "Save/load in a streamed world", Performance budgets; world-partition persistence hooks.

**Built (review).** As above. On a 4-core container in release, medians of 15:

| What | Before | Now |
|---|---|---|
| `bench_save_snapshot`: 25 live cells, 1,000 stored ones, 40 changed entities each | 85 ms | 0.35 ms |
| The same with no stored cells | 2.1 ms | 0.31 ms |
| The same with 10,000 stored cells | | 0.73 ms |
| `finish`, off the tick: the first with those 1,000 cells, and the second | | 57 ms, 4.2 ms |
| No stored cells, 40 registered types and 4 of them on each prop | 3.64 ms before the readers | 0.68 ms |
| 40 s at 300 km/h, up to 4,000 live props: the tick of a save, and the longest | 1.3 to 1.4 ms, 2.3 to 2.8 ms before the readers | 1.2 ms, 2.0 ms |

- The files are byte for byte those of the code before: `play()` in `tests/save_cells.rs` (SHA-256
  `405b0ffeb14a90bc...`) and the bench's scene (`58a2a880e1885ae4...`), compared once by hand.
- `gate.perf_save` ran once here: one benchmark judged, within its budget, in 39 s with a warm build.
- 1,000 stored cells keep 7.9 MB of bytes, about 200 for each changed entity.
- Step 7 is built, as the review asked (`reviews/game83-review.md`): `World::value_reader` finds a component by name
  once, `get_value` is built on it, and a read of the cells finds each name once. The scene of the row could not show
  what the lookup cost, with one registered type; one with 40 does.
- The longest tick of the drive is at the 2 ms of the "Save stress" row in this container (2.03 ms in the last run). It has four times the
  live entities of the snapshot row, and without saves the longest tick is 0.4 to 0.5 ms.
- `a_tombstone_a_cell_took_is_not_global` was there already, as `a_tombstone_a_cell_holds_leaves_the_global_list`: a
  guid in a stored cell, one in a live cell, one in neither. `a_delta_that_does_not_encode_fails_its_save_only` is
  `a_cell_that_does_not_encode_fails_its_save_only`, with a store that fails; `SharedDelta`'s side of it, a failure that
  is not kept, is in `a_decoded_delta_keeps_only_bytes_of_this_version`. Both threads' tests are in
  `tests/background_saves.rs`.
- Controls: bytes kept through a change, bytes kept by a copy, and older bytes kept by a load each fail their test.
- Provisional on: GAME-60 (review).

Still open:
- Person check: the reference runner gives `bench_save_snapshot` and the longest tick of the drive ("Save stress",
  2 ms). The gate's log has both. If the drive is over, the next step is a package of its own: a save reads only the
  live components whose change stamp has moved since the last one. Not slicing (D4).
- Person check: `cert/pc.ron` EUC-PC-06 passes by `gate.perf`, which does not run `bench_save_snapshot`; decide whether
  `gate.perf_save` gets a row.

### GAME-61 Raw sections in saves, and a game's own schema

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-16 | review |

**Goal.** A save stores its subsystem blobs and cell deltas as bytes, not as JSON number lists, and a game's
save migrations have a number the engine never uses. Every older file still loads.

**Read first.** `reviews/saves-batch-ruling.md` D1 to D4 and D9; `reviews/p5/game16-ruling.md`; module spec
Data formats (`.msav`), "Save/load in a streamed world"; `save.rs` (`SaveCodec`, `Migration`,
`engine_migrations`); `tests/save_format.rs`; `tests/fuzz.rs`; `tests/framework.rs`
(`older_schemas_are_migrated`).

**Change.** `euc_gameplay/src/save.rs`; `tests/save_format.rs`, `tests/save_corpus/`, `tests/fuzz.rs`,
`tests/framework.rs`; the module spec's `.msav` line, Implementation status and "Still to do"; `progress.md`.

**Format 3.** The 18-byte header and the closing blake3 are as now. All numbers are little-endian.

```text
stored  = game_schema u32 | decoded length u64 | frame lengths u32 each | zstd frames of 64 KiB chunks
payload = head length u64 | head (JSON) | each subsystem's bytes, in order | each cell's bytes, in order
head    = { header, global, subsystems: [{ key, version, bytes }], cells: [{ cell, bytes }] }
```

**API.**

```rust
pub const SAVE_FORMAT: u16 = 3;

impl SaveCodec {
    /// The engine's schema and steps, with game schema 0.
    pub fn new(schema: u32, migrations: Vec<Migration>) -> Self;             // as now
    /// The game's own schema and steps, which run after the engine's.
    pub fn with_game(self, schema: u32, migrations: Vec<Migration>) -> Self;
    pub fn game_schema(&self) -> u32;
    /// Takes a whole save as JSON, `data` as number lists, and writes it in the current format.
    pub fn encode_payload(&self, schema: u32, payload: &[u8]) -> Result<Vec<u8>, SaveError>; // as now
}

pub enum SaveError {
    // added
    NewerGameSchema { found: u32, supported: u32 },
    MissingGameMigration(u32),
    GameMigration { from: u32, message: String },
}
```

`SaveGame`, `SubsystemBlob`, `CellDelta` and `Migration` do not change. The head's types are private.

**Steps.**
1. Give the format-2 frame reader the bytes after `game_schema`, so formats 2 and 3 share it. Order of checks:
   magic, format, lengths, hash, engine schema, game schema, then decompress.
2. Encode: build the head from borrowed data, then append each section's bytes. `MAX_SAVE_PAYLOAD` is checked
   on the whole payload before compressing.
3. Decode: check the head's length, then that 8, the head and the stated section lengths add up to exactly the
   payload, with checked adds. Anything else is `Corrupt`. Allocate nothing from a stated length before this.
4. Bring every format to D3's view. For format 3 replace each `bytes` with `section`. For formats 1 and 2 take
   each `data` list out into a section first; one that is not a list of whole numbers from 0 to 255 is
   `Corrupt`.
5. Run the engine's steps, then the game's. Then put the sections back: a `section` that is out of range, or
   used twice, is `Corrupt`. A section no entry names is left out.
6. Keep the check that what was read can be written back, on the head only.
7. `encode_payload` uses step 4's code for `data` lists. A payload with no such lists is written as it is, so
   tests can still make a well-framed file with a bad payload.
8. Replace `required()` with a list, `CORPUS: [(schema, format)]`: (1, 1), (2, 1), (3, 1), (4, 1), (4, 2),
   (4, 3). The guard asserts that the last pair is `(SAVE_SCHEMA, SAVE_FORMAT)`. Bless (4, 3). Do not write
   any older file again.
9. Docs: `engine_migrations`, `SaveCodec` and `Migration` say that a game uses `with_game`, that its steps see
   the engine's current shape, and that they never see section bytes.

**Tests.**
- `format_3_stores_sections_as_raw_bytes`: for blobs of 0, 1,000, 40,000 and 100,000 bytes and two cells, the
  decoded length is exactly 8 + head + the sections' lengths, the sections' bytes are found at their places,
  the file reads back equal, and encoding twice gives the same bytes.
- `the_section_view_is_the_same_from_every_format`: one step that records what it sees is run on the same
  save in formats 1, 2 (the corpus file) and 3. The three views are equal and hold no `data`.
- `a_migration_may_drop_or_reorder_sections`: the right bytes stay with the right keys. A step that repeats an
  index, or names one past the end, is `Corrupt`.
- `a_games_schema_is_its_own`: a game at 1 writes a file; a codec with the engine's schema raised by one and
  the game's at 2 runs the engine's step and then the game's, once each, in that order. Control, the
  way it is done today: a file written with `new(SAVE_SCHEMA + 1, ..)` and read with that number raised by one
  and both steps listed never runs the engine's step.
- `a_newer_game_schema_is_refused` before anything is decompressed, and a missing game step is named.
- `a_damaged_head_is_refused`: a head length past the payload, section lengths one too many and one too few,
  and lengths that overflow a `u64` when added.
- The existing damaged-table, hash-first, newer-format and `format_1_still_loads` tests, at format 3. Every
  corpus file loads to its unchanged `.expected.json`.
- Fuzz: `gameplay_save` seeds gain a format-2 file (from the corpus) and keep one format-3 file of several
  frames. Format 3 holds the payload and the sections copied from it, so `per_byte` becomes 12,288 (twice
  about 5,100, rounded up); the comment gives that sum. If a run goes past it, find
  the allocation before raising the bound.

**Goldens.** One new corpus file with its expected JSON. No existing one changes.

**Done when.** The tests pass in `euc_gameplay` with and without `world` and in `euc_narrative`; a fuzz run of
the `gameplay_save` target is clean; `cargo run -p xtask -- ci --affected --test-jobs 4` passes; the spec and
`progress.md` are updated.

**Review.** Code review. Save format: met by `reviews/saves-batch-ruling.md`.

**Not in scope.** Reflect binary (D2). A thumbnail. Reading only the header for a save menu. Jobs (GAME-60).
`write_atomic` in platform.

**Spec.** Gameplay-framework Data formats and schemas (`.msav`).

**Built (2026-12-28).** As above, with these notes.
- `fuzz.rs` keeps `per_byte` at 8,192. The bound is on the largest single allocation, not on their sum, and a
  section copied out of the payload is no larger than the payload. 6.3 million inputs in 90 s ran clean (seed 20815).
- `encode_payload` writes a payload that is not a JSON object as the head, as it is. A `data` that is not a list of
  bytes is `Corrupt` there too.
- The check that a load can be written back covers the header and the global part. The rest is strings, whole
  numbers and bytes.
- Provisional on: GAME-16 (review).

### GAME-62 Networked inventory

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | GAME-17, GAME-13 | todo |

**Scope.** Filed by the GAME-17 ruling (`reviews/p5/game17-ruling.md` 1), in `euc_gameplay_net`
following GAME-13's pattern. `Inventory` replicated, transactions predicted on the client by
`txn_id` and replaced by the server's result, the server gate that keeps `apply_txn` off clients
of a dedicated server (invariant 2), the anti-dupe path, fuzzing of `InventoryTxn` and
`InventoryTxnResult` decode, and a check of the catalog's content hash between client and server.

**Spec.** Gameplay-framework Inventory transactions, GAMEPLAY-D7.

### GAME-63 Inventories in saves

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-16, GAME-17, GAME-61 | review |

**Goal.** A pawn's `Inventory` and `Carried` come back from a save, slot for slot. After a patch that changes
items or bags, what no longer fits is kept and reported, never lost.

**Read first.** `reviews/saves-batch-ruling.md` D5 to D7 and D9; `reviews/p5/game17-ruling.md` 2;
`inventory.rs` (`Inventory`, `accepts`, `add`, `ItemCatalog`); `interaction.rs` (`Carried`); `save.rs`
(`PawnSave`, `capture_save_with`, `restore_save_with`, `Restored`); `tests/save_roundtrip.rs`.

**Change.** `euc_gameplay/src/save.rs`, `src/inventory.rs`, `src/lib.rs` (exports);
`tests/save_items.rs` (new), `tests/save_roundtrip.rs`, `tests/save_format.rs`, `tests/save_corpus/`;
`docs/guide/items.md`; the module spec's Implementation status and "Still to do"; `progress.md`.

**API.**

```rust
pub const SAVE_SCHEMA: u32 = 5;
/// Schema 4 to 5: the payload is unchanged; a pawn may now hold items.
pub const MIGRATE_ADD_ITEMS: Migration;

pub struct PawnSave {
    // added, each `serde(default, skip_serializing_if = "Option::is_none")`
    pub items: Option<ItemsSave>,
    /// `Carried::items`. Its limits are the game's and are not saved.
    pub carried: Option<BTreeMap<String, u32>>,
}

pub struct ItemsSave {
    /// `InventoryLayout::name` when it was saved.
    pub layout: String,
    /// Filled slots only, ascending.
    pub slots: Vec<SlotSave>,
    /// Items an earlier load could not place. Left out when empty.
    pub unplaced: Vec<ItemCount>,
}
pub struct SlotSave { pub slot: u16, pub item: String, pub count: u32 }
pub struct ItemCount { pub item: String, pub count: u32 }

/// What a load could not put in an entity's `Inventory`. It goes into the next save.
pub enum SavedItems {
    /// The entity had no `Inventory`, or the world no `ItemCatalog`.
    Waiting(ItemsSave),
    /// The rest was placed.
    Left(Vec<ItemCount>),
}
impl Component for SavedItems {}

/// Tries again: call it after giving a spawned entity its `Inventory`, or once there is room.
/// Returns how many items are still not placed.
pub fn place_saved_items(world: &mut World, entity: Entity) -> Result<u64, InventoryError>;

pub struct Restored { /* added */ pub items_left: usize }       // entities with a `SavedItems` after the load
```

**Steps.**
1. Capture. With an `Inventory`: its filled slots by the catalog's string ids, and `Left`'s items as
   `unplaced`. With none and a `Waiting`: that record, unchanged. With neither: `None`. A filled slot whose
   item the catalog cannot name, or no catalog, fails the save with `SaveError::Items(String)`: a save that
   quietly leaves items out is worse than one that reports.
2. Restore. An entity whose save has `items: None` keeps its inventory and any `SavedItems`, as an older save
   must; `carried: None` keeps `Carried`. Otherwise the live `SavedItems` is removed first.
3. With a live `Inventory` and a catalog, start from an empty one over the **live** layout, so a starting kit
   does not add to the saved items:
   - first pass, by slot: an item goes in its saved slot when the slot exists, is empty and accepts it, up to
     `max_stack` and the weight limit;
   - second pass: what is left, then `unplaced`, goes through `add`, in order;
   - the remainder is `Left`. An id the catalog does not know goes there at once.
4. With no `Inventory` or no catalog the whole record is `Waiting`. `place_saved_items` runs step 3 for a
   `Waiting`; for a `Left` it only adds to the live inventory. It removes the component when nothing is left.
5. `Carried`: the counts replace the live ones and the live limits stay. A count over its limit is kept. An
   entity without one gets a `Carried` with no limits.
6. A load sends no `ItemEquipped`: the docs say that a game sets its equipment effects from the slots after a
   load. One warning per load gives the number of entities and the first few item ids not placed.
7. `CORPUS` gains (5, 3), blessed by this build: slots, `unplaced` and `carried` all filled.
8. `items.md`: a short "Saving items" part (what is saved, `place_saved_items`, showing `SavedItems` to the
   player, renaming an item with a `with_game` step), and inventories leave its "Not built yet".

**Tests** (`tests/save_items.rs` unless said).
- `an_inventory_comes_back_slot_for_slot`: gaps, part stacks and an equipment slot, into a live entity that
  has a starting kit. The inventories are equal and there is no `SavedItems`.
- `items_are_saved_by_name`: a catalog with an item added that sorts first, so every `ItemId` moves. The same
  items come back. Control: assert that the `ItemId`s did move.
- `nothing_is_lost_when_the_game_changed`: 500 seeded cases of a changed catalog (items gone, smaller
  `max_stack`, heavier, other `equip`) and layout (fewer slots, other kinds, other limit). For every id the
  inventory plus `SavedItems` equals what was saved; every slot kind, stack limit and weight limit holds; and
  over the cases each cause leaves something at least once. Saving and loading again under the first catalog
  and layout, with nothing done between, gives the same total for every id.
- `a_spawned_entity_keeps_its_items_waiting`: a load into an empty world, saved again: the same `items`. Then
  an `Inventory` and `place_saved_items`: all placed, component gone.
- `placing_the_rest_adds_and_does_not_replace`: a `Left` with items picked up since.
- `an_empty_saved_bag_empties_the_live_one`, and `an_older_save_leaves_the_live_bag_alone` (schema 4 file).
- `carried_comes_back_and_keeps_live_limits`, with a count over its limit.
- `a_bag_the_catalog_cannot_name_fails_the_save`.
- Damaged records do not panic and make no items: a slot listed twice, a count of 0, counts that add past
  `u32::MAX`, a slot past the layout.
- `save_roundtrip.rs`: random inventories and `Carried` join the worlds. The fuzz seeds gain a pawn with items.

**Goldens.** One new corpus file with its expected JSON. No existing one changes: the new fields are left out
when empty.

**Done when.** The tests pass with and without `world`; `cargo run -p xtask -- ci --affected --test-jobs 4`
passes; the guide, spec and `progress.md` are updated.

**Review.** Code review. Save format: met by `reviews/saves-batch-ruling.md`.

**Not in scope.** Inventories of entities a streamed cell owns, and dropped pickups (GAME-82). Networked
inventories (GAME-62). Attributes, effects and active abilities in saves.

**Spec.** Gameplay-framework Save/load in a streamed world.

**Built (2026-12-28).** As above, with these notes.
- The types, `place_saved_items` and the capture and restore are in a module of their own,
  `src/saved_items.rs`; `inventory.rs` gained the call that fills one slot.
- `SavedItems::items` lists what an entity's record holds, for a game to show.
- Two cases the text left open, both settled so that nothing is lost. A `Waiting` beside a bag that nobody
  placed is saved as the bag's slots with the waiting items in `unplaced`. A `Left` on an entity whose bag is
  gone is saved as `unplaced` with no slots.
- `other equip` alone leaves items only when the general slots are full, so that cause's cases use a full bag.
- Provisional on: GAME-16, GAME-17 (review), and GAME-61 in the same change.

### GAME-64 Session-world agent commands

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-17 | todo |

**Scope.** Filed by the GAME-17 ruling (`reviews/p5/game17-ruling.md` 3). The agent surface's
session-world commands the spec lists and Implementation status marks not built:
`gameplay.spawn_pawn`, `possess`, `give_item`, `movement_trace`, `save` and the rest, on an open
session with `world.write` where they mutate. Also `gameplay.activate_ability` (added by the
GAME-18 ruling, `reviews/p5/game18-ruling.md` 7).

**Spec.** Gameplay-framework Agent surface.

### GAME-65 Predicted abilities

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | GAME-18, GAME-13 | todo |

**Scope.** Filed by the GAME-18 ruling (`reviews/p5/game18-ruling.md` 5). In `euc_gameplay_net`:
`AbilityActivate {ability, key}`, `AbilityConfirm` and `AbilityReject`, with `ActivationKey`
mapped to `PredictionKey` by slot byte `224 + slot`; rollback of predicted effects by key;
`gameplay.abilities.max_pending_predictions` made live; `AbilityActivate` decode fuzzing; the
ability `net_policy` read; predicted item use, coordinated with GAME-62. A predicted `TraceTarget` is
traced on the server where the shooter saw the world, as hitscan is.

**Spec.** Gameplay-framework Abilities, effects and attributes (the prediction sequence).

### GAME-66 Ability target trace

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-18, GAME-12, GAME-27 | review |

**Goal.** An ability hits what the player aims at, with no Rust in the game.

**Read first.** `reviews/game66-ruling.md`, `reviews/p5/game18-ruling.md`, `euc_gameplay`'s `src/abilities.rs`,
`src/aim.rs` and `ShotPasses` in `src/seat_shots.rs`, `docs/guide/abilities.md`.

**Change.**

| File (`euc_gameplay` unless named) | Change |
|---|---|
| `src/ability_trace.rs` (new) | `TraceMiss`, `TargetTrace`, `preview_target`, the resolved trace, the trace. |
| `src/abilities.rs` | The task, its checks, `ResolvedAbility::traces`, the step in `run_tasks`, the event. |
| `src/aim.rs` | `first_hit` and `pawn_query` become `pub(crate)`. No change in what they do. |
| `src/combat.rs` | `gameplay.abilities` also reads `PHYSICS_ACCESS` and `TRANSFORM_ACCESS`. |
| `src/scenario.rs` | The tag names of a `TraceTarget` are collected with the rest. |
| `src/lib.rs` | Exports. |
| `tests/ability_trace.rs` (new), `tests/abilities.rs`, `tests/abilities_alloc.rs` | Below. |
| Docs | The guide, `docs/what-to-use.md`, the module spec, `progress.md`. |

**API.**

```rust
pub enum AbilityTask {
    // ...as today, and:
    /// Looks along the owner's aim and makes what it meets the activation's target.
    TraceTarget {
        /// Metres from the eye. Above 0, at most [`MAX_TRACE_REACH_M`].
        reach_m: f32,
        /// How far beside the line a target may be, metres. 0, the default, is the line alone.
        #[serde(default)]
        radius_m: f32,
        /// What the trace meets; anything else is looked through. Default: every layer.
        #[serde(default)]
        layers: LayerMask,
        #[serde(default)]
        required_tags: Vec<String>,
        #[serde(default)]
        blocked_by_tags: Vec<String>,
        #[serde(default)]
        on_miss: TraceMiss,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TraceMiss { #[default] End, Keep, Clear, Owner }

/// Format limits, not settings.
pub const MAX_TRACE_REACH_M: f32 = 1000.0;
pub const MAX_TRACE_RADIUS_M: f32 = 2.0;

/// What a trace found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetTrace {
    /// `None` is a miss, whatever `on_miss` then does.
    pub target: Option<Entity>,
    /// Where the trace met something, and the surface's normal. `None` when it met nothing.
    pub point: Option<(WorldPos, Vec3)>,
}

pub enum AbilityTaskEvent {
    // ...as today, and:
    Traced(TargetTrace),
}

/// What `ability`'s first `TraceTarget` would find for `owner` now. Changes nothing. `None` when
/// the ability has no such task, or is not in the library.
pub fn preview_target(world: &World, owner: Entity, ability: AbilityId) -> Option<TargetTrace>;
```

**Steps.**

1. Add the task and its checks to `AbilityDef::validate`: `reach_m` finite, above 0 and at most 1000; `radius_m`
   finite, 0 or more and at most 2; `layers` not empty. Each error names the ability and the task's index.
2. Resolve the tags in `resolve`, with the same error for an unknown tag as `WaitSignal`. Keep the resolved traces in
   `ResolvedAbility::traces`; `ResolvedTask::TraceTarget` holds an index into it and stays `Copy`.
3. Write `trace(world: &World, owner, &ResolvedTrace) -> TargetTrace` by D2 to D5 of the ruling. Cast both ray and ball with
   `ShotPasses::of(world, owner).sweep(..)`: a `Projectile` with `velocity: dir * reach_m`, `dt: 1.0` and the radius.
   When neither finds a target, `point` is the ray's.
4. In `run_tasks`: run the trace, set `inst.target` by the result or by `on_miss`, apply D9, `write_back`, then
   `call_logic` with `Traced`. The loop then goes on.
5. `preview_target` calls the same `trace`.
6. The validator, the access sets, the tests, the docs.

**Tests** (`tests/ability_trace.rs`, with a real `PhysicsWorld`; each control must fail if the rule is taken out).

| Test | Shows | Control |
|---|---|---|
| `a_trace_makes_what_is_looked_at_the_target` | The effect lands on the pawn ahead | The look turned away |
| `a_trace_replaces_the_activation_s_target` | The traced one wins | `on_miss: Keep` with nothing ahead |
| `a_wall_blocks_the_trace` | A miss; `point` is on the wall. The wall has an entity | Without the wall it hits |
| `a_layer_left_out_is_looked_through` | The same wall, its layer out of `layers` | Every layer: a miss |
| `the_reach_is_from_the_eye` | A hit just inside `reach_m` | A miss just outside |
| `a_ball_finds_a_near_miss_and_never_spoils_a_hit` | 0.3 m beside the line; past a pillar | Radius 0 misses one |
| `a_hit_zone_is_its_owner` | The target is the pawn, not the zone's entity | |
| `the_owner_and_its_mount_are_passed` | From a seat, past the mount and a passenger | The mount, not sat on |
| `a_crouched_owner_traces_from_the_lower_eye` | A low wall blocks it | Standing sees over |
| `an_aim_rig_traces_what_the_reticle_covers` | It takes what `solve_aim` points at | Without the rig, another |
| `the_aim_line_uses_the_layers_of_the_trace` | A near pane left out does not bend it | With the layer, a miss |
| `the_filter_reads_tags_by_hierarchy` | Required and blocked tags, a parent tag for its child | |
| `a_refused_pawn_blocks_the_one_behind` | D4 | Alone, the one behind is hit |
| `each_miss_does_what_the_data_says` | All four, with the end reason and what ran after | |
| `without_physics_or_a_look_it_misses` | No panic, `on_miss` runs | |
| `the_logic_sees_the_new_target_and_the_point` | On a hit and on a miss | |
| `logic_that_restarts_its_ability_on_a_miss_keeps_the_new_one` | D9. A `WaitSecs` comes before the trace | |
| `a_trace_after_a_wait_uses_the_look_of_that_tick` | D2 | |
| `a_preview_changes_nothing_and_agrees` | Equal to the task's result; components, attributes and events unchanged | |

- `tests/abilities.rs`: `load_errors` gains each bad reach and radius, an empty mask and an unknown tag. The
  validator test gains an ability with a trace, with and without a `tags.ron`. Seeded: 200 runs of moving pawns and
  walls, twice each, give the same targets, points and end reasons; assert that hits and misses both came up often.
  Restoring the components mid ability, before its trace, with nothing else moving, gives the same target again.
- `tests/abilities_alloc.rs`: one waiting ability has already run a `TraceTarget` with `on_miss: Keep`. The count
  stays 0. The tick of a trace itself may allocate.

**Settings.** None. **Goldens.** None.

**Done when.** `cargo test -p euc_gameplay` and with `--features world`; clippy with and without `world`; the wasm32
check; `cargo run -p xtask -- check-plan`; `doc_freshness`; the merge gate of `AGENTS.md`. No existing test in
`tests/abilities.rs` or `tests/aim.rs` changes what it expects.

**Review.** Look hardest at: the ray before the ball; the entity of a hit against its owner; D9; that a world without
physics still runs.

**Not in scope.** Prediction and rewinding (GAME-65). Several targets, cones and areas. Points on the ground as
targets, and drawing a reticle or marker. Refunds. Jumps between tasks. Soft lock or picking the nearest to the
line. A bench.

**Spec.** Gameplay-framework "Abilities, effects and attributes (GAS-class)": ability tasks.

**Built (2026-12-28).** As above, with these notes.
- Reading physics and transforms left `gameplay.abilities` unordered in worlds with `CombatPlugin` but no
  `GameplayPlugin`: against `anim.mounts`, `anim.sockets` and `anim.motion_match`, and against `vehicles.telemetry`
  and `vehicles.damage`. Any world in the default `Deterministic` executor refuses such a schedule, in release too.
  `CombatPlugin` now chains the abilities before `anim.evaluate` and the vehicle pair before `gameplay.effects`,
  the order that `GameplayPlugin` gives (`the_abilities_are_ordered_without_the_gameplay_plugin`).
- The seeded runs and the restore are in `tests/ability_trace.rs`, which has the world with physics.
- The restart test runs with and without a `WaitSecs` before the trace. Only without one has the new instance the
  key of the old: that is the one that fails when the ability is ended after the logic.
- In the seat test the passenger is met by its hit zone, since a rider's own collider leaves the scene.
- Controls: a ball instead of the ray, the ball's point on a miss, every layer for the aim line, a zone taken as
  itself and an end after the logic each fail their own test.
- Provisional on: GAME-18 (review).

### GAME-67 Ground that is slippery, slow or bouncy

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | — | review |

**Goal.** Each surface type can have its own grip, speed, jump and bounce, so ice is slippery and
mud is slow without a game writing its own movement. Asked for by a game's feedback (entry 24):
physics knew the surface under a pawn and movement ignored it.

**Read first.** Module spec Movement; `euc_physics` `SurfaceType` and `PhysicsMaterial`;
`euc_gameplay/src/movement.rs`.

**Change.** `euc_gameplay/src/surroundings.rs` (new), `movement.rs`, `plugin.rs`;
`euc_gameplay_net/src/plugin.rs`.

**API.** `SurfaceMovement` (a resource, by `SurfaceType`; `set`, `get`, `from_ron`) of
`SurfaceResponse { speed, grip, jump, bounce }`; `MoveEnvironment::gather(world)`, which
`PawnStep::env` borrows.

**Steps.** 1. The table and its validation. 2. The surface under the feet, read from the position.
3. Grip as a limit on the change of velocity, in walking, stopping and sliding. 4. Speed, jump and
bounce. 5. The networked stepper gathers the same environment.

**Tests.** `euc_gameplay/tests/surroundings.rs`: ice is slow to start and to stop, grip holds a
pawn whose `stop_time` is 0, a slide runs further on ice, mud slows and holds down jumps, the
surface changes where the pawn walks, bounces get lower and come to rest, bad numbers are refused,
and surroundings that change nothing move a pawn bit for bit as before.
`euc_gameplay_net/tests/surroundings.rs`: an owner predicts ice and bounces with no rollback.

**Settings.** None: the values are level and game data.

**Done when.** The tests above pass; `cargo run -p xtask -- ci`.

**Review.** `PawnStep`'s new fields, grip as a limit in m/s² rather than a factor, the slide fix.

**Built (review).** As in the API. Choices:
- **Grip is a limit in m/s², not a factor.** A factor on `stop_time` does nothing to a pawn that
  stops at once. The limit slows starting, stopping and turning alike, whatever the pawn's params.
- **No new state and nothing on the wire.** The step finds the surface from the pawn's position, so
  a re-simulated tick finds the same one. The server and its clients must hold the same table and
  the same level.
- **`PawnStep` has two new public fields**, `env` and `push`. Code that builds one by literal adds
  `env: &MoveEnvironment::NONE, push: MovementPush::default()` to keep what it had.
- **A bug fixed on the way.** Going into a slide did not restart `mode_time`, so a slide after a
  sprint longer than `slide_max_time` (1 s) ended on its first tick. It restarts now, and
  `a_long_sprint_still_ends_in_a_slide` holds it. This changes movement traces with such a slide.

Still open:
- A slope does not pull a pawn down it, however low the grip.
- The footing of the moment is not reported to animation, so a slipping clip is the game's to choose.
- `euc_gameplay_topdown`'s walker takes a ground's speed from its `CellClass` but has no grip.

### GAME-68 Water, wind and pads that move the player

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-67 | review |

**Goal.** An outside push adds to normal movement: a river carries, wind blows, a pad launches, a
blast knocks back, and a zone changes gravity. Asked for by a game's feedback (entry 24).

**Read first.** GAME-67; `euc_physics` sensors and `SceneQuery::overlap`; `gameplay_net.pawn`;
ACHT's motion records (`euc_gameplay_net/src/record.rs`).

**Change.** The files of GAME-67 and `euc_gameplay_net/src/record.rs`.

**API.** `MovementVolume { flow, speed, grip, jump, gravity, drag, launch, full_depth_m }` on an
entity with a sensor collider; `MovementPush { flow, impulse }` on the pawn;
`CharacterMovement::moved_by_surroundings`.

**Steps.** 1. The volumes a pawn's capsule is in, combined in entity order. 2. Flow as a moving
frame the pawn's own movement is relative to. 3. Launches and impulses lift the pawn. 4. The server
consumes an impulse, a client drops its own. 5. Anti-cheat's record is stamped.

**Tests.** `euc_gameplay/tests/surroundings.rs`: a river carries a pawn that stands and one that
walks, a turned volume flows the way it is turned, shallow water acts in part, a wall stops what
the water carries, deep water floats a pawn at its surface, a pad throws every pawn as high, an
impulse lands once, a steady push carries until cleared. `euc_gameplay_net/tests/surroundings.rs`:
an owner predicts rivers and pads with no rollback; a server's impulse corrects its owner, a
client's own does nothing, and the flight is stamped as a discontinuity.

**Settings.** None: level and game data.

**Done when.** The tests above pass; `cargo run -p xtask -- ci`.

**Review.** Client authority over pushes; the discontinuity stamp; volume order.

**Built (review).** As in the API. Choices:
- **Flow is a frame, not a force.** A pawn that swims against a 2 m/s river at 4 m/s makes 2 m/s,
  and one that stands drifts at the river's speed.
- **The engine does not link water or weather to movement.** A game copies `WaterSample::flow_mps`
  or `WindSample::velocity_m_s` into `MovementPush::flow`, as strongly as its design wants, and
  `euc_gameplay` gains no crate edge.
- **A client cannot push itself.** An impulse set on a client's own pawn is dropped. A push the
  server alone knows arrives as a correction.
- **Anti-cheat.** While something that can add speed (a flow, a launch, an impulse, a bounce, a
  speed or jump factor above 1, gravity below 0) acts on a pawn, and through the fall it causes,
  its motion record is stamped as a discontinuity, so speed checks do not flag a river. They do
  not check the pawn there either. Ice, mud and other things that only hold a pawn back stamp
  nothing.
- **A flow that changes is set from a prediction system**, because `MovementPush` keeps no
  history: a rollback would otherwise re-simulate old ticks with today's wind
  (`a_wind_set_for_each_tick_is_predicted_through_a_rollback`).

Still open:
- Flow is level only. An updraft is a volume with `gravity` below 0.
- Climbing, vaulting, warped and seated pawns are not moved; an impulse that arrives then is lost.
- Anti-cheat could bound a carried pawn by the flow it is in rather than skip it. It has to before
  any movement mode a client has authority over.

**Ruling.** Decision Maker, 2026-12-23, on this WP, GAME-67 and ANIM-35: the design, the public
API and the slide fix approved, with seven fixes, all made: what stamps a discontinuity, how a
changing flow is predicted, the guide's example, the docs of level launches, the arm limits at a
low spine share, numbers that panicked, and the note on carried pawns above.
The Decision Maker, by the owner's delegation, also approved three rows in the protected
`engine/ci/code-pins/allow.ron`: `AimLayers::step` (call-only), `Setup.before_predict` and
`fn prediction` in the net harness (host-only); `pending_max` stays 197.

### GAME-69 Swimming and diving

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | GAME-68, GAME-71 | review |

**Goal.** A pawn swims in deep water, dives where it looks, comes up, and climbs out. Asked for by
a game's feedback (entry 24).

**Read first.** GAME-68; `movement.rs`; `mirror.rs`; environment's `WaterQuery`.

**Change.** `euc_gameplay`: `movement.rs`, `surroundings.rs`, `params.rs`, `anim.rs`, `breath.rs`.
`euc_gameplay_net`: `mirror.rs`, `validation.rs`, `plugin.rs`.

**API.** `MovementMode::{Swimming, Diving}`; `MovementVolume::swim`; `MovementPush::water`, the
world height of a surface; `MovementParams::{swim_speed, swim_sprint_speed, swim_accel, swim_depth,
swim_float}`; `CharacterMovement::water_depth`; `Breath`; animation parameters `swimming`,
`diving` and `water_depth`, and `mode` 9 and 10.

**Steps.** 1. How deep the feet are, from the volumes and the push. 2. Into the water and out of it,
at two depths. 3. The surface: floating and swimming level. 4. Under it: the look decides, jump
rises, crouch sinks. 5. Out over a bank, a dock or steps. 6. Breath. 7. The mirrors and the
validator's envelopes.

**Tests.** `euc_gameplay/tests/surroundings.rs`: deep water is swum and shallow water waded, a diver
goes where it looks and comes up, a fall slows and comes back up, a swimmer climbs onto a dock and
wades up steps, a current carries a swimmer and a sea needs no volume, breath runs out and comes
back. `euc_gameplay_net/tests/surroundings.rs`: an owner predicts swimming, diving and a level
throw.

**Settings.** None: `MovementParams` are game data, as its other speeds are.

**Done when.** The tests above pass; `cargo run -p xtask -- ci`.

**Review.** The wire change; leaving the water; the envelopes.

**Built (review).** As in the API. Choices:
- **Where the water is comes from the game or the level.** A `swim` volume's surface is the top of
  its bounds. A sea has no volume: the game copies `WaterSample::surface_height_m` into
  `MovementPush::water`, so `euc_gameplay` gains no crate edge.
- **Depths are shares of standing height**, so a small creature swims where a tall one wades.
  Swimming starts at `swim_depth` and ends at nine tenths of it, so an edge does not flicker.
- **Water resists harder the faster the pawn moves**, so a high dive ends within a few metres.
- **Under water a pawn that does nothing stays where it is.** Sinking and floating are the game's
  to add, with jump and crouch or a flow.
- **`Breath` only counts.** What happens at zero is the game's. Nothing is sent: both sides count
  from the same movement.
- **The standing capsule is kept.** A swimmer that walked in crouched stands up when it has room.
- **Wire.** Two modes at the end of `NetMode`, which still fits its bits, and the new params in
  `NetMovementParams`: the schema hash changes, so a client and a server must be the same build.

Still open:
- A diver does not fit where only a crouched pawn does.
- Swimming makes no noise that bots hear.
- Vaulting, climbing and weapons in the water are not limited; a game decides.

### GAME-71 Throws that carry, and carried pawns that stand still

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-68 | review |

**Goal.** A sideways launch or a level knockback goes somewhere, and a pawn that stands in a river
does not look or sound as if it walks. Filed by GAME-68's ruling.

**Read first.** GAME-68; `anim.rs`; `loudness.rs`; `follow_pawns` in `euc_gameplay_net`.

**Change.** The files of GAME-69 and `loudness.rs`.

**API.** `carry_s` on `MovementVolume` (its launch) and `MovementPush` (its impulse), 0.4 s;
`MovementParams::thrown_accel`, 6 m/s²; `CharacterMovement::{thrown_left, carried}` and
`own_velocity()`; `NetCarried`.

**Steps.** 1. A throw sets the time left; until then the pawn changes its velocity by no more than
`thrown_accel`. 2. The flow is kept beside the velocity, and what reads the pawn's own movement
takes it off. 3. The time left is predicted; the flow goes to other clients.

**Tests.** `euc_gameplay/tests/surroundings.rs`: a level throw carries and then lets go, a carried
pawn stands still to itself. `euc_gameplay_net/tests/surroundings.rs`: a level throw is one
correction, and another client has the current of a pawn it does not predict.

**Settings.** None: game data.

**Done when.** The tests above pass; `cargo run -p xtask -- ci`.

**Review.** That a pawn nothing throws moves as before; the wire change.

**Built (review).** As in the API. Choices:
- **A limit, not a factor.** A pawn that stops at once has no rate to scale, so `thrown_accel` is
  the most any pawn can do while it is thrown. At the defaults a level 6 m/s throw goes about 2 m.
- **`thrown_left` is predicted state** in `NetPawnMotion`, sent to the owner only. Saves leave it
  out while it is 0, so old saves keep their bytes.
- **`NetCarried` exists only on a carried pawn**, is written only when the flow changes, and is
  never predicted.
- **A changed default.** A launch or an impulse with a sideways part now carries. `carry_s: 0.0`
  gives GAME-68's behaviour, and one straight up is as it was.
- **A flow that holds a pawn against a wall is not its own movement**: `carried` is clipped by what
  the move met, as the velocity is.

**Ruling.** Decision Maker, 2026-12-23, on this WP and GAME-69: approved with six fixes, all made
with tests: animation on networked pawns takes the flow off, a pawn pinned to a wall is still and
silent, anti-cheat's hearing uses the pawn's own movement, stepping out of water is stamped so the
validator does not flag it, a ladder under water uses up breath, and four sentences in the docs.
PHYS-60 is filed rather than fixed here.

**Spec.** Gameplay-framework Movement.

### GAME-72 Riding under prediction

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | GAME-73, ANIM-26 | todo |

**Scope.** Filed by the ruling that a mount is no vehicle (`reviews/input10-ruling.md`, B). The player who rides predicts the mount and themselves, on
`euc_gameplay::riding` and the character controller; today `Riding` and `Mountable` are local, and predicted riders and mounts are refused. VEH-14 needs
it for a session's riders.

**Spec.** Item 16, vehicle and mount usage; the vehicles spec's evolution path v2.

### GAME-70 Shooter feel on the follow camera

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-12, GAME-28, GAME-30 | review |

**Goal.** Filed from game feedback (round 2, entry 27). A `CameraRig` can smooth steps, dip on a
landing, kick when a gun fires, widen with speed and reframe for a tall screen. Each is an option,
off until a game turns it on.

**Read first.** `euc_gameplay_camera/src/lib.rs` and `shake.rs`; `euc_gameplay/src/plugin.rs`
(`frame_rig`, `follow_pose`); `euc_gameplay/src/shake.rs`.

**Change.** `euc_gameplay_camera` (`src/feel.rs`, `CameraRig`), `euc_gameplay` (the followed pawn's
motion, `ShakeTriggers::kick_on`, `ViewAspect`), `docs/guide/camera.md`.

**API.**

```rust
pub struct CameraFeel { pub steps: Option<StepSmoothing>, pub landing: Option<LandingDip>,
    pub kick: Option<KickFeel>, pub speed_fov: Option<SpeedFov>, pub tall_screen: Option<TallScreen> }
pub struct CameraMotion { pub feet_y: f64, pub velocity: Vec3, pub grounded: bool }
pub struct Kick { pub pitch_deg: f32, pub yaw_deg: f32, pub back_m: f32 }
pub struct CameraFrame { pub dt: f32, pub shake: ShakeOffset, pub motion: Option<CameraMotion>,
    pub aspect: Option<f32>, pub motion_scale: f32 }
impl CameraRig { pub fn kick(&mut self, kick: Kick);
    pub fn update_frame(&mut self, query: &SceneQuery, filter: &QueryFilter, pose: &CameraPose,
        frame: &CameraFrame) -> CameraView; }
```

**Tests.** A default rig's view is bit-for-bit what it was; each effect alone; the same path at 30
and 240 frames a second; no effect moves the rig's yaw and pitch or `PawnInput`; the camera stays out
of walls; reduced motion stops the dip, the kick and the widening; a cut drops them all; a frame
allocates nothing.

**Settings.** None new: `gameplay.camera.shake_scale` and `ui.reduced_motion` scale the dip, the
kick and the widening.

**Done when.** `cargo test -p euc_gameplay_camera -p euc_gameplay`; `xtask ci`.

**Review.** Cosmetic only: nothing authoritative reads any of it.

**Built (review).** As specified, with the kick's trigger on the existing `ShakeTriggers` (`kick_on`)
rather than a second resource. A rig following something that is not a pawn reads its body's velocity,
so speed widens the view of a vehicle too; it has no feet, so it neither smooths steps nor dips. A
rise further than `StepSmoothing::max_step_m` in one frame is followed at once. The Decision Maker
approved `CameraFeel::shooter()`'s defaults as a starting point, and the code pin rows: `ShakeTriggers::on`
and `kick_on` are world-owned, which corrects the class `on` had.

Person check:

- The defaults of `CameraFeel::shooter()` in a real game, on a monitor and on a phone held upright.
