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
  viewer or a pin, and `PhaseOnly` crowds advance a clip phase (ANIM-07, done).
- **Missing:** montages and slots, sockets and retargeting, ACL and `.mclip`, cook processors and
  graph hot reload, `AnimNetState`, motion matching, FABRIK, look-at, hand and full-body IK, physical
  animation, facial weights, warp targets.
  Settings: 10 keys, 6 live.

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
| P3a | L | APIPE-04 | review |

**Goal.** Clip and graph cook processors, a `.mclip` format with notifies stored in the clip, and
graph hot reload in the editor. Keep the pipeline's range quantisation; ACL needs a person's
decision on a C++ binding before it is added.

**Tests.** Error against uncompressed ≤ 0.5 mm per joint on the fixture; golden `.mclip`;
random-bytes robustness; `graph_hot_reload_keeps_state`.

**Done when.** `cargo test -p euc_animation -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Cook deterministic.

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
| P4 | L | ANIM-04 | todo |

**Scope.** Mount and dismount, rider lean, warp targets for vaults and doors, FABRIK chains.

**Spec.** Evolution path v1 (P4).

### ANIM-10 Motion matching

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | ANIM-06 | todo |

**Scope.** Motion database, query and hysteresis. Gate: query budget; no switch for gains under 10%.

**Spec.** Task slicing step 9.

### ANIM-11 Crowd PhaseOnly LOD

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ANIM-07 | todo |

**Scope.** PhaseOnly evaluation for crowds, paired with character rendering's animation textures.

**Spec.** Task slicing step 8.

### ANIM-12 Physical blend and facial weights

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | PHYS-12, CHAR-04 | todo |

**Scope.** Blending between animated and ragdoll poses; facial weights and a viseme map for lipsync.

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
| P7 | L | ANIM-10, ANIM-11 | todo |

**Scope.** Learned motion-matching projection, 2,000 PhaseOnly pedestrians, a 128 Hz server row.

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
| P4 | M | REND-17 | todo |

**Scope.** A skinned character's pose is drawn between its last two tick poses at `TickAlpha`, so limbs
move at the frame rate as the root already does (REND-17): the previous tick's pose rows are kept
for drawn characters and blended in extraction, never in the simulation. A snap of the root snaps
the pose. Tests: a walking character's hand moves every frame at 240 Hz on a 60 Hz tick; alpha 1
draws today's pose bit for bit; no pose row is kept for a character that is not drawn.

**Spec.** This module's spec; renderer spec, Implementation status (REND-17).

### ANIM-17 Skeleton rigs and retarget bakes in the cook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | ANIM-05, ANIM-06 | review |

**Goal.** A `.mskel` reader that applies a `SkeletonRig` (`Skeleton::apply_rig`) to the imported
skeleton, and a clip cook option that bakes a clip for a target skeleton through
`AnimClip::retarget`, so retargeting runs at cook time and the runtime samples only clips made
for its own skeleton. Off the P3b → P4 gate. Today nothing on main outside `euc_animation` calls `AnimClip::retarget`,
`Retarget::new` or `SkeletonRig`, and nothing reads a `.mskel` file. Filed by the ANIM-05 done
ruling (`reviews/done-sweep/batch2-ruling-b.md` B8).

**Spec.** [animation.md](../../modules/simulation/animation.md) (sockets and retargeting, ANIM-05;
clip and graph cooking, ANIM-06).

**Built (review).** See the module spec's Implementation status. `SkeletonRig::read_mskel` and `Skeleton::from_scene_with_mskel` (the skin with the `.mskel` beside it applied; `mskel_path` names it), and `cook_clip_with` with `ClipCookOptions { retarget: Some(RetargetBake { source, rate_hz }) }`, which bakes through `Retarget::new` and `AnimClip::retarget` and cooks the result for the target skeleton (`AnimClip::to_ir` turns the baked clip back into IR). A footstep moves to the target joint in the same humanoid slot. Both live in `euc_animation` beside `cook_clip`: the pipeline cannot depend on animation (animation depends on it), and nothing in the pipeline calls the clip processor yet (it waits for a processor interface, as ANIM-06 notes). Tests: `mskel_applies_to_the_imported_skeleton`, `clip_cook_bakes_a_retargeted_clip`.

### ANIM-18 LOD viewer from the client camera; predicted pawns at Full

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ANIM-07 | review |

**Goal.** The client sets `AnimLodViewer` from the active camera before `anim.evaluate`, and the
locally controlled (predicted) pawn evaluates at Full whatever its distance. Today no engine crate
inserts the viewer, so every character runs at Full; once a client sets it, a predicted pawn beyond
`anim.lod_distances_m.full` would get its root motion every 2nd or 4th tick while the server applies
it every tick, and mispredict. Off the P3b → P4 gate. Filed by the ANIM-07 done ruling
(`reviews/done-sweep/batch3-ruling-b.md` B7).

**Tests.** A client world with the camera 20 m from its predicted pawn keeps that pawn at Full, with
root motion every tick; a remote pawn at the same distance runs at Half.

**Spec.** [animation.md](../../modules/simulation/animation.md) (LOD update rates, ANIM-07).

**Built (review).** `gameplay_net.anim_lod_viewer`, added by `GameplayNetPlugin` on a client before `anim.evaluate`, sets `AnimLodViewer` from the active camera (the first rig, in entity order, following a predicted pawn, else the first `CameraView`; none removes the viewer) and pins predicted characters with a graph at Full, releasing its own pins when they stop being predicted. It works with or without `NetAnimPlugin`, whose owner path pins at Full as before. Test: `a_predicted_pawn_stays_at_full_while_a_remote_as_far_drops_to_half` (a mutant that drops the pin fails it). An offline world sets no viewer: nothing in the engine chooses one there.

### ANIM-19 Socket followers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ANIM-05 | review |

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

**Built (review).** `SocketFollower { attach: SocketAttach::SocketName | SocketAttach::Joint, offset }`, and `anim.sockets` after `anim.evaluate` (writes `TRANSFORM_ACCESS`), on every side; errors count in `AnimStats::socket_errors`. `SocketFollower` is not registered for replication or reflection. Tests: `follower_tracks_socket`, `follower_with_missing_socket_keeps_last_transform_and_counts_an_error`, `followers_hash_the_same_across_worker_counts`, and `effect_follows_animated_socket` in `euc_vfx` with `euc_animation` as a dev-dependency (dev-dependencies are not layer-checked; `layers.ron` is unchanged).

### ANIM-20 Predicted root motion

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | ANIM-08 | todo |

**Goal.** Networked pawns can move by root motion. Their animation state, and the root motion it makes, is predicted with the pawn's movement in the prediction step, so the client and the server apply the same displacement each tick. Until then, `gameplay_net.no_root_motion` drops root motion on every networked pawn (ANIM-08 R2). Filed by ANIM-08 (`reviews/anim08-plan.md` R2).

**Tests.** A root-motion montage on an owned pawn moves it the same on server and client, with no rollbacks on a clean link. Under loss, a correction restores both the pawn and its animation.

**Spec.** [animation.md](../../modules/simulation/animation.md) (root motion, ANIM-08).

### ANIM-21 Evaluate animation after the tick's movement

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ANIM-03 | review |

**Goal.** `anim.evaluate` runs after the tick's movement and physics in every world, so a tick's animation reads that tick's movement. Today `gameplay.anim_params` is anchored only before `anim.evaluate`, and nothing anchors either after movement. In the ANIM-08 test server, the scheduler ran `anim.evaluate` ahead of netcode's pawn step (measured with probe systems). Nothing guarantees that any world's animation reads the tick's own movement. ANIM-08 orders it on a networked server only (`gameplay_net.anim_from_mirrors` after `netcode.server.after`). The owner may move this WP earlier. Filed by ANIM-08.

**Tests.** A schedule test that `gameplay.anim_params` and `anim.evaluate` run after `physics.sync_out` in a world with `GameplayPlugin` and `AnimationPlugin`. A pawn that starts walking on tick T has a non-zero `speed` in the graph that evaluates on tick T.

**Done when.** Every world runs `gameplay.anim_params` and `anim.evaluate` in one order, after `physics.sync_out`. `NetAnimPlugin`'s server anchor (`gameplay_net.anim_from_mirrors` after `netcode.server.after`) is removed, and `the_server_evaluates_after_the_tick_moves` in `euc_gameplay_net` still passes (`reviews/anim08-plan.md` R11).

**Spec.** [animation.md](../../modules/simulation/animation.md), [gameplay-framework.md](../../modules/gameplay/gameplay-framework.md).

**Built (review).** `AnimationPlugin` adds `anim.evaluate` with `add_system_after(physics.sync_out)`, and `GameplayPlugin` adds `gameplay.anim_params` between `physics.sync_out` and `anim.evaluate`. `NetAnimPlugin` puts `gameplay_net.anim_from_mirrors` between `gameplay.anim_params` and `anim.evaluate` on both sides; the server anchor after `netcode.server.after` is removed. A collider posed from a bone at `physics.pose_colliders` reads tick T−1's pose on tick T, on every side (R11). Tests: `animation_runs_after_physics_sync_out` (it fails without the anchors once a system is added between the step and sync out), `a_pawn_that_starts_walking_has_speed_on_that_tick`; `the_server_evaluates_after_the_tick_moves` passes unchanged.

## Module rules for implementers

1. `evaluate` is pure and allocation-free; hashes match across worker counts.
2. Raycasts for IK are gathered outside evaluation jobs.
3. Game-specific graphs and clips are game content.
