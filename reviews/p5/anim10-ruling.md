# ANIM-10 expansion and scope ruling (Decision Maker, delegated, 2026-12-18)

The stream A implementer asked for the outline ANIM-10 "Motion matching" (P5, XL, depends
ANIM-06, done) to be expanded into a full WP that one agent can build and test in one sitting in
this container, and for a ruling on its scope. `reviews/p5/next-wp-after-wpart15-ruling.md`
("Why not the others") already named ANIM-10 the next pick after CHAR-07, "cut to a database and
query first". Ollie is away, and the standing instruction sends this decision here. Nothing in
this ruling marks an Open section Decided (R15).

Read for this ruling, at the worktree's head bd3bb14f (CHAR-07 on top of WPART-15, NARR-09, BEH-11
and ANIM-11): AGENTS.md; `docs/game-engine/build/README.md` (rules, WP format); the animation build
spec ("Where the code stands", ANIM-06, ANIM-10, ANIM-11, ANIM-14, ANIM-16, ANIM-27, module
rules); the animation module spec (Implementation status, What to build 12, 13, 17 and 21, Tick
order, "Motion matching", "Crowds", the Public API sketch's `MotionDatabase`, Data formats
(`.mmatch`, CVars), Integration points, Performance budgets, Definition of done, Testing, Task
slicing step 9, Invariants, Known traps, Human review required, Evolution path, Risks and open
questions, Design decisions ANIM-D1 to ANIM-D10); `animation.settings.ron`;
`verify/baselines/reference/euc_animation.json`; `progress.md` (row 27 and section 27);
`docs/what-to-use.md`; `reviews/p5/anim11-ruling.md` and `next-wp-after-wpart15-ruling.md`
(format). Code in `euc_animation`: `src/clip.rs` (`AnimClip::sample`, `root_delta`,
`root_delta_span`, `strip_root`, `notifies_crossed`), `src/pose.rs` (`Pose`, `blend_toward`,
`model_transforms`, `write_palette`), `src/skeleton.rs` (`root_motion_joint`, `find`),
`src/graph.rs` (`GraphNode`, `ClipNode`, `BoundGraph`), `src/instance.rs` (crossfades, frozen
poses, `driven`), `src/lod.rs` (`AnimLod`, `AnimLodDistances::lod_at`, `AnimLodPin`,
`PhaseOnly`), `src/ecs.rs` (`AnimationPlugin::install`, `evaluate_system`, `palette_system`,
`AnimStats`, `placement_of`), `src/tick_pose.rs` (`record_poses`), `src/settings.rs`,
`src/error.rs`, `src/fixture.rs`, `src/mclip.rs` (format style), `src/lib.rs`, `Cargo.toml`;
`tests/lod.rs` (`bench_phase_only`), `tests/crowd.rs` (`SimJobs` runs),
`tests/socket_alloc.rs` (the counting allocator); `euc_verify_harness/src/bench.rs`
(`exclusive`, `measure`, `record`, units); `euc_verify/src/perf.rs` (`µs` is a time unit);
`euc_gameplay/src/anim.rs` (root motion is applied to any entity with `RootMotionDelta` and
`RootMotion`).

## What the code has, and the gaps that shape the ruling

