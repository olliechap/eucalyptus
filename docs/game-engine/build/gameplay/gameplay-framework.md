# Gameplay framework build spec (`euc_gameplay`)

| | |
|---|---|
| Module spec | [gameplay/gameplay-framework.md](../../modules/gameplay/gameplay-framework.md) |
| Crates | `euc_gameplay` (L4), `euc_gameplay_grid` (L4), `euc_gameplay_weapons` (L4, GAME-07), `euc_gameplay_camera` (L4, GAME-12); `euc_gameplay_abilities` and `euc_gameplay_save` are specified, not built |
| Level now | v1 (P2): controllers, pawns, feel-spec movement, cameras, checkpoints, saves, grid movement |
| Next level | grid split, tags and attributes (M1), weapons, damage and missions for the 3D slice (P3a), prediction keys (P3b), vehicles and races (P4), v2 (P5 to P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 6,548 lines, 57 tests: `PlayerController` (`ControllerKind::{LocalHuman, RemoteHuman, Bot, NpcBrain}`),
  pawns and possession, `GameMode`, `MoveIntent`, `CharacterMovement` (walk to ladder),
  riding moving bodies, `MovementParams` from RON, root motion and animation parameters, third- and
  first-person cameras, checkpoints, respawn, versioned `SaveGame`, the scripted-input harness.
- `euc_gameplay_grid` (GAME-01, review) holds top-down tile movement for 2D games (`GridMover`,
  `Wander`), moved out of `euc_gameplay` so the core framework has no genre code (RFC-002).
- GAME-02 (review): `src/tags.rs` (`TagRegistry`, `TagSet`) and `src/attributes.rs`
  (`AttributeSet`, `aggregate`).
- GAME-12 (review): `src/aim.rs` (`AimRig`, `AimStance`, `solve_aim`, `look_angles_to`), the converging
  over-the-shoulder aim weapons and bots use, and the rigs in `euc_gameplay_camera`.
- GAME-24 (review): `src/present.rs` (`present_cameras`, `CameraPresentation`), per-frame camera
  presentation.
- GAME-26 (review): `PawnEye` and `eye_of` in `src/aim.rs`, the one eye the camera, weapons and bots'
  aim read.
- GAME-11 (review): missions in the game live in `euc_narrative::mission` (narrative depends on
  gameplay): `MissionMode`, fail rules on `Killed`, and retry from the checkpoint save.
- **Missing:** effects and abilities, attribute replication, damage and hit zones, weapons, interaction
  and inventory, prediction keys, anti-cheat data,
  vehicle seats, the session-world agent commands. Settings: 7 keys, 2 live (the others are for
  systems not built yet, or session scope).
- BEH-04 (review): `src/bots.rs`, the bot controller that drives pawns from behaviour's brain actions.
- GAME-03 (review): `src/scenario.rs` (`.scenario.ron`, `run_scenario`, `validate_gameplay_assets`);
  engine-mcp's `gameplay_validate_assets` and `gameplay_run_scenario`.

## Work packages

### GAME-01 Move grid movement into its own crate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** `grid.rs` moves to `euc_gameplay_grid` (L4), following the module's sub-crate pattern, so the
core framework has no genre code (RFC-002 "when touched" item).

**Change.** Move the code and tests; add the new crate to the workspace,
`LAYERS` and the module spec's crate list.

**Tests.** Moved tests pass.

**Done when.** `cargo test -p euc_gameplay -p euc_gameplay_grid`;
`cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** No behaviour change.

### GAME-02 Tags and attributes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | REFL-02 | review |

**Goal.** Hierarchical gameplay tags and attributes (base, modifiers, current) with aggregation, the
base for damage, effects and abilities.

**Read first.** Module spec tags and attributes section.

**Tests.** The aggregation property test (any modifier order gives the same value); tag hierarchy
queries.

**Done when.** `cargo test -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** Deterministic aggregation order.

### GAME-03 Settings and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** `gameplay.*` tools: `gameplay.run_scenario` (scripted input harness headless) and
`gameplay.validate_assets` (movement params and modes), plus the keys the code honours made live.

**Tests.** Contract tests.

**Done when.** `cargo test -p euc_gameplay -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Scenarios run on the fixed tick, deterministic.

### GAME-04 AI controller path

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | review |

**Goal.** `ControllerKind::NpcBrain` and `Bot` controllers take actions (fire, reload, use) as well as
`MoveIntent` through one `ControllerInput`, so behaviour drives pawns exactly as players do.

**Tests.** `bot_controller_fires_through_same_path` (the weapon sees the same request a human sends).

**Done when.** `cargo test -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** No bot-only shortcut in weapons or movement.

### GAME-05 Effects

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | GAME-02 | review |

**Goal.** Instant, duration and periodic effects that apply attribute modifiers and tags, stack by
rule, and expire on the tick.

**Tests.** Unit and determinism tests; stacking rules.

**Done when.** `cargo test -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** Effects are data.

### GAME-06 Damage pipeline and hit zones

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | GAME-05 | review |

**Goal.** Damage requests flow through modifiers (armour, hit zone multipliers, resistances) to
health, with death, downed and kill events, hit zones mapped from physics colliders on bones.

**Tests.** Golden damage scenarios; `headshot_multiplier_applies`; events in order.

**Done when.** `cargo test -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** One pipeline for players, bots and environment damage.

### GAME-07 Hitscan weapons

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | GAME-06, PHYS-03 | review |

**Goal.** `euc_gameplay_weapons` with a weapon data asset, fire modes, hitscan traces through the
query snapshot, ammo and reload, and fire events for VFX and audio.

**Tests.** `fire_rate_matches_asset`, `hitscan_hits_target`, reload state machine.

**Done when.** `cargo test -p euc_gameplay_weapons`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Weapons for the slice are game data; the engine ships a neutral example.

### GAME-08 Recoil and spread

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | GAME-07 | review |

**Goal.** Deterministic recoil patterns and spread (seeded per shot), so the client and server agree.

**Tests.** Spray goldens; `spread_seeded_same_on_both_sides`.

**Done when.** `cargo test -p euc_gameplay_weapons`; `cargo run -p xtask -- ci`.

**Review.** No unseeded randomness.

### GAME-09 Projectiles, ballistics and melee

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | GAME-07 | review |

**Goal.** Projectile weapons with gravity and drag on batched sweeps, and melee swings as shaped
sweeps on animation notifies (the slice's melee weapon).

**Tests.** Ballistic arc test; melee hit window from notifies; the hit-registration test offline.

**Done when.** `cargo test -p euc_gameplay_weapons -p euc_animation`; `cargo run -p xtask -- ci`.

**Review.** Same sweep code on client and server.

### GAME-10 Interaction and pickups

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | GAME-02 | review |

**Goal.** Interactables (doors, switches, pickups) with focus, prompts and use requests, enough for
the slice's ammo and health pickups.

**Tests.** `use_request_reaches_interactable`, `pickup_conserves_items` (property test).

**Done when.** `cargo test -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** Inventory proper is GAME-17.

### GAME-11 Missions: objectives, fail and retry

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | NARR-02 | review |

**Goal.** A game mode hook that runs narrative's missions, fails on rules (player dead, objective
lost), and retries from the last checkpoint with a clean state.

**Tests.** `fail_then_retry_restores_checkpoint`; the harness plays a sample mission to the end.

**Done when.** `cargo test -p euc_gameplay -p euc_narrative`; `cargo run -p xtask -- ci`.

**Review.** Mission content is game data.

### GAME-12 Camera crate and aiming camera

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** Cameras move into `euc_gameplay_camera`, with an over-the-shoulder aiming rig (zoom, shoulder
swap, collision) for the slice.

**Tests.** Moved tests pass; camera goldens per mode.

**Done when.** `cargo test -p euc_gameplay -p euc_gameplay_camera`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Existing games keep their camera behaviour.

### GAME-22 Deprecate the root camera re-exports

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | GAME-12 | review |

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

### GAME-23 Active view arbiter and blending

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | GAME-12 | todo |

**Goal.** One active view in `euc_gameplay_camera`, chosen and blended between gameplay rigs,
narrative's `CinematicCamera`, photo, spectator and replay cameras. A narrative → camera edge needs
its own `layers.ron` review when it is proposed.

**Done when.** `cargo test -p euc_gameplay_camera`; `cargo run -p xtask -- ci`.

**Review.** Blends are data; no game names in the engine.

### GAME-24 Per-frame camera presentation with late latch

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | GAME-12, INPUT-02 | review |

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
for windowed clients is GAME-29. Provisional on: GAME-12 (review), INPUT-02 (review).

### GAME-13 Prediction declarations and keys

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | NETC-03 | todo |

**Goal.** Movement, weapons and effects declare what they predict; prediction keys tie a client's
predicted fire and effects to the server's confirmation or rejection. `PawnEye`, `AimRig` and `AimStance` are
replicated with the pawn, so the server's eye and aim match the client's.

**Tests.** The prediction-consistency test; rejected fire rolls back ammo and effects.

**Done when.** `cargo test -p euc_gameplay -p euc_netcode`; `cargo run -p xtask -- ci`.

**Review.** The server stays authoritative for every outcome.

### GAME-14 Anti-cheat validation data

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ACHT-01, GAME-08 | todo |

**Goal.** Weapons and movement publish the limits validators check (fire rate, spread bounds, max
speeds per mode) as data.

**Tests.** Validators read the limits from the asset; an injected fault is caught.

**Done when.** `cargo test -p euc_gameplay -p euc_anticheat`; `cargo run -p xtask -- ci`.

**Review.** Limits come from the same asset the game uses.

### GAME-15 Vehicle seats, mounts and races

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | VEH-10 | todo |

**Scope.** Enter and exit, seat requests, the mount, race rules, the race replay viewer and photo mode.

**Spec.** Evolution path v1 (P4); task slicing steps 12 and 14.

**Note.** The race replay viewer and photo mode land in `euc_gameplay_camera` (GAME-12's crate).

### GAME-16 Saves with cell deltas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-13 | todo |

**Scope.** World-state saves with world partition's cell deltas. Gate: round trip, migration corpus,
stress.

**Spec.** Task slicing step 8.

### GAME-17 Inventory, items and loot

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | GAME-10 | todo |

**Scope.** Items, inventory, loot tables. Gate: conservation property test.

**Spec.** Task slicing step 6.

### GAME-18 Abilities

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | GAME-05 | todo |

**Scope.** `euc_gameplay_abilities` with data tasks, costs, cooldowns.

**Spec.** Task slicing step 5.

### GAME-19 Spawn system and wanted heat

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-17, POP-07 | todo |

**Scope.** Spawn selection, crime and wanted heat, the NPC pawn bridge at city scale. When
expanding, read the 2D recommendations record (`reviews/loop-run-recommendations-decision.md` on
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
| P3a | S | — | review |

**Scope.** The `gameplay_*` tools live in `euc_engine_mcp/src/gameplay.rs` today. Move them into `euc_gameplay`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

### GAME-26 One eye for the camera, the shot and bots' aim

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | GAME-07, GAME-12, VER-04 | review |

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
The NETC-06 Review and GAME-13 Goal now require the server to use `aim_of` on replicated pawn state
and `PawnEye` to be replicated. Provisional on: GAME-07 (review), GAME-12 (review), VER-04 (review).

### GAME-27 Interaction and bots' sight from the pawn's eye

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | GAME-26 | todo |

**Scope.** `Interactor::eye_height_m` (focus) and bots' `Perception::eye_height_m` (sight) keep
their own standing heights after GAME-26, so a crouched pawn focuses, and a crouched bot sees, from
1.6 m. Interaction focus starts at `eye_of`, and `Interactor::eye_height_m` is deprecated.
`euc_behavior` sits below gameplay and cannot read `PawnEye`, so gameplay keeps each bot pawn's
perception eye in step with `eye_of` before `ai.perceive`, or passes the eye in. Tests: a crouched
pawn focuses the interactable under its crosshair; a crouched bot behind a 1.2 m wall does not see
a target beyond it.

**Spec.** This module's spec, interaction; [behavior](../../modules/game-ai/behavior.md), perception.

### GAME-28 Interpolated follow target for frame presentation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | GAME-24, REND-17 | todo |

**Scope.** With `CameraPresentation::Frame`, the rigs frame the pawn where the renderer draws it:
`frame_rig` takes the pawn's position, its eye (`eye_of` at both ticks) and `AimStance` blends
(aim fraction and shoulder side) between the last two ticks at the tick alpha REND-17 publishes, from the same
previous-tick state the pawn mesh uses, so camera and pawn move together at the frame rate and the
zoom and shoulder swap no longer step at tick rate. A discontinuity (teleport, respawn, possession
change) does not interpolate. The tick path, `PawnInput` and every authoritative read are
unchanged. The cosmetic third-person reticle is projected from `solve_aim` on the latched look, so
it stays on the screen centre between ticks. Tests: at a 60 Hz tick and 240 Hz presents, a
sprinting pawn's offset from the camera is constant within 1 mm across the frames of a tick; alpha
0 gives today's view bit for bit; a respawn does not sweep the camera across the map;
`presentation_never_feeds_back_into_simulation` still passes.

**Spec.** This module's spec (camera, the Decided aim item); renderer spec `FrameContext::tick_alpha`;
runtime-kernel `TickClock::alpha`.

### GAME-29 Engine-driven frame presentation for windowed clients

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | GAME-24, GAME-28, KERN-07 | todo |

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
still gets tick views; the determinism double run is unchanged.

**Spec.** This module's spec; input spec item 11 and "Late-latch look"; runtime-kernel "Game client".

### GAME-30 Camera shake as a frame-rate cosmetic layer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | GAME-24 | todo |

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

### GAME-33 Top-down movement crate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | L | TILE-06, NAV-14 | todo |

**Scope.** A new genre crate, `euc_gameplay_topdown` (L4, shared, beside `euc_gameplay_grid`),
for free movement seen from above in 2D world metres (x right, y down): `Dir8` with conversions to
and from headings; the client picks a sheet row from a heading with REND-22's
`SpriteSheet::direction_for`, so this shared crate never depends on the renderer; `Walker` (wish velocity from an
`axis2d` value, acceleration and braking, the ground's speed from TILE-06, `move_circle`, facing
snapped to eight directions, an aim direction kept apart from the facing); `ArcadeCar`
(`CarInput { throttle, steer, handbrake }`, heading separate from velocity, steering that yaws
with speed, lateral grip that the handbrake lowers, wall contacts that remove the velocity into
the contact, no tunnelling); `FollowCamera2d` (a dead zone, smoothing on the frame clock, clamping
to map bounds, a pixel-snapped view origin for the canvas); and `PathFollower` (follows NAV-14's
smoothed points, re-plans on a cadence, slides off a blocked neighbour). Everything steps on the
fixed tick and is tested without a GPU. Trig on the tick goes through `euc_math::det`; `Dir8` from
a vector uses comparisons against tan 22.5°, with no `atan2`. The crate needs a row in
`engine/layers.ron` (protected: architect) and a place in the gameplay framework spec's Crate(s)
field. `ArcadeCar` is a kinematic genre car, not the vehicles module (VEH), and takes no
`VehicleInput`. Game rules stay out: wanted levels, spawn counts and chase directors are the
game's (GAME-19 owns the engine side of wanted heat at P5).

**Spec.** The gameplay framework spec's crate list (genre crates beside the framework, RFC-002);
TILE-06; NAV-14. Background (optional, outside this repository): 2D note 05.

## Module rules for implementers

1. Players, bots and NPCs share one path for movement, weapons and damage.
2. Every gameplay random draw is seeded; client and server agree.
3. Game rules and content are data in the game; the engine ships neutral examples.
