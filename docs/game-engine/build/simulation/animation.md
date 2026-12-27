# Animation build spec (`euc_animation`)

| | |
|---|---|
| Module spec | [simulation/animation.md](../../modules/simulation/animation.md) |
| Crates | `euc_animation` (L3) |
| Level now | v1 (P2 skeletal playback and graphs) |
| Next level | v1 gaps (M1), montages, aim and cooking for the 3D slice (P3a), net state (P3b), mounts (P4), motion matching (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 6,881 lines, 29 tests. `Skeleton`, `AnimClip` (step, linear, cubic; compressed clips), `Pose`,
  `SkinningPalette`, `AnimGraph` (RON; clips, blend spaces, layered and additive blends, state
  machines, eased parameters), pure `AnimGraphInstance::evaluate`, speed-synced in-place playback,
  root motion, notifies, `TwoBoneIk`, `FootIk` with sole clamp and support line, `AnimationPlugin`
  after physics. Hashes match across worker counts. Root-motion yaw turns the pawn, foot probes cast
  as one batch grouped by filter, and `reset_on_enter` restarts nested machines (ANIM-01, done).
  `state_view` reflects graph state, evaluation opens `euc.animation.*` zones, skeletons and IK
  goals draw as debug lines, and `anim_*` tools drive characters in sessions (ANIM-02, done).
  Far characters evaluate at half or quarter rate and blend between turns, by distance to the
  viewer or a pin, and `PhaseOnly` crowds advance a clip phase (ANIM-07, done). Crowd characters
  (`CrowdAnim`) get a graph seeked to their phase within the quarter distance and go back to a
  phase past a band once settled, capped per tick, with a 1,000-pedestrian bench (ANIM-11, review).
  `PhaseOnly` crossfades from one clip to another over a time, with no graph, and crowd bodies
  draw the blend (ANIM-27, review).
  Motion matching's core: a `MotionDatabase` of foot, hip and trajectory features built from clips
  at load, an exact search bounded by boxes of rows, a `MotionMatcher` with 10% hysteresis and
  crossfades, and `anim.motion_match` under `anim.motion_queries_per_tick` (ANIM-10, review).
- **Missing:** montages and slots, sockets and retargeting, ACL and `.mclip`, cook processors and
  graph hot reload, `AnimNetState`, motion matching in graphs, inertialised transitions, the
  `.mmatch` cook, networked matching, its debug view and goals from movement (ANIM-28 to
  ANIM-33), look-at, hand and full-body IK, physical
  animation, facial weights. FABRIK, warp targets, the mount attachment and rider lean are
  ANIM-09 (review).
  Settings: 13 keys, 10 live.

## Work packages

### ANIM-01 Root-motion yaw, batched foot probes and nested re-entry

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** Gameplay applies root-motion yaw as well as translation; foot probes go out as one batch per
tick (grouped by filter); a state can mark its nested machine `reset_on_enter`.

**Read first.** `src/ecs.rs`, `src/instance.rs`; `euc_gameplay::anim`.

**Tests.** `root_motion_yaw_turns_capsule`, `foot_probes_batched_match_single`,
`nested_machine_resets_when_flagged`; hashes across worker counts unchanged.

**Done when.** `cargo test -p euc_animation -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Review.** `reset_on_enter` defaults to the current behaviour.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-c.md` C9; record `reviews/done-sweep/ANIM-01.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### ANIM-02 Reflection, spans, debug views and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | REFL-02 | done |

**Goal.** Runtime types derive `Reflect` (inspector and agents can read graph state), evaluation has
`euc.animation.*` spans, debug draw shows skeletons and IK goals, and `anim.*` tools read and set
parameters and dump a pose.

**Tests.** Contract tests; `graph_state_reflects`.

**Done when.** `cargo test -p euc_animation -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** No allocation added to `evaluate`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-b.md` B6, with KERN-25 filed; record `reviews/done-sweep/ANIM-02.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### ANIM-03 Montages and slot nodes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** One-shot montages (attack, reload, hit react) play in slot nodes over the graph with blend
in and out, sections and notifies, started by gameplay.

**Tests.** `montage_blends_in_and_out`, `montage_section_jump`, `montage_notifies_fire_once`; determinism.

**Done when.** `cargo test -p euc_animation`; `cargo run -p xtask -- ci`.

**Review.** Montage state is part of the evaluated state (for net sync later).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-a.md` A9; record `reviews/done-sweep/ANIM-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### ANIM-04 Aim offsets, look-at and hand IK

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | ANIM-05 | done |

**Goal.** Aim offsets (2D additive blend by pitch and yaw), look-at for heads and hand IK that keeps
the off hand on a weapon socket.

**Tests.** `aim_offset_at_zero_is_identity`, `hand_ik_reaches_socket_within_1mm`, `look_at_respects_limits`.

**Done when.** `cargo test -p euc_animation`; `cargo run -p xtask -- ci`.

**Review.** IK raycasts stay outside the job.

**Implementer notes.** None of the three raycasts: they read the pose, the skeleton and a model-space target, so they can run inside the job. `AimOffset` takes poses directly (one per point), measured from its (0, 0) pose rather than from rest; a graph node and a clip-sampling constructor are left for when a game authors aim clips. `LookAt` limits a cone around the animated facing, not separate yaw and pitch limits. Nothing drives them from ECS yet.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-a.md` A5 (sample, passed); record `reviews/done-sweep/ANIM-04.md`, on `main` 022822a3 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### ANIM-05 Sockets and the retarget map

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** `Skeleton` has named sockets (weapon, hand, head) with offsets, and a retarget map so clips
from one biped play on another.

**Tests.** `socket_world_transform`, `retargeted_clip_matches_on_same_proportions`.

**Done when.** `cargo test -p euc_animation`; `cargo run -p xtask -- ci`.

**Review.** Retargeting is cook-time where possible.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-b.md` B8; record `reviews/done-sweep/ANIM-05.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### ANIM-06 Clip and graph cooking with hot reload

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | APIPE-04 | done |

**Goal.** Clip and graph cook processors, a `.mclip` format with notifies stored in the clip, and
graph hot reload in the editor. Keep the pipeline's range quantisation; ACL needs a person's
decision on a C++ binding before it is added.

**Tests.** Error against uncompressed ≤ 0.5 mm per joint on the fixture; golden `.mclip`;
random-bytes robustness; `graph_hot_reload_keeps_state`.

**Done when.** `cargo test -p euc_animation -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Cook deterministic.

**Fixed after the done sweep (`reviews/done-sweep/batch11-ruling-b.md` B2).** `from_compressed`
decoded every frame of every morph weight channel to `f32` keys, and a constant channel costs no
payload bytes a frame, so a 1 MiB `.mclip` could ask for about 19 GiB. A clip's morph tracks now
decode only when their key times and values (`frame_count × (weights + 1)` floats, summed over
the tracks) fit `MAX_MORPH_FLOATS` (2^22, 16 MiB); past it the clip is refused before anything
is allocated, and the value buffer is sized exactly. Test: `morph_weights_decode_within_the_budget`
(a 1.3 KB payload of 60 s at 1000 Hz with 100 constant weights is refused with no allocation over
64 KiB; the old code allocated 24 MB; a clip just under the budget still decodes). The same
expansion in the pipeline's own `CompressedClip::decode` and `to_ir` is for the filing the ruling
names (APIPE-29 "Bounded clip decode"), not this fix.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 8 and Q4: #539 (59cd25b4) resolves `reviews/done-sweep/batch11-ruling-b.md` B2, approved in `reviews/b11-fixes-pr539-review.md` E3; record `reviews/done-sweep/ANIM-06.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### ANIM-07 LOD update rates

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | done |

**Goal.** Far or unseen characters evaluate at lower rates (every 2nd or 4th tick, interpolated), and
bots fill a match without the animation budget blowing.

**Tests.** `lod_rate_interpolates`; the PhaseOnly precursor bench row.

**Done when.** `cargo test -p euc_animation`; `cargo run -p xtask -- ci`.

**Review.** Server evaluation stays at full rate for hit-relevant bones.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-b.md` B7 (sample, passed); record `reviews/done-sweep/ANIM-07.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### ANIM-08 Animation net state

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ANIM-03, REPL-02 | done |

**Goal.** `AnimNetState` (state ids, phases, set and eased parameter values, montage) replicates, and
a client restores it after a correction without visible pops.

- Register `AnimNetState` with `Prediction::interpolate_only` (carried from NETC-17's Goal; `reviews/done-sweep/batch18-ruling-a.md` A5).

**Tests.** The reconcile integration test; size per character within budget.

**Done when.** `cargo test -p euc_animation -p euc_replication`; `cargo run -p xtask -- ci`.

**Review.** Restore is exact (same hash as the server at that tick).

**Resolution (delegated review, 2026-11-22), `reviews/anim08-plan.md`.** Not Decided.
- **R1, exactness.** "Exact" means the owner's net state equals the server's bit for bit at every tick after a restore, and the pose is within 1 mm of the server's outside a blend; a pose hash is not the criterion. The owner keeps a ring of its own net states and restores only on a mismatch at the confirmed tick. A restore never cuts the drawn pose (`anim.net_restore_fade_s`; bound: no bone's per-tick change over an uncorrected twin's by more than 1 cm or 2 degrees). The wire carries each networked float's eased value. Net binding refuses states whose clips are not locked to the state's phase.
- **R2, root motion.** Deferred to P4m (predicted root motion in `PredictionSet`). A networked pawn has root motion off on server and client, enforced at registration.
- **R3, graph identity.** `NetAnimGraph { hash: u64, generation: u8 }` on the reliable stream; `NetAnim` carries the generation byte, no hash. The hash is over the canonical RON, the skeleton and the clips, not `Debug` output. A dev graph mismatch counts `anim.net_graph_mismatch`, applies nothing and never panics. `restore` returns `Result`. The budget test asserts encoded `MAX_BITS`; `NetAnim` has a priority below `NetPawn`.
- **R4, layering.** `NetAnim` lives in `euc_gameplay_net` (a direct `euc_animation` edge); `euc_animation` has no edge to transport, replication or netcode.
- **R5.** Remote phases interpolate forward; a remote crossfades locally on a state change; replayed ticks fire no notifies; the owner is never driven from `Drawn<NetAnim>`; the tests listed in the ruling. Split at the crate boundary if past M.

**Built (part 1, `euc_animation`).** See the module spec's Implementation status. Against R1: the restore fade is a crossfade from the instance as it was before the restore, still animating, rather than a fade from a frozen copy of the drawn pose. A frozen pose stalls a walking character's limbs: measured against the twin it exceeded the bound by 3 to 5.5 cm per tick whatever the correction's size. The crossfade meets it for a 0.3 m/s misprediction caught after 12 ticks (7.4 mm, 0.68 degrees); the excess is the fade's slope times the correction, so larger corrections exceed it (`restore_fade_sweep`: 2 cm for 24 ticks of divergence). The review of PR #572 accepted this as R6 with a scaled bound for any correction (at most 1 cm or 30% of the cut's excess, and 2 degrees or 30% of the cut's angle), which `restore_fade_sweep` now asserts on every row. A restore inside a running fade fades from what is drawn: the fade copy keeps its own copy with that copy's blend held, which keeps a second correction 2 to 6 ticks into a fade within 8.2 mm (dropping the earlier copy gave up to 1.7 cm, and letting both fades move gave 1.09 cm). `follow` drives until `release`. An eased networked parameter steps one grid step when easing would round back to the same step. `StateTime` conditions are refused in net-bound graphs. Part 2 is the `NetAnim` mirror in `euc_gameplay_net`.

**Built (part 2, `euc_gameplay_net`).** See the module spec's Implementation status. Against the PR #572 addendum: R7, the tick byte is not on the wire. `net_anim_shares_its_entitys_state_tick` runs three clients at 60 ms and 10% loss under a 12 kbps budget, and the `NetAnim` each owner holds always equals the server's at the entity's `ServerStateTick`. That held over 656 frames and 64 skipped state ticks, so the owner dates the server's state by the entity's state tick. R8, the plugin is opt-in. A server that registers it and a client that does not are refused at connection. Root motion is off on networked pawns through `GameplayNetPlugin` (`gameplay_net.no_root_motion`), with or without the plugin. Two findings shaped the build:
- **The two sides' movement differed.** A graph read the world's `CharacterMovement`, which differs between server and client in its low bits: the server holds the step's unsnapped result, and the client's has moved on. Networked pawns' parameters are now written from their mirrors, which both sides hold on one grid (`gameplay_net.anim_from_mirrors`).
- **The server evaluated before the pawn step.** Nothing orders `anim.evaluate` after movement: `gameplay.anim_params` is anchored only before it. So the server evaluated tick T from tick T−1's movement. On the server, the plugin anchors its mirror system after `netcode.server.after`, so the server evaluates after the step. ANIM-21 is the general fix.

After these changes, an owner on a clean link restores once, as its instance starts, and once more for a montage only the server plays. Under loss, an owner restores no more often than its movement is rolled back, because a replay reads each tick's mirrors as netcode re-simulated them.

Note from the done sweep (`reviews/done-sweep/batch3-ruling-b.md` B7): a predicted pawn must
evaluate at Full for restore to be exact; ANIM-18 ensures it. A world whose simulation must match
another peer's never sets `AnimLodViewer`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-b.md` B8 and `reviews/done-sweep/batch23-ruling-b.md` B9, on #572 (merge 19ba7e74) and #575 (merge 7a3d230c), with `reviews/anim08-plan.md` R1 to R11, `ci-logs/anim08-pr1-targeted.log`, `ci-logs/anim08-pr1-mutations.log`, `ci-logs/anim08-pr2-targeted-r2.log` and `ci-logs/anim08-pr2-mutations.log`; record `reviews/done-sweep/ANIM-08.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; its engine tree is 7a3d230c's). Every dependency is `done`.

### ANIM-09 Mounts, warp targets and FABRIK

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | ANIM-04 | done |

**Goal.** The animation side of mounts, vaults and doors, and the general chain solver the spec names (`FabrikIk`). Four pieces, each pure on the fixed tick and allocation-free once built:
- **FABRIK chains.** A chain of up to 16 joints, parent to child, reaches a model-space target with forward and backward reaching, an optional pole that picks the side the chain bends to, and a weight. For tails, spines, tentacles, cranes and arms with more than two bones; `TwoBoneIk` stays the analytic solver for legs.
- **Warp targets.** A root-motion montage moves the character so that, at the end of a window of its clip, it stands at a world-space target position and, optionally, facing. A vault lands on the far side of an obstacle whatever its depth; a door's open montage starts from the handle. The warp bends the authored root motion each tick in a closed loop, so the last tick of the window lands on the target exactly.
- **The mount attachment.** A rider entity sits on a socket of its mount: `anim.mounts` writes its `WorldTransform` from the mount's pose after `anim.evaluate`, easing onto the seat from where the rider was over a blend time, so a mount montage that ends near the seat does not pop.
- **Rider lean.** A pose layer that tilts the rider's spine joints into the mount's acceleration (into turns, back or forward when it speeds up or slows down), eased, limited and weighted.

Mount and dismount are these pieces together: gameplay plays a mount montage warped to the seat (`seat_placement`), then inserts `RiderSeat`; to dismount it removes `RiderSeat` and plays a dismount montage warped to a point beside the mount. The gameplay side (who may mount what, the rider's capsule and movement while seated, input to the mount, vault and door interactions) is ANIM-24 and ANIM-25; replication of mount state and warps on predicted pawns is ANIM-26 (P4m).

**Read first.** Module spec: "Implementation status" (ANIM-03 montages, ANIM-04 look-at and hand IK, ANIM-19 socket followers, ANIM-20a predicted root motion), "Public API sketch" (`FabrikIk { max_iters }`, default 8), Invariants 1 and 2, "Evolution path" v1 (P4). `euc_animation/src/ik.rs` (`TwoBoneIk`, `global`), `aim.rs` (`LookAt`, `HandIk`), `socket.rs`, `instance.rs` (`advance_montages`, `root_motion`), `ecs.rs` (`evaluate_system`, `placement_of`), `clip.rs` (`RootMotionDelta::then`, `AnimClip::root_delta`). `euc_gameplay/src/anim.rs` (`gameplay.root_motion` turns the delta into a world displacement next tick) and `movement.rs` (vaults follow a planned path today). `euc_math::det`.

**Change.** `euc_animation` only: new `src/fabrik.rs`, `src/warp.rs`, `src/mount.rs`, and `tests/fabrik.rs`, `tests/warp.rs`, `tests/mount.rs`; `MotionWarp` in the evaluation job and `anim.mounts` in `AnimationPlugin` (`src/ecs.rs`); two `pub(crate)` accessors in `src/instance.rs`; exports in `src/lib.rs`. No new crate or crate edge, no settings key, no change to gameplay, physics, ECS or networking crates.

**API.**

```rust
pub const MAX_FABRIK_JOINTS: usize = 16;
pub struct FabrikIk { pub max_iters: u8 /* 8 */, pub tolerance_m: f32 /* 1e-4 */,
    pub pole: Option<Vec3>, pub weight: f32, /* chain */ }
impl FabrikIk {
    pub fn new(skeleton: &Skeleton, root: u16, tip: u16) -> Result<Self, AnimError>;
    pub fn from_names(skeleton: &Skeleton, root: &str, tip: &str) -> Result<Self, AnimError>;
    pub fn chain(&self) -> &[u16];
    pub fn solve(&self, pose: &mut Pose, skeleton: &Skeleton, target: Vec3)
        -> Result<FabrikReport, AnimError>;          // target in model space
}
pub struct FabrikReport { pub iterations: u8, pub error_m: f32, pub reached: bool }

pub struct WarpTarget { pub position: WorldPos, pub yaw: Option<f32> }   // entity yaw, radians
pub struct MotionWarp { pub montage: String, pub window_s: [f32; 2], pub target: WarpTarget,
    pub max_scale: f32 /* 4 */ }                                         // Component
impl MotionWarp {
    pub fn new(montage: impl Into<String>, window_s: [f32; 2], target: WarpTarget) -> Self;
    pub fn is_done(&self, instance: &AnimGraphInstance) -> bool;
}
pub fn warp_delta(tick: RootMotionDelta, rest: RootMotionDelta, target: Vec3,
    target_yaw: Option<f32>, share: f32, max_scale: f32) -> RootMotionDelta;
impl AnimGraphInstance {
    pub fn montage_time(&self, montage: &str) -> Option<f32>;
    pub fn warp_root_motion(&mut self, warp: &MotionWarp, before_s: Option<f32>,
        target: Vec3, target_yaw: Option<f32>) -> Option<f32>;        // the share, when warped
}

pub const MOUNTS: &str = "anim.mounts";                                 // after EVALUATE, before SOCKETS
pub struct RiderSeat { pub mount: Entity, pub seat: SocketAttach, pub offset: Transform,
    pub blend_s: f32, /* state */ }                                     // Component
impl RiderSeat { pub fn new(mount: Entity, seat: SocketAttach) -> Self; pub fn seated(&self) -> bool; }
pub fn seat_placement(world: &World, mount: Entity, seat: &SocketAttach, offset: &Transform)
    -> Option<Placement>;                                                // the rider's model frame
pub struct RiderLean { pub forward: Vec3, pub roll_per_g: f32, pub pitch_per_g: f32,
    pub max_angle: f32, pub ease_s: f32, pub weight: f32, /* joints, state */ }   // Component
impl RiderLean {
    pub fn new(skeleton: &Skeleton, joints: &[(&str, f32)]) -> Result<Self, AnimError>;
    pub fn step(&mut self, accel_model: Vec3, dt_s: f32);
    pub fn tilt(&self) -> Vec3;
    pub fn apply(&self, pose: &mut Pose, skeleton: &Skeleton) -> Result<(), AnimError>;
}
```

**Steps.**
1. `FabrikIk`: chain from tip up to root (refuses a tip not under the root, more than 16 joints, fewer than 2, a zero-length bone); positions in model space; an unreachable target straightens the chain toward it; otherwise backward and forward passes until the tip is within `tolerance_m` or `max_iters`; the pole turns each inner joint about the line through its neighbours toward the pole; rotations from each bone's old direction to its new one, parent to child, so bone lengths and twist are kept. Only `+ - * /` and `sqrt`, so the result has the same bits on every platform.
2. `warp_delta`: the remaining authored motion `tick.then(rest)` mapped onto the target: horizontally by the rotation and uniform scale that takes it there (scale clamped to `1/max_scale..=max_scale`, the rest added by `share`), vertically and in yaw by adding `share` of the difference. With `share` 1 and nothing left the tick lands on the target.
3. `warp_root_motion`: from the named montage's clip time before and after the tick, the share of the window the tick covers and the clip's root motion from the tick's end to the window's end; replaces the instance's root motion. Windows inside one section run; section jumps are not followed.
4. `anim.evaluate`: an entity with a `MotionWarp` (and no `AnimExternalStep`) gets its target in its model frame before the job and is warped in the job after evaluation.
5. `RiderSeat` and `anim.mounts`: the seat's world transform from the mount's placement, its pose's model transforms and the socket or joint, then `offset`; the rider eases from its transform at insertion with `nlerp` and a linear blend over `blend_s`. Riders in entity order; an error counts in `AnimStats::mount_errors` and keeps the rider where it was.
6. `RiderLean`: the mount's acceleration from its last two velocities (finite differences of its seat-free `WorldTransform`), in the rider's model frame; the tilt is `roll_per_g` and `pitch_per_g` of it over g, clamped to `max_angle`, eased with `1 - det::exp(-dt / ease_s)`; applied to the joints by their shares, parent to child, about the horizontal axis that tilts the top toward the acceleration (`det::sin` and `det::cos`).
7. Docs: module spec Implementation status, Still to do and lib docs; `progress.md`; new outlines ANIM-24, ANIM-25 (P4) and ANIM-26 (P4m).

**Tests.** `tests/fabrik.rs`: `fabrik_reaches_target_within_1mm` (a 5-joint chain), `fabrik_keeps_bone_lengths`, `fabrik_straightens_toward_an_unreachable_target`, `fabrik_pole_picks_the_bend_side`, `fabrik_weight_zero_leaves_the_pose`, `fabrik_refuses_bad_chains`, `fabrik_solve_allocates_nothing` is covered by fixed arrays (no heap in `solve`). `tests/warp.rs`: `warp_lands_on_the_target_at_window_end` (pure: a curved authored path warped to a farther, turned target, within 1 mm and 1 mrad), `warp_outside_the_window_changes_nothing`, `a_montage_warps_onto_a_world_target` (ECS: a root-motion montage on the biped, the test applying each tick's delta to the transform as gameplay does, lands within 1 mm and 1 mrad of a target 0.6 m farther and 30° turned), `warp_is_deterministic_across_worker_counts`. `tests/mount.rs`: `rider_follows_the_seat_socket`, `rider_blends_onto_the_seat`, `rider_leans_into_a_turn` (a mount on a circle: the rider's head moves toward the centre, within the limit), `a_mount_error_keeps_the_rider_and_counts`, `mounts_are_deterministic_across_worker_counts`.

**Settings.** None. The tunings are per component (`max_iters`, `max_scale`, lean gains), as foot IK's are; no world-wide key.

**Done when.** `cargo test -p euc_animation`; `cargo run -p xtask -- check-plan`; `cargo run -p xtask -- ci`.

**Review.** No physics or ECS calls inside a solve; warps and mounts in entity order; new transcendentals go through `euc_math::det`; the gameplay half is filed, not half-built.

**Spec.** [animation.md](../../modules/simulation/animation.md) (Evolution path v1, P4).

**Built (review).** See the module spec's Implementation status ("mounts, warp targets and FABRIK"). All in `euc_animation`: `src/fabrik.rs`, `src/warp.rs`, `src/mount.rs`, the warp in the evaluation job and `anim.mounts` in `src/ecs.rs`, `montage_time` and `warp_root_motion` in `src/instance.rs`; `AnimStats::mount_errors` is new. No new crate, crate edge, setting or dependency; no change outside the animation crate. Tests as listed above, under these names; `fabrik_solve_allocates_nothing` became a property of the code (fixed arrays, no `Vec` in `solve`) rather than a test, and `fabrik_arm_from_the_spine_reaches_and_repeats_bit_for_bit` and `lean_refuses_bad_joints` were added.

Provisional on: nothing outside this WP. The gameplay side is filed as ANIM-24 and ANIM-25 (P4) and the networked side as ANIM-26 (P4m), so no P4 package waits on P4m.

Choices:
- **FABRIK without trigonometry.** Positions by reaching, rotations by `qfrom_to` from each bone's animated direction; only `+ - * /` and `sqrt`, so the solve needs no `det` functions and has the same bits everywhere. A straight chain with a target on its own line cannot fold by reaching, so it is bent by 1% of its length toward the pole (or `axis × X`) first; the pole is applied again after the passes. FABRIK does not implement `IkSolver`: that trait's `IkGoal` names three joints.
- **The warp is a closed loop, not a precomputed curve.** Each tick re-measures from where the capsule actually is, so collision or a blend changing the motion is corrected on later ticks, and the window's last tick lands exactly. Horizontal motion is turned and scaled (the path keeps its shape, which a door approach needs); height and yaw get their difference by time share (a vault's arc keeps its shape whatever the obstacle's height). The stretch limit stops a far target from turning a small shuffle into a leap: beyond it the remainder is spread by time.
- **The warp is an entity component read by `anim.evaluate`**, applied after the graph step in the same job, with the target taken into the model frame on the main thread first; the window is in clip seconds of a named montage, as the montage's sections are. A warp on another montage or outside its window changes nothing bit for bit (tested).
- **The seat places the rider's model frame**, not its entity, so a seat socket with an identity rotation faces the rider's rig the way the mount's rig faces whatever either entity's `ModelFacing`. The blend onto the seat is linear with `nlerp`: arithmetic only.
- **Lean from finite differences of the mount's transform**, kept on the `RiderSeat`, so it needs no velocity from physics or gameplay and works for any mount (a vehicle, a creature, a platform). New transcendentals (`exp`, `sin`, `cos`, `atan2` for the entity yaw) go through `euc_math::det`; the existing tick code's std calls are unchanged (that is MATH-11's deliberate simulation change).

Still open:
- Gameplay: vaults and mantles still follow `LedgePath`; doors have no interaction (ANIM-24). Seating a pawn (capsule out of the scene, `External` movement, input to the mount, dismount space checks) is ANIM-25.
- Replication: `RiderSeat`, `RiderLean` and `MotionWarp` are local and unregistered; predicted pawns (`AnimExternalStep`) are not warped, and a net-bound instance's root delta is quantised before the warp runs (ANIM-26, P4m).
- A warp window that spans a section jump measures the remaining clip motion as if the clip played straight on; the closed loop still lands, but the path bends more on the jump.
- A rider at a reduced LOD rate leans only from the pose `anim.evaluate` leaves on its interpolated ticks; riders are expected at Full (pin them).
- FABRIK has no joint limits (cones, hinges); full-body IK is still P5.
- `anim.mounts` writes the rider's `WorldTransform` only; how a rider's drawn transform interpolates between ticks follows physics' rules for an entity without a body.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-A.md P4. `anim.mounts` is a new system between `anim.evaluate` and `anim.sockets` that writes `TRANSFORM_ACCESS`, as `anim.sockets` does.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-A.md P5. `AnimStats` gained a field (`mount_errors`); nothing outside the crate builds it by literal.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, with #783 retro-reviewed and clear (`reviews/done-sweep/retro-ANIM-09.md`); person checks met (P4, P5); record `reviews/done-sweep/ANIM-09.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### ANIM-10 Motion matching

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | ANIM-06 | review |

**Goal.** Motion matching's core, on the CPU and deterministic. A `MotionDatabase` is built at load
from a skeleton's clips: rows of foot positions and velocities, hip velocity, and the root's past
and future trajectory, normalised per feature group. An exact search, bounded by boxes of 16 and
64 rows, returns the row a brute-force reference returns, bit for bit. A `MotionMatcher` searches
when due, switches only for a 10% gain or when its one-shot clip ends, crossfades, and publishes
root motion. `anim.motion_match` plays matched characters toward a game's `MotionGoal`. It
searches for at most `anim.motion_queries_per_tick` Full-rate characters a tick, and that setting
becomes live. `bench_motion_query` measures the spec's query row on hardware. Ruling:
`reviews/p5/anim10-ruling.md` (R1 to R15).

**Read first.** The ruling. Module spec: What to build 12 and 17; Tick order; "Motion
matching"; the Public API sketch (`MotionDatabase`); Data formats (`.mmatch`, CVars); Performance
budgets (Motion query, Motion queries per tick); Known traps; ANIM-D4; Risks and open questions;
Implementation status (ANIM-11's paragraph for form). Code: `src/clip.rs` (`sample`, `root_delta`,
`root_delta_span`, `strip_root`), `src/pose.rs` (`blend_toward`, `model_transforms`),
`src/skeleton.rs` (`find`, `root_motion_joint`), `src/instance.rs` (how a crossfade fades out of
a frozen pose), `src/lod.rs` (`lod_at`, `AnimLodPin`, `crowd_clip_key`), `src/ecs.rs`
(`AnimationPlugin::install`, `evaluate_system`'s stats, `palette_system`, `placement_of`),
`src/tick_pose.rs` (`record_poses`), `src/settings.rs`, `src/error.rs`, `src/fixture.rs`,
`src/math.rs` (`Fnv`); `tests/lod.rs` (`bench_phase_only`), `tests/crowd.rs` (`SimJobs` runs),
`tests/socket_alloc.rs` (counting allocator); `euc_verify_harness/src/bench.rs`.

**Change.** `euc_animation` only, plus docs:
- `src/motion.rs` (new): the constants, `MotionClipId`, `MotionClip`, `MotionWeights`,
  `MotionDbDesc`, `MotionQuery`, `MatchHit`, `MotionSearchStats`, `MotionDatabase` (features,
  build, normalisation, boxes, `query`, `query_brute`, `hash`) (R3 to R5).
- `src/matcher.rs` (new): `MotionMatchConfig`, `MotionSearchNeed`, `MatchDecision`,
  `MotionMatcher`, `MotionGoal`, `MOTION_MATCH` and the system (R6 to R9).
- `src/ecs.rs`: `AnimationPlugin::install` adds `anim.motion_match`; `palette_system` takes the
  skeleton from a `MotionMatcher` when there is no graph; `AnimStats` gains four counters.
- `src/settings.rs`: `motion_queries_per_tick`. `src/error.rs`: `AnimError::Motion(String)`.
- `src/fixture.rs`: `biped_locomotion`. `src/lib.rs`: modules, exports, the crate doc.
- `Cargo.toml`: `[[test]] name = "motion_alloc"`, `harness = false`.
- Tests: `tests/motion.rs` and `tests/motion_alloc.rs` (new). No existing assertion changes.
- Settings: `anim.motion_queries_per_tick` gets `live: true`.
- Docs as Step 9 lists.

No new crate, crate edge, third-party dependency, golden or baseline. `graph.rs`, `instance.rs`,
`lod.rs`, `crowd.rs`, `net.rs`, `predict.rs`, `tick_pose.rs`, `pose.rs`, `clip.rs` and every
other crate are not changed.

**API.**

```rust
// motion.rs
pub const MOTION_FEATURES: usize = 31;
pub const MOTION_PAST_S: f32 = 0.2;
pub const MOTION_FUTURE_S: [f32; 3] = [0.2, 0.5, 1.0];
pub const MAX_MOTION_ROWS: u32 = 1 << 18;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MotionClipId(pub u16);
#[derive(Clone, Debug)]
pub struct MotionClip { pub clip: Arc<AnimClip>, pub looping: bool }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionWeights { pub foot_position: f32, pub foot_velocity: f32, pub hip_velocity: f32,
    pub past_position: f32, pub past_facing: f32, pub future_position: f32, pub future_facing: f32 }
impl Default for MotionWeights { /* all 1.0 */ }
#[derive(Clone, Debug, PartialEq)]
pub struct MotionDbDesc { pub left_foot: String, pub right_foot: String, pub hips: String,
                          pub sample_hz: f32, pub weights: MotionWeights }
impl MotionDbDesc { pub fn new(left_foot: &str, right_foot: &str, hips: &str) -> Self; } // 30 Hz
/// Raw (unnormalised) features in the character frame, in R3's order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionQuery { pub features: [f32; MOTION_FEATURES] }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MatchHit { pub clip: MotionClipId, pub time_s: f32, pub row: u32, pub cost: f32 }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MotionSearchStats { pub rows: u32, pub small_boxes: u32, pub large_boxes: u32 }
/// Feature database for motion matching. Query is allocation-free.
#[derive(Debug)]
pub struct MotionDatabase { /* skeleton, clips, rows (raw and normalised), candidates, boxes */ }
impl MotionDatabase {
    pub fn build(skeleton: Arc<Skeleton>, clips: &[MotionClip], desc: &MotionDbDesc)
        -> Result<Self, AnimError>;
    pub fn skeleton(&self) -> &Arc<Skeleton>;
    pub fn clips(&self) -> &[MotionClip];
    pub fn find_clip(&self, name: &str) -> Option<MotionClipId>;
    pub fn rows(&self) -> u32;
    pub fn candidates(&self) -> u32;
    pub fn is_candidate(&self, row: u32) -> bool;
    /// The row nearest `time_s` in `clip` (wrapped if looping, clamped if not).
    pub fn row_at(&self, clip: MotionClipId, time_s: f32) -> Option<u32>;
    pub fn row_clip_time(&self, row: u32) -> Option<(MotionClipId, f32)>;
    pub fn features(&self, row: u32) -> Option<[f32; MOTION_FEATURES]>;   // raw
    pub fn cost(&self, query: &MotionQuery, row: u32) -> f32;
    pub fn query(&self, query: &MotionQuery) -> Option<MatchHit>;
    pub fn query_with_stats(&self, query: &MotionQuery, stats: &mut MotionSearchStats)
        -> Option<MatchHit>;
    /// The CPU reference: every candidate in row order.
    pub fn query_brute(&self, query: &MotionQuery) -> Option<MatchHit>;
    pub fn hash(&self) -> u64;
    pub fn resident_bytes(&self) -> u64;
}

// matcher.rs
pub const MOTION_MATCH: &str = "anim.motion_match";
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionMatchConfig { pub search_interval_s: f32, pub min_gain: f32,
    pub end_margin_s: f32, pub same_clip_window_s: f32, pub blend_s: f32 }  // 0.1, 0.10, 0.2, 0.2, 0.2
impl Default for MotionMatchConfig { /* as above */ }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionSearchNeed { No, Due, Forced }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MatchDecision { NoCandidate, Keep { current_cost: f32 },
                         Switch { to: MatchHit, gain: f32, forced: bool } }
/// The desired future trajectory, model frame, at `MOTION_FUTURE_S` (Component).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionGoal { pub positions: [[f32; 2]; 3], pub facings: [[f32; 2]; 3] }
impl MotionGoal {
    pub fn new(positions: [[f32; 2]; 3], facings: [[f32; 2]; 3]) -> Self;
    pub fn steady(velocity: [f32; 2], turn_rate: f32) -> Self;
}
/// One matched character (Component).
#[derive(Clone, Debug)]
pub struct MotionMatcher { /* database, config, clip, time, since search, fade, scratch poses */ }
impl MotionMatcher {
    pub fn new(database: Arc<MotionDatabase>, config: MotionMatchConfig, clip: MotionClipId,
               time_s: f32) -> Result<Self, AnimError>;
    pub fn database(&self) -> &Arc<MotionDatabase>;
    pub fn config(&self) -> &MotionMatchConfig;
    pub fn current(&self) -> (MotionClipId, f32);
    /// Incoming weight of a crossfade; 1 when none is running.
    pub fn fade_weight(&self) -> f32;
    pub fn need(&self) -> MotionSearchNeed;
    pub fn query_for(&self, goal: &MotionGoal) -> MotionQuery;
    pub fn decide(&self, query: &MotionQuery, hit: Option<MatchHit>) -> MatchDecision;
    pub fn search(&mut self, goal: &MotionGoal) -> MatchDecision;
    pub fn advance(&mut self, dt: f32, root_motion: bool, out: &mut Pose)
        -> Result<RootMotionDelta, AnimError>;
}

// ecs.rs, new AnimStats fields
pub motion_matched: u32,           // matched characters played this tick
pub motion_queries: u32,           // full searches this tick (≤ anim.motion_queries_per_tick)
pub motion_switches: u32,          // searches that switched clip or time
pub motion_queries_deferred: u32,  // due but over the cap; they wait

// settings.rs, new AnimConfig field
pub motion_queries_per_tick: u32,  // anim.motion_queries_per_tick, 8, clamped 0..=8

// error.rs
AnimError::Motion(String)

// fixture.rs
/// A biped locomotion clip keyed at 30 Hz: the legs as `biped_cycle`; the root's speed goes
/// linearly from `speed_start` to `speed_end` (m/s) while it turns `turn` radians about +Y,
/// starting along +Z; position integrated at the key times.
pub fn biped_locomotion(name: &str, duration: f32, swing: f32, speed_start: f32,
                        speed_end: f32, turn: f32) -> AnimationIr;
```

If a name or signature must differ to fit the code (a derive, a `Component` impl, a borrow),
change the spelling, not the meaning, and say so in the PR.

**Steps.**
1. **`biped_locomotion`** and the features (R3) for one row. Then
   `features_follow_the_definition` passes before anything else.
2. **The database** (R4): rows, candidates, normalisation, refusals, `hash`.
3. **The search** (R5): `query_brute` first, then the boxes and `query`. Then
   `the_bounded_search_equals_brute_force` and `the_bounded_search_prunes`.
4. **The matcher** (R6, R7): need, `query_for`, `decide`, `search`, `advance` with crossfades,
   frozen poses and root motion.
5. **`MotionGoal`** (R8).
6. **The system** (R9): install, the cap and its order, LOD gating, the graph refusal, the
   stats, the palette fallback.
7. **The setting** (R10): `AnimConfig`, `SETTING_KEYS`, `apply_from`, `live: true`.
8. **The bench** (R11). **Checks**: every command under Done when.
9. **Docs** (R13):
   - Module spec:
     - a new Implementation status paragraph, "Built, in review (motion matching core,
       ANIM-10)", saying what was built in the terms above, with the measured pruning fraction.
       It records the differences from the spec: no foot-contact flags, one past point, built
       at load with no `.mmatch` yet, crossfades rather than inertialisation, no graph node,
       and matched characters not networked.
     - "Still to do": "Motion matching" becomes "Motion matching in graphs (ANIM-29),
       inertialised transitions (ANIM-28), the `.mmatch` cook (ANIM-30), networked matching
       (ANIM-31), its debug view and tool (ANIM-32), goals from gameplay movement (ANIM-33)",
       plus the R2 items not filed.
     - "Motion matching" (How it works): one paragraph with the feature list (R3) and the
       search's exactness (R5).

     Not "Risks and open questions", Design decisions, the budget table or the Definition of
     done boxes.
   - Build spec:
     - this WP's Status and its `Built` paragraph;
     - "Where the code stands": a motion-matching sentence; "Missing" without "motion
       matching" but naming ANIM-28 to ANIM-33; "Settings: 13 keys, 10 live";
     - ANIM-14's Depends on gains ANIM-30;
     - ANIM-28 to ANIM-33 appended after ANIM-27.
   - `progress.md`, `docs/what-to-use.md`, as the ruling's list says.

**Tests.** Generated neutral data only: the fixture biped, `biped_locomotion` clips with names
`walk`, `run`, `turn_l`, `turn_r`, `idle`, `start` and `stop`, and seeded sets for the bench. No
name or content from any game. "The small set" is:
- `walk` (1.4 m/s, looping, 1 s);
- `run` (3.5 m/s, looping, 0.7 s);
- `turn_l` and `turn_r` (1.4 m/s turning +π/2 and −π/2 over 1 s, looping);
- `idle` (speed 0, swing 0, looping, 2 s);
- `start` (0 to 1.4 m/s, one-shot, 1.5 s) and `stop` (1.4 to 0 m/s, one-shot, 1.5 s);

all with the foot joints `foot_l` and `foot_r` and hips `pelvis`, at 30 Hz. The matcher tests
build it with `tuned()` weights (foot and hip velocity 0.5, future positions 3, future facings 2,
others 1); the 2-minute set and the bench keep the default weights
(`reviews/p5/anim10-crossfade-weights-ruling.md`, Q2).

`tests/motion.rs`:
- `features_follow_the_definition`:
  - on `walk` with swing 0, every row has: future positions (0, 0.2v), (0, 0.5v) and (0, v);
    facings (0, 1); past position (0, −0.2v); hip velocity (0, 0, v); each within 1e-3;
  - on `turn_l`, the future facings are at angles `ω × 0.2`, `ω × 0.5` and `ω × 1.0` within
    1e-3 rad;
  - on `idle`, foot velocities are zero within 1e-4;
  - a planted foot of `walk` with swing reads a speed under 0.1 × v on its planted rows.
- `one_shot_ends_are_not_candidates`: `start` rows before 0.2 s and after `duration − 1.0` are
  not candidates; every `walk` row is; `query_brute` never returns a non-candidate over 200
  seeded queries.
- `builds_are_bit_identical`: two builds give the same `hash` and the same raw and normalised
  row bits. A changed clip order or weight changes the hash.
- `bad_databases_are_refused`, one case each:
  - no clips;
  - a clip on `biped_with_arms`;
  - an unknown joint;
  - `sample_hz` 9 and 121;
  - a NaN and a negative weight;
  - rows past `MAX_MOTION_ROWS` (37 clips of 60 s at 120 Hz, refused before sampling);
  - one-shots too short for any candidate.

  None panics.
- `the_bounded_search_equals_brute_force`: 500 seeded queries on the small set and 500 on a
  2-minute seeded set (rows plus seeded noise, and random goals, including far outside the
  data): `query` and `query_brute` give the same row and the same cost bits every time.
- `the_bounded_search_prunes` (R11): the 2-minute set; the mean fraction of candidates fully
  costed, asserted at 1.3 × measured; printed.
- `no_switch_for_gains_under_ten_percent` (the outline's gate):
  - with `decide` on a playing `walk` and a query whose current cost is `c`, hits of cost
    `0.92c` and `0.905c` keep, and `0.895c` and `0.5c` switch with the gain reported;
  - a hit in `walk` within 0.2 s of the playing time keeps, at any cost;
  - a forced need switches at a gain of 1%;
  - over a 600-tick run following goals that change every 90 ticks, every `Switch` has a gain
    of at least 0.10 or is forced.
- `the_matcher_follows_its_goal`: from `idle`, `steady([0, 1.4], 0)` plays `walk` within 60
  ticks and keeps it for the next 120; `steady([0, 1.4], π/2)` plays `turn_l` within 15 ticks;
  `steady([0, 0], 0)` ends in `idle` within 90 ticks. If a window fails on the data rather than
  the code, it may grow up to 2×, and the PR says so.
- `crossfades_do_not_pop_and_end_on_the_clip`:
  - on each switch tick and each tick of the fade, no joint turns more in a tick than 1.25 × the
    larger of the two clips' own largest per-tick turn, plus Δw × that joint's angle between the
    outgoing and incoming poses at that tick, plus 1e-4 rad. Δw is the tick's change in fade
    weight (`dt / blend_s`, 1/12 here, less on the tick the fade ends). The outgoing pose is the
    outgoing clip's sample, or the frozen pose for a fade out of one (whose own turn is 0). Both
    poses are as the matcher samples them (`strip_root`ed when root motion is on). (Amended by
    `reviews/p5/anim10-crossfade-weights-ruling.md`: the blend term is what a linear crossfade
    adds by construction.)
  - `blend_s` after a switch, the pose equals the incoming clip's `strip_root`ed sample bit for
    bit;
  - a switch during a fade fades out of the frozen pose, under the same bound.
- `root_motion_follows_the_clips`:
  - on `walk`, 60 ticks of `RootMotionDelta` sum to the clip's `root_delta_span` over 1 s within
    1e-4 m;
  - during a fade, each tick's delta is the weight blend of the two clips' deltas;
  - with `root_motion` off, the deltas are zero and the root joint moves in the pose.
- `queries_are_capped_and_nobody_starves`: 20 matched characters with goals and no viewer:
  - `motion_queries` is at most 8 every tick, and `motion_queries_deferred` counts the rest;
  - every character searches within 3 ticks of becoming due;
  - with `anim.motion_queries_per_tick` 3 (through `AnimConfig::apply_from`), 3 a tick;
  - with 0, none, and every character still plays.
- `only_full_rate_characters_search`: with a viewer, one character at 30 m plays and never
  searches; one at 30 m pinned `AnimLodPin(Full)` searches; one at 2 m searches.
- `a_matcher_beside_a_graph_is_refused`: an entity with the walker graph and a `MotionMatcher`
  evaluates its graph as before, and `errors` counts it with a `last_error` naming the matcher.
- `matched_characters_are_drawn`: with `PaletteCamera` and an extract run, a matched character
  gets a `SkinningPalette` equal to `write_palette` of its pose. After two ticks it has a
  `PreviousPose`.
- `matched_characters_are_deterministic`: 16 matched characters following seeded goals for
  1,200 ticks, with `SimJobs` of 0 and 4 workers and `anim.deterministic` on: per-tick hashes of
  (entity bits, clip, time bits, pose hash, root delta bits) are identical, with at least 40
  switches in each run.
- `the_motion_setting_is_read`: default 8; `apply_from` sets it; 9 and −1 clamp to 8 and 0.
- `bench_motion_query` (ignored, R11).

`tests/motion_alloc.rs` `motion_queries_allocate_nothing` (`harness = false`, the
`socket_alloc.rs` counting allocator): after the build and a warm-up, 1,000 `query` calls, 1,000
`search` calls and 600 `advance` calls, with fades, allocate nothing. 600 ticks of the system
with 16 matched characters allocate what they do with 1.

**Settings.** `anim.motion_queries_per_tick` gets `live: true`. No key is added. The
`motion_features` choice of `anim.debug_view` stays without an implementation (ANIM-32).
`cargo run -p xtask -- check-settings` passes.

**Done when.**
- `cargo test -p euc_animation` (every test, including `motion` and `motion_alloc`)
- `cargo test -p euc_animation --test motion -- --ignored bench_motion_query` (debug, without
  `EUC_VERIFY_BENCH_LOG`; prints only)
- `cargo test -p euc_animation --features tools`
- `cargo test -p euc_gameplay --test animation` (unchanged; root motion still applies)
- `cargo run -p xtask -- check-settings`, `check-plan`, `check-server`, `budgets-sync --check`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - every existing `euc_animation` test passes with no expectation changed;
  - the files of R12 are the only code changed;
  - no `Cargo.toml` `[dependencies]` changed;
  - no golden, baseline or budget changed.

**Review.**
- `query` equals `query_brute` by construction (R5): the bound uses the cost's dimension order,
  and ties go to the lower row.
- No `HashMap`, `Instant` or unseeded randomness. Every order is the row or entity order.
- The current-state half of a query comes from the playing row, and the gate's 10% rule is
  `decide`'s only switch path besides forced.
- At most `anim.motion_queries_per_tick` searches a tick, Full-rate only, forced first then
  longest waiting. A character with a graph is refused, not matched.
- `anim.evaluate`, graphs, crowds, net and prediction are untouched. `anim.palette` changed
  only in where it finds the skeleton.
- Person check: `bench_motion_query` on the reference machine (R11).

**Spec.** [animation.md](../../modules/simulation/animation.md) (What to build 12; Motion matching;
Performance budgets; Task slicing step 9).

**Built (review).** See the module spec's Implementation status ("motion matching core"). All in
`euc_animation`: `src/motion.rs`, `src/matcher.rs`, the install, the palette's skeleton fallback
and four `AnimStats` counters in `src/ecs.rs`, `motion_queries_per_tick` in `src/settings.rs`,
`AnimError::Motion`, `fixture::biped_locomotion`. Measured: the bounded search fully costs a mean
2.49% of the candidates on the 2-minute set (2,550 candidates; `the_bounded_search_prunes` asserts
1.3 × that); the 10-minute bench set has 18,150 rows and 12,750 candidates in 6.1 MiB, and a debug
build answers a query in about 300 µs (a smoke only; the release figure is the person check). A
crossfade's worst tick is 0.82 of the amended bound, whose largest Δw term is 0.023 rad. Against
the WP:
- The small set is weighted (`tuned()`, ruled): with every weight 1 an idle character never
  starts walking, because the query's current-state half is the playing row's own. With the
  weights, every goal-following window passes at its written size (walk, `turn_l` and idle are
  reached on the first tick).
- The crossfade bound gains the Δw term (ruled). Under the bound as first written the worst tick
  was 1.069 × it (7 of 1,200 ticks).
- `walk` and the other moving clips swing their legs at the stride that matches their speed
  (`swing = v × duration / (0.8 × 2π)`), so the fixture's feet plant. A planted foot is read as
  "at least two rows of each foot under 0.1 × v, and at least two over v".
- The refusal of 37 one-minute clips is checked by the error, not by timing it (clippy refuses
  `Instant` in the crate's tests outside benches).
- `anim.motion_match` sits between `anim.evaluate` and `anim.mounts`, so a system that a game
  chains between those two must also order itself after `MOTION_MATCH` in a deterministic
  world. `tests/ecs.rs`'s `test.after_evaluate` chain gains `MOTION_MATCH`; no assertion
  changes.
- Added beyond the API: `MotionDatabase::{clip, sample_hz, weights, normalised, normalise}` and
  `MotionMatcher::since_search_s`, for the tests and ANIM-32.

### ANIM-11 Crowd PhaseOnly LOD

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ANIM-07 | review |

**Goal.** A thousand crowd pedestrians cost a phase each: a crowd character advances one clip's
phase with no graph, gets a graph from its archetype when it comes within the quarter-rate
distance (or is pinned), seeked to its phase so its pose does not pop, and goes back to a phase
past a hysteresis band once its graph is settled. The crowd tick for 1,000 pedestrians is gated at
0.06 ms by `bench_phase_only`, and a crowd renderer can read each pedestrian's clip key and drawn
phase without a crate edge. Ruling: `reviews/p5/anim11-ruling.md` (R1 to R10).

**Read first.** `reviews/p5/anim11-ruling.md`. Module spec: LOD policy (item 17), "Crowds",
"Performance budgets" (the two PhaseOnly rows), Invariant 7, ANIM-D5, the Open question on who
chooses clips (stays open), Implementation status (ANIM-07, ANIM-16, ANIM-18, ANIM-22). Character
rendering spec: "Crowds", `CrowdInstance`, the animation interface request; CHAR-07 (outline).
Code: `euc_animation/src/lod.rs`, `src/ecs.rs` (`evaluate_system`, `AnimStats`, the mounts
system's closure-with-state pattern), `src/instance.rs` (`new`, `NodeRt`, `advance`, `node_phase`,
`follow`'s direct writes of eased values), `src/graph.rs` (`BoundGraph`, a machine's default state
and its states' `subtree`), `src/tick_pose.rs`, `src/settings.rs`, `src/fixture.rs` (`walker`,
`WALKER_GRAPH`), `src/math.rs` (`Fnv`); `tests/lod.rs`, `tests/socket_alloc.rs` (the counting
allocator model); `euc_verify/src/budgets.rs` (bench names in "How measured").

**Change.** `euc_animation` only, plus docs and the baseline file:
- `src/crowd.rs` (new): `CrowdAnim` and the crowd step's state (cached query, scratch lists).
- `src/lod.rs`: `PhaseOnly` (private `clip`, cached key, last step), `crowd_clip_key`.
- `src/instance.rs`: `seek_node`; crate-private helpers to set a parameter with its eased value
  and to tell whether the instance is settled (R5).
- `src/ecs.rs`: `anim.evaluate` becomes a closure owning the crowd step's state (the system name
  and anchors do not change); the crowd step replaces the `entities_with::<PhaseOnly>()` loop;
  `AnimStats` gains four counters.
- `src/settings.rs`: two keys. `src/lib.rs`: exports and crate docs.
- `tests/crowd.rs` (new), `tests/crowd_alloc.rs` (new, `harness = false` in `Cargo.toml`),
  `tests/lod.rs` (`bench_phase_only` rewritten).
- Docs as listed in Steps 8. `verify/baselines/reference/euc_animation.json` through
  `budgets-sync --write` only.
No new crate, crate edge or dependency; no change to rendering, population, gameplay or ECS crates.

**API.**

```rust
// lod.rs
pub struct PhaseOnly { pub phase: f32, pub rate: f32, /* clip, key, last step: private */ }
impl PhaseOnly {
    pub fn new(clip: Arc<AnimClip>, phase: f32, rate: f32) -> Self;      // unchanged
    pub fn clip(&self) -> &Arc<AnimClip>;
    pub fn set_clip(&mut self, clip: Arc<AnimClip>, phase: f32);        // cuts; drawn step 0
    pub fn advance(&mut self, dt: f32);                                 // unchanged
    pub fn clip_key(&self) -> u64;                                      // crowd_clip_key of the clip
    pub fn drawn_phase(&self, alpha: f32) -> f32;                       // between ticks, wrapped
    pub fn sample_pose(&self, skeleton: &Skeleton, out: &mut Pose) -> Result<(), AnimError>;
}
/// FNV-1a 64 over `name` (UTF-8), one 0x00 byte, then `skeleton_hash` little-endian.
pub fn crowd_clip_key(name: &str, skeleton_hash: u64) -> u64;
pub fn advance_phase_only(crowd: &mut [PhaseOnly], dt: f32);            // unchanged

// crowd.rs
#[derive(Clone, Debug)]
pub struct CrowdAnim { /* graph, node index, clip, rate, params: private */ }   // Component
impl CrowdAnim {
    /// `node` is a clip or blend-space node the graph evaluates in its default states; the clip
    /// is on the graph's skeleton.
    pub fn new(graph: Arc<BoundGraph>, node: &str, clip: Arc<AnimClip>, rate: f32)
        -> Result<Self, AnimError>;
    /// A parameter value the graph starts with on promotion (an eased float starts eased to it).
    pub fn with_param(self, name: &str, value: ParamValue) -> Result<Self, AnimError>;
    pub fn graph(&self) -> &Arc<BoundGraph>;
    pub fn node(&self) -> &str;
    pub fn clip(&self) -> &Arc<AnimClip>;
    pub fn rate(&self) -> f32;
    pub fn phase_only(&self, phase: f32) -> PhaseOnly;
    /// The instance a promotion builds: parameters set, `node` seeked to `phase`.
    pub fn instance_at(&self, phase: f32) -> AnimGraphInstance;
}

// instance.rs
impl AnimGraphInstance {
    /// Sets a clip or blend-space node's phase (looping: wrapped; else clamped) and marks it
    /// started, so the next advance continues from it.
    pub fn seek_node(&mut self, node: &str, phase: f32) -> Result<(), AnimError>;
}

// ecs.rs, new AnimStats fields
pub crowd_promoted: u32,             // crowd characters given a graph this tick
pub crowd_demoted: u32,              // returned to PhaseOnly this tick
pub crowd_promotions_deferred: u32,  // due but over anim.crowd_promotions_per_tick
pub crowd_demotions_waiting: u32,    // due but their graph is not settled

// settings.rs, new AnimConfig fields
pub crowd_demote_margin_m: f32,      // anim.crowd_demote_margin_m, 16
pub crowd_promotions_per_tick: u32,  // anim.crowd_promotions_per_tick, 8
```

**Steps.**
1. `PhaseOnly`: make `clip` private, cache `clip_key`, keep the signed step of the last
   `advance` for `drawn_phase` (`(phase - step × (1 − alpha)).rem_euclid(1.0)`); `set_clip` resets
   the step. `sample_pose` samples at `phase × duration` and holds the root as the graph does for an
   in-place clip (`strip_root` when the skeleton has a root-motion joint).
2. `seek_node` (R4). Crate-private: set a parameter and its eased value together; `is_settled`
   (every machine in its default state with no crossfade, no montage on any slot, not driven, not
   predicted).
3. `CrowdAnim::new` refuses: an unknown node; a node that is not a clip or blend space; a node not
   in the subtree of the root's default states (followed through lerps, additive, layered and slot
   inputs and nested machines' default states); a clip whose skeleton hash differs from the graph's
   (`SkeletonMismatch`); a non-finite rate. `with_param` refuses an unknown name (`UnknownParam`)
   or the wrong kind (`ParamKind`). `instance_at` builds `AnimGraphInstance::new`, applies the
   parameters with their eased values and seeks the node.
4. The crowd step (R5), first in `anim.evaluate` after `record_poses` and the clock: a cached
   `QueryState` over the crowd, scratch lists kept in the system's state; decide each character
   (pin, viewer, distance with the margin); promote up to the cap, nearest first, from the
   pre-advance phase; demote settled characters past the margin (phase plus owed time; remove the
   listed components); advance every PhaseOnly that stays; count `lods[3]` and the four new
   counters. A steady tick allocates nothing per character.
5. Settings: the two keys in `animation.settings.ron` (`live: true`), `SETTING_KEYS`,
   `AnimConfig::apply_from` (margin clamped 0..=200, cap 1..=256).
6. Budget table (R7): the two "How measured" cells; `cargo run -p xtask -- budgets-sync --write`;
   rewrite `bench_phase_only` (R7's world, 1,000 characters, one `run_schedule` a sample; print the
   empty-world run beside it).
7. Tests below.
8. Docs: module spec Implementation status (a "Built (crowd PhaseOnly at scale, ANIM-11)"
   paragraph), Still to do (drop "Crowd PhaseOnly at scale ..."), the Crowds section (promotion
   gives a graph at the rate the LOD policy gives, R3; the band, the cap, the settled rule, the
   accessors), Data formats (the two cvars and the `clip_key` formula), the Integration row for
   character rendering (`PhaseOnly::clip_key` and `drawn_phase`, read in extract by the client's
   glue, no crate edge), the two budget rows; this build spec's "Where the code stands" and its
   settings count (12 keys, 9 live); ANIM-14's Scope names `bench_phase_only_2k`; the new outline
   ANIM-27; one sentence in CHAR-07's Scope (character-rendering build spec): "Reads each crowd
   entity's `PhaseOnly::clip_key` (mapped to its atlas row at cook) and `PhaseOnly::drawn_phase`
   through the client's extract glue; no edge to `euc_animation` (ANIM-11)."; `progress.md` row 27
   (Animation): "crowd PhaseOnly promotion to a seeked graph and back, with a 1,000-pedestrian
   bench (ANIM-11, review)". Do not edit the Open question, its lean or ANIM-D5.

**Tests.** `tests/crowd.rs` uses the fixture walker as the archetype: `CrowdAnim::new(walker
graph, "moves", walk clip, 1.0).with_param("speed", Float(1.4))`, with the walk clip built as
`tests/lod.rs`'s `walk_clip()` (same biped, same skeleton hash), a viewer at the origin, default
settings (promote at ≤ 80 m, demote past 96 m, cap 8), 60 Hz. "Twin" is a `PhaseOnly` without
`CrowdAnim` at 1,000 m with the same clip, phase and rate. Pose comparison is `tests/lod.rs`'s
`close` (translation and `|dot| − 1` each under the tolerance).
- `a_crowd_character_gets_a_graph_inside_the_quarter_distance`: at 120 m, 30 ticks with no
  instance and `lods[3] == 1`; moved to 79 m, the next tick it has an `AnimGraphInstance` and an
  `AnimLodState` at Quarter, no `PhaseOnly`, and `crowd_promoted == 1`; one at 5 m is promoted at
  Full (no `AnimLodState`).
- `promotion_seeks_the_phase_without_a_pop`: start phases 0.0, 0.37 and 0.99 (the wrap). Full
  case (5 m): on the promotion tick and each of the 60 after, the pose is `close` to the twin's
  `sample_pose` within 1e-4, and `node_phase("moves")` equals the twin's phase within 1e-5. Quarter
  case (60 m): on the promotion tick the pose is `close` to the twin's within 1e-4; over the 16
  ticks after, no joint turns more in one tick than 1.25 × the twin's largest per-tick joint turn
  over the same ticks, plus 1e-4 rad.
- `demotion_waits_past_the_margin_and_keeps_the_phase`: promoted at 60 m; at 90 m, 120 ticks with
  no demotion; at 97 m, the next tick it has a `PhaseOnly` whose phase is the twin's within 1e-4
  (wrap-aware), and no `AnimGraphInstance`, `Pose`, `AnimLodState`, `PreviousPose`,
  `SkinningPalette`, `AnimNotifies` or `RootMotionDelta`; `CrowdAnim` stays.
- `no_flips_inside_the_band`: its distance swings between 70 and 95 m (period 2 s) for 600 ticks:
  1 promotion and 0 demotions in total.
- `demotion_waits_for_the_default_state`: promoted, then `still` set true for 30 ticks, then moved
  to 200 m: still a graph for 60 ticks with `crowd_demotions_waiting == 1` each tick; `still` set
  false: demoted no sooner than 12 ticks (the 0.2 s crossfade) and within 24.
- `promotions_are_capped_and_nearest_first`: 40 characters at 41 to 80 m, 1 m apart, on spread
  directions, the viewer inserted on tick 1: ticks 1 to 5 promote exactly the 8 nearest left each
  tick (41 to 48 m first), `crowd_promotions_deferred` 32, 24, 16, 8, 0; with
  `anim.crowd_promotions_per_tick` = 3 through `AnimConfig::apply_from`, 3 a tick.
- `pins_and_the_missing_viewer_decide_for_crowds`: no viewer: a crowd character at 2 m stays
  PhaseOnly for 60 ticks; one pinned `Full` at 300 m is promoted and evaluates at Full. With a
  viewer: pinned `PhaseOnly` at 2 m stays PhaseOnly; a promoted one given `AnimLodPin(PhaseOnly)`
  is demoted on its next tick.
- `phase_only_crowds_never_build_a_graph` (Invariant 7): 1,000 characters at 100 to 299 m for 600
  ticks: no entity has an `AnimGraphInstance`, `evaluated == 0`, `crowd_promoted == 0` and
  `lods[3] == 1000` on every tick.
- `crowds_are_deterministic_across_worker_counts`: 256 characters on a 16 × 16 grid 8 m apart, the
  viewer crossing it at 6 m/s for 1,200 ticks; `SimJobs` of 0, 1, 2 and 4 workers with
  `anim.deterministic` off, and once on: per tick, a hash over every crowd entity in entity order
  of (entity bits, promoted or not, phase bits or pose bits) is identical in all five runs, and
  each run has at least 50 promotions and 50 demotions.
- `crowd_anim_checks_what_it_names`: unknown node; a `Machine` node; a node only in a non-default
  state (a two-state graph written in the test); a clip of another skeleton (`SkeletonMismatch`);
  an unknown parameter (`UnknownParam`); a bool given to a float (`ParamKind`). Each refused.
- `seek_node_sets_a_phase_and_refuses_other_nodes`: on a walker instance, `seek_node("moves",
  1.3)` gives `node_phase` 0.3, and one evaluation of `dt` later 0.3 + `dt` / the space's length
  within 1e-6; `seek_node("main", 0.5)` is refused and changes nothing.
- `drawn_phase_runs_between_ticks_and_wraps`: phase 0.95, a step of 0.1: after `advance`,
  `drawn_phase(0.0) == 0.95`, `drawn_phase(0.5) == 0.0` and `drawn_phase(1.0) == 0.05`, each within
  1e-6; a negative rate wraps the other way; after `set_clip`, `drawn_phase(a) == phase` for any
  `a`.
- `clip_key_is_the_documented_hash`: `clip_key()` equals an FNV-1a 64 computed in the test over
  the name, a 0x00 byte and the skeleton hash's little-endian bytes, and `crowd_clip_key` of the
  same.
- `crowd_settings_are_read`: defaults 16 m and 8; `apply_from` with both keys sets them, and
  out-of-range values clamp.
- `tests/crowd_alloc.rs` `crowd_ticks_allocate_nothing_per_character` (`harness = false`, the
  `socket_alloc.rs` counting allocator): after 60 warm-up ticks, the allocations of each of 600
  steady `run_schedule` ticks with 1,000 PhaseOnly crowd characters (no promotion or demotion)
  equal those with 1.
- `tests/lod.rs`: the existing four tests pass unchanged; `bench_phase_only` rewritten as R7.

**Settings.** Add to `animation.settings.ron`, both `live: true`:
`anim.crowd_demote_margin_m` (name "Crowd demotion margin", help "A crowd character with a graph
goes back to a clip phase only this far past the quarter-rate distance, so it does not switch back
and forth at the edge.", section "LOD", `Int(min: 0, max: 200)`, default 16, unit "m", scope Game,
cost [Cpu], phase 5, spec "Crowds") and `anim.crowd_promotions_per_tick` (name "Crowd promotions
per tick", help "Most crowd characters given a graph in one tick, nearest first. The rest wait for
a later tick.", section "Budgets", `Int(min: 1, max: 256)`, default 8, unit "characters", scope
Game, cost [Cpu], phase 5, spec "Crowds").

**Done when.**
- `cargo test -p euc_animation`
- `cargo test --release -p euc_animation --test lod -- --ignored --test-threads=1 bench_phase_only`
  with `EUC_VERIFY_BENCH_LOG` set, its median under 0.06 ms; then the perf gate's judgement for
  this crate (`cargo run -p euc_verify --bin euc-verify -- run --trigger nightly --only gate.perf
  --changed-file engine/crates/simulation/euc_animation/src/crowd.rs`), both logged in the PR.
- `cargo run -p xtask -- budgets-sync --check`, `cargo run -p xtask -- check-settings`,
  `cargo run -p xtask -- check-plan`, `cargo run -p xtask -- check-server`
- `cargo run -p xtask -- ci`
- A reviewer can check: no `AnimGraphInstance` is built for a character that is not promoted
  (`CrowdAnim` holds an `Arc<BoundGraph>` only); the crowd step runs in entity order with sorted
  promotion candidates; the only baseline change is R7's two rows.

**Review.**
- The crowd step allocates nothing per character in a steady tick, and the alloc test compares
  1,000 against 1, not against zero.
- Promotion goes through the ordinary graph path on its tick (no `dt = 0` special case); the seek
  is from the pre-advance phase.
- Demotion is refused while the graph is not settled, and the components R5 lists are removed.
- No viewer: nothing promoted or demoted by distance; pins still work.
- The budget rows, the baseline file and the bench agree: `bench_phase_only` is the P5 row at
  1,000 characters through the system; `bench_phase_only_2k` is the P7 row and has no bench yet.
- `clip_key`'s formula is documented in the module spec and matches the test's hand computation.
- No clip-choosing logic, no edit to the Open question, its lean or ANIM-D5; nothing in
  `euc_char_render`, `euc_population` or `euc_client`.

**Built.** As above, by the ruling. Results: `tests/crowd.rs` (14 tests) and
`tests/crowd_alloc.rs` pass; the whole crate's tests pass; clippy is clean. `bench_phase_only`
in release in the build container: median 0.011 ms for a tick of 1,000 crowd characters through
the system (target 0.03 ms, limit 0.06 ms); the same tick with no crowd, 0.0007 ms, so the row
measures the crowd, not the scheduler. `budgets-sync --write` changed exactly the two rows of R7
(`bench_phase_only` now the P5 row, `bench_phase_only_2k` added for P7, no samples). Choices
inside the ruling:
- The crowd step reads and advances phases in one query pass (`PhaseOnly`, transform and pin
  together) instead of one entity lookup per component, which took the first version's 0.052 ms
  to 0.011 ms. Phases advance in query order (each is independent); promotions and demotions
  still run in sorted order (demotions by entity, promotions nearest first).
- A demoted character's phase is advanced on its demotion tick too (it takes the node's phase
  plus the time owed, then this tick's advance), so it matches a full-rate twin on that tick, as
  the demotion test requires.
- `demotion_waits_for_the_default_state`'s lower bound is 9 ticks, not 12: at 200 m the graph runs
  at Quarter, and its first turn after `still` clears carries up to 3 ticks of time from before.

Still open:
- `gate.perf` was not judged by `euc-verify run --trigger nightly --only gate.perf`: that runs
  every ignored bench in the workspace, which did not fit beside the stream's CI run; the bench's
  own median (0.011 ms against the 0.06 ms hard limit) is logged above.
- Person check (delegated, Decision Maker, at review): the `verify/baselines/reference/euc_animation.json`
  diff (R7).
- The eucalyptus MCP server did not connect, so the task board was not updated.

**Spec.** [animation.md](../../modules/simulation/animation.md) (Crowds, LOD policy, Performance
budgets; Task slicing step 8).

### ANIM-12 Physical blend and facial weights

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | PHYS-12b, CHAR-04 | todo |

**Scope.** Blending between animated and ragdoll poses; facial weights and a viseme map for lipsync.
PHYS-12b's drives hold a ragdoll's pose and nothing drives its root: balance and moving about are this
package's or the game's.

**Spec.** Task slicing steps 10 and 11.

### ANIM-13 150-player server graphs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | ANIM-08 | todo |

**Scope.** Server graphs for 150 players at 60 Hz within budget.

**Spec.** Evolution path v2.

### ANIM-14 v3: learned projection and 2,000 pedestrians

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | ANIM-10, ANIM-11, ANIM-30 | todo |

**Scope.** Learned motion-matching projection, 2,000 PhaseOnly pedestrians
(`bench_phase_only_2k`, the P7 budget row), a 128 Hz server row.

**Spec.** Evolution path v3.

### ANIM-15 Move the `anim_*` agent surface into `euc_animation`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | MCP-15 | done |

**Scope.** The `anim_*` tools live in `euc_engine_mcp/src/anim.rs` today. Move them into `euc_animation`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_engine_mcp --test anim`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-b.md` B5, with the Done when line added; record `reviews/done-sweep/ANIM-15.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### ANIM-16 Pose rows between ticks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-17, REND-28 | done |

**Goal.** A skinned character's pose is drawn between its last two tick poses at the frame's
`TickAlpha`, so its limbs move at the frame rate as its root already does (REND-17). The
previous tick's local pose is kept only for characters that are drawn, and the blend happens in
extraction (`anim.palette`), never in the simulation. A snap of the root (REND-28's count)
snaps the pose too. At alpha 1, and in every world that does not draw, nothing changes.

**Read first.** Module spec: "Tick order" (the `Extract` lines), `SkinningPalette` and
Implementation status (ANIM-07's LOD blend). Renderer build spec REND-17 (`Built`), REND-28
(the snap count) and REND-29 (the same rules for 2D). Physics spec, "Done (tick interpolation
of the drawn pose, REND-17)". `euc_physics/src/tick_interp.rs` (`PreviousTransform`,
`TickAlpha`, `NoTickInterpolation`, `drawn_snaps`, the record order) and `src/ecs.rs`
(`drawn_transform`); `euc_animation/src/ecs.rs` (`evaluate_system`, `palette_system`,
`placement_of`), `src/pose.rs` (`Pose::blend_toward`, `write_palette`, `SkinningPalette`) and
`src/lod.rs` (`AnimLodState::shown`).

**What is there.** `anim.evaluate` writes each character's local `Pose` once a tick.
`anim.palette` runs in `Extract`, every frame, and writes the `SkinningPalette` (world times
inverse bind, camera-relative, this frame's and the last's) from that tick's pose placed at the
entity's `WorldTransform`. So a 60 Hz game drawn at 240 Hz draws the same palette for four
frames: the limbs stand still three frames in four, and the palette's root sits at the tick's
pose while `drawn_transform` (which the character feature draws its instance at) has moved on
between ticks.

**Change.** `euc_animation` only:
- `src/tick_pose.rs` (new): `PreviousPose`, its sparse registration, `record_poses` and
  `drawn_pose`.
- `src/ecs.rs`: `anim.evaluate` calls `record_poses` first, before anything writes a pose this
  tick. `anim.palette` writes from the drawn pose at the drawn placement (`drawn_transform`
  turned by `ModelFacing`), and drops the palette's motion on a snap.
- `src/pose.rs`: `SkinningPalette::snaps`.

**Where the previous pose is recorded.** Physics records its previous transform in a frame-loop
callback as a tick begins (`RECORD_PREVIOUS_ORDER`). A pose is written by `anim.evaluate`, a
world system, so the record runs at the top of that system: just before the tick's pose is
made, the pose of the tick before becomes the previous one. That needs no wiring for worlds
stepped by hand, and it holds through a re-simulation that runs the schedule again (the
previous pose is then the re-simulated tick before, as it should be). A game system that
writes the pose after `anim.evaluate` (IK layers, a ragdoll's `write_pose`) is in the current
pose and so in the next tick's previous one. A pose written outside a tick (netcode restoring a
graph in `NetReceive`) is blended toward from the old previous pose, as a physics `shift` is.

**Which characters keep one.** Those with a `Pose` and a `SkinningPalette` (only worlds that
extract have palettes: servers, bots and determinism runs keep nothing) and no
`NoTickInterpolation` (netcode's remote entities, drawn in the past by their own
interpolation). A character that loses its palette or gains the opt-out loses its previous
pose at the next record. The record is in no state hash: `PreviousPose` is not reflected.

**Snaps.** `PreviousPose` keeps the `drawn_snaps` count each of its two poses was made at. If
the count now differs from the previous pose's, the root snapped since that pose and the
current pose is drawn with no blend, until a tick makes a new pair after the snap. A count, as
REND-28 explains, still sees a snap that two ticks in one frame have recorded over. The
palette keeps the count it was written with (`SkinningPalette::snaps`); on a change its
`previous` is set to its `current`, so the joints' motion vectors are zero on the frame that
draws the snap, as `GpuScene::teleport` does for the character feature.

**The blend.** Per joint, translation and scale lerped and rotation nlerped the short way:
`Pose::blend_toward`, the blend the graph and LOD already use. At a tick's rotation steps the
difference from a slerp is far below a pixel, and it is about a fifth of the cost. Alpha at or
above 1, no `TickAlpha`, a previous pose for another skeleton or joint count, or a snap draws
the current pose itself, so the endpoint is the current pose bit for bit; alpha 0 or below
draws the previous pose itself.

**API.**

```rust
// euc_animation
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreviousPose {
    /// The local pose when the current tick began.
    pub pose: Pose,
    /// `euc_physics::drawn_snaps` when `pose` was made.
    pub snaps: u32,
    /// `drawn_snaps` when the current pose was made.
    pub current_snaps: u32,
}
impl Component for PreviousPose {}
pub fn register_previous_pose(world: &mut World);
/// Call before a tick writes poses; `anim.evaluate` does.
pub fn record_poses(world: &mut World);
/// The pose `entity` is drawn with this frame, written into `out`; false with no `Pose`.
pub fn drawn_pose(world: &World, entity: Entity, out: &mut Pose) -> bool;
pub struct SkinningPalette { pub current: Vec<Mat3x4>, pub previous: Vec<Mat3x4>, pub snaps: u32 }
```

**Steps.** `tick_pose.rs` with its unit tests; the evaluate and palette changes; the ECS tests
through physics' real `TickRecorder` and `publish_tick_alpha`; the module spec (Tick order,
Implementation status), `progress.md` and this WP's `Built`.

**Tests.** `tests/pose_rows.rs`, a world with `PhysicsPlugin` and `AnimationPlugin`, a walking
biped on a tracked pawn, ticks at 60 Hz and frames at 240 Hz through `TickRecorder::record`,
`publish_tick_alpha` and the `Extract` label:
- `a_walking_limb_moves_every_frame`: the foot's palette translation changes on every frame,
  and the steps between the four frames of a tick are within 25% of a quarter of the tick's
  step; the control with the alpha held at 1 moves one frame in four.
- `alpha_one_draws_todays_pose_bit_for_bit`: at alpha 1 the palette equals
  `Pose::write_palette` of the current pose at `placement_of`; at alpha 0 it equals the previous
  pose's at the previous root, both bit for bit.
- `a_snap_draws_the_current_pose`: after `PreviousTransform::snap` the frames between ticks draw
  the current pose and the palette's `previous` equals its `current` on the first of them; once
  a tick after the snap has run a new pair, the blend is back.
- `only_drawn_characters_keep_a_previous_pose`: before an extract, without a palette, with
  `NoTickInterpolation` (it is removed), and in a world that never extracts, no `PreviousPose`.
- `the_record_changes_no_simulation`: pose hashes over 120 ticks with and without extracts and
  the blend are equal.

**Settings.** None. Tick interpolation is on wherever physics' `TickAlpha` is published.

**Done when.** `cargo test -p euc_animation`; `cargo test -p euc_gameplay --test animation`;
`cargo run -p xtask -- ci`.

**Review.** The blend is in `Extract` only and reads nothing the tick reads; `PreviousPose` is
sparse and unreflected; a world without `TickAlpha` writes the same palette bits as before for
an entity with no `VisualOffset` or tracked ancestor; no shader, material or PSO change.

**Built (review).** As the Change list says, in `euc_animation` only: `src/tick_pose.rs`
(`PreviousPose`, `register_previous_pose`, `record_poses`, `drawn_pose`), `anim.evaluate`
recording first, `anim.palette` writing from the drawn pose at `drawn_placement_of`, and
`SkinningPalette::snaps`. No new crate edge (`euc_animation` already depends on
`euc_physics`), no setting, no shader, material or PSO change.

Provisional on: nothing (REND-17 is `done`; REND-28's `drawn_snaps` is merged at `review`
and is used as it is).

Choices:
- **Blend local poses, not palette rows.** Lerping the `Mat3x4` rows shrinks and shears a
  turning limb; blending each joint's local transform and composing again keeps bone lengths.
  So the blend lives where the skeleton is, in `anim.palette` (which already runs in
  `Extract`), and the previous tick is kept as a local `Pose`, not as rows.
- **Record inside `anim.evaluate`, not in a frame-loop callback.** The pose is made by that
  system, so recording just before it needs no wiring in worlds stepped by hand, and a
  re-simulation that runs the schedule again leaves the right previous pose.
- **"Drawn" means it has a `SkinningPalette`.** Palettes only exist where `Extract` runs, so
  this keeps servers, bots and determinism runs free of the record without a new flag.
  `NoTickInterpolation` opts out too, so netcode's remote pawns stay on their own
  interpolation.
- **Two snap counts.** The count each pose of the pair was made at, so a snap anywhere
  between the two poses (in `NetReceive`, in the tick before or after evaluation, or recorded
  over by a catch-up frame) draws the current pose. A snap made after a tick's evaluation also
  skips the blend for the following tick, one tick longer than the root; that is the safe side
  of a respawn that resets the animation.
- **nlerp, not slerp,** for each joint's rotation: what the graph and LOD blends use, and a
  tick's joint turn is small enough that the two do not differ visibly.
- **The palette's root moves to the drawn transform.** It was at the tick's `WorldTransform`
  while the character feature drew the instance at `drawn_transform`; both now agree. With no
  `TickAlpha` the palette is bit for bit as before, unless the entity or an ancestor has a
  `VisualOffset` (netcode's correction smoothing), which the palette now includes like every
  other drawn reader.

Tests: `tests/pose_rows.rs` (five, listed above). The walk test skips the ticks where the
fixture's 30 Hz linear cycle holds the foot still at the top of its swing (two equal keys);
the foot moves in at least 25 ticks of 30, and in each of them every frame's step is within
25% of a quarter of the tick's. `cargo test -p euc_gameplay --test animation` is unchanged.

Still open:
- The engine has no path from `SkinningPalette` to character rendering's `CharacterPose`: a
  game copies the rows. `CharacterPose` is documented as model space while the palette is
  world times inverse bind relative to the camera, so a game copying `current` across must
  undo the placement. A bridge (and which space the two agree on) is a later WP.
- Remote pawns keep tick-rate poses (they are `NoTickInterpolation`); drawing them between
  their interpolated net states is P4m.
- `anim.palette` still lists its entities with `entities_with` each frame; a kept query
  is ECS-02's sweep.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch27-ruling-A.md P6. Watch a walking character at a high refresh rate on a 60 Hz tick (and a
  respawn) in a windowed client; the tests check the numbers, not the look.

**Spec.** This module's spec; renderer spec, Implementation status (REND-17).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md` and `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-ANIM-16.md`); held until REND-28 was marked, which this change does; carry: the look at a high refresh rate to VER-23 (P6); record `reviews/done-sweep/ANIM-16.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`) and at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`), both "ci ok". Every dependency is `done`.

### ANIM-17 Skeleton rigs and retarget bakes in the cook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | ANIM-05, ANIM-06 | done |

**Goal.** A `.mskel` reader that applies a `SkeletonRig` (`Skeleton::apply_rig`) to the imported
skeleton, and a clip cook option that bakes a clip for a target skeleton through
`AnimClip::retarget`, so retargeting runs at cook time and the runtime samples only clips made
for its own skeleton. Off the P3b → P4 gate. Today nothing on main outside `euc_animation` calls `AnimClip::retarget`,
`Retarget::new` or `SkeletonRig`, and nothing reads a `.mskel` file. Filed by the ANIM-05 done
ruling (`reviews/done-sweep/batch2-ruling-b.md` B8).

**Spec.** [animation.md](../../modules/simulation/animation.md) (sockets and retargeting, ANIM-05;
clip and graph cooking, ANIM-06).

**Built.** See the module spec's Implementation status. `SkeletonRig::read_mskel` and `Skeleton::from_scene_with_mskel` (the skin with the `.mskel` beside it applied; `mskel_path` names it), and `cook_clip_with` with `ClipCookOptions { retarget: Some(RetargetBake { source, rate_hz }) }`, which bakes through `Retarget::new` and `AnimClip::retarget` and cooks the result for the target skeleton (`AnimClip::to_ir` turns the baked clip back into IR). A footstep moves to the target joint in the same humanoid slot. Both live in `euc_animation` beside `cook_clip`: the pipeline cannot depend on animation (animation depends on it), and nothing in the pipeline calls the clip processor yet (it waits for a processor interface, as ANIM-06 notes). Tests: `mskel_applies_to_the_imported_skeleton`, `clip_cook_bakes_a_retargeted_clip`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row ANIM-17; record `reviews/done-sweep/ANIM-17.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### ANIM-18 LOD viewer from the client camera; predicted pawns at Full

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ANIM-07 | done |

**Goal.** The client sets `AnimLodViewer` from the active camera before `anim.evaluate`, and the
locally controlled (predicted) pawn evaluates at Full whatever its distance. Today no engine crate
inserts the viewer, so every character runs at Full; once a client sets it, a predicted pawn beyond
`anim.lod_distances_m.full` would get its root motion every 2nd or 4th tick while the server applies
it every tick, and mispredict. Off the P3b → P4 gate. Filed by the ANIM-07 done ruling
(`reviews/done-sweep/batch3-ruling-b.md` B7).

**Tests.** A client world with the camera 20 m from its predicted pawn keeps that pawn at Full, with
root motion every tick; a remote pawn at the same distance runs at Half.

**Spec.** [animation.md](../../modules/simulation/animation.md) (LOD update rates, ANIM-07).

**Built (review).** The camera's owner writes `AnimLodViewer` (review B-S1): `euc_gameplay` sets it from the active camera (the first rig, in entity order, following one of `CameraLodViewer::focus`, else the first `CameraView`; none removes the viewer), from `gameplay.camera` under `CameraPresentation::Tick` and from `present_cameras` and `FramePresenter` under `Frame`, written in place through a cached query (B-S2). Only a world with a `CameraLodViewer` resource gets a viewer, and only `GameplayNetPlugin` on a client inserts one: an offline world's root motion feeds `gameplay.movement`, so a viewer there would make the simulation depend on the camera; an offline viewer needs every root-motion pawn pinned at Full first and is left to a follow-up WP. `euc_gameplay_net` reads nothing from the camera: its `gameplay_net.anim_lod_pin`, before `gameplay.camera` on a client (split in two since: see the follow-up below), pins predicted characters with a graph and no pin at Full, names the predicted pawns as the viewer's focus, and on a character that stops being predicted removes only the pin it set, so a game's own pin at any rate is never taken over or removed (N4); it keeps its query and scratch list, so a steady tick allocates nothing. It works with or without `NetAnimPlugin`, whose owner path pins at Full as before. Tests: `a_predicted_pawn_stays_at_full_while_a_remote_as_far_drops_to_half` (a mutant that drops the pin fails it), `the_viewer_follows_the_predicted_pawns_rig_and_pins_come_and_go_with_prediction` and `an_offline_world_with_a_camera_gets_no_viewer` (`euc_gameplay_net`), `the_lod_viewer_follows_the_camera_only_where_a_world_opts_in` (`euc_gameplay`, Tick, Frame and no opt-in).

Re-review follow-up (PR #695): `gameplay_net.anim_lod_pin` was anchored before `gameplay.camera` only, and nothing ordered it before `anim.evaluate`. It is split in two client systems: `gameplay_net.anim_lod_pin` pins (and unpins) before `anim.evaluate`, and `gameplay_net.anim_lod_focus` (`ANIM_LOD_FOCUS`) names the predicted pawns as the viewer's focus before `gameplay.camera`, each with its own cached query and scratch list. `the_lod_pin_runs_before_anim_evaluate` (`tests/anim_lod_pin.rs`) checks the client's schedule puts the pin in an earlier wave than `anim.evaluate`. A game's own pin on a predicted pawn, at any rate, stands (main's pin system leaves any existing `AnimLodPin`), and `follow_anim` no longer pins the client's pawn either; `AnimExternalStep` keeps a pawn prediction steps at Full regardless. Tests: `a_games_own_pin_on_a_predicted_pawn_stands` (no networked animation: the Half pin stands and the pawn evaluates at Half) and `a_pawn_prediction_steps_is_posed_at_full_under_a_games_pin` (networked animation: the Half pin stands and the pawn is posed at Full every tick). Mutants on the split systems (each run against `tests/anim_lod_pin.rs` and `tests/anim_lod.rs`, then reverted; all killed): the pin anchored after `anim.evaluate` (`the_lod_pin_runs_before_anim_evaluate`); the pin overriding a game's pin (both pin tests and `the_viewer_follows_the_predicted_pawns_rig_and_pins_come_and_go_with_prediction`); no pin set (that test and `a_predicted_pawn_stays_at_full_while_a_remote_as_far_drops_to_half`); the focus never set (`the_viewer_follows_…`); `anim.evaluate` honouring the pin on an `AnimExternalStep` pawn (`a_pawn_prediction_steps_is_posed_at_full_under_a_games_pin`).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #8 (sample, read in full); record `reviews/done-sweep/ANIM-18.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### ANIM-19 Socket followers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ANIM-05 | done |

**Goal.** Animation writes a socket follower's transform, so an effect or item attached to a bone
follows it. The binding layer review of VFX-05's attachment design asked for this WP (its condition
1, then named ANIM-16, which was never filed; ANIM-16 is now "Pose rows between ticks"). Off the
P3b → P4 gate; the owner may move it into P3a if the P3a slice's muzzle effects need it. Filed by
the VFX-05 conformance ruling (`reviews/done-sweep/conformance-ruling-2.md` C15).
- `SocketFollower { attach: SocketName | Joint, offset }` on a `ChildOf(character)` entity.
- `anim.sockets` runs after `anim.evaluate` and writes `WorldTransform`, declaring
  `TRANSFORM_ACCESS` as a write.
- It runs on servers, and followers are never replicated or saved.

**Tests.** `follower_tracks_socket`,
`follower_with_missing_socket_keeps_last_transform_and_counts_an_error`, and a hash test across
worker counts. Plus `effect_follows_animated_socket` in `euc_vfx`, with `euc_animation` as a
dev-dependency, within 0.1 mm of `Skeleton::socket_world`.

**Spec.** [animation.md](../../modules/simulation/animation.md) (sockets),
[vfx.md](../../modules/rendering/vfx.md) (attachment).

**Built.** `SocketFollower { attach: SocketAttach::SocketName | SocketAttach::Joint, offset }`, and `anim.sockets` after `anim.evaluate` (writes `TRANSFORM_ACCESS`), on every side; errors count in `AnimStats::socket_errors`. The system keeps its queries and its follower and model-transform lists across ticks, reads each follower by reference and looks its socket up by name in place, so a steady tick allocates nothing (review B-S4). `SocketFollower` is not registered for replication or reflection. Tests: `follower_tracks_socket`, `follower_with_missing_socket_keeps_last_transform_and_counts_an_error`, `followers_hash_the_same_across_worker_counts`, and `effect_follows_animated_socket` in `euc_vfx` with `euc_animation` as a dev-dependency (dev-dependencies are not layer-checked; `layers.ron` is unchanged). Re-review follow-up: `tests/socket_alloc.rs` (no libtest harness, `euc_memory`'s counting allocator, `euc_memory` a new dev-dependency) checks that 16 followers over 240 ticks add no allocation to a tick, against a world with the same child entities and no `SocketFollower`; the earlier per-tick `Vec` and query version of the system failed it (3,360 allocations).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row ANIM-19; record `reviews/done-sweep/ANIM-19.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### ANIM-20a Predicted root motion: the animation side

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | ANIM-08 | done |

**Goal.** Networked pawns can move by root motion. Their animation state, and the root motion it makes, is predicted with the pawn's movement in the prediction step, so the client and the server apply the same displacement each tick. Until then, `gameplay_net.no_root_motion` drops root motion on every networked pawn (ANIM-08 R2). Filed by ANIM-08 (`reviews/anim08-plan.md` R2). Split from ANIM-20 at the crate boundary by the delegated review of PR #695 (`reviews/p4m-b5-pr695-review-b.md`, "ANIM-20 ruling", R12 to R17), which sized the whole at L. This part is `euc_animation`'s:
- an `AnimExternalStep` marker: on an entity that carries it, `anim.evaluate` does not advance the graph or write `RootMotionDelta` or notifies, poses it from its current logic state at Full, then runs foot IK, `PreviousPose` and `anim.sockets` as usual (R12);
- the instance's `step` split into `advance_logic(dt, notifies) -> RootMotionDelta` and `pose(out)`, with `step` the two in sequence for every other entity (R12);
- `load_predicted` and the stored data with its quantisation, as plain data: per machine the previous state and its phase on the 1/65536 grid, the fading transition's index, `from_frozen`, the fade's elapsed ticks and the ticks in state; the montage slot's blend ticks and bits; the tick's root delta on a 2^-14 m (±2 m) and 2^-16 rad (±0.5 rad) grid, clamped and counted in `anim.root_motion_clamped`; seconds counted in ticks on this path (R13, R14);
- `bind_net` refusing, for a graph with root-motion content, an eased float parameter that is not `net` (R13).

Resolution (delegated review, 2026-11-25): R12 to R14 of `reviews/p4m-b5-pr695-review-b.md` answer the three open questions (the graph's logic steps in the prediction list, `anim.evaluate` only poses it; `NetAnim` plus an owner-only `NetAnimMotion` of at most 32 B are the predicted state and the instance is never rolled back; the grids above). Not a Decided section.

**Tests.** The split is bit-identical for entities that do not predict: offline goldens and pose hashes unchanged. `load_predicted` after `advance_logic` round-trips every carried field; `bind_net` refuses an eased non-`net` float on a root-motion graph; the stored data fits 32 B (R17).

**Spec.** [animation.md](../../modules/simulation/animation.md) (root motion, ANIM-08).

**Built (review).** In `euc_animation` only; see the module spec's Implementation status. `src/predict.rs` (`AnimExternalStep`, `AnimNetMotion` with `NetMachineMotion`, `NetMontageMotion` and `NetRootDelta`, the grids and `AnimNetMotion::BITS`), the instance's `advance_logic`, `pose`, `pose_drawn`, `predicted_state`, `load_predicted`, `fade_from`, `root_motion_clamped`, and `anim.evaluate`'s external path; `bind_net`'s new refusals in `src/net.rs`. No new crate edge, no setting (`anim.root_motion_clamped` is a counter gameplay keeps, not a setting).

Choices:
- **Predicted mode is a state of the instance.** `load_predicted` turns it on and `advance_logic` then keeps the carried fields on their grids; without it `advance_logic` is exactly `evaluate`'s logic, so the split changes no bit for any entity that does not predict, net-bound ones (remotes, NPCs) included. Only the predicted path snaps the fading state's phase and counts seconds in ticks.
- **Ticks are derived from seconds.** The instance keeps seconds; in predicted mode each is put back on `n × dt` after the tick, and stored as `n = round(s / dt)`. That reloads to the same bits. A blend out that begins near a montage's end starts a fraction of a tick in, and is rounded to a whole tick on both sides alike.
- **The fade's transition is recorded when it fires** (a new `via` on the machine state). A fade no transition began (a `restore` or `follow` fade, a hot reload) cannot be stored, so a predicted tick ends it; on the predicted path every fade comes from a fired transition.
- **State and transition indices take 8 bits on the wire,** so the stored state fits: 2 × 66 + 50 + 64 = 246 bits. `bind_net` refuses a machine with more than 256 states or transitions (no graph in the engine comes near).
- **The unit grid is the existing one** (65,535 steps, `quant_unit`), which the ruling calls 1/65536; the previous state's phase uses it too.
- **`load_predicted` ends any `follow` driving,** so a pawn that turns predicted on a client stops being driven at once.

Mutants (each run against `tests/predicted.rs`, then reverted; all killed): dropping from `load_predicted` the previous state, its phase, the transition, `from_frozen`, the fade's ticks, the ticks in state, the montage's blend-in ticks, blend-out length, blend-out ticks, `from_frozen` or `stopped`, or the root delta; storing a zero previous phase, no ticks in state, no fade ticks or `stopped` false; and not snapping the previous phase, the root delta or the time in state in predicted mode. All but the last three load mutants fail both `load_predicted_after_advance_logic_round_trips_every_field` and `a_predicted_instance_reloaded_at_any_tick_matches_one_that_was_never_reloaded`; the root-delta load mutant and the store mutants fail the first, and the time-in-state snap mutant fails it on the bitwise time-in-state check.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #6 (`reviews/anim20-pr704-review.md`, #704); record `reviews/done-sweep/ANIM-20a.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### ANIM-20b Predicted root motion: the networked pawn

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | ANIM-20a | done |

**Goal.** The `euc_gameplay_net` half of ANIM-20 (`reviews/p4m-b5-pr695-review-b.md` R12, R13, R15 to R17):
- `NetAnimMotion` (`#[replicated(stream = snapshot, condition = Owner)]`, predicted) and `NetAnim` registered with `prediction.interpolate::<NetAnim>()`, exact `matches` on the grid;
- `gameplay_net.anim_predict` with `prediction.add_after_physics`: load, parameters from the mirrors, `advance_logic`, store; notifies only when `first_time_predicted`; on the server for owned pawns and on the client for the predicted pawn;
- the pawn step on tick T+1 applies the root delta stored on tick T; `no_root_motion` lifts only for bound pawns that carry `AnimExternalStep`, which comes and goes with `Predicted` (`prediction.carry::<AnimExternalStep>()`);
- a fade only when the logic state at the present differs after re-simulation (a clone at the first re-simulated tick);
- `NetAnimRing`, `gameplay_net.record_anim` and the owner branch of `follow_anim` removed.

No change to netcode's `Prediction` API is expected (R15). If one turns out to be needed, it lands after #691, which edits `reconcile.rs` and `plugin.rs`; NETC-49 and NETC-50 are not waited for.

**Tests.** R17 in full: a 600-tick clean link with root-motion locomotion and an input-started montage, mirrors bit-identical every tick with no rollbacks and equal footstep and `ActionFinished` counts; corrections mid-crossfade and mid-blend; a movement-only correction starts no fade; mutants that drop each `NetAnimMotion` field; bot to player to bot hand-over; `NetAnim` ≤ 23 B and `NetAnimMotion` ≤ 32 B; a bench row for `anim_predict` plus the pose on 64 owned pawns; `Drawn<NetAnim>` still reaches remotes.

**Spec.** [animation.md](../../modules/simulation/animation.md) (root motion, ANIM-08), [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md).

**Built (review).** In `euc_gameplay_net` (`src/anim.rs`, the pawn step in `src/plugin.rs`, the harness), plus `AnimGraphInstance::begin_predicting` in `euc_animation`. No change to `euc_netcode` (R15): `register`, `interpolate`, `carry` and `add_after_physics` were enough. No new crate edge, no new setting.
- `NetAnimMotion` is `AnimNetMotion` as a replicated component: 2 bits of fade and 8-bit indices per machine, the root delta as four 16-bit grid steps, at most 32 B (`MAX_BITS` ≤ 256, a const assert); owner-only on the snapshot stream at priority 0.5; `PredictedComponent` with exact `matches`. `NetAnim` is also predicted with exact `matches`, and `interpolate::<NetAnim>()` keeps `Drawn<NetAnim>` for remotes.
- `gameplay_net.anim_predict` (after physics, both sides) steps every `Predicted` pawn with a net-bound instance (on a client, once its `NetAnimGraph` matches): load `NetAnim` and `NetAnimMotion`, parameters from the tick's mirrors, `advance_logic`, store; notifies and the `predicted_ticks` and `root_motion_clamped` counts on first-time ticks only. The first re-simulated tick of a correction clones the instance (`corrections`); back at the present the clone fades the pose only when `predicted_state` (root aside) differs (`correction_fades`). The pawn step reads the stored delta (`root_motion_of`), rotated into the world by the pawn's rotation, and applies its yaw to facing unless mantling.
- `gameplay_net.anim_release` (both sides, before `anim.evaluate`) takes `AnimExternalStep` and the tracking off a pawn no longer `Predicted` and ends predicted mode, so `anim.evaluate` steps it on from where prediction left it (a hand-back to a bot). `NetAnimRing`, `NetAnimTick`, `gameplay_net.record_anim` and the owner branch of `follow_anim` are gone; `publish_anim` no longer writes `NetAnim` for a predicted pawn.

Deviations from the goal's wording:
- **`NetAnimPlugin::register(&self, prediction)` registers the prediction system,** not `GameplayNetPlugin`: the system needs the side, and a game without `NetAnimPlugin` registers nothing new. The schema hash refuses a client and server that disagree.
- **The marker comes and goes in `anim_predict` and `anim_release`,** not in netcode's hand-over: `carry::<AnimExternalStep>()` keeps it across restores, and a pawn that starts being predicted gets it on its first predicted tick.
- **A first-time tick loads the mirrors only when netcode changed them** (they differ from what the system stored on the tick before). So a montage a world system starts on one side (a server-only hit reaction) plays there, as R13 has it: a misprediction the next correction fixes, with one fade.
- **A pawn that starts being predicted** with no stored state (a bot handed to a player, or the client's first predicted tick) enters predicted mode from its own state with `begin_predicting`. On a client that state is the last one it was sent, a few ticks old, so the first confirmed tick corrects it once; the clean-link test allows that hand-over (`HAND_OVER_TICKS`, 6 ticks, one rollback) and compares bit for bit after it.
- **The clean link's footstep counts are 2 and 2:** the root-motion graph has one footstep notify, on `walk`, and the script walks twice.

Tests (`tests/anim_predict.rs`, in full sessions with the harness's `net_pawn_root_graph` (walk and run move the root, the lunge blends in over 0.1 s and turns the root 0.5 rad) and a montage started from input in the prediction list): `a_clean_link_predicts_root_motion_bit_for_bit` (836 ticks compared, 389 with root motion, 120 with the lunge, equal footstep and `ActionFinished` counts, at most the hand-over's rollback), `corrections_mid_crossfade_and_mid_blend_resimulate_exactly` (pushes at the crossfade's 5th tick and the blend-in's 3rd; mirrors equal after re-simulation, a fade per correction that changed the animation, worst bone step 2.0 mm and 0.15° over the server's, no notifies written on a re-simulated tick), `a_movement_only_correction_starts_no_fade`, `a_server_only_montage_is_corrected_with_a_fade`, `a_hand_over_from_bot_to_player_to_bot_is_continuous`, `remote_pawns_still_get_a_drawn_net_anim`, `owners_match_the_server_under_loss_and_a_tight_budget`; `tests/anim.rs` `networked_pawns_move_by_root_motion_only_when_predicted` (with the root-motion graph: the owned pawn moves more than 0.5 m and turns more than 0.2 rad in a lunge; a bot, and a pawn without `NetAnimPlugin`, under 1 mm and 1 mrad); unit `the_motion_mirror_is_lossless_and_fits_32_bytes`; in `euc_animation`, `begin_predicting_puts_a_stepped_instance_on_the_predicted_grid`. Bench (`bench_anim_predict_64`, ignored, a debug build in a shared container, so noisy): 64 pawns a tick, `anim.evaluate` 718 µs against `anim_predict` plus the pose 724 µs (1.01×) in one run, 625 µs against 736 µs (1.18×) in another. The bench takes the VER-26 guard, so `euc_verify_harness` is a new dev-dependency of `euc_gameplay_net`.

Mutants (each run, then reverted; all killed): in `NetAnimMotion::motion`, dropping each field of either machine (fade kind, previous state, its phase, transition, fade ticks, ticks in state), the montage's blend-in ticks, blend-out length and ticks, `stopped` and `from_frozen`, the root translation and the root yaw (19, each killed by `the_motion_mirror_is_lossless_and_fits_32_bytes`); fading on every correction (`a_movement_only_correction_starts_no_fade`); never fading (`corrections_mid_crossfade_and_mid_blend_resimulate_exactly`, `a_server_only_montage_is_corrected_with_a_fade`); loading the mirrors on every first-time tick (`networked_pawns_move_by_root_motion_only_when_predicted`: the server's lunge, started by a world system, is lost); never reloading on a first-time tick (five session tests); applying no root motion (`networked_pawns_move_by_root_motion_only_when_predicted`); not turning the delta by the pawn's rotation (the clean-link, corrections and loss tests); not adding the root yaw to the facing (`networked_pawns_move_by_root_motion_only_when_predicted`, after the harness's lunge was given a 0.5 rad turn for it); `anim_release` keeping the marker or predicted mode (`a_hand_over_from_bot_to_player_to_bot_is_continuous`, after it was made to check predicted mode); notifies written on re-simulated ticks (`corrections_mid_crossfade_and_mid_blend_resimulate_exactly`, after it was made to check); and `begin_predicting` not snapping (`begin_predicting_puts_a_stepped_instance_on_the_predicted_grid`, after it was made to compare the pose and the carried seconds before stepping). A second snap in `begin_predicting`, onto the net grid, survived because every net-bound tick already ends on that grid; it was removed. Not mutation-tested: `begin_predicting` ending `follow` driving.

Review of PR #704 (`reviews/anim20-pr704-review.md`):
- **Compatibility (S2).** `NetAnimMotion` is a new replicated component, so the schema hash of every app with `NetAnimPlugin` changes: a client and a server built before and after this change refuse each other, and replays recorded before it do not load.
- **The clean link's check (S1).** `a_clean_link_predicts_root_motion_bit_for_bit` also asserts that no tick after the hand-over was re-simulated, so no compared row was overwritten by a re-simulation and the one allowed rollback is the hand-over's.
- **`ModelFacing` must agree on both sides (N1).** `root_motion_of` reads it, and it is a local component a game sets per world: a server and a client that give the pawn different values mispredict every tick. Binding it into the graph or skeleton identity, so `net_hash` covers it, is left for later.
- **A snapped correction cuts the pose (N2).** When netcode snaps a server state (outside the history, or newer than the newest prediction), nothing is re-simulated, the first-time tick loads the new mirrors with no clone, and the pose cuts with no fade. That is the right result for a snap.
- **Allocations (N3).** `anim_predict` builds an entity list, a notifies list and an `AnimNotifies` value each tick (plus one clone per correction, accepted by R9): ANIM-23 (review).
- **The bench row (N4)** was measured in a debug build only (1.01× and 1.18× of `anim.evaluate` for 64 pawns, a shared container); a release figure is a person check for VER-20's reference benches.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #7 (`reviews/anim20-pr704-review.md`, #704; its N3 stays a note); record `reviews/done-sweep/ANIM-20b.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### ANIM-21 Evaluate animation after the tick's movement

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ANIM-03 | done |

**Goal.** `anim.evaluate` runs after the tick's movement and physics in every world, so a tick's animation reads that tick's movement. Today `gameplay.anim_params` is anchored only before `anim.evaluate`, and nothing anchors either after movement. In the ANIM-08 test server, the scheduler ran `anim.evaluate` ahead of netcode's pawn step (measured with probe systems). Nothing guarantees that any world's animation reads the tick's own movement. ANIM-08 orders it on a networked server only (`gameplay_net.anim_from_mirrors` after `netcode.server.after`). The owner may move this WP earlier. Filed by ANIM-08.

**Tests.** A schedule test that `gameplay.anim_params` and `anim.evaluate` run after `physics.sync_out` in a world with `GameplayPlugin` and `AnimationPlugin`. A pawn that starts walking on tick T has a non-zero `speed` in the graph that evaluates on tick T.

**Done when.** Every world runs `gameplay.anim_params` and `anim.evaluate` in one order, after `physics.sync_out`. `NetAnimPlugin`'s server anchor (`gameplay_net.anim_from_mirrors` after `netcode.server.after`) is removed, and `the_server_evaluates_after_the_tick_moves` in `euc_gameplay_net` still passes (`reviews/anim08-plan.md` R11).

**Spec.** [animation.md](../../modules/simulation/animation.md), [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md).

**Built.** `AnimationPlugin` adds `anim.evaluate` with `add_system_after(physics.sync_out)`, and `GameplayPlugin` adds `gameplay.anim_params` between `physics.sync_out` and `anim.evaluate`. `NetAnimPlugin` puts `gameplay_net.anim_from_mirrors` between `gameplay.anim_params` and `anim.evaluate` on both sides; the server anchor after `netcode.server.after` is removed. A collider posed from a bone at `physics.pose_colliders` reads tick T−1's pose on tick T, on every side (R11). Tests: `animation_runs_after_physics_sync_out` (it fails without the anchors once a system is added between the step and sync out), `a_pawn_that_starts_walking_has_speed_on_that_tick`; `the_server_evaluates_after_the_tick_moves` passes unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row ANIM-21; record `reviews/done-sweep/ANIM-21.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### ANIM-22 A LOD viewer offline

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ANIM-18 | done |

**Goal.** Filed by the delegated review of PR #695 (`reviews/p4m-b5-pr695-review-b.md` S1). ANIM-18 sets `AnimLodViewer` only on a networked client, so every character in an offline world runs at Full. Give offline worlds the viewer too, from the side that owns the camera, on one condition: every pawn whose root motion feeds `gameplay.movement` is pinned at Full, so its movement never depends on where the camera is and offline determinism and replays hold.

**Tests.** An offline world with the camera 20 m from a root-motion pawn and a cosmetic character: the pawn stays at Full and its movement trace is bit-identical to a run with no viewer; the cosmetic character runs at Half.

**Built.** As amended by `reviews/p4m-b15-plan-ruling.md` (B1 to B6, Q2): `GameplayPlugin` gives every world a `CameraLodViewer`, with no setting (the opt-out is removing it); `gameplay.anim_lod_pin`, immediately before `anim.evaluate`, pins at Full every pawn `gameplay.movement` steps (through the step's own `stepped_by_movement`) and every character a hit zone is posed from, and removes only the pins it set; `GameplayNetPlugin` inserts `NetworkedAnimLod`, so the offline pins stand down on both sides and a server has no viewer. On a networked client the offline pins stand down, so a remote pawn with hit zones can be posed at Half or Quarter for the client's own hit claims; the server validates at Full (unchanged since ANIM-18; batch34-ruling.md D2). Tests: `pinned_characters_simulate_the_same_wherever_the_camera_is` and `a_character_that_loses_its_hit_zones_loses_its_pin_but_a_games_pin_stays` (`euc_gameplay_weapons`), `a_server_world_with_a_camera_gets_no_viewer` and the rewritten `an_offline_world_with_a_camera_gets_a_viewer_and_pins_its_pawns` (`euc_gameplay_net`), and the rewritten no-opt-in case of `the_lod_viewer_follows_the_camera_only_where_a_world_opts_in` (`euc_gameplay`).

**Spec.** [animation.md](../../modules/simulation/animation.md) (LOD update rates).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch34-ruling.md` row 9, reviewed in `reviews/p4m-b15b-pr845-review.md` (C1 met; N1 and N2 are GAME-56); D2; record `reviews/done-sweep/ANIM-22.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b34.log` (the standing rule, condition 2). Every dependency is `done`.


### ANIM-23 `anim_predict` allocates nothing in steady state

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ANIM-20b | done |

**Goal.** Filed by the review of PR #704 (`reviews/anim20-pr704-review.md` N3). `gameplay_net.anim_predict` builds an entity list, a notifies list and an `AnimNotifies` value every tick; ANIM-08's R11 S1 had made the owner path it replaces allocation-free. Keep cached queries and scratch lists in the system's state and write notifies in place. The clone per correction stays (R9).

**Tests.** A counting-allocator run of an owned pawn over 600 predicted ticks on a clean link adds no allocations after warm-up.

**Spec.** [animation.md](../../modules/simulation/animation.md) (root motion, ANIM-08).

**Built.** Plan `plans/p4m-b15-plan.md` PR A as amended by `reviews/p4m-b15-plan-ruling.md` A1 to A6. `ANIM_PREDICT`'s closure owns its state (`AnimPredict` in `euc_gameplay_net/src/anim.rs`): a cached `QueryState` for the predicted pawns with an instance, a scratch entity list cleared, refilled and sorted with `sort_unstable_by_key(|e| e.to_bits())` (the order `sorted` gave, A3), and a scratch notifies list. `AnimNotifies` is cleared and refilled in place on first-time ticks, inserted only the first time, and left alone on a re-simulated tick (A5). The pawn's `NetAnimPredict` goes back through `get_mut`. `NetAnimStats` is written in place through `resource_mut` and inserted only when missing (A2). The fallback `NetPawnParams` is still read each tick, so a replaced resource is followed (A1; `MovementParams` is plain numbers, so the copy allocates nothing). The clone per correction stays (R9). `NetAnimPlugin::register` registers no new type and keeps the system's name, so the gameplay registry's `schema_hash` stays `0xd0643df1100146b2` (A6). One more allocation was the tick's largest: `euc_gameplay::anim::write_anim_params`, which `anim_predict` and `gameplay.anim_params` call, set by name every movement parameter, and each one the graph does not declare (or declares with another kind) built an error holding the name as a `String`, 16 a tick for the networked pawn graph; it now checks the parameter's kind first (`AnimGraphInstance::param`), so nothing is written differently and nothing is allocated. Test `tests/anim_predict_alloc.rs` (`harness = false`, a counting allocator, the `late_alloc.rs` model, A4): probe systems registered just before and just after `gameplay_net.anim_predict` in the after-physics list on both sides (the harness's `Setup::before_anim_predict`) count only its own allocations; an owned pawn on a clean link starts and stops walking, then stands. After a 60-tick warm-up (extended until each side has sent a notify, which sizes the notifies list and the event queue), 600 server and 599 client predicted ticks allocate exactly once for each `AnimNotifyEvent` sent (each one box in the ECS's event queue; 6 a side), and 229 and 234 notify-free ticks in a row allocate nothing; no tick is re-simulated after the warm-up. No `euc_ecs` change. The `anim_predict` tests (`tests/anim_predict.rs`, traces bit for bit with the server's) pass unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row ANIM-23; record `reviews/done-sweep/ANIM-23.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### ANIM-24 Warped vaults and door interactions in gameplay

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ANIM-09 | done |

**Goal.** Filed by ANIM-09, which built the animation side. Gameplay's vaults and mantles follow a planned path (`euc_gameplay/src/movement.rs`, `LedgePath`) and play no montage. Let a game author a vault or mantle as a root-motion montage with a `MotionWarp` whose target is the path's landing point, so the body's motion and the capsule's agree; the pawn follows the warped root motion in a movement mode that does not add gravity or ground snapping to it, and falls back to the path when the warp cannot be placed. Doors: an interaction that plays a door montage warped to a point and facing in front of the handle, and fires the door's open on a notify. Generic test rigs only.

**Read first.** Module specs: animation "Implementation status" (ANIM-09 warp targets, ANIM-03 montages and notifies), gameplay-framework "Implementation status" (`MovementMode::External`, root motion, GAME-10 interaction, GAME-48 `det`). This build spec's ANIM-09 and ANIM-26. `euc_animation/src/warp.rs` (`MotionWarp`, `warp_delta`), `instance.rs` (`play_montage`, `stop_montage`, `montage_time`, `warp_root_motion`), `ecs.rs` (the warp in `anim.evaluate`, `AnimNotifies`). `euc_gameplay/src/movement.rs` (`plan_ledge`, `start_mantle`, `Mantle`, `step_movement`), `anim.rs` (`gameplay.root_motion`), `plugin.rs` (`gameplay.movement` and the order round it), `interaction.rs` (`handle`), `tests/movement_strict.rs` (the guard against platform transcendentals).

**Change.** `euc_gameplay`: a new `src/warped.rs` with two systems installed by `GameplayPlugin`, a component a game puts on a pawn and one it puts on an interactable; `interaction.rs` starts a warped use; `tests/warped.rs`. `euc_animation`: one read-only accessor on `BoundGraph`. No change to `step_movement`, `Mantle`, `PawnStep` or `MovementMode` (so `euc_gameplay_net`, which builds them, is untouched), and none to physics, ECS, networking or MCP crates. No new crate, crate edge, dependency or setting.

**API.**

```rust
// euc_animation
impl BoundGraph {
    /// The montage's authored root motion from `t0_s` to `t1_s` of its clip; `None` for an
    /// unknown montage or one without root motion.
    pub fn montage_root_delta(&self, montage: &str, t0_s: f32, t1_s: f32) -> Option<RootMotionDelta>;
}

// euc_gameplay
pub const WARPED_MOVES: &str = "gameplay.warped_moves";   // after gameplay.root_motion, before gameplay.movement
pub const WARPED_STARTS: &str = "gameplay.warped_starts"; // after gameplay.movement, before physics.pose_colliders
pub struct WarpedMontage { pub montage: String, pub window_s: [f32; 2],
    pub max_scale: f32 /* 4 */, pub block_tolerance_m: f32 /* 0.02 */ }
impl WarpedMontage { pub fn new(montage: impl Into<String>, window_s: [f32; 2]) -> Self; }
pub struct TraversalMontages { pub vault: Option<WarpedMontage>, pub mantle: Option<WarpedMontage> } // Component, on a pawn
pub struct WarpedUse { pub approach: WarpedMontage, pub handle: Vec3, pub stand_off_m: f32,
    pub cue: String }                                                  // Component, on an Interactable
pub enum WarpedMoveKind { Vault, Mantle, Use { target: Entity }, Other }
pub struct WarpedMove { pub kind: WarpedMoveKind, pub montage: WarpedMontage, pub target: WorldPos,
    pub yaw: f32, pub exit_velocity: Vec3, pub cue: Option<String>, pub cue_fired: bool } // Component, state
pub enum WarpedMoveEnd { Finished, Blocked, Interrupted }
pub struct WarpedMoveEnded { pub pawn: Entity, pub kind: WarpedMoveKind, pub end: WarpedMoveEnd,
    pub at: WorldPos }                                                 // Event
pub enum WarpRefusal { NoPawn, Predicted, NoGraph, NoMontage, BadWindow, OutOfScale }
pub fn start_warped_move(world: &mut World, pawn: Entity, kind: WarpedMoveKind,
    montage: &WarpedMontage, target: WorldPos, yaw: f32, exit_velocity: Vec3,
    cue: Option<String>) -> Result<(), WarpRefusal>;
pub fn use_stand_point(target: &WorldTransform, use_: &WarpedUse, user_feet: WorldPos) -> (WorldPos, f32);
pub enum InteractOutcome { /* ... */ Approaching }                  // new variant
```

**Steps.**
1. `montage_root_delta` in `euc_animation` (the clip's `root_delta` over the span, through the montage's clip).
2. `start_warped_move`: refuses a pawn without `CharacterMovement`, one stepped elsewhere (`ExternalStep` or `AnimExternalStep`: predicted warps are ANIM-26), one without a graph, a montage the graph lacks or that has no root motion, a window outside the clip, and a target the authored window's level motion cannot reach within `1/max_scale..=max_scale` (or that needs level motion a window without any cannot give). Otherwise it plays the montage, inserts the `MotionWarp` (target position and yaw) and the `WarpedMove`, and puts the pawn in `MovementMode::External` with no velocity.
3. `gameplay.warped_starts`, after movement: a pawn with `TraversalMontages` whose step has just planned a vault or mantle (`Mantling` with `mode_time` 0) and has the matching montage gets a warped move to the plan's landing point (`Mantle::to`) facing the plan's direction; its feet go back to `Mantle::from`, undoing the path's first tick, which nothing has read yet. When `start_warped_move` refuses, the pawn keeps the path.
4. `gameplay.warped_moves`, before movement and after `gameplay.root_motion`: moves each warped pawn by its `RootMotion` displacement with `move_and_slide` at the free settings (no gravity, no ground snap, collision checked) and clears the displacement (the yaw is left for `gameplay.movement`, which turns an `External` pawn by it). A move short of its displacement by more than `block_tolerance_m` is blocked: the montage stops and the move ends. A montage that is no longer playing ends the move. A pawn whose mode is no longer `External` (a respawn) is interrupted. Ending removes the `MotionWarp` and the `WarpedMove`, sets `Falling` with the exit velocity (a vault's forward speed, else none) so the next step lands it, and sends `WarpedMoveEnded`.
5. Doors: an `Interactable` with a `WarpedUse` does not act on a use; `handle` starts a warped move to `use_stand_point` (the handle, `stand_off_m` out along the target's ±Z on the user's side, at the user's feet height, facing the handle) and answers `Approaching`. `gameplay.warped_moves` applies the use (the same checks and action as an immediate one) on the montage's `cue` notify, or when the montage finishes without it, and sends a second `Interacted`; a blocked or interrupted approach answers `Refused`. When the warp cannot start, the use acts at once, as before.
6. Docs: both module specs' Implementation status, `progress.md`, this WP's Built paragraph.

**Tests.** `euc_gameplay/tests/warped.rs`: `one_vault_montage_lands_on_the_plan_over_two_depths` (0.6 m and 1.2 m deep boxes, one montage, within 1 cm of `Mantle::to`, never inside the box), `a_door_montage_starts_at_the_handle_from_three_angles` (within 1 cm and 1° of the stand point and facing, the door toggles once on the cue), `a_blocked_warp_ends_without_tunnelling` (a wall between the pawn and the door's stand point: the move ends `Blocked`, the montage stops, the pawn stays on its side, the use is `Refused`), `a_warp_that_cannot_be_placed_keeps_the_path` (an unknown montage, and a window with no level motion), `warped_vaults_repeat_across_worker_counts`. Existing movement, interaction and animation tests unchanged.

**Settings.** None. The tunings are per montage (`window_s`, `max_scale`, `block_tolerance_m`), as ANIM-09's are; no world-wide key.

**Done when.** `cargo test -p euc_gameplay -p euc_animation`; `cargo run -p xtask -- check-plan`; `cargo run -p xtask -- ci`.

**Review.** Movement's pure step is unchanged; the warped move is a `MovementMode::External` owner and says so; collision checks every warped tick (no tunnelling); systems walk pawns in entity order; no platform transcendentals or `from_axis_angle` in `euc_gameplay/src`; predicted pawns are refused, not half-warped.

**Spec.** [animation.md](../../modules/simulation/animation.md) (warp targets, ANIM-09), [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md).

**Built (review).** See the gameplay framework spec's Implementation status ("warped vaults, mantles and door approaches"). `euc_gameplay`: `src/warped.rs` (`gameplay.warped_moves`, `gameplay.warped_starts`, `TraversalMontages`, `WarpedUse`, `WarpedMove`, `WarpedMoveEnded`, `start_warped_move`, `use_stand_point`), the approach branch in `interaction.rs` (`InteractOutcome::Approaching`), both systems and two reflected components in `GameplayPlugin`; `euc_animation`: `BoundGraph::montage_root_delta`, `montage_duration` and `montage_slot`. Tests as listed, in `euc_gameplay/tests/warped.rs`, plus `the_stand_point_is_in_front_of_the_handle_on_the_users_side` and `a_use_without_a_graph_acts_at_once`. A mutation that drops the `MotionWarp` fails the vault (10 cm off) and door (1.6 m off) tests. No new crate, crate edge, dependency or setting; `step_movement`, `Mantle`, `PawnStep` and `MovementMode` are unchanged, so `euc_gameplay_net` is untouched.

Provisional on: nothing outside this WP. Predicted pawns are refused, so nothing here waits on ANIM-26 (P4m).

Choices:
- **The warped move is an `External` owner, not a new movement mode.** `MovementMode::External` already means "another system moves the pawn and sets the next mode"; a new variant or a field on `Mantle` or `PawnStep` would change types `euc_gameplay_net` builds and mirrors (another agent's area, and ANIM-26's work). The pure step stays as it was; a graph sees `external` true and the montage, not `mantling`, during a warped vault.
- **The plan decides, the montage moves.** Movement still plans the ledge (heights, depth, `path_clear`), so a warped vault happens exactly where a path vault would and lands on the same point; `gameplay.warped_starts` takes it over after the step that planned it and puts the feet back at the plan's start (the path's first tick has been read by nothing). One montage serves every depth because the warp scales the window's level motion; height and yaw take their difference by time share, as ANIM-09 built.
- **Collision on every warped tick.** The pawn moves by its root motion through `move_and_slide` at the free settings, so it never passes through anything; a move that has lost more than `block_tolerance_m` (2 cm, summed: a per-tick threshold would miss a slow warp) to collision stops its montage and hands the pawn back where it stands.
- **"Cannot be placed" is decided up front** from the graph alone: no graph, an unknown montage or one without root motion, a bad window, a predicted pawn, or a target outside `1/max_scale..=max_scale` of the window's authored level motion. Those keep the path (vaults) or use at once (doors), as a pawn without montages does.
- **Doors are any `Interactable` with a `WarpedUse`.** The stand point is `stand_off_m` along the target's ±Z on the user's side of the handle, at the user's feet height, facing the handle; the use then runs through the same checks and action as an immediate one, on the montage's cue or when the montage finishes without it. The door's own opening (a hinge, a kinematic body) stays the game's answer to the `Toggled` event, as before.
- **`WarpedMove` is saved with the pawn** so a world saved mid-vault does not leave the pawn `External` for ever: with no montage playing after a load, the move ends on its first tick.

Still open:
- Predicted pawns: `start_warped_move` refuses pawns with `ExternalStep` or `AnimExternalStep`, so a networked vault follows the planned path and a networked door is used at once (ANIM-26, P4m, replicates and predicts warps).
- `gameplay.warped_moves` runs on the main thread, pawn by pawn, not on the job system as movement does; a game with many pawns warping in one tick may want it batched.
- A warped vault's landing is the plan's air point (`Mantle::to`); the drop after it is ordinary falling. A montage whose clip keeps moving after its window moves the pawn on, unwarped, until it ends.
- A blocked approach stops the montage with a fixed 0.1 s blend.

Person check:
- (Delegated, Decision Maker, 2026-11-29: decided as built, reviews/done-sweep/batch31-ruling.md P10.) `gameplay.warped_moves` (between `gameplay.root_motion` and `gameplay.movement`) and `gameplay.warped_starts` (between `gameplay.movement` and `physics.pose_colliders`) are new systems in `GameplayPlugin` with the animation hook's access.
- (Delegated, Decision Maker, 2026-11-29: decided as built, reviews/done-sweep/batch31-ruling.md P10.) `InteractOutcome` gained `Approaching`; nothing outside `euc_gameplay` matches on it exhaustively.
- (Delegated, Decision Maker, 2026-11-29: decided as built, reviews/done-sweep/batch31-ruling.md P10.) `TraversalMontages` and `WarpedMove` are registered for snapshots (`euc_gameplay::TraversalMontages`, `euc_gameplay::WarpedMove`).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 17; its checks decided as built (P10); record `reviews/done-sweep/ANIM-24.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### ANIM-25 Mount and dismount in gameplay

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ANIM-09, ANIM-24 | done |

**Goal.** Filed by ANIM-09. A pawn mounts a mountable entity: an interaction checks the seat is free, plays the rider's mount montage warped to `seat_placement`, then inserts `RiderSeat` and `RiderLean`; while seated the rider's capsule is out of the physics scene (or kinematic) and its movement mode is `External`, and the rider's movement input drives the mount's controller. Dismount removes `RiderSeat`, restores the capsule at a free point beside the mount (a shape cast for space), and plays a dismount montage warped there. A mount that dies or is despawned throws its rider off the same way. The rider's foot IK is off while seated. Generic rigs only.

**Read first.** Module specs: animation "Implementation status" (ANIM-09 mounts, rider lean and warp targets), gameplay-framework "Implementation status" (ANIM-24 warped moves, `MovementMode::External`, GAME-10 interaction, GAME-31 save identity, GAME-48 `det`). This build spec's ANIM-09, ANIM-24 and ANIM-26. `euc_animation/src/mount.rs` (`RiderSeat`, `RiderLean`, `seat_placement`, `anim.mounts`), `ecs.rs` (`placement_of`, `ModelFacing`). `euc_gameplay/src/warped.rs` (`start_warped_move`, `gameplay.warped_moves` and its `end`), `interaction.rs` (`handle`, `run_interaction`), `plugin.rs` (`controllers`, `movement`, the order), `anim.rs` (`anim_params` and foot IK), `save.rs` (`PawnSave`, `capture_save_with`, `restore_save_with`), `damage.rs` (`LifeState`), `tests/movement_strict.rs`. `euc_physics`: the `Collider` sync (a body leaves the scene when its entity loses its `Collider`), `SceneQuery::overlap`, `move_and_slide`.

**Change.** `euc_gameplay` only: a new `src/riding.rs` (components, the `gameplay.riders` system, mount and dismount); `warped.rs` gains two `WarpedMoveKind` variants, excludes the mount's body from a mount or dismount warp, and hands a finished mount or dismount move to `riding.rs`; `interaction.rs` starts a mount on a `Mountable` and leaves riders out of focus and use; `plugin.rs` installs the system and registers the components; `save.rs` gains `PawnSave::riding`; `tests/riding.rs`. No change to `step_movement`, `PawnStep`, `MovementMode` or `CharacterMovement` (so `euc_gameplay_net` is untouched), none to `euc_animation`, physics, ECS, networking or MCP crates. No new crate, crate edge, dependency or setting.

**API.**

```rust
pub const RIDERS: &str = "gameplay.riders";   // after gameplay.controllers, before gameplay.movement
pub struct MountSeat { pub socket: String /* a socket, else a joint, of the mount's skeleton */,
    pub offset: Transform, pub drives: bool, pub lean: Option<SeatLean> }
pub struct SeatLean { pub joints: Vec<(String, f32)> /* the rider's */, pub roll_per_g: f32,
    pub pitch_per_g: f32, pub max_angle: f32, pub ease_s: f32 }
pub struct Mountable { pub seats: Vec<MountSeat>, pub exits: Vec<Vec3> /* mount frame, feet */,
    pub mount_montage: Option<WarpedMontage>, pub dismount_montage: Option<WarpedMontage>,
    pub seat_blend_s: f32 /* 0.2 */ }                                       // Component, on the mount
pub enum RidePhase { Mounting, Seated, Dismounting }
pub struct Riding { pub mount: Entity, pub seat: u8, pub phase: RidePhase, /* state */ } // Component
pub struct Mounted { pub rider: Entity, pub mount: Entity, pub seat: u8 }              // Event
pub struct Dismounted { pub rider: Entity, pub mount: Entity, pub at: WorldPos, pub thrown: bool } // Event
pub enum MountRefusal { NoPawn, Predicted, NotMountable, SeatTaken, NoSeat, Busy }
pub enum DismountRefusal { NotSeated, NoSpace }
pub fn start_mount(world: &mut World, rider: Entity, mount: Entity) -> Result<RidePhase, MountRefusal>;
pub fn request_dismount(world: &mut World, rider: Entity, exit: Option<usize>) -> Result<(), DismountRefusal>;
pub fn dismount_point(world: &World, rider: Entity, mount_frame: &WorldTransform, exit: Vec3) -> Option<WorldPos>;
pub enum WarpedMoveKind { /* ... */ Mount { mount: Entity }, Dismount { mount: Entity } } // new variants
pub struct PawnSave { /* ... */ pub riding: Option<RideSave> }                       // new field
pub struct RideSave { pub mount: EntityGuid, pub seat: u8 }
```

**Steps.**
1. `start_mount`: refuses a rider without `CharacterMovement` and transform, one already riding or warping, a predicted rider or mount (`ExternalStep`, `AnimExternalStep`: ANIM-26), a mount without `Mountable`, graph or pose (`seat_placement` is `None`), and a mount whose seats are all taken. It takes the rider's capsule out of the scene (removes its `Collider`, kept on the `Riding`) and plays the mount montage as a warped move (`WarpedMoveKind::Mount`) to `seat_placement`'s position and entity yaw; without a montage, or when the warp is refused, the rider is seated at once and eases on over `seat_blend_s`.
2. Seating: `Riding` goes `Seated`, `RiderSeat` (and a `RiderLean` when the seat has one and the rider's skeleton has its joints) is inserted, and the rider stays `External`. `Mounted` is sent.
3. `gameplay.riders`, in entity order: a seated driver's `PawnInput` (bar use) is the mount's; a use press while seated asks to dismount; a mount that is gone or `LifeState::Dead` throws the rider off; a rider whose mode is no longer `External` (a respawn) is stood up where it is; a seated rider's `facing_yaw` and velocity follow the seat and the mount; a seated rider without a `RiderSeat` (a loaded save or snapshot) gets one back, snapped.
4. Dismount: the first exit (the asked one first, then the rest in order) where a capsule dropped from the rider's height to the ground beside the mount (`move_and_slide`, free settings) lands where asked and overlaps nothing is the point. `RiderSeat` and `RiderLean` go; the dismount montage warps there (`WarpedMoveKind::Dismount`, the mount's body excluded), and when it ends the capsule comes back where it ended (where it is when that is free, else at the exit point). Without a montage, or when the warp is refused, the rider is put at the point at once. No free exit refuses a request; a throw-off then stands the rider up where it is. `Dismounted` is sent.
5. Interaction: an `Interactable` that is `Mountable` starts a mount on use (`Approaching`, then a second `Interacted` with `Used` or `Refused`; `Used` at once without a montage). Riders focus and use nothing.
6. Saves: a mounting or seated rider saves `riding` (the mount's guid and seat); a dismounting one saves standing at its exit point, falling. A load seats a saved rider on its mount (or stands it up when the mount is not there) and stands up a live rider the save has standing. A save with no rider writes the same bytes as before.
7. Docs: module specs' Implementation status, `progress.md`, this WP's Built paragraph.

**Tests.** `euc_gameplay/tests/riding.rs`: `mount_ride_a_circle_and_dismount_on_both_sides` (the mount turns a circle on the rider's input; dismounts left and right land within 1 cm of their exit points, where the montage ended), `the_rider_never_overlaps_the_mount` (every tick the rider has a collider, it overlaps nothing of the mount), `seated_riders_are_external_with_foot_ik_off`, `a_taken_seat_refuses_a_second_rider`, `despawning_the_mount_throws_the_rider_off`, `a_dead_mount_throws_the_rider_off`, `a_saved_game_with_a_seated_rider_loads_seated`, `a_dismount_with_no_space_is_refused`, `a_mount_without_montages_seats_at_once`, `riding_repeats_across_worker_counts`. Existing movement, warped, interaction, save and animation tests unchanged.

**Settings.** None. The tunings are per mount (`seats`, `exits`, montages, `seat_blend_s`, lean gains), as ANIM-24's are per montage.

**Done when.** `cargo test -p euc_gameplay`; `cargo run -p xtask -- check-plan`; `cargo run -p xtask -- ci`.

**Review.** The rider's capsule is out of the scene from the mount's first tick to the dismount's last, and comes back only where a capsule fits; mount and dismount warps reuse ANIM-24's warped move; systems walk riders in entity order; no platform transcendentals or `from_axis_angle` in `euc_gameplay/src`; predicted riders and mounts are refused, not half-seated; a save without riders is unchanged byte for byte.

**Spec.** [animation.md](../../modules/simulation/animation.md) (mount attachment and rider lean, ANIM-09), [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md).

**Built (review).** See the gameplay framework spec's Implementation status ("mount and dismount"). `euc_gameplay` only: `src/riding.rs` (`gameplay.riders`, `Mountable`, `MountSeat`, `SeatLean`, `Riding`, `RidePhase`, `Mounted`, `Dismounted`, `start_mount`, `request_dismount`, `dismount_point`), `WarpedMoveKind::Mount` and `Dismount` in `warped.rs` (the mount's body left out of the move's collision; a finished move handed to `riding.rs`), the mount branch and the riders' exclusion in `interaction.rs`, the system and two reflected components in `GameplayPlugin`, and `PawnSave::riding` (`RideSave`) in `save.rs`. Tests as listed, in `euc_gameplay/tests/riding.rs`, except `the_rider_never_overlaps_the_mount`, which is a check on every tick of every other test (`run_until`) rather than a test of its own. A mutation that keeps the mount's body in the warp's collision fails six of them. No new crate, crate edge, dependency or setting; `step_movement`, `PawnStep`, `MovementMode` and `CharacterMovement` are unchanged, so `euc_gameplay_net` is untouched; nothing in `euc_animation` changed.

Provisional on: ANIM-09 and ANIM-24 (both `review`); their person checks stand. Predicted riders and mounts are refused, so nothing here waits on ANIM-26 (P4m).

Choices:
- **Out of the scene means no body.** A rider's `Collider` and `RigidBody` are taken off (kept on its `Riding`) from the mount's first tick to the dismount's last, so the physics sync destroys its body: nothing can hit a seated rider and it pushes nothing, including its mount. A kinematic body without a collider would have stayed in the scene for no use. They come back only at a point a standing capsule fits.
- **Mounting and dismounting are ANIM-24 warped moves** with two new kinds, not a parallel mover: the montage, the closed-loop warp, the collision on every tick and the `Blocked` and `Interrupted` ends are the same; the only difference is that the mount's own body is left out of the sweep, since a rider climbs through where its collider is. The seat target is `seat_placement`'s position and the entity yaw under the rider's `ModelFacing`.
- **Mount data lives on the mount** (`Mountable`: seats, exits, both montages, the seat blend, a lean per seat) because a horse and a motorbike differ in where riders sit and how they lean, while the montages must be on the rider's graph by those names. A rider whose skeleton lacks a seat's lean joints sits without a lean.
- **The exit check** drops a standing capsule with `move_and_slide` (free settings) from the rider's height straight down at the exit; the exit is refused when the drop is pushed sideways (the space above is taken) or the landed capsule overlaps anything, the mount included. Exits are tried asked-first, then in order.
- **Input to the mount** is the rider's whole `PawnInput` with use cleared, written after `gameplay.controllers`, so the mount's own `CharacterMovement` steps on it as it would on a player's; a mount needs nothing new. A driver getting off resets the mount's input, so a mount with no controller of its own stops. Use while seated gets off; riders focus and use nothing.
- **Saves** record the seat by the mount's guid (`PawnSave::riding`, skipped when `None`, so a save without riders has the bytes it had and the schema stays 4). A rider saved on its way on loads seated; one on its way off loads standing at its exit point, falling. A load stands up live riders the save has standing before it seats the saved ones. A seated rider found without a `RiderSeat` (a snapshot, where `RiderSeat` is unregistered) is snapped back onto its seat by `gameplay.riders`.
- **Thrown off** is the same dismount from the mount's last transform (kept on `Riding`) when the mount is despawned or `LifeState::Dead`; with no free exit a thrown rider stands up where it is and falls.

Still open:
- Replication: `Riding` and `Mountable` are local; predicted riders and mounts are refused (ANIM-26, P4m; then GAME-72).
- Vehicles: a mount is no `VehicleClass::Mount` and will not be one (`reviews/input10-ruling.md`, B); a vehicle can be `Mountable` today only if its controller reads the driver's `PawnInput`.
- A mount warp stopped short (`Blocked`) puts the capsule back where it stopped, or at the rider's start when that overlaps something; it is not swept back.
- The rider's mount and dismount montages are named on the mount, so every rider that uses a mount needs them in its graph; a per-rider override is not built.
- Between `gameplay.movement` and `anim.mounts` a seated rider's transform is upright at the seat's yaw; `anim.mounts` writes the seat's full rotation later in the tick.
- A mount despawned mid-tick counts one `AnimStats::mount_errors` before `gameplay.riders` throws the rider off on the next tick.
- Person check (delegated, Decision Maker, 2026-11-29): decided as built, reviews/done-sweep/batch32-ruling.md P7. `gameplay.riders` is a new system between `gameplay.controllers` and `gameplay.movement` with the animation hook's access.
- Person check (delegated, Decision Maker, 2026-11-29): decided as built, reviews/done-sweep/batch32-ruling.md P7. `PawnSave` gained a public field (`riding`); a game that builds `PawnSave` by literal must add `riding: None`. `WarpedMoveKind` gained `Mount` and `Dismount`; nothing outside `euc_gameplay` matches on it exhaustively.
- Person check (delegated, Decision Maker, 2026-11-29): decided as built, reviews/done-sweep/batch32-ruling.md P7. `Mountable` and `Riding` are registered for snapshots (`euc_gameplay::Mountable`, `euc_gameplay::Riding`).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 19; its checks decided as built (P7); record `reviews/done-sweep/ANIM-25.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### ANIM-26 Replicated mounts and predicted warps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | ANIM-09, ANIM-20b, ANIM-25 | done |

**Goal.** Filed by ANIM-09. `RiderSeat` and `MotionWarp` are local components: no side replicates them, and `gameplay_net.anim_predict` steps a predicted pawn's graph with `advance_logic`, which applies no warp. Replicate a rider's seat (mount entity, seat, blend) as a snapshot component so remote clients seat riders the server seated; apply a predicted pawn's `MotionWarp` inside the prediction step after `advance_logic` and before the root delta is quantised, with the warp target part of the predicted input so a correction re-simulates the same warp; and keep the lean's eased tilt out of the predicted state (it is cosmetic) or store it, by a decision recorded here.

**Tests.** A networked vault with a warp predicts bit for bit on a clean link and corrects without a pop under loss; a remote client sees a rider seated on the right mount and seat within one snapshot.

**Spec.** [animation.md](../../modules/simulation/animation.md) (prediction and replication; ANIM-09), [prediction-lag-compensation.md](../../modules/networking/prediction-lag-compensation.md).

**Built.** See the module spec's Implementation status ("replicated mounts and predicted warps"). `euc_animation`: `WarpStep`, `WarpTarget::in_frame`, `AnimGraphInstance::advance_logic_warped` and `montage_time_of` (`advance_logic` is the unwarped case, bit for bit). `euc_gameplay_net`: `NetRiderSeat` with `gameplay_net.publish_seats` and `gameplay_net.follow_seats` (new `src/riders.rs`), and `NetMotionWarp` applied in `gameplay_net.anim_predict` (`src/anim.rs`), both registered by `NetAnimPlugin`. No new crate, crate edge, dependency or setting; `euc_gameplay` is unchanged. The animation registry's `schema_hash` moves from `0x504d5543e78ff7a5` to `0xfded86c9d4f17b2b`, so builds before and after refuse each other's `Hello`; the gameplay registry without animation and the class table hash do not move. Tests: `a_remote_client_seats_a_rider_within_one_snapshot` (seated on the client's copy of the mount and the same joint, offset and blend on the frame the first snapshot with the seat arrives, 3 frames after the server seated it on a 30 ms link, within 0.5 mm of the server's rider after the ease, and unseated after a dismount), `a_networked_vault_with_a_warp_predicts_bit_for_bit` (two vaults: every tick after the hand-over equal, no re-simulation, both land within 1 cm and 0.01 rad of their targets; measured 0.4 mm), `a_networked_vault_corrects_without_a_pop_under_loss` (10% loss, 60 ms, a 4.5 cm push mid-warp: equal after the re-simulation but for the ticks between the push and the correction, both vaults land, the drawn pawn's largest frame step no more than the server's largest tick step plus 1 cm), all in `euc_gameplay_net/tests/anim_ride_warp.rs`; `the_logic_step_warps_onto_a_target` (`euc_animation/tests/warp.rs`); mirror round trips and delta sizes; the schema-hash refusal in `tests/delta_bits.rs`. After the #925 review (S2) and the #926 review (C1): the seat systems keep their queries and lists across ticks and look mounts up by binary search; `tests/seat_alloc.rs` counts a steady tick of each at zero allocations.

Choices:
- **The seat is the `RiderSeat`, not `Riding`.** The server publishes whatever seated a networked rider (ANIM-25's `start_mount` or a game's own insert); the seat goes as a socket index into the mount's skeleton (both sides bind the same graph by `net_hash`) or a joint, with the offset and blend raw, so a client resolves it without the mount's `Mountable`. The client waits for the mount and its graph before seating, and skips riders it predicts (ANIM-25 refuses predicted riders).
- **The warp target is predicted state.** `NetMotionWarp` is registered with netcode's history, so a re-simulated tick warps toward the target that tick had and a correction restores the server's. Its target is taken into the frame of the pawn's `NetPawn` at the tick, the frame the next pawn step applies the delta in, on both sides from the same bits. It is kept inactive rather than removed when its window ends: replication removes a tracked component a snapshot does not carry, which deleted the owner's newly predicted warp until the server's caught up (seen in the first run of the clean-link test).
- **Decision: the lean's eased tilt stays out of the predicted state** (and off the wire). It is cosmetic: `anim.mounts` applies it to the rider's evaluated pose after the step, and nothing gameplay, physics or the root delta reads depends on it; each side measures it from the mount's own transform. Predicted riders are refused (ANIM-25), so no predicted pawn carries one, and a client that wants remote riders to lean gives them a `RiderLean` from its own mount data.

Still open:
- Seating a predicted pawn (the owner's input to a predicted mount, a predicted rider's capsule) stays refused by `start_mount`.
- Remote riders get no `RiderLean` from the wire, and their drawn transform between ticks follows ANIM-09's open item.
- A game's local `MotionWarp` on a predicted pawn is still ignored: a game sets `NetMotionWarp` in the prediction list instead. ANIM-24's warped moves refuse predicted pawns as before.
- Under loss, the ticks between a server change and the correction keep their first prediction in the owner's history (netcode corrects from the newest server state); only their record differs, the present is corrected.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-a.md` A2, #925 (`acf1285b`): merged tree = the approved head ab7c234f; the wire read at merge (`p4m-pr925-review.md` §2 to §5); Still open accepted as recorded; record `reviews/done-sweep/ANIM-26.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### ANIM-27 Crowd clip crossfades

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ANIM-11, CHAR-07, CHAR-33 | review |

**Goal.** `PhaseOnly::set_clip` cuts, so a pedestrian that stops to idle or starts to walk pops.
Give the crowd form a crossfade without a graph:
- `PhaseOnly::crossfade_to(clip, phase, time_s)` keeps the outgoing clip, its phase and rate and
  a weight falling linearly from 1 to 0, advanced wherever a phase advances, with
  `drawn_fade(alpha)` beside `drawn_phase(alpha)`;
- a demotion starts no fade, and a promotion drops one, counted;
- a fading crowd body draws the mix of its two clips' palettes. `prepare` blends them on the CPU
  into rows its atlas reserves, and `vs_crowd` reads them as a one-frame clip. Every path draws
  the blend: shadows, maps, cut and skin parts, and the band and switch dissolves;
- `euc_client` carries it from `PhaseOnly` to a new `CrowdClipFade` component.

No WGSL, pipeline, layout or list layout changes, and a frame with no fade is CHAR-33's bit for
bit. Nothing in the engine calls `crossfade_to`: who changes a crowd clip is the spec's Open
question, and it is not decided here. Ruling: `reviews/p5/anim27-expansion-ruling.md` (R1 to
R18).

**Read first.**
- The ruling; `reviews/p5/anim11-ruling.md` (R2, R4, R5); `reviews/p5/anim10-crossfade-weights-ruling.md`
  (Q1); `reviews/p5/char33-expansion-ruling.md` (R11, R14, R16).
- Animation module spec: Implementation status (ANIM-07, ANIM-11), Crowds, Integration points,
  Invariants, Risks and open questions (the PhaseOnly clip question). This build spec's ANIM-11.
- Character-rendering module spec: Implementation status (CHAR-07, CHAR-25, CHAR-33), How it
  works: Crowds, Performance budgets.
- Code:
  - `euc_animation`: `src/lod.rs` (`PhaseOnly`), `src/crowd.rs` (`CrowdStep::run`, `promote`,
    `demote`), `src/ecs.rs` (`AnimStats`), `tests/crowd.rs` (helpers, `crowd_hash`,
    `crossing`, `drawn_phase_runs_between_ticks_and_wraps`);
  - `euc_char_render`:
    - `src/anim_texture.rs` (all of it);
    - `src/crowd.rs`: `CROWD_SKIN_WGSL`'s `crowd_pick`, `VS_CROWD_WGSL`, `Crowds::add_atlas`,
      `set_frame`, `Member`, `member_sphere`, `entry_words`, `push_entry`, `prepare`;
    - `src/feature.rs`: `ExtractedCrowd`, `extract`, `sync_crowds`, `prepare`'s crowd block;
    - `src/casters.rs` (`CrowdMapMember`);
    - `tests/crowds.rs` (rig, `add_bar`, `compare`, `assert_twins`,
      `motion_vectors_follow_the_phase_and_snaps_have_none`), `tests/crowd_shadows.rs` (rig,
      `crowd_bodies_cast_like_their_character_twin`, `a_crowd_only_scene_casts_and_out_of_view_members_too`),
      `tests/crowd_cut_parts.rs` (the checker);
  - `euc_client`: `src/crowd_frames.rs`, `tests/crowd_frames.rs`;
  - `euc_rhi`: `Device::write_texture`, `TextureRegion`.

**Change.**
- `euc_animation`:
  - `src/lod.rs`: `PhaseOnly`'s fade (an inline private field), `crossfade_to`, `fade_clip`,
    `fade_weight`, `drawn_fade`, `DrawnClipFade`; `advance` advances and ends the fade; `set_clip`
    clears it; rustdoc (R3, R4);
  - `src/crowd.rs`: the counts and the drop on promotion; the module doc (R5);
  - `src/ecs.rs`: `AnimStats::crowd_fading` and `crowd_fades_dropped`;
  - `src/lib.rs`: re-export `DrawnClipFade`.
- `euc_char_render`:
  - `src/anim_texture.rs`: `sample_clip_fade` (R6);
  - `src/crowd.rs`:
    - `CROWD_CLIP_FADE_ROWS`, `CrowdFadeFrom`, `CrowdClipFadeStats`;
    - `set_fade_from`, `fade_from`, `clip_fade_stats`;
    - the reserve in `add_atlas` (R7);
    - in `prepare`: the row assignment and blend, the halves, the entry words and last-frame rule,
      and the two-clip sphere (R8, R9);
    - rustdoc of `set_frame` and the module doc;
  - `src/feature.rs`: the extract's `CrowdClipFade`, `sync_crowds`, and the reserved rows'
    `write_texture` in `prepare` (R7, R11);
  - `src/components.rs`: `CrowdClipFade`; one sentence in `CrowdFrame`'s rustdoc;
  - `src/lib.rs`: re-exports and the crate doc's list.
- `euc_client`: `src/crowd_frames.rs`: `write_crowd_frames` writes and removes `CrowdClipFade`;
  the module doc (R11).
- Tests:
  - new: `euc_animation/tests/crowd_clip_fades.rs`, `euc_char_render/tests/crowd_clip_fades.rs`;
  - new functions in `anim_texture.rs`'s and `crowd.rs`'s test modules;
  - new functions appended to `euc_client/tests/crowd_frames.rs`.

  No existing test changes.
- Docs as Step 9 lists.

No `Cargo.toml`, settings file, crate, third-party dependency, golden, baseline or budget row
changes. No WGSL text, pipeline, bind group layout, vertex layout or `CROWD_WORDS` changes.
`euc_rhi`, `euc_renderer`, `euc_geometry`, `euc_lighting`, `euc_materials` and `euc_population` are
not changed.

**API.**

```rust
// euc_animation (lod.rs)
impl PhaseOnly {
    /// Crossfades from the clip it plays to `clip`, played from `phase` at `self.rate`, over
    /// `time_s` seconds (ANIM-27). The outgoing clip keeps its phase, its drawn step and the rate
    /// it had, and its weight falls linearly from 1 to 0; the fade ends the tick after it reaches
    /// 0. Back to the outgoing clip mid-fade, the two swap and the weight becomes 1 − weight
    /// (`phase` is ignored). To a third clip, the oldest is dropped. A `time_s` that is not finite
    /// and above 0 cuts, as `set_clip`. The clip must be on the same skeleton (not checked). Who
    /// calls it is the module spec's Open question; nothing in the engine does.
    pub fn crossfade_to(&mut self, clip: Arc<AnimClip>, phase: f32, time_s: f32);
    pub fn fade_clip(&self) -> Option<&Arc<AnimClip>>;
    /// The outgoing clip's weight after the last advance; 0 with no fade.
    pub fn fade_weight(&self) -> f32;
    /// The outgoing clip as a frame between ticks draws it: its key, its phase the way it played
    /// and its weight, from the last tick (`alpha` 0) to this one (1). `None` with no fade.
    pub fn drawn_fade(&self, alpha: f32) -> Option<DrawnClipFade>;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnClipFade { pub clip_key: u64, pub phase: f32, pub weight: f32 }

pub struct AnimStats {
    // …, then:
    /// PhaseOnly characters with a clip fade after this tick's advance (ANIM-27).
    pub crowd_fading: u32,
    /// Crowd characters given a graph this tick while their PhaseOnly faded; the fade is dropped.
    pub crowd_fades_dropped: u32,
}

// euc_char_render
pub const CROWD_CLIP_FADE_ROWS: u32 = 32;
pub struct CrowdFadeFrom { pub clip: Option<CrowdClip>, pub phase: f32, pub weight: f32 }
pub struct CrowdClipFadeStats { pub fading: u32, pub blended: u32, pub over_rows: u32,
                                pub unbaked: u32, pub reserve_bytes: u64 }
impl Crowds {
    pub fn set_fade_from(&self, id: CrowdId, from: Option<CrowdFadeFrom>) -> Result<(), CharacterError>;
    pub fn fade_from(&self, id: CrowdId) -> Option<CrowdFadeFrom>;
    pub fn clip_fade_stats(&self) -> CrowdClipFadeStats;
}
impl AnimTexture {
    pub fn sample_clip_fade(&self, clip: Option<CrowdClip>, phase: f32,
                            from_clip: Option<CrowdClip>, from_phase: f32, weight: f32,
                            scratch: &mut Vec<[f32; 12]>, out: &mut Vec<[f32; 12]>);
}
/// ECS: the clip a crowd body fades out of, by key (written by `euc_client`).
pub struct CrowdClipFade { pub clip_key: u64, pub phase: f32, pub weight: f32 }
```

If a name or signature must differ to fit the code, change the spelling, not the meaning, and say
so in the PR. Do not use "cross-fade" in new renderer names (CHAR-28 has it).

**Steps.**
1. **The fade** (R3, R4): `PhaseOnly`'s field, `crossfade_to`, `advance`, `set_clip`,
   `drawn_fade` and the accessors. Then the first four tests of
   `euc_animation/tests/crowd_clip_fades.rs`. Run `cargo test -p euc_animation`; every existing
   test must pass unchanged.
2. **The crowd step** (R5): the counters and the drop. Then
   `the_crowd_step_fades_drops_on_promotion_and_demotes_clean` and
   `crowd_fades_are_deterministic_across_worker_counts`.
3. **The blend** (R6): `sample_clip_fade` and its unit test.
4. **The reserve and the rows** (R7, R8): `add_atlas`, the halves, the row assignment, the blend
   in `prepare`, the write, the spheres, the stats, `set_fade_from`. Then the reserve and sphere
   unit tests, `a_fading_body_draws_the_blend_of_its_clips` and
   `fades_over_the_rows_draw_their_frame_s_clip`. If `write_texture` refuses the region, or a
   row past the clip table does not draw, stop (stop 1 or 6).
5. **Motion** (R9): the last-frame rule. Then `motion_vectors_follow_a_clip_fade`.
6. **Every path and every byte** (R12): `clip_fades_leave_every_other_byte_alone`,
   `a_fading_body_casts_its_blend` and `fading_cut_and_skin_parts_keep_their_batches`. Run
   `cargo test -p euc_char_render`.
7. **ECS and glue** (R11): the extract, `sync_crowds`, `write_crowd_frames`. Then
   `crowd_clip_fade_components_drive_the_fade` and the `euc_client` tests.
8. **Checks**: every command under Done when, the web profile runs included.
9. **Docs** (R17, R18):
   - Animation module spec:
     - a new Implementation status paragraph after ANIM-11's: "Built, in review (crowd clip
       crossfades, ANIM-27)", saying what is built, the drop on promotion, the counters, the
       measured numbers, and "who calls `crossfade_to` is the Open question below; nothing in
       the engine does". Provisional on ANIM-11, CHAR-07 and CHAR-33;
     - "Still to do": "Crowd clip crossfades without a graph (ANIM-27), and who chooses a crowd
       character's clip (the Open question below)" becomes "Who chooses a crowd character's clip
       (the Open question below), and crowd clip fades blended in pose space";
     - Crowds: after the sentence on `clip_key` and `drawn_phase`, add "`PhaseOnly::crossfade_to`
       fades from one clip to another without a graph: the outgoing clip keeps its phase and rate
       and its weight falls linearly to 0, a demotion starts no fade and a promotion drops one;
       a renderer reads `drawn_fade` beside `drawn_phase` (ANIM-27)";
     - the Integration points row for character rendering: after `drawn_phase`, add "and
       `drawn_fade`".

     Not the Open question, its lean, Design decisions, Invariants, the Public API sketch, Data
     formats, Performance budgets or the Definition of done boxes.
   - Character-rendering module spec:
     - a new Implementation status paragraph after CHAR-33's: "Done (crowd clip crossfades,
       ANIM-27, in review)". It carries:
       - the reserve, the blend and the rows, with no WGSL, PSO or list change;
       - the measured numbers;
       - R17's person checks and records, including that `vs_crowd`'s three copies were not
         changed and CHAR-33's note on them binds the next WP that changes `vs_crowd`;
       - "Provisional on ANIM-11, CHAR-07 and CHAR-33 (and CHAR-08, CHAR-25, CHAR-26, CHAR-28,
         CHAR-29, CHAR-31, CHAR-32 and CHAR-35), all in review".
     - "Still to do": after "packed-half palettes", add ", crowd clip fades blended in pose space,
       more than 32 fading bodies an atlas a frame".

     Not CHAR-07's, CHAR-33's or any other existing paragraph, the LOD table, Risks and open
     questions, Design decisions, Human review required, Known traps, Invariants, Data formats,
     the Public API sketch or the Definition of done boxes.
   - This build spec: this WP's Status and its `Built` paragraph; "Where the code stands": after
     ANIM-11's sentence, "`PhaseOnly` crossfades from one clip to another over a time, with no
     graph, and crowd bodies draw the blend (ANIM-27, review)".
   - Character-rendering build spec, "Where the code stands": a bullet after CHAR-33's, "Crowd clip
     crossfades (ANIM-27, review): a fading crowd body draws the mix of its two clips' palettes,
     blended once a frame into rows its atlas reserves and read as a one-frame clip; no shader
     change".
   - `progress.md` and `docs/what-to-use.md`, as the ruling's table says.

**Tests.** Generated neutral data only: CHAR-07's bar with its `swing` (key 11) and `lift` (key
22) clips, CHAR-35's checker, animation's `biped` and `biped_cycle` clips, and grey materials. No
names from any game. GPU tests return early with no adapter, and ran on lavapipe here. Fade timing
uses `dt` = 1/64 s and `time_s` = 0.25 s, so the weights are exact binary fractions (16 ticks).

`euc_animation/tests/crowd_clip_fades.rs`:
- `a_crossfade_starts_where_the_clip_was_drawn`. A PhaseOnly on clip A (1.0 s), advanced 10
  ticks, then `crossfade_to(B, 0.4, 0.25)`:
  - at alphas 0, 0.5 and 1, `drawn_fade` is A's key, with the phase bit for bit equal to
    `drawn_phase(alpha)` before the call, and weight 1.0;
  - `drawn_phase` is 0.4 at every alpha, and `clip_key` is B's.
- `crossfade_weights_fall_linearly_and_the_fade_ends`. Each tick n = 1..=16: the weight is exactly
  `1 − n/16`. After tick 16 the fade still exists at weight 0, and after tick 17 `drawn_fade` is
  `None` and `fade_weight()` is 0. On every tick:
  - the outgoing phase equals, bit for bit, the phase of a twin PhaseOnly left on A;
  - the incoming's equals a twin given `set_clip(B, 0.4)` at the same moment.

  After the call, setting `rate` to 2.0 changes only the incoming's advance.
- `drawn_fade_runs_between_ticks`. Across a fade with A's phase passing 1.0: at alpha 0 the
  drawn weight and phase are the last tick's, at alpha 1 this tick's, and in between linear, with
  the phase wrapping the way it played (as `drawn_phase_runs_between_ticks_and_wraps`).
- `crossfade_cases`:
  - a `time_s` of 0, −1, NaN and ∞ leaves the PhaseOnly field for field equal (`phase`, `rate`,
    `clip_key`, `drawn_phase` at 0.5, `drawn_fade`) to a twin given `set_clip`;
  - `set_clip` during a fade clears it;
  - back to A at weight 0.75: B is the outgoing at weight 0.25, both phases are kept, and
    `drawn_fade` and `drawn_phase` describe the same two clips with the weights swapped;
  - to a third clip C at weight 0.5: B (the incoming) is the outgoing at weight 1, and A is gone;
  - to B while playing B: allowed, fading from B at its phase.
- `the_crowd_step_fades_drops_on_promotion_and_demotes_clean`. `CrowdAnim` characters past
  100 m, with a viewer, as `tests/crowd.rs` sets them up:
  - fades started on 5 of them advance under `anim.evaluate` bit for bit as twins advanced by
    hand, and `crowd_fading` is 5 until they end, then 0;
  - a plain `PhaseOnly` (no `CrowdAnim`) fades too;
  - moving a fading one inside 80 m promotes it that tick: `crowd_fades_dropped` is 1, and the
    graph's node phase is the incoming phase (ANIM-11's seek);
  - moving it back past 96 m demotes it once settled, and the new PhaseOnly has no fade.
- `crowd_fades_are_deterministic_across_worker_counts`. ANIM-11's crossing setup
  (`tests/crowd.rs`'s `crossing`, copied), plus every tick the character at index
  `(tick × 7919) mod n` crossfading between two clips over 0.25 s. The per-tick hash includes each
  PhaseOnly's phase, its fade's phase and its weight bits:
  - the hashes are identical on 0, 1, 2 and 4 workers and in deterministic mode;
  - at least 200 fades start and at least one is dropped by a promotion.

`euc_char_render` unit tests (new functions):
- in `anim_texture.rs`: `clip_fade_rows_mix_the_two_samples`. For weights 1.0, 0.75, 0.5 and 0.25
  and three phase pairs, every float of `sample_clip_fade` equals `mix(from, to, 1 − w)` of the
  two `sample_rows` bit for bit. At weight 1 it equals `sample_rows(from_clip, from_phase)` bit
  for bit, and an unknown clip is the bind row on that side, as `sample_rows` has it.
- in `crowd.rs`: `fade_reserve_fits_the_texture_limit`. An atlas of 100 rows reserves 64 (32 a
  half); one of 8,186 reserves 6 (3 a half); one of 8,192 reserves 0.
- in `crowd.rs`: `fade_spheres_hold_both_clips`. For pairs of CHAR-07's clip spheres, the two-clip
  sphere holds each: centre distance plus radius is at most its radius plus 1e-5.

`euc_char_render/tests/crowd_clip_fades.rs` (GPU; CHAR-07's rig and bar, copied):
- `a_fading_body_draws_the_blend_of_its_clips`. A member with frame (`lift`, 0.6) and
  `set_fade_from(swing, 0.3, w)` for w in 1.0, 0.75, 0.5 and 0.25, at facings 0 and 2.2:
  - against a character twin posed with `sample_clip_fade`'s rows (`set_pose_rows`), CHAR-07's
    `assert_twins` (at most 1% and 2/255);
  - at w = 1, the same bound against a plain member drawing (`swing`, 0.3);
  - `clip_fade_stats()` is `{ fading: 1, blended: 1, over_rows: 0, unbaked: 0 }`;
  - the worst share and channel are printed.
- `fades_over_the_rows_draw_their_frame_s_clip`:
  - 34 fading members of one atlas in view: `{ fading: 34, blended: 32, over_rows: 2 }`, and the
    two with the highest ids draw pixels bit-identical to the same frame with their fades
    cleared;
  - an atlas whose rows leave a reserve of 6: 4 faders give `blended: 3, over_rows: 1`;
  - an atlas of 8,192 rows: every fader is over the rows and draws bit-identically to no fade;
  - a fade whose clip is not in the atlas counts in `unbaked` and draws its frame's clip;
  - `reserve_bytes` is the sum of each atlas's reserved rows × joints × 48.
- `motion_vectors_follow_a_clip_fade`. CHAR-07's `still` and `moving` checks:
  - plain `swing` at 0.0, then frame (`lift`, 0.6) with fade (`swing`, 0.2, 1.0): moving, and
    within 2/255 of the motion of a plain `swing` going from 0.0 to 0.2;
  - weight 0.5 next frame: moving;
  - frame (`lift`, 0.65) with no fade after a blended frame (`lift`, 0.62, `swing` at 0.05): moving;
  - a fade to a clip that is neither last frame's clip nor its outgoing (a cut): still;
  - a teleport during a fade: still;
  - a fader over the rows at its fade's first frame: still.
- `clip_fades_leave_every_other_byte_alone`. **First**, CHAR-07's bar and CHAR-35's checker-cut
  mesh, with a skin profile on one member (CHAR-33), in three runs: never faded; faded then
  `None`; faded with weight 0. Each is checked with `r.char.debug_view` `off` and `profile`:
  - the Albedo, Normals, Depth, Emissive, InstanceIds and MotionVectors captures, a renderer
    shadow view and CHAR-25's cascade are bit-identical to the first run's;
  - `batches()`, `stats()` and `shadow_stats()` are equal.

  **Then** two members side by side, A fading at weight 0.5 and B not, against the same frame
  with A not fading:
  - every pixel covered by A in neither run is bit-identical, in every capture;
  - `batches()`, `stats()` and `shadow_stats()` are equal.
- `a_fading_body_casts_its_blend`. `crowd_shadows.rs`'s hook rig: a fader at weight 0.5 against a
  character twin posed with the blend, in the cascade: IoU at least 0.995, depth gap at most
  1e-4. The same with the fader out of every view (a map member only): it casts its blend, with
  the same bounds, and `clip_fade_stats().blended` is 1.
- `fading_cut_and_skin_parts_keep_their_batches`. CHAR-35's checker-cut mesh with a skin profile,
  fading at 0.5:
  - `batches()` are the no-fade run's (`cut` and `skin` included);
  - the cut part keeps 30 to 70% of its pixels;
  - its skin pixels decode `(SKIN_MODEL_ID, family)`.
- `crowd_clip_fade_components_drive_the_fade`. ECS entities with `CrowdCharacter`, `CrowdFrame`
  and `CrowdClipFade`:
  - `fade_from(id)` equals the component, with the key mapped to the atlas's clip;
  - a changed weight follows the next frame;
  - removing the component gives `None` the next frame;
  - a key the atlas lacks gives `clip: None` and counts in `unbaked`.

Appended to `euc_client/tests/crowd_frames.rs` (new functions after the last one; the file's
helpers reused):
- `crowd_clip_fades_follow_phase_only`. An entity with `CrowdCharacter` and a PhaseOnly given
  `crossfade_to`:
  - at `TickAlpha` 0.25 and 1.0, `write_crowd_frames` writes a `CrowdClipFade` equal field for
    field to `drawn_fade(alpha)`;
  - after the fade ends the component is gone;
  - a PhaseOnly without a fade has none;
  - removing the PhaseOnly removes both components;
  - the return value counts `CrowdFrame`s only.
- `a_crowd_crossfade_moves_no_joint_more_than_its_share`. `bake_crowd_atlas` of `walk`
  (`biped_cycle`, 1.0 s, swing 0.6) and `idle` (2.0 s, swing 0.1). A PhaseOnly on `walk` at
  phase 0.25 calls `crossfade_to(idle, 0.0, 0.25)`, then 20 ticks at 1/64 s. Each tick, rows are
  `sample_clip_fade` of the drawn frame and fade at alpha 1:
  - every joint's translation (as `worst_translation` measures it) moves at most
    `max(Δout, Δin) + Δw × |out − in| + 1e-5` m, where `Δout` and `Δin` are the two clips' own
    rows' moves between the same phases, and `|out − in|` is their difference at the tick before;
  - the same run with `set_clip` instead has one tick that moves at least twice the fade's worst
    tick.
  - Both worst ticks are printed.
- `crowd_crossfade_rows_against_a_pose_blend`. At weights 0.25, 0.5 and 0.75 and four walk
  phases, the row blend against animation's pose blend (the outgoing pose `blend_toward` the
  incoming by `1 − w`, written with `write_palette` as `reference` writes it):
  - `worst_translation` at most `FADE_POSE_M`, which is 1.3 × the measured worst, in the
    `BETWEEN_FRAMES_M` pattern;
  - and at most 0.25 × `worst_translation` of the two clips' own rows at the same phases.
  - Both numbers are printed.
- `a_fading_pedestrian_blends_on_the_gpu` (returns early with no adapter). The file's GPU rig: a
  pedestrian past 100 m, crossfaded by test code under `AnimationPlugin` and
  `install_crowd_frames`. During the fade, `Crowds::fade_from` is `Some` and
  `clip_fade_stats().blended` is 1. After it ends, both are back to `None` and 0.

Existing tests: none changes (R15).

**Settings.** None. `cargo run -p xtask -- check-settings` passes unchanged.

**Done when.**
- `cargo test -p euc_animation`: unit tests, `crowd_clip_fades`, `crowd`, `crowd_alloc`, `lod`,
  and every existing test.
- `cargo test -p euc_char_render`: unit tests, `crowd_clip_fades`, `crowds`, `crowd_skin`,
  `crowd_cut_parts`, `crowd_parts`, `crowd_variants`, `crowd_fade`, `crowd_switch`,
  `crowd_impostors`, `crowd_shadows`, `ecs_tiers`, `ecs`, `map_shadows`, and every existing test.
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test crowd_clip_fades --test crowds --test crowd_shadows`
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_client --test crowd_frames`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_client --test crowd_frames --test population_tiers`
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - no existing test function, helper or expectation changed; `euc_client/tests/crowd_frames.rs`
    only gained functions at its end;
  - no `Cargo.toml` or settings file changed;
  - no WGSL constant, pipeline, bind group layout, vertex layout or `CROWD_WORDS` changed;
  - no file changed in `euc_rhi`, `euc_renderer`, `euc_geometry`, `euc_lighting`, `euc_materials`
    or `euc_population`;
  - no golden, baseline, budget row or protected path changed;
  - nothing outside tests calls `crossfade_to`.

**Review.**
- A frame with no fade takes exactly CHAR-33's path: the same words, batches, binds and draws,
  and no texture write.
- `crossfade_to` and `advance` allocate nothing, and the fade lives inline in `PhaseOnly`.
- At weight 1 the blended rows are the outgoing clip's rows exactly, so a fade's first frame does
  not pop.
- Each fading member gets one row a frame, in (mesh, id) order, and the half it writes is not the
  half last frame's motion reads.
- A fading member is culled by the sphere of both its clips.
- No lock is held across `Crowds` and `Characters`. `prepare` allocates nothing per member per
  frame (the two row scratch vectors are kept).
- The Open question's text, its lean, ANIM-D5 and Invariant 7 are unchanged, and no engine code
  chooses a crowd clip.

**Built (review).** As the Change list says, in `euc_animation`, `euc_char_render` and
`euc_client` only. No WGSL text, pipeline, bind group layout, vertex layout or `CROWD_WORDS`
changed, so there is no PSO change and no re-cook; `vs_crowd`'s three pinned copies are left
alone, and CHAR-33's note on them binds the next WP that changes `vs_crowd`. No `Cargo.toml`,
settings file, golden, baseline or budget row changed, and no existing test was edited:
`euc_client/tests/crowd_frames.rs` only gained functions at its end. Nothing outside tests calls
`crossfade_to`, and the Open question on who chooses a crowd clip is untouched.

Provisional on: ANIM-11, CHAR-07 and CHAR-33 (`review`), and through CHAR-33 on CHAR-08,
CHAR-25, CHAR-26, CHAR-28, CHAR-29, CHAR-31, CHAR-32 and CHAR-35 (`review`).

Measured (lavapipe, this container):
- the weights are exactly `1 − n/16` over 16 ticks of 1/64 s, the fade is gone on tick 17, and
  the fade hashes are identical on 0, 1, 2 and 4 workers and in deterministic mode
  (245 fades started over 1,200 ticks, 6 dropped by a promotion);
- per tick, no joint moves more than its share (`max(Δout, Δin) + Δw × |out − in|`); the
  crossfade's worst tick moves a joint 0.0609 m against the cut's 0.7338 m;
- the row blend against animation's pose blend: worst 0.0607 m (`FADE_POSE_M` is 1.3 times
  that), at most 0.102 of the two clips' own difference (stop 10's limit is 0.25);
- a fading body against a character twin posed with the same rows: 0.0000 of covered pixels
  differ, channels by 2 (bound 1% and 2/255); at weight 1 it matches a plain member of the
  outgoing clip within the same bound;
- the cascade: IoU 1.0000 and depth gap 0 against the twin, in view and with the fader out of
  every view;
- the motion of a fade's first frame equals a plain member's of the outgoing clip (0 channels);
- a fading cut skin head keeps 0.500 of its pixels, every one `(SKIN_MODEL_ID, 5)`, and its
  batches are the no-fade run's;
- a fade, a fade then `None`, and a fade at weight 0 leave every capture, the shadow view, the
  cascade, `batches()`, `stats()` and `shadow_stats()` bit for bit as never fading (debug view
  `off` and `profile`); A fading beside B changes none of the pixels A does not cover (993 of A's);
- the reserve is 64 rows an atlas (`joints × 48` bytes a row: 6,144 bytes for the bar's two
  joints), 6 rows for an atlas of 8,186 rows and none for one of 8,192.

Readings inside the ruling:
- Rows go to faders in member id order within each atlas (the members are kept by id), to every
  fader whose form draws a body, before culling, so a culled fader that casts into a map still
  draws its blend there. This is the ruling's fallback to the "(mesh, id) order" line; with one
  mesh an atlas, as every test and the street have, the two are the same.
- A fade whose clip is not in the atlas (`Crowds::clip` gives `None` for an unknown key) counts
  in `unbaked` and draws its frame's clip.
- The blend samples the member's phase as set, not the crowd list's quantised phase word.
- The test atlases add a third clip (`sway`, key 44) for the cut case and a padding clip for the
  reserve cases. `euc_client`'s GPU test adds a two-clip atlas to the file's `Gpu`, whose own
  atlas has one clip.

Still open:
- Person check (VER-23): on a real GPU with real crowd content, a pedestrian crossfading between
  walk and idle (a game's own call) shows no pop and no visible limb shortening mid-fade, at the
  distances crowd bodies draw. The palette mix's measured difference from a pose blend above is
  the number to judge against.
- Person check (VER-20): `bench_crowd_p5` with a tenth of the bodies fading, on a GPU with
  timestamps, against the LOD2 row (≤ 0.20 ms, hard limit 0.40 ms), with the CPU cost of
  `prepare` with 32 fading bodies an atlas beside it; and `bench_phase_only` with no fades and
  with a tenth fading, against the P5 row (0.03 / 0.06 ms). Neither was run here.
- The person checks of ANIM-11, CHAR-07 and CHAR-33, and through CHAR-33 those of CHAR-08,
  CHAR-25, CHAR-26, CHAR-28, CHAR-29, CHAR-31, CHAR-32 and CHAR-35, carry forward.
- Recorded for a person, not decided (R17): a crowd crossfade mixes palettes, not local poses,
  so a large turn between the clips is cut across mid-fade; at most 32 bodies an atlas blend in a
  frame and the rest cut, and the reserve counts in the 32 MB "Animation textures resident" row;
  a promotion mid-fade drops the fade (`AnimStats::crowd_fades_dropped`), so the pose can step by
  the remaining weight; a crossfade to a third clip mid-fade drops the oldest with a step of its
  drawn weight; nothing in the engine calls `crossfade_to`.
- The eucalyptus MCP server did not connect, so the task board was not updated.

**Spec.** [animation.md](../../modules/simulation/animation.md) (Crowds; Open question on PhaseOnly
clips); [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds;
Implementation status: CHAR-07, CHAR-25, CHAR-33).

### ANIM-28 Inertialised motion-matching transitions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ANIM-10 | todo |

**Scope.** Filed by `reviews/p5/anim10-ruling.md` (R2). A matcher's switch keeps one clip
sampled: at the switch it records, per joint, the offset between the pose drawn and the incoming
clip and the offset's velocity, and decays both to zero with a critically damped spring over a
half-life. No outgoing clip is sampled during the transition. `MotionMatchConfig` gains the
half-life; crossfades stay as an option. Gate: no joint turns more in a tick than ANIM-10's
crossfade bound, and a transition costs one clip sample a tick.

**Spec.** [animation.md](../../modules/simulation/animation.md) (Motion matching).

### ANIM-29 Motion matching in graphs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | ANIM-10 | todo |

**Scope.** Filed by `reviews/p5/anim10-ruling.md` (R2). A `MotionMatch` graph node that plays
what a matcher picks inside a state, so motion matching replaces the locomotion sample before
evaluate commits (Tick order), under the graph's crossfades, layers, montages, foot IK, sockets
and mounts. Covers:
- the `.magraph` format and its version, the cook's checks, the content hash and hot reload;
- `seek_node` and the settled rule;
- `bind_net` refusing the node until ANIM-31;
- matched characters at Half and Quarter rates;
- notifies from matched clips.

Gate: a graph with the node and the same goals picks the same clips and times as ANIM-10's
matcher; the matcher's 8-a-tick cap counts graph and component matches together.

**Spec.** [animation.md](../../modules/simulation/animation.md) (Tick order; Motion matching;
What to build 12).

### ANIM-30 The motion database cook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ANIM-10 | todo |

**Scope.** Filed by `reviews/p5/anim10-ruling.md` (R2). The spec's `.mmatch`:
- feature rows quantised to `i16` per dimension over the normalisation;
- the clip table by `crowd_clip_key`;
- room for the learned projection (`f16`, ANIM-14);
- a reader that refuses and never panics.

A cook step builds it from a clip list and a skeleton, and a game loads it instead of building
at start. The format is ruled when this is expanded. Gate: two cooks give the same bytes; a cooked
database answers 1,000 seeded queries with the same rows as the load-time build, or within a
stated quantisation bound; the reader survives the fuzz rule.

**Spec.** [animation.md](../../modules/simulation/animation.md) (Data formats; Integration points,
asset pipeline).

### ANIM-31 Networked and predicted motion matching

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | ANIM-29, ANIM-08 | todo |

**Scope.** Filed by `reviews/p5/anim10-ruling.md` (R2). The spec's mitigation for "Motion matching
vs prediction":
- the owning client and the server search on the same feature row with the same cap and order;
- the chosen clip and time travel in the net state;
- a correction restores the matcher and re-simulates;
- remote clients follow clip and time and never search.

The net state's layout is Human review required. Gate: a predicted matched pawn re-simulates bit
for bit under loss, and its cost stays within `AnimNetState`'s budget row.

**Spec.** [animation.md](../../modules/simulation/animation.md) (Prediction and replication; Risks:
motion matching vs prediction).

### ANIM-32 Motion-matching debug view and tool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | ANIM-10 | todo |

**Scope.** Filed by `reviews/p5/anim10-ruling.md` (R2).
- `anim.debug_view`'s `motion_features` choice, made live: the goal's and the playing row's
  trajectories and foot features as `DebugDraw` lines.
- The `anim.query_motion` tool (`{database, query}` → `{clip, time_s, cost}`) in the `anim_*`
  surface behind `tools`.

Gate: the lines for a fixture character match its features; the tool returns `query`'s hit.

**Spec.** [animation.md](../../modules/simulation/animation.md) (What to build 21; Agent surface).

### ANIM-33 Motion goals from gameplay movement

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ANIM-10 | todo |

**Scope.** Filed by `reviews/p5/anim10-ruling.md` (R2). Gameplay writes a matched pawn's
`MotionGoal` from its movement model: the desired velocity and facing, predicted forward with a
spring, in the model frame, before `anim.evaluate`, so a pawn is matched with no game code. The
crate (gameplay's movement or a bridge) is chosen when this is expanded. Gate: a pawn walking a
seeded path with a fixture database stays within a stated distance of its capsule's trajectory,
and its clips follow its speed changes.

**Spec.** [animation.md](../../modules/simulation/animation.md) (Motion matching; Integration
points, gameplay-framework).

### ANIM-34 Files that hold only animation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ANIM-05 | review |

**Goal.** Filed from engine feedback by a game built on the engine. A `.glb` with joints and clips and no mesh stopped
with "scene has no skin 0", so exporters had to add a skin nothing used.

**Scope.** `Skeleton::from_nodes`, used by `from_scene` for a scene with no skins;
`Skeleton::matched_to` and `AnimClip::from_scene`, which match another file's clips by joint name.

**Tests.** `euc_animation/tests/clip_files.rs`; `a_file_of_only_animation_cooks_and_loads`.

**Done when.** `cargo test -p euc_animation`; `cargo test -p euc_asset_pipeline --lib`;
`cargo run -p xtask -- ci`.

**Review.** A scene with a skin builds the skeleton it built, hash included.

**Spec.** [animation.md](../../modules/simulation/animation.md); ANIM-05.

**Built (review).** As scoped. The importer and the cook already took such files.

### ANIM-35 Arms, spine and head that aim at a target

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ANIM-04, ANIM-19 | review |

**Goal.** Gameplay sets a target and the character aims at it: each arm on its own target, sharing
the turn with the spine, within limits, rising and lowering smoothly. Asked for by a game's
feedback (entry 23): `AimOffset` needs nine authored poses and serves one direction, and nothing
drove it, `LookAt` or `HandIk` from gameplay.

**Read first.** ANIM-04 and ANIM-19 above; `euc_animation/src/ik.rs`, `aim.rs`, `sockets.rs`; the
LOD section of `ecs.rs`.

**Change.** `euc_animation/src/aim_layers.rs` (new), `ecs.rs`, `lib.rs`.

**API.** `AimLayers` (a component) with `ArmAim`, `AimSpine`, `HeadLook` and a `HandIk` hold;
`AimTarget { None, Point, Direction, Entity }`; `ArmLimits`; `AimGrip { barrel, top, muzzle }`;
`ArmAim::weight`, `on_target` and `error`; the system `anim.aim`; `AnimStats::aim_errors`.

**Steps.** 1. Each arm's held direction, limits and easing. 2. The spine's share. 3. The arm solve,
with the muzzle's line through the target. 4. Head and off hand. 5. The system, after
`anim.mounts` and before `anim.sockets`. 6. The animation's own joints put back before the next
evaluate.

**Tests.** `euc_animation/tests/aim.rs`: an arm's line runs through targets all over its reach; two
arms hold two targets; the spine takes its share and no more; an arm stops at its limits or lowers
past them; rising, swinging and lowering never jump; a body that turns leaves the aim where it was;
the head looks and returns; the off hand holds the aimed weapon; bad rigs are refused; the system
follows an entity and a weapon on a socket follows the hand, the same for 1 and 4 workers; a
reduced LOD rate never blends the aim into the animation.

**Settings.** None: the values belong to a character.

**Done when.** The tests above pass; `cargo run -p xtask -- ci`.

**Review.** The arm placed from proportions, not a pose; the restore before evaluate.

**Built (review).** As in the API. Choices:
- **No aiming pose or clip is needed.** The arm is placed from the skeleton's proportions, so any
  rig with an upper arm, a forearm and a hand works, and the arm holds still while the legs run.
- **The direction is held in the world**, so a body that turns under the arm does not drag it.
- **The animation's joints are put back before the next `anim.evaluate`**, because the LOD blend
  starts from the world's `Pose`.
- **Opposite targets.** The spine follows the mean of the raised arms, so two arms aiming to
  opposite sides leave it facing ahead.

Still open:
- `AimOffset` is still the game's to apply, and there is no aim offset graph node.
- Targets are not replicated. A game sets them on each side, from the remote pawn's look or its own
  replicated target.
- An arm does not avoid the body or a wall.
- Person check (goes to the Decision Maker): how an aiming character looks in motion on a skinned
  rig: raising and lowering, a swing between targets, both arms on opposite targets, the outward
  limit, straight up and down, and walking while aiming. The WP is not `done` before it passes.

### ANIM-36 Crowd crossfades a game can call at any time

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | ANIM-27 | review |

**Goal.** Three cases where `PhaseOnly::crossfade_to` (ANIM-27) surprises a game. Filed by
`reviews/engine-feedback-3-ruling.md`, which changes R4 of ANIM-27's own ruling
(`reviews/p5/anim27-expansion-ruling.md`).

**Scope.**
- Asking for the clip already playing does nothing. In ANIM-27 it restarts the clip, so a game that
  asks every tick freezes the body.
- A third clip in the middle of a fade fades out of whichever of the two clips shows more. ANIM-27
  always drops the oldest, which early in a fade is nearly a full cut.
- Going back to the old clip on the tick after a fade ended is a new fade, from the phase asked for.

**Tests.** In `euc_animation/tests/crowd_clip_fades.rs`: the clip already playing, asked for every tick,
advances as if it was not asked for; a third clip at an outgoing weight of 0.75 and of 0.25 fades out
of the clip that shows more each time; going back mid-fade turns the fade round, and going back once
it has ended starts from the phase given.

**Done when.** `cargo test -p euc_animation`; `cargo run -p xtask -- ci`. Then `docs/guide/hordes.md`
drops its warning about calling it only on a change.

**Spec.** [animation.md](../../modules/simulation/animation.md) (Crowds).

**Built (review).** As scoped, in `PhaseOnly::crossfade_to` (`euc_animation/src/lod.rs`).
- The clip already playing is left alone whatever the phase and time, a time that would cut included,
  so asking every tick never freezes the body. `set_clip` restarts it.
- At an equal share a third clip fades out of the clip played, as in ANIM-27.
- `crossfade_cases` no longer asserts that asking for the clip playing fades out of itself.

Ruling: `reviews/engine-feedback-4-ruling.md`.

Still open:
- A game that alternates between two new clips every tick restarts the fade each time.
- When a third clip drops the clip that was fading in, last frame's clip is neither of the two left, so
  a crowd body has no motion from its limbs for one frame.

## Module rules for implementers

1. `evaluate` is pure and allocation-free; hashes match across worker counts.
2. Raycasts for IK are gathered outside evaluation jobs.
3. Game-specific graphs and clips are game content.