1. **Nothing of motion matching exists.** No `MotionDatabase`, query, matcher or feature code.
   The spec's sketch is one line: `MotionDatabase::query(&self, q: &MotionQuery) ->
   Option<MatchHit>` ("clip, time_s, cost"), "Query is allocation-free".
2. **Clips already give everything features need.** `AnimClip::sample` writes local TRS without
   allocating. `root_delta(skeleton, t0, t1)` gives the root's motion between two times in the
   frame at `t0` (translation and yaw), and `root_delta_span` follows a looping clip across its
   end. `strip_root` holds the root as a graph holds a root-motion clip. `Pose::model_transforms`
   gives joint positions in the model frame. `euc_math::det::{sin, cos}` are deterministic.
3. **Transitions.** Graph crossfades blend two poses with `Pose::blend_toward`, and an
   interrupted crossfade fades out of a frozen pose. Nothing in the crate has pose velocities or
   per-joint offsets, which inertialisation needs.
4. **The ECS.** `anim.evaluate` evaluates entities with an `AnimGraphInstance`. `record_poses`
   (at its top) keys on `Pose` and `SkinningPalette`, not on the graph. `anim.palette` writes the
   palette of every entity with a `Pose`, but takes the skeleton from the `AnimGraphInstance`
   and skips entities without one. Gameplay applies `RootMotionDelta` to any entity that has
   `RootMotion`. `AnimationPlugin` anchors `anim.mounts` between `anim.evaluate` and
   `anim.sockets`.
5. **A graph node is not cheap.** A `MotionMatch` node would touch the `.magraph` format and
   `GRAPH_VERSION`, cook checks, the content hash, hot reload, `seek_node`, the settled rule,
   `bind_net` and prediction. That is an L of its own.
6. **The setting exists and is not live.** `anim.motion_queries_per_tick` (Int 0 to 8, default
   8, phase 5, spec "Motion matching") is in the settings file without `live`, and `AnimConfig`
   does not read it. `anim.debug_view` has a phase-5 choice `motion_features` that nothing
   implements. The file has 13 entries, 9 of them live (the build spec's "12 keys" is stale).
7. **The budget row exists.** "Motion query ≤ 30 µs, hard limit 50 µs, `bench_motion_query`" is
   in the spec's table and in `euc_animation.json` with no samples. "Motion queries per tick ≤ 8"
   is a cvar hard cap. The P5 content target is "≥ 10 minutes" of locomotion; v3's trigger is
   "Database over 30 minutes misses the 50 µs query hard limit".
8. **Fixtures.** `fixture::biped_cycle` makes a straight cycle that can travel along +Z, but
   nothing turns, starts or stops. Tests must generate a motion set, and the fixtures can.
9. **Environment.** About 4.9 GB free, lavapipe only, no network for crates. A release build of
   the crate's tests may not fit beside `xtask ci`. ANIM-10 is CPU-only, so nothing here needs a
   GPU.

## Rulings

**R1. Scope.** ANIM-10 becomes an **L** and builds, all inside `euc_animation`:
- **The feature database** (`MotionDatabase`): rows of pose and trajectory features sampled
  from a list of clips at a fixed rate, normalised and weighted per feature group, built at load
  from `AnimClip`s (R3, R4).
- **The search**: an exact nearest neighbour over candidate rows, bounded by two levels of
  axis-aligned boxes, with a brute-force CPU reference it must equal bit for bit (R5).
- **The matcher** (`MotionMatcher`): when to search, the spec's hysteresis (a new match must
  gain 10%, or the one-shot clip is ending), playback of the chosen clip and time, crossfades
  with the graph's frozen-pose rule, and root motion (R6, R7).
- **The goal** (`MotionGoal`): the desired future trajectory a game writes, with one helper
  that extrapolates a steady velocity and turn rate (R8).
- **The ECS hook**: `anim.motion_match`, a system after `anim.evaluate` that plays every matched
  character and searches for at most `anim.motion_queries_per_tick` of them a tick, Full-rate
  characters only. It makes that setting live. `anim.palette` draws matched characters (R9,
  R10).
- **`bench_motion_query`** and a deterministic work-count test (R11).

**R2. Cut and filed (new outlines below).**
- **Inertialised transitions** (per-joint offsets decayed with a critically damped spring, so a
  switch needs no second clip sample): **ANIM-28**. ANIM-10 crossfades.
- **Motion matching in graphs** (a `MotionMatch` graph node that replaces the locomotion sample
  inside a state, as the Tick order says; notifies from matched clips; matched characters under
  LOD rates, foot IK, sockets and mounts): **ANIM-29**. ANIM-10's matched characters have no
  graph.
- **The `.mmatch` cook** (quantised `i16` rows, the clip table, a processor, a cooked database
  equal to the load-time build): **ANIM-30**. ANIM-10 builds at load.
- **Networked and predicted matching** (the spec's "Motion matching vs prediction" mitigation:
  the owning client and the server search on the same feature row with the same cap, remote
  clients follow clip and time): **ANIM-31**. ANIM-10's matched characters are not networked.
- **The `motion_features` debug view and the `anim.query_motion` tool**: **ANIM-32**.
- **Motion goals from gameplay movement** (the desired trajectory from the movement model, so
  a pawn is matched without game code): **ANIM-33**.
- **Not filed**, and listed in the spec's "Still to do":
  - explicit foot-contact flags as features (R3 uses foot positions and velocities instead);
  - matched characters at reduced update rates (they sample every tick; only searching is
    gated by LOD);
  - searching on kernel jobs (at most 8 queries a tick run on the calling thread).

**R3. The features.** `MOTION_FEATURES = 31` `f32` values a row, in this order, every one in the
**character frame at the row's time** (the frame `root_delta` uses: the root's ground position
and yaw at that time, the model's forward +Z):

| Index | Group | Values |
|---|---|---|
| 0..6 | foot positions | left foot, right foot: model-space position after `strip_root` (xyz) |
| 6..12 | foot velocities | left foot, right foot (xyz, m/s) |
| 12..15 | hip velocity | the hips joint (xyz, m/s) |
| 15..17 | past position | where the root was `MOTION_PAST_S` (0.2 s) ago (xz) |
| 17..19 | past facing | the model's forward then, a unit vector (xz) |
| 19..25 | future positions | the root at 0.2, 0.5 and 1.0 s ahead (`MOTION_FUTURE_S`) (xz each) |
| 25..31 | future facings | the model's forward at those times, unit vectors (xz each) |

- **Velocities** are as the world sees them, root motion included: the joint's position one
  sample period earlier (`1 / sample_hz`), placed through the root's motion over that period,
  subtracted from its position now and divided by the period. So a planted foot of a walk reads
  about zero, and the hips of a straight walk read the walk's speed.
- **Past and future points** follow the clip's root motion with `root_delta` and
  `root_delta_span`: through the loop for a looping clip, clamped at 0 and at the end for a
  one-shot. A facing is `(sin yaw, cos yaw)` of the yaw change, with `euc_math::det`.
- Joint names come from the build description (`left_foot`, `right_foot`, `hips`).
- **Rows 0 to 18 are the "current state" half; rows 19 to 30 the "goal" half.** A query takes
  the current-state half from the database row the matcher is playing (R6), not from a live pose,
  and the goal half from a `MotionGoal`.
- **Differences from the spec**, recorded in Implementation status: "foot contacts" are carried
  by foot positions and velocities, not flags; the past has one point (0.2 s).

**R4. The database.**
- `MotionDatabase::build(skeleton, clips, desc)`. Each `MotionClip` is an `Arc<AnimClip>` and
  `looping`. `MotionDbDesc` holds the three joint names, `sample_hz` (default 30, allowed 10 to
  120) and `MotionWeights` (one weight per group of R3, default 1).
- **Rows.** Per clip, in the order given: `frames = max(1, round(duration_s × sample_hz))`. A
  looping clip has rows `f = 0..frames` at `t = f × duration_s / frames`. A one-shot has rows
  `f = 0..=frames`, so its end is a row.
- **Candidates.** Every row of a looping clip. A one-shot row only if `t − 0.2 ≥ 0` and
  `t + 1.0 ≤ duration_s`, so no candidate's trajectory is clamped. Other rows are stored (a
  query reads its current-state half from them) and never returned by a search.
- **Normalisation.** Per dimension, the mean over every row. Per group, one scale: the mean of
  its dimensions' standard deviations over every row, divided by the group's weight. A group
  whose scale is 0 or not finite takes scale 1 (an in-place set has no trajectory). Means and
  deviations are summed in `f64` in row order, then stored as `f32`. Stored rows are normalised,
  so a cost is a plain squared distance. Raw rows are kept too (`features`), for tests and
  ANIM-32.
- **Refused**, with `AnimError::Motion(String)` and no panic, before any row is sampled when the
  counts allow:
  - no clips, or more than `u16::MAX`;
  - a clip for another skeleton (`SkeletonMismatch`);
  - an unknown joint name;
  - `sample_hz` outside 10 to 120, or a weight that is negative or not finite;
  - more than `MAX_MOTION_ROWS` (2^18) rows;
  - no candidate row at all;
  - a feature that comes out not finite.
- **`hash()`**: FNV-1a 64 over the layout, the clip keys (`crowd_clip_key` of each clip, in
  order), `looping` flags, the normalisation and every stored row's bits. Two builds of the same
  input give the same hash.

**R5. The search.**
- **Cost**: the squared Euclidean distance between the normalised query and a normalised row,
  summed in dimension order 0 to 30.
- **The answer** is the candidate with the lowest cost; on equal cost, the lowest row.
  `query_brute` is the reference: every candidate in row order. `query` must return the same row
  and the same cost bits for every query (tested).
- **Bounds.** Candidates in row order are cut into small boxes of 16 and large boxes of 64. Each
  box keeps its per-dimension minimum and maximum. A box's lower bound is the squared distance
  from the query to the box (`q − clamp(q, lo, hi)` per dimension), summed in the same order.
- **The walk**: large boxes in order; skip one whose bound is `≥` the best cost so far; inside,
  small boxes the same way; inside, rows, stopping a row's sum as soon as it is `≥` the best.
  - It is exact. Rounding is monotone, so a bound summed in the same order never exceeds the
    row's cost. Rows are visited in increasing order and only a strictly lower cost replaces the
    best, so nothing skipped could have won.
- `query_with_stats` also counts rows fully costed and boxes tested (`MotionSearchStats`). The
  search allocates nothing.

**R6. When the matcher searches, and when it switches.**
- `MotionMatchConfig` is per-character tuning, like a graph's crossfade times, not an engine
  setting: `search_interval_s` 0.1, `min_gain` 0.10, `end_margin_s` 0.2, `same_clip_window_s`
  0.2, `blend_s` 0.2. The 10% and 0.2 s are the spec's.
- **Need** (`MotionSearchNeed`):
  - `Forced` when the playing clip is a one-shot with less than `end_margin_s` left;
  - `Due` when `search_interval_s` has passed since the last search (a new matcher is due at
    once);
  - `No` otherwise.
- **The query** (`query_for(goal)`): the current-state half of the row nearest the playing time
  (`round` on the clip's rows, wrapped for a looping clip, clamped for a one-shot), and the
  goal's twelve values.
- **The decision** (`decide(query, hit)`), with the current cost `c` the query's cost at that
  row:
  - no hit: `NoCandidate`, keep playing;
  - a hit in the playing clip within `same_clip_window_s` of the playing time (wrap-aware for
    a looping clip): `Keep`;
  - forced: `Switch`, whatever the gain;
  - otherwise `Switch` only when `hit.cost ≤ c × (1 − min_gain)`, else `Keep`.

  `Switch` reports the gain `(c − hit.cost) / c` (1 when `c` is 0 or the current row is not a
  candidate) and whether it was forced. The outline's gate, "no switch for gains under 10%", is
  this rule.
- `search(goal)` is `query_for`, `db.query`, `decide` and the switch, and restarts the interval
  whatever the decision.

**R7. Playback and transitions.**
- The playing clip advances at rate 1. A looping clip wraps. A one-shot holds its last frame
  until a search moves it on.
- **A switch crossfades** over `blend_s`: the outgoing clip keeps advancing, and the incoming
  weight rises linearly from 0 to 1 (`fade_weight`). The pose is the outgoing sample
  `blend_toward` the incoming sample at that weight.
- **A switch during a crossfade** freezes the blended pose and fades out of it, as a graph's
  interrupted crossfade does. A frozen pose has no root motion.
- **Root motion.** With `root_motion` on (`anim.root_motion`), every clip is treated as a
  root-motion clip: samples are `strip_root`ed, and the tick's `RootMotionDelta` is each clip's
  `root_delta_span` over `dt`, its translation and yaw blended by the fade weight. With it off,
  nothing is stripped and the delta is zero.
- After a crossfade ends, the pose is the incoming clip's sample bit for bit.
- Everything is a pure function of the database, the matcher's state, the goal and `dt`. The
  matcher keeps its scratch poses, and a steady step allocates nothing.
- **Notifies from matched clips are not sent** (ANIM-29).

**R8. The goal.**
- `MotionGoal { positions: [[f32; 2]; 3], facings: [[f32; 2]; 3] }`: xz at `MOTION_FUTURE_S`, in
  the matched character's model frame (`placement_of`: its `WorldTransform` turned by
  `ModelFacing`). It is a component a game writes before `anim.evaluate`, in the slot where
  parameter writers already go (`add_system_between(SYNC_OUT, EVALUATE, …)`).
- `MotionGoal::new` normalises the facings: a zero or non-finite facing becomes +Z, and a
  non-finite position becomes 0.
- `MotionGoal::steady(velocity, turn_rate)`: the velocity (model xz, m/s) turning at
  `turn_rate` rad/s about +Y, integrated in fixed 1/60 s steps from the origin, with the facing
  turning from +Z at the same rate. A positive `turn_rate` turns the way a fixture clip's
  positive `turn` does.
- How a game turns its movement into a goal is ANIM-33.

**R9. The ECS hook.**
- **`anim.motion_match`** (`MOTION_MATCH`), installed by `AnimationPlugin`, runs
  `add_system_between(EVALUATE, MOUNTS, …)` with the same access as `anim.mounts`. It runs after
  `anim.evaluate`, so `record_poses` has already kept last tick's pose.
- **Each tick**, every entity with a `MotionMatcher`, in entity order:
  1. An entity that also has an `AnimGraphInstance` is skipped. It is counted in
     `AnimStats::errors`, with `last_error` naming it; its graph runs as before.
  2. **Its rate.** `AnimLodPin` if present, else the viewer distance through
     `config.lod.lod_at`, else Full with no viewer (a server). Only Full may search. Others play
     on.
  3. **Searches.** The due ones (`need() != No`, a `MotionGoal` present, Full) are ordered:
     `Forced` first, then the longest since their last search, then entity bits. The first
     `anim.motion_queries_per_tick` search, and the rest wait. So no character waits forever,
     and the cap is the spec's hard cap (ANIM-D4).
  4. Every matched character then advances by the tick's `dt` and writes its `Pose` and
     `RootMotionDelta`.
- **`AnimStats`** gains `motion_matched`, `motion_queries`, `motion_switches` and
  `motion_queries_deferred`. They are added to the resource `anim.evaluate` inserted that tick,
  not a new one. Matched characters are not counted in `lods`.
- **Drawing.** `palette_system` takes the skeleton from the `MotionMatcher`'s database when the
  entity has no `AnimGraphInstance`. Nothing else in `anim.palette` or `record_poses` changes, so
  matched characters are drawn between ticks (ANIM-16) like any other.
- `anim.evaluate`, `AnimGraphInstance`, the crowd step and the net and prediction code are
  unchanged.

**R10. Settings.**
- **`anim.motion_queries_per_tick` becomes live**: `AnimConfig::motion_queries_per_tick`
  (default 8, clamped 0 to 8; 0 means no searches), in `SETTING_KEYS` and
  `apply_from`; `live: true` in `animation.settings.ron`. Nothing else in its entry changes.
- No key is added. `anim.debug_view`'s `motion_features` choice stays unimplemented (ANIM-32).
- The build spec's settings line becomes "13 keys, 10 live".
  `cargo run -p xtask -- check-settings` must pass.

**R11. The bench and the budget.**
- **`bench_motion_query`** (ignored, in `tests/motion.rs`) builds a generated database of 10
  minutes at 30 Hz (18,000 rows: 300 two-second `biped_locomotion` clips over a seeded spread
  of speeds 0 to 4 m/s, turns of −π to π a clip and swings, half of them looping). It takes 1,000
  seeded queries, each a row's current-state half with a goal from a seeded `steady`. Each sample
  times 100 queries and is recorded per query with `record(.., "µs", ..)`, under
  `exclusive()`, as `euc_animation::bench_motion_query`.
- **This container runs it in debug only, as a smoke**, without `EUC_VERIFY_BENCH_LOG`, so
  nothing is recorded. The baseline file is not changed (its row exists).
- **Person check**, stated in the PR for whoever marks ANIM-10 done: "`bench_motion_query` in
  release on the reference machine, against Motion query (≤ 30 µs, hard limit 50 µs)."
- **The deterministic guard** (`the_bounded_search_prunes`, plain `cargo test`): on a 2-minute
  database built the same way, 500 seeded queries. It asserts the mean fraction of candidate rows
  fully costed at 1.3 × the measured value, and the PR states the measured fraction. A fraction
  over 1/4 is reported in the PR as a budget risk for the person check. It is not a stop.
- **No budget number changes.**

**R12. Crates and files.** `euc_animation` only. No new crate, crate edge, third-party
dependency, golden or baseline.
- New: `src/motion.rs` (features, database, search) and `src/matcher.rs` (`MotionMatcher`,
  `MotionGoal`, the system).
- Changed:
  - `src/ecs.rs`: the install, the palette skeleton fallback, the `AnimStats` fields;
  - `src/settings.rs`: the key;
  - `src/error.rs`: `AnimError::Motion(String)` (no crate outside matches on `AnimError`
    exhaustively; checked);
  - `src/fixture.rs`: `biped_locomotion`;
  - `src/lib.rs`: modules, exports and the crate doc;
  - `Cargo.toml`: one `[[test]] name = "motion_alloc"`, `harness = false`.
- Tests: `tests/motion.rs` and `tests/motion_alloc.rs` are new.
- Not changed: `graph.rs`, `instance.rs`, `lod.rs`, `crowd.rs`, `net.rs`, `predict.rs`,
  `tick_pose.rs`, `pose.rs`, `clip.rs`, and every other crate.

**R13. Docs.** As listed at the end. Motion matching is a tool a game uses directly, so
`docs/what-to-use.md` gains a row. No guide page covers 3D characters, so none is added and the
`make-a-game` skill is unchanged, as ANIM-11 and CHAR-07 did.

**R14. Who reviews what.** Under Ollie's delegation, this ruling stands in for a person on:
- the feature set and its differences from the spec (R3);
- the hysteresis's exact form and the same-clip window (R6);
- the query cap's order (R9);
- making `anim.motion_queries_per_tick` live (R10);
- building the database at load, with no `.mmatch` format yet (R2);
- the outlines ANIM-28 to ANIM-33, and ANIM-14's added dependency.

No budget number, palette layout, `AnimNetState` layout, `evaluate` purity or ACL question is
touched, so nothing under Human review required is decided here.

**R15. Open sections.** Nothing here decides an Open item.
- Neither Open question (52 face channels; who chooses a PhaseOnly clip) is touched.
- The risk "Motion matching vs prediction" keeps its mitigation as written. ANIM-10's matched
  characters are not networked, and ANIM-31 builds the mitigation.

The PR must not edit "Risks and open questions", Design decisions or the Definition of done boxes
(the P5 box names motion matching and stays unticked: graphs, cook and network are still to do).

## The full WP (replaces the ANIM-10 outline in `docs/game-engine/build/simulation/animation.md`)

````markdown
### ANIM-10 Motion matching

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | ANIM-06 | todo |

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

all with the foot joints `foot_l` and `foot_r` and hips `pelvis`, at 30 Hz.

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
    larger of the two clips' own largest per-tick turn, plus 1e-4 rad;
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
````

## Changes to existing WPs in the same PR

- **ANIM-10** itself is replaced by the full WP above, with metadata `| P5 | L | ANIM-06 | todo |`.
  Then `doing`, then `review` with a `Built` paragraph.
- **ANIM-14** (v3, learned projection): Depends on becomes `ANIM-10, ANIM-11, ANIM-30`, since the
  spec puts the learned projection in the `.mmatch` file.

## New outline WPs

Append after ANIM-27 in `docs/game-engine/build/simulation/animation.md`:

````markdown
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
````

## Doc changes in the ANIM-10 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/simulation/animation.md` | ANIM-10 replaced by the full WP (status `doing`, then `review` with `Built`). "Where the code stands": a sentence for the motion-matching core (`MotionDatabase`, exact bounded search, `MotionMatcher` with 10% hysteresis and crossfades, `anim.motion_match` under the per-tick cap; ANIM-10, review); "Missing" drops "motion matching" and names ANIM-28 to ANIM-33; "Settings: 13 keys, 10 live". ANIM-14's Depends on gains ANIM-30. ANIM-28 to ANIM-33 appended after ANIM-27 |
| `docs/game-engine/modules/simulation/animation.md` | Implementation status: "Built, in review (motion matching core, ANIM-10)" with the measured pruning fraction and the differences of Step 9; "Still to do" as Step 9 says; one paragraph in "Motion matching". Not "Risks and open questions", Design decisions, the budget table or the Definition of done boxes |
| `docs/game-engine/modules/simulation/animation.settings.ron` | `anim.motion_queries_per_tick` gains `live: true`. Nothing else |
| `progress.md` | Row 27: append "motion matching's core: a feature database built from clips, an exact bounded search, a matcher with 10% hysteresis and crossfades, and `anim.motion_match` capped by `anim.motion_queries_per_tick` (ANIM-10, review)". Its last cell's "**P5 (v2):** motion matching, crowd LOD, facial" becomes "**P5 (v2):** motion matching in graphs (ANIM-29), inertialised transitions (ANIM-28), the `.mmatch` cook (ANIM-30), networked matching (ANIM-31), crowd LOD, facial". Section 27: a Done bullet saying the same with the pruning fraction; the P5 To do line's "motion matching" becomes the same four WPs plus ANIM-32 and ANIM-33. The roadmap row (line 78) is unchanged |
| `docs/what-to-use.md` | Beside the crowd row, a row: "A 3D character whose locomotion is picked from a large set of clips (motion matching)" → `euc_animation`'s `MotionDatabase`, `MotionMatcher` and `MotionGoal`, played by `anim.motion_match` (ANIM-10) |
| `docs/guide/*`, `.claude/skills/make-a-game/SKILL.md` | Unchanged: no guide page covers 3D characters (as ANIM-11 and CHAR-07 ruled) |

