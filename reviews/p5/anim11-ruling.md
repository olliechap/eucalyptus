# ANIM-11 expansion ruling (Decision Maker, delegated, 2026-12-18)

Asked by the stream A implementer: expand the outline ANIM-11 "Crowd PhaseOnly LOD" (P5, M,
depends ANIM-07, done) into a full WP of about 2 agent-days, with no game content. Ollie is away;
the standing instruction sends this decision here. Nothing in this ruling marks an Open section
Decided. The Open question in the animation spec ("should PhaseOnly clips be chosen by population
(activity) or by a tiny graph?") stays open: ANIM-11 is built so that either answer fits (R9).

Read for this ruling, at the worktree's `main`: AGENTS.md; `docs/game-engine/build/README.md`
(rules, WP format, review list item 8); the animation build spec (ANIM-07, ANIM-11, ANIM-14,
ANIM-18, ANIM-22, ANIM-23, "Where the code stands"); the animation module spec (LOD policy item
17, Crowds, the budget table, Implementation status, Invariant 7, ANIM-D5, the Open question);
`animation.settings.ron`; character rendering's spec (Crowds, `CrowdRenderBatch`,
`CrowdInstance`, `.manimtex`, the interface request that `euc_char_render` never depends on
`euc_animation`) and CHAR-07 (outline); population's spec (tiers, POP-04, `PopulationMember`,
no edge to animation); `euc_animation` `src/lod.rs`, `src/ecs.rs` (`evaluate_system`),
`src/instance.rs` (`NodeRt`, `advance`, `node_phase`), `src/fixture.rs` (`WALKER_GRAPH`),
`src/settings.rs`, `src/tick_pose.rs`, `tests/lod.rs`; `euc_verify` `budgets.rs` (how a row's
bench name is read) and `perf.rs` (the hard-limit verdict); `verify/baselines/reference/euc_animation.json`;
`verify/gates/engine.ron` (`gate.perf`).

## What the code has, and the gaps that shape the ruling

1. `PhaseOnly { clip, phase, rate }` is advanced each tick by `anim.evaluate`, through
   `entities_with::<PhaseOnly>()` (a fresh `Vec` and a sort every tick) and a `get_mut` per entity.
   Nothing ever turns a crowd character into a graph character or back. A graph character's rate is
   clamped to Quarter (`.min(AnimLod::Quarter)`).
2. There is no public way to set a node's phase. `NodeRt { phase, started, stamp }` is private;
   a blend space samples its members at the space's own phase, so seeking the blend space is
   enough for a speed-synced locomotion state.
3. The fixture walker's default state is a 1D blend space on `speed` whose declared default is
   0.0 (pure idle). A promotion that leaves parameters at their declared defaults would pop a
   walking pedestrian into idle, so the archetype must carry its parameter values.
4. **The bench and the budget rows do not match.** `budgets-sync` reads a row's bench from
   back-quoted `bench_*` names in "How measured". The P7 row (2,000 pedestrians, 0.05 / 0.10 ms)
   names `bench_phase_only`; the P5 row (1,000, 0.03 / 0.06 ms) says "same bench, smaller n", which
   names no bench, so it is not enforced. The baseline `euc_animation::bench_phase_only` carries
   the P7 numbers while the bench runs 1,000 phases over a bare slice, not the system. So today the
   P5 budget is asserted nowhere.
5. `gate.perf` judges a bench's median against the baseline's hard limit whether or not the
   baseline has samples (`perf.rs`, `HardLimitExceeded`). It runs on Nightly and Release, not in
   `xtask ci`.
6. Character rendering's `CrowdInstance { entity, clip: u16, phase, seed, palette }` must be filled
   without a crate edge from `euc_char_render` to `euc_animation`. The `clip: u16` is a row in the
   render side's `.manimtex` atlas, which only the render cook knows.
7. Highest ANIM number in use: ANIM-26. ANIM-27 is the next free number.

## Rulings

**R1. Scope.** ANIM-11 builds, all in `euc_animation`:
- a crowd archetype component, `CrowdAnim`, naming the graph a crowd character gets when promoted,
  the graph node whose phase is the crowd phase, the PhaseOnly clip and rate, and the parameter
  values the graph starts with;