## Stop and report, do not decide

Stop and report it on the board and in the PR, rather than working around it, if:
1. **Code outside R12 must change.** The system cannot be built without changing `graph.rs`,
   `instance.rs`, `tick_pose.rs`, `pose.rs`, `clip.rs`, net or prediction code, or another
   crate. This includes `palette_system` needing more than the skeleton fallback, or
   `record_poses` needing a change.
2. **The search is not exact.** `query` and `query_brute` differ on any query, and the cause is
   not a bug in the bound's order. Do not loosen the test to a tolerance.
3. **The features cannot be computed as R3 defines them** from `root_delta`, `root_delta_span`
   and `strip_root` (for example, a looping clip's past point cannot follow the loop with the
   public API). Report it; do not change `clip.rs`.
4. **Ordering.** `add_system_between(EVALUATE, MOUNTS, …)` is refused, or puts the system
   before `anim.evaluate`'s `record_poses`. Do not move existing systems.
5. **A budget or baseline would change**, or `budgets-sync --check` fails.
6. **An Open question blocks**, or a choice would settle the "Motion matching vs prediction" risk
   (ANIM-31's).
7. **Disk.** Free disk falls under about 3 GB before `xtask ci`. Then report, and run `ci` with
   `--allow-missing deny` only if cargo-deny is the missing piece, and say so. Do not run a
   release build of the bench here.

Report in the PR, but go on, if the pruning fraction is over 1/4 (R11) or a goal-following
window had to grow (Tests).

## Notes for the implementer

- **Order.** Features first. `features_follow_the_definition` is the ground truth for every
  later difference.
- **One arithmetic.** Write `cost` and the box bound as one loop over dimensions 0 to 30 in the
  same order, with the same subtraction and square. That order is what makes the bounded search
  exact, so do not reorder it, vectorise it differently or fold it into a running distance.
- **Fold the weights in.** Stored rows and the normalised query are `(x − mean) / scale` with the
  group weight inside `scale`. A weight of 0 then needs care: such a group contributes nothing,
  so treat a scale of infinity as "this dimension is 0" rather than dividing by 0.
- **The query's current half is a database row**, not the live pose. That keeps the query cheap
  and the same on every machine. During a fade it is the incoming clip's row.
- **Stats merge.** `anim.evaluate` inserts a fresh `AnimStats` each tick; `anim.motion_match`
  runs after it and must add its four counters (and any `errors`) to that resource, not replace
  it.
- **Clip ends.** A one-shot that reaches its end with no search granted (cap or no goal) holds
  its last frame and stays `Forced`. It never wraps.
- **Generated sets.** Build the bench and 2-minute sets from `biped_locomotion` with a seeded
  `euc_math` RNG in the test file. No asset files.
- **Commit and PR.** One commit, `ANIM-10 Motion matching`, on the stream A stack
  (`stream-a-pr-batching-ruling.md`: at most six WPs a batch). The PR's first lines give the R11
  person check and the measured pruning fraction.
- **The board.** If the eucalyptus MCP server does not connect in the container, say so in the
  PR; the reviewer then updates the board.