- promotion (PhaseOnly to a graph) and demotion (graph to PhaseOnly) inside `anim.evaluate`, by
  distance to `AnimLodViewer` with hysteresis, by `AnimLodPin`, with a per-tick promotion cap,
  nearest first;
- the seek that makes a promotion not pop (`AnimGraphInstance::seek_node`), and a demotion that
  keeps the phase;
- the plain data the future crowd renderer reads from a PhaseOnly entity (`PhaseOnly::clip_key`,
  `PhaseOnly::drawn_phase`), with no crate edge and no extract system;
- an allocation-free crowd step (cached query and scratch in the system's state), `AnimStats`
  counters for promotions and demotions;
- the P5 budget row enforced: `bench_phase_only` measures the crowd tick as the system runs it, at
  1,000 pedestrians, against 0.03 / 0.06 ms; the P7 row moves to `bench_phase_only_2k` (ANIM-14);
- two live settings.

**R2. Deferred, not in ANIM-11.**
- Character rendering's side (CHAR-07): the `.manimtex` cook, the atlas row table from
  `clip_key` to `CrowdInstance::clip`, `CrowdRenderBatch`, the vertex shader, and the client glue
  that reads `PhaseOnly` in extract and fills `CrowdInstance` (it lives where CHAR-18's
  `CharacterPose` glue lives, `euc_client`, not in either L3 crate). ANIM-11 only adds a sentence
  to CHAR-07's Scope naming the two accessors it will read.
- Which clip a pedestrian plays, and when it changes (population's activity, or a tiny graph):
  the Open question. ANIM-11 takes whatever clip its spawner gives `CrowdAnim` and offers
  `PhaseOnly::set_clip`; it adds no clip-choosing logic (R9).
- Mapping population's `PopTier::Minimal` to "PhaseOnly at any distance": population has no edge
  to animation, so the game's `MemberHooks` (or a later glue WP) inserts
  `AnimLodPin(AnimLod::PhaseOnly)` on a Minimal member. ANIM-11 makes that pin mean what item 17
  says; it does not add the mapping.
- Crossfading a crowd character from one clip to another without a graph: filed as ANIM-27
  (outline, below). `set_clip` cuts.
- 2,000 pedestrians and the P7 row: ANIM-14, which now names `bench_phase_only_2k`.
- Replication: `CrowdAnim` and `PhaseOnly` are local and unregistered. Online crowds are
  client-only cosmetic Minimal-tier members (population spec, "Online modes"); a crowd entity the
  simulation reads is pinned (ANIM-22), which with R5 promotes it.
- The `anim_*` agent surface listing crowd characters, and a debug view for them.

**R3. What "promotion to Full" means.** The spec's Crowds section says "Promotion to Full builds a
graph instance from the archetype default and seeks to `phase`". Read it as promotion to *a graph*:
once it has an `AnimGraphInstance`, the character's rate follows the LOD policy that already exists
(Full, Half or Quarter by distance or pin, never below Quarter). A crowd character promoted at 79 m
therefore runs at Quarter; one promoted by an `AnimLodPin(Full)` or at 5 m runs at Full. The doc
sentence is reworded to say so in the same change (doc list below). This is a reading of a
non-Open design sentence to match what is built, not a new decision.

**R4. The seek.** On the tick a character is promoted, the crowd step builds its instance from
`CrowdAnim` (parameters set and, for an eased float, its eased value set to the same value, so the
graph does not ease from the declared default), seeks `CrowdAnim`'s node to the PhaseOnly phase
*before* this tick's advance, marks that node started, removes `PhaseOnly`, and inserts the
instance and an empty `Pose`. The graph step then evaluates it on the same tick with that tick's
`dt`, on the path every graph character takes (at Full, or as a reduced-rate character's first
turn, which evaluates at once because it has no poses). No special `dt = 0` path. With the
graph's rate for that node equal to the PhaseOnly rate, the promoted pose on the promotion tick is
the PhaseOnly clip sampled at the phase a PhaseOnly twin reaches that tick; with different rates
it differs by at most one tick's worth of the rate difference. Notifies start after the seek point:
a footstep in (old phase, new phase] fires on the promotion tick, none before.

`seek_node` takes a clip node or a 1D or 2D blend space; any other kind is refused with
`AnimError::Graph`. A looping node's phase is taken `rem_euclid(1.0)`; a non-looping node's is
clamped to 0..=1.

**R5. Who is promoted and demoted, and when.** For each entity with `CrowdAnim`, in entity order:
- **Pin first.** `AnimLodPin(AnimLod::PhaseOnly)` keeps it PhaseOnly at any distance (population's
  Minimal, item 17) and demotes a promoted one (when settled, below). Any other pin (Full, Half,
  Quarter) promotes it whatever its distance and never demotes it while the pin stands; the graph
  then runs at the pinned rate as today.
- **No viewer, no pin.** A world without `AnimLodViewer` (a server) promotes and demotes nothing by
  distance: PhaseOnly stays PhaseOnly, a promoted character stays promoted. This keeps ANIM-07's
  "no viewer, every graph at Full" for graph characters without turning a server's crowd into
  1,000 graphs; anything the simulation reads from a crowd character is pinned (ANIM-22).
- **Distance, with hysteresis.** Promote when its distance to the viewer is at most
  `anim.lod_distances_m.quarter` (80 m), so `lod_at` is not `PhaseOnly`. Demote only past
  `quarter + anim.crowd_demote_margin_m` (16 m, so 96 m). 16 m is 20 % of 80 m, population's band.
  No dwell time: the band alone is the rule; a game that flips pins pays for it.
- **Cap, nearest first.** At most `anim.crowd_promotions_per_tick` (8) promotions a tick (pin
  promotions count against it), the nearest first, ties by `Entity::to_bits`; distance is the f64
  `WorldPos::relative_to(..).length()`. The rest wait for a later tick and are counted. Demotions
  are not capped (they free work).
- **Demotion waits until the graph is settled:** every machine in its default state with no
  crossfade, no montage on any slot, not driven (`is_driven`), not predicted, no
  `AnimExternalStep`. A promoted character a game has put in another state stays a graph (at
  Quarter) until it returns; it is counted each tick it waits. The new PhaseOnly takes the node's
  phase plus the time a reduced-rate `AnimLodState` still owes (`pending_dt`), at the PhaseOnly
  rate over the clip's duration, wrapped, so it continues where a full-rate twin would be.
- **Demotion removes** `AnimGraphInstance`, `Pose`, `AnimLodState`, `PreviousPose`,
  `SkinningPalette`, `AnimNotifies`, `RootMotionDelta`, `IkGoals` and `AnimHotReloaded`, and inserts
  `PhaseOnly` (from `CrowdAnim`'s clip and rate). `CrowdAnim` stays on the entity in both forms.
- A `CrowdAnim` entity without `WorldTransform` is never promoted by distance (pins still apply).
  A `CrowdAnim` entity with neither `PhaseOnly` nor an instance gets `crowd.phase_only(0.0)` on its
  first tick; a spawner should insert its own `phase_only(phase)` from the member's seed so crowds
  do not walk in step.
- A `PhaseOnly` without `CrowdAnim` (ANIM-07's form) only advances, as today; it is never
  promoted. A graph character without `CrowdAnim` is never demoted.

Order inside `anim.evaluate`: `record_poses`, the clock, then the crowd step (decide from this
tick's transforms; promote with the pre-advance phase; demote; advance every PhaseOnly that stays),
then hot reloads and the graph step as now. A character promoted this tick is evaluated this tick;
one demoted this tick is advanced from its next tick on. The crowd step runs on the calling
thread: at about 15 ns a character it is not worth jobs, and it then needs no ordering argument.

**R6. What character rendering reads, without a crate edge.** On the ECS entity, read in extract
by the client's glue:
- `PhaseOnly::clip_key() -> u64`, cached at construction and on `set_clip`: FNV-1a 64 (offset
  `0xcbf29ce484222325`, prime `0x100000001b3`, the crate's existing `Fnv`) over the clip's name in
  UTF-8, one `0x00` byte, then the clip's skeleton hash as 8 little-endian bytes. The free function
  `crowd_clip_key(name, skeleton_hash)` computes the same. The render cook, which reads the
  `.mclip` header's `skeleton_hash` and knows the clip's name, computes the same key without linking
  `euc_animation` and maps it to its atlas row (`CrowdInstance::clip`). The formula is documented
  in the module spec's Data formats.
- `PhaseOnly::drawn_phase(alpha: f32) -> f32`: the phase between the last tick and this one at the
  frame's `TickAlpha`, going the way the clip played (the signed step of the last advance, wrapped),
  so a 240 Hz frame rate draws crowd limbs between ticks as ANIM-16 does for graph poses. After
  `set_clip` or a fresh `new`, the step is 0 and `drawn_phase` is `phase`.
- `PhaseOnly::sample_pose(skeleton, out)`: the CPU reference of what the animation texture draws
  (the clip at `phase × duration`, the root held as a graph holds an in-place clip's root). Tests
  use it for the continuity bound; a game without animation textures may use it too.
- `PhaseOnly::clip` becomes private, read through `clip()`, so the cached key cannot go stale;
  `phase` and `rate` stay public fields. `PhaseOnly::new` keeps its signature. Only
  `euc_animation`'s own code and tests use `PhaseOnly` today.

**R7. The budget rows and the bench.** In the module spec's budget table:
- P5 row "PhaseOnly advance, P5 (v2) 1,000 pedestrians": How measured becomes `bench_phase_only`.
- P7 row "PhaseOnly advance, P7 (v3) 2,000 pedestrians": How measured becomes
  `bench_phase_only_2k`. ANIM-14 builds that bench; until then its baseline has no bench, as
  `bench_motion_query` and `bench_server_players` have none today.
- `cargo run -p xtask -- budgets-sync --write` in the same change, so `euc_animation::bench_phase_only`
  carries 0.03 ms / 0.06 ms and a new `euc_animation::bench_phase_only_2k` carries 0.05 / 0.10 ms
  (review list item 8). `verify/baselines/` is a protected path: that diff is a person check
  (below).
- `bench_phase_only` times one `World::run_schedule` of a world with only `AnimationPlugin`
  (deterministic config and executor) and an `AnimLodViewer` at the origin, holding 1,000 crowd
  characters (`CrowdAnim` of the walker, `PhaseOnly`, `WorldTransform`) placed 100 to 299 m out on
  directions spread by index, so all stay PhaseOnly and the distance test runs for each. That is the
  cost a tick of crowd actually adds, which is what the row's "PhaseOnly advance" means for a game.
  It also prints, not records, the same schedule run with no crowd, for the review.
- The gate is `gate.perf` (hard limit on the median). `xtask ci` does not run benches; the WP's
  Done when runs the bench and the gate's judgement once and logs both. A median over 0.06 ms on
  the implementer's machine is a stop-and-report, not a reason to change the row.
- `advance_phase_only` stays public (a game with its own crowd store may use it); it is no longer
  what the bench times.

**R8. Settings.** Two keys, both read by this WP, so both `live: true`:
`anim.crowd_demote_margin_m` (Int 0..=200, default 16, m, section "LOD", spec "Crowds") and
`anim.crowd_promotions_per_tick` (Int 1..=256, default 8, characters, section "Budgets", spec
"Crowds"). `SETTING_KEYS` grows from 7 to 9. No other key. The module's settings become 12 keys,
9 live; the build spec's "Settings: 10 keys, 6 live" line is stale (7 are live today) and is
corrected to the new count.

**R9. The Open question stays open.** ANIM-11 neither has population choose clips nor adds a tiny
graph. `CrowdAnim` holds the clip its spawner chose; `set_clip` lets either answer change it later.
The spec's Open line, its "current lean" and ANIM-D5 are not edited. ANIM-D5 ("PhaseOnly crowds
have no graph instance") is what Invariant 7 enforces, and ANIM-11 keeps it: `CrowdAnim` holds an
`Arc<BoundGraph>`, never an instance, and an instance exists only on a promoted character.

**R10. Size.** M stands. If it runs past M, the split is at R6: ship promotion, demotion, the bench
and settings first, and the three `PhaseOnly` accessors second, in the same WP's second PR.

**Person check (delegated).** The `verify/baselines/reference/euc_animation.json` diff from R7 is a
protected-path change. The Decision Maker checks it at review under the standing delegation: it
must be exactly the two rows above, produced by `budgets-sync --write`, with no samples changed.

## The full WP (replaces the ANIM-11 outline in `docs/game-engine/build/simulation/animation.md`)

````markdown
### ANIM-11 Crowd PhaseOnly LOD

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ANIM-07 | todo |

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

Still open:
- Person check (delegated, Decision Maker, at review): the `verify/baselines/reference/euc_animation.json`
  diff is exactly `bench_phase_only` moved to the P5 row (0.03 / 0.06 ms) and `bench_phase_only_2k`
  added with the P7 row (0.05 / 0.10 ms), written by `budgets-sync --write`, samples unchanged.

**Spec.** [animation.md](../../modules/simulation/animation.md) (Crowds, LOD policy, Performance
budgets; Task slicing step 8).
````

## New outline WP (append after ANIM-26 in the animation build spec)

````markdown
### ANIM-27 Crowd clip crossfades

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | ANIM-11 | todo |

**Scope.** `PhaseOnly::set_clip` cuts from one clip to the next, so a pedestrian that stops to
idle or starts to walk pops on screen. Give the crowd form a crossfade without a graph: the
outgoing clip, its phase and a weight easing to 0 over a time, advanced in the crowd step, with
`drawn_phase` and `clip_key` for both, and a demotion that starts no fade. Character rendering's
`CrowdInstance` must carry the second clip and the weight (a CHAR change to file with it). Who
changes a crowd character's clip (population by activity, or a tiny graph) is the spec's Open
question and is not decided here. Filed by `reviews/p5/anim11-ruling.md` (R2).

**Spec.** [animation.md](../../modules/simulation/animation.md) (Crowds; Open question on PhaseOnly
clips).
````

ANIM-14's Scope becomes: "Learned motion-matching projection, 2,000 PhaseOnly pedestrians
(`bench_phase_only_2k`, the P7 budget row), a 128 Hz server row." Its dependencies are unchanged.

## Doc changes in the ANIM-11 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/simulation/animation.md` | ANIM-11 replaced by the full WP above (status `doing`, then `review` with a `Built` paragraph); "Where the code stands" (crowd promotion and demotion; settings 12 keys, 9 live); ANIM-14 Scope names `bench_phase_only_2k`; ANIM-27 appended |
| `docs/game-engine/modules/simulation/animation.md` | Implementation status paragraph; Still to do; Crowds (R3 wording, band, cap, settled rule, accessors); Data formats (two cvars, `clip_key` formula); Integration row for character rendering; budget table "How measured" cells (R7). Not the Open question, its lean, ANIM-D5 or the Definition of done boxes |
| `docs/game-engine/modules/simulation/animation.settings.ron` | The two keys (R8) |
| `docs/game-engine/build/rendering/character-rendering.md` | One sentence in CHAR-07's Scope (Steps 8) |
| `progress.md` | Row 27 (Animation), the built list |
| `verify/baselines/reference/euc_animation.json` | Through `budgets-sync --write` only; person check above |

No `docs/guide/` page or `make-a-game` skill step describes crowds today, so neither changes.

## Notes for the implementer

- Stop and ask if `run_schedule` of the bench world with no crowd already costs more than 30 µs on
  your machine: the row would then be measuring the scheduler, and the bench boundary needs a new
  ruling rather than a quiet change.
- If the walker's `moves` blend space at `speed` 1.4 does not play `walk` alone (the edge case of
  `speed_sync` at exactly the last point), use a speed at the last point that gives rate 1 and say
  so in the PR; the continuity tests rely on equal rates (R4).
- `AnimLodPin(AnimLod::PhaseOnly)` on a graph character without `CrowdAnim` still runs at Quarter,
  as today. Only `CrowdAnim` gives that pin its item 17 meaning.
