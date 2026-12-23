# BEH-11 expansion ruling (Decision Maker, delegated, 2026-12-18)

Asked by the stream A implementer: expand the outline BEH-11 "Utility runtime and civilians" (P5, L,
depends BEH-08, done) into a full WP of about 3 to 4 agent-days, with no game content. Ollie is
away; the standing instruction sends this decision here. Nothing in this ruling marks an Open
section Decided, and no Open question blocks the scope (R13).

Read for this ruling, at the worktree's head 6fc9317a: AGENTS.md; `docs/game-engine/build/README.md`
(rules, WP format); the behaviour build spec (Where the code stands, BEH-01 to BEH-24); the
behaviour module spec (What to build items 3, 16, 17, 18; Utility AI; Tick timeline and budgets;
Perception; API sketch; Data formats; Integration points; Performance budgets; Testing and
acceptance criteria; Task slicing step 10; Invariants; Known traps; Risks and open questions;
Implementation status); `behavior.settings.ron`; `euc_behavior` `src/lib.rs` (`ResponseCurve`),
`runtime.rs`, `hsm.rs`, `asset.rs`, `tree.rs`, `tasks.rs`, `actions.rs`, `scheduler.rs`,
`perception.rs` (`hear`, `remember`), `debug.rs`, `agent_surface.rs`; its tests (`brain.rs`,
`combat.rs`, `perception.rs`, `perceive_alloc.rs`, `fuzz.rs`, `tree.rs`'s `bench_bt_resume`);
`euc_verify_harness::bench`; `euc_verify` `perf.rs` (`judge_benches`);
`verify/baselines/reference/euc_behavior.json`; `engine/layers.ron`; the population spec (tiers,
`CallPolice`, dispatch) and build spec (POP-07); navigation's spec (Crowd, sidewalk graph) and
`euc_nav/src/crowd.rs`; `reviews/p5/anim11-ruling.md` (format, and whether crowd animation touches
this WP: it does not); `progress.md` (row 27, matrix row 30, section 30); `docs/guide/` and the
`make-a-game` skill (no page covers AI).

## What the code has, and the gaps that shape the ruling

1. `ResponseCurve` (linear, logistic, exponential, piecewise) is in `lib.rs`. `eval` clamps to
   [0, 1], maps a non-finite result to 0 and uses `euc_math::det::exp` and `det::pow`, so it is
   already deterministic. It has no serde, no validation, and `Piecewise` is an unbounded `Vec`.
   Nothing else of utility AI exists: no sets, no scorer trait, no selection.
2. A state machine state hosts only a tree (`StateDef::tree`). The brain asset is format version 1
   (RON `version: 1`, cooked bytes `EBRN` + `1`). `tests/brain.rs` checks that changing the version
   byte to 2 is refused.
3. `run_brains` collects every brain into a fresh `Vec`, asks the scheduler, then for each chosen
   brain in order clones its blackboard, actions, runtime, squad blackboard and perception memory,
   runs `think`, and inserts them back. It allocates every tick, so the spec's "Allocations in
   Decide: 0" row is not met today and no test asserts it (only `perceive_alloc` covers Perceive).
   Brains are independent within a tick: a think reads and writes only its own components, and the
   squad blackboard is written only in `ai.squads`.
4. Tasks get a `BrainCtx` with no world access and cannot send events. `BrainActions` has no bark,
   interact or call field. `BrainActions` is built with `..BrainActions::default()` outside the
   crate, so a new field is source-compatible.
5. Perception: a heard gunshot adds 0.6 to the awareness meter, exactly the Alerted threshold, and
   crossing Alerted wakes the brain (`NewHostile`) in the same tick (perceive runs before decide).
   The next tick the meter decays below Alerted. A record lives while its meter or its confidence is
   above 0, and a noise sets confidence to 0.6, which decays over 0.6 × `memory_s`. So a panic keyed
   to "Alerted now" would end after one tick; it has to be held by the memory record (R5).
6. Brains never move pawns. Gameplay's bot controller (L4) steers toward `BrainActions::move_to`,
   and `euc_behavior` (L3) cannot depend on it. Brains do not request navmesh paths. A civilian
   plaza test in this crate therefore needs a test-only walker that stands in for gameplay.
7. The budget row "Utility set, 12 options × 4 considerations" (2 µs target, 5 µs hard limit, per
   set evaluation) already names `bench_utility_12x4`, and the reference baseline already has that
   bench with no samples. No baseline or protected-path change is needed. (Outside this WP:
   `bench_bt_resume` records the time of 1,000 brains per sample, about 0.06 ms, against a
   per-tree row of 1.5 / 4 µs, so `gate.perf` would read it as past its hard limit. The BEH-11 PR
   reports this as an out-of-scope finding and does not change it.)
8. The scheduler charges 2 µs a think by default. The P5 pedestrian mix (200 Full, 350 Reduced
   every 4th tick, 450 Minimal every 15th) is about 318 thinks a tick, about 636 µs against the
   1 ms decide budget. Wakes and combat brains are never skipped.
9. Population names behaviour's `CallPolice` event as an incident source (population spec,
   dispatch; POP-07, outline), but no such event exists and there is no population-to-behaviour
   crate edge yet. BEH-11 defines the event. Consuming it is POP-07's job.

## Rulings

**R1. Scope.** BEH-11 builds, all in `euc_behavior`:
- **Utility sets** as data in the brain asset: options, each with a rank, a weight, up to 8
  considerations and the tree it runs; set-level inertia and top N. They are validated at cook.
- **SoA evaluation**: `UtilityBatch` scores one set for many brains at once. It gathers every
  brain's consideration inputs into one column per consideration, then normalises, applies the curve
  and multiplies column by column. Results are bit-identical to scoring each brain alone.
- **Selection**: dual utility (rank buckets, then weighted random among the top N), with inertia and
  a commitment rule (R4).
- **Hosting**: a state machine state hosts a tree or a utility set. The chosen option runs its tree,
  with aborts and restarts as R5 says.
- **`UtilityScorer`**: game-registered inputs, through the task registry.
- **Threat keys**: the runtime writes the brain's perceived threat into `threat`, `threat_level` and
  `threat_pos` when its layout declares them.
- **The decide system as `Decider`**: passes that batch utility brains by set.
- **A civilian library**: six built-in tasks (`idle`, `wander`, `notice`, `flee`, `cower`,
  `call_police`), the `CallPolice` event, and `examples/civilian.brain.ron`.
- **Brain asset format version 2**, which still loads version 1.
- **Tests**: the civilian plaza gate (1,000 civilians), determinism across worker counts, an
  allocation-free evaluator, and `bench_utility_12x4` against the existing row.

**R2. Deferred, not in BEH-11.**
- *Ambient actions at smart objects* (sit, use): smart objects are BEH-12. Its Scope gains one
  sentence (doc changes).
- *Full AI LOD per tier* (Minimal runs "HSM only, scripted motion", Reduced runs no EQS): BEH-13.
  In BEH-11, Minimal and Reduced brains run their whole asset on the scheduler's intervals, as every
  brain does today. The Implementation status says so.
- *Decide without allocation* (the spec's 0-allocation row for Decide; finding 3): new **BEH-25**.
  BEH-11's own evaluator allocates nothing once warm, and a test checks it. The `Decider`'s
  per-brain clones stay as `run_brains` has them. BEH-13's Depends on gains BEH-25.
- *Utility in traces, inspection and the `ai_*` tools*, and the spec's civilian plaza trace golden:
  new **BEH-26**. Adding fields to `ai_inspect` or `ai_trace` output changes their schema, which
  needs a tool version bump under engine-mcp's rule 5 and `xtask surface-check`. BEH-11 changes no
  tool schema. It only makes `inspect_brain`'s existing `tree` and `running` fields show the current
  option's tree, which keeps the same shape.
- *Conversation pairs*: new **BEH-27**. It needs a pairing coordinator and `BrainActions::bark`.
- *Brains that request paths* (wander and flee goals on the navmesh and sidewalk graph, `move_to`
  through `PathRequests` and `Crowd`): new **BEH-28**. BEH-11's goals are straight-line points,
  tested on an open plaza.
- *Reacting to vehicles* (dodge): new **BEH-29**. It needs moving vehicles in perception, which
  depends on traffic (POP-02).
- *Decide on worker threads*: BEH-13 (its P7-mix row is measured on 14 workers). BEH-11's decide
  stays serial.
- *WASM-bridged scorers*: scripting's module. The `UtilityScorer` trait here is the ABI it bridges.

**R3. Scoring.** For each option *i* with considerations *j* in declared order:
- **Input** *x* (f32), by `UtilityInput`:
  - `Key(name)`: a Bool, I32, U32, F32 or Entity key, read through `BbDyn::as_f64` (an entity
    counts as 1 when set).
  - `DistanceTo(name)`: the flat (x, z) distance in metres from the brain's position to a Pos key.
  - `ThreatAwareness`: 0 to 3, the awareness of the brain's most threatening perception record at
    any level (`most_threatening(Unaware)`), or 0 when it has none.
  - `ThreatDistance`: the flat distance to that record's `last_pos`.
  - `TicksSinceChosen`: ticks since this option last started.
  - `Scorer(name)`: a registered `UtilityScorer`'s return value.
- **Missing input.** An input is missing when it has no value: no position, no record, an option
  never chosen, or a non-finite scorer value. The consideration's score is then its `missing`
  value, a number in [0, 1], and the curve is not applied.
- **Normalise.** `x' = clamp((x − lo) / (hi − lo), 0, 1)` with `range: (lo, hi)`, where `lo < hi`.
- **Consideration score.** `c = curve.eval(x')`, which is in [0, 1].
- **Compensation**, applied to each consideration before the product (Dave Mark's "Infinite Axis"
  form, which the spec cites): `c' = c + (1 − c) × m × c`, with `m = 1 − 1/n` computed once per
  option at cook, where *n* is the option's consideration count. The spec writes the formula with
  `score`; BEH-11 reads `score` as each consideration's score, and the spec's Utility AI paragraph
  is clarified to say so. This is a reading of Decided design text, not an Open question.
- **Option score** `s = weight × Π c'`, multiplied in declared order starting from 1.0, so it is in
  [0, weight] ⊆ [0, 1]. An option with no considerations scores its weight.
- The f32 operations happen in exactly this order in both the batch and the single-brain path.
  There is no FMA, no reassociation and no platform transcendental (curves use `det`). The batch is
  laid out so each stage is a loop over one column with no per-lane branch on the curve kind:
  `ResponseCurve::eval_column` matches the variant once per column.

**R4. Selection** (`UtilitySet::select`, per brain, after scoring):
1. If an option is current, its score is multiplied by `1 + inertia` (default 0.1, the spec's
   "+10%").
2. The bucket is the highest `rank` among options with a score above 0. If none scores above 0,
   there is no choice: the current option's tree is aborted and nothing runs.
3. The candidates are that bucket's options with a score above 0, ordered by score descending, then
   by option index ascending, cut to the first `top_n` (default 1).
4. **Commitment (the momentum rule).** If the current option's tree is still running and it is a
   candidate, it stays, with no draw.
5. Otherwise one candidate is the choice. If there are two or more, one draw `u = rng.f32() × Σ
   scores` is walked through the candidates in their order and the first whose running sum exceeds
   `u` is chosen (the last if rounding leaves none). The rng is the brain's own stream.
6. A choice that differs from the current option, or equals it after its tree finished, *starts*:
   the old tree is aborted if it was running, the chosen tree's state is reset, and
   `last_chosen[option] = tick`. A kept option does not restart and keeps its `last_chosen`.
   `select` returns `Option<UtilityPick { option, start }>`. Every call also copies this think's
   scores (inertia included) into `UtilityState::last_scores`, for BEH-26.

**R5. Hosting, threat keys and the decide passes.**
- `StateDef` gains `utility: Option<String>`. A state may host a tree or a utility set, not both;
  cook refuses both. The deepest active state that hosts either one runs it (`Hsm::running_host`).
  `Hsm::running_tree` keeps its signature and returns `Some` only when that deepest host is a tree.
- While a utility state is active, each think scores, selects (R4) and ticks the chosen option's
  tree. When that tree finishes, the result becomes the state's `state_status`, so `TreeDone`
  transitions work from utility states. Leaving the state aborts the running option tree and clears
  `current`. `last_chosen` is kept for the brain's life.
- **Threat keys** (consts `KEY_THREAT = "threat"` (Entity), `KEY_THREAT_LEVEL = "threat_level"`
  (I32), `KEY_THREAT_POS = "threat_pos"` (Pos)). When the brain's layout declares them, `think`
  writes them from its own `PerceptionMemory` before it takes the tick's changes, so transitions and
  observer aborts see them the same think:
  - The record is `most_threatening(Unaware)`.
  - `threat` is its target, or none.
  - `threat_level` is its awareness as 0 to 3, or 0 when there is no record.
  - `threat_pos` is its `last_pos`, and is left as it was when there is no record.
  
  This is how `ai.squads` already writes `squad_*` keys. A layout that declares one of these names
  with another type is refused at cook. Because a record outlives "Alerted now" (finding 5), a panic
  state enters on `threat_level >= 2` and leaves on `threat` NotSet.
- **`Decider`** (a struct with `run(&mut self, world)`, kept by `BehaviorPlugin` as `Perceiver` is;
  the system name `ai.decide` and its chain do not change; `run_brains(world)` stays public and runs
  a fresh one):
  - **Pass 1**, in the scheduler's order: load each chosen brain's parts, write the threat keys and
    take any state machine transition.
  - **Pass 2**, for brains whose active host is a utility set, grouped by (`BrainAssetId`, set
    index) in that sorted order: one `UtilityBatch::score` per group, then `select` per brain.
  - **Pass 3**, in the scheduler's order: run each brain's tree, send `CallPolice` (R7), write the
    parts back and record traces.
  
  Since brains are independent within a tick (finding 3), the passes change nothing for a brain
  without a utility set; a digest test pins this against the base commit.
- `think` (one brain, signature unchanged) runs the same steps with a batch of one. That it equals
  the batched path is tested at the batch level, bit for bit.

**R6. Budgets, LOD and time slicing.**
- A brain's utility set is scored only when the brain thinks. The scheduler's intervals, phase
  offsets, wakes and decide budget are unchanged, and so is its cost model (`think_cost_us` per
  asset, 2 µs by default).
- No separate slicing is needed: a set of at most 32 options × 8 considerations is bounded, and a
  12 × 4 set is budgeted at ≤ 2 µs.
- Per-tier limits are BEH-13 (R2).
- The evaluator (`UtilityBatch::score` and `UtilitySet::select`) allocates nothing once warm: its
  columns keep their capacity, and views come from a closure, not a `Vec` of views.
- Decide as a whole still allocates as `run_brains` does today (BEH-25).

**R7. The civilian library.**
- **Tasks**, registered in `BtTaskRegistry::default()`. Each writes only `BrainActions` and
  blackboard keys, and reads only perception, the blackboard and its own position:
  - `idle { min_ticks, max_ticks }`: stops (no move, no sprint, no crouch) for a number of ticks
    drawn once, then succeeds.
  - `wander { home: Pos key, radius_m, arrive_m }`: draws a point uniformly over the disc of
    `radius_m` around `home`, using `det::sin` and `det::cos` and two draws. It keeps the offset as
    two f32 in the node's 8-byte scratch and walks there (no sprint). It succeeds on `Reached` and
    fails on `Blocked`.
  - `notice { ticks }`: stands and looks at the threat record's `last_pos` for `ticks`, then
    succeeds. With no record it succeeds at once.
  - `flee { distance_m, safe_m }`: each think, `move_to` is the brain's position plus `distance_m`
    along the flat direction away from the threat record's `last_pos`, with sprint on. A degenerate
    direction (under 0.1 m) is drawn from the rng. It succeeds when the flat distance to `last_pos`
    is at least `safe_m` or when there is no record. It fails with no position.
  - `cower { ticks }`: stops, crouches and looks at `last_pos` for `ticks`, then succeeds. Its abort
    clears crouch and look.
  - `call_police`: stops and sets `BrainActions::call_police` for one think, then clears it and
    succeeds.
- **`CallPolice { caller, at, suspect: Option<Entity>, seen_at: Option<WorldPos>, tick }`**
  (`Event`): pass 3 sends one when a think turns `call_police` on (it was off before the think).
  `at` is the caller's position. `suspect` and `seen_at` come from the caller's own most
  threatening record, so the event carries only what the caller perceived. Gameplay ignores the
  flag, and population reads the event later (POP-07).
- **`examples/civilian.brain.ron`** (`example_civilian`, version 2), the engine's neutral example.
  Its text is binding, below. It has two states:
  - `calm` hosts `ambient`: `idle` and `wander` at rank 0, and `notice` at rank 1 when Suspicious.
  - `panic` hosts `react`: `flee` and `cower` at rank 1 by threat distance, and `call` (a 3,600-tick
    cooldown through `TicksSinceChosen`) and `watch` at rank 0, once 70 m or more from the threat.
  
  `calm` goes to `panic` at `threat_level >= 2`; `panic` goes back to `calm` when `threat` is NotSet.

**R8. Brain asset format version 2.**
- `BRAIN_FORMAT_VERSION` becomes 2.
- `BrainAssetDef` gains `utility: Vec<(String, UtilitySetDef)>` (serde default).
- Cook accepts RON version 1, which may not use `utility` or `StateDef::utility`, and version 2.
- Cooked bytes:
  - Version 2 adds a `u16` utility index to each state record after `initial` (`u16::MAX` for
    none), and a utility section after the machine. The section holds each set's name, inertia,
    top N and options, and each option's name, tree index, rank, weight and considerations. A
    consideration is stored as its input tag and its key or scorer by name (rebound on load, as
    trees rebind tasks), `lo`, `hi`, `missing` and the curve (a tag and f32 bits, with at most 8
    piecewise points).
  - `from_bytes` reads version 1 and version 2 and refuses any other version. Any bytes give an
    asset or an error, never a panic.
- The existing examples stay at `version: 1`.
- `tests/brain.rs`'s refusal check moves from byte value 2 to 3, an unknown version. The intent,
  "another version is refused", is kept, not weakened. A new check loads a version 1 cooked brain
  captured as hex on the base commit.

**R9. Crate, API names and layers.**
- Code: `euc_behavior` only, in new `src/utility.rs` and `src/civilian.rs` plus edits listed in
  the WP.
- No new crate, no crate edge and no third-party dependency. `serde` is already a dependency, and
  `ResponseCurve` gains `Serialize` and `Deserialize`. `engine/layers.ron` is unchanged.
- No change outside `euc_behavior` except docs. If a crate outside it matches `BrainActions`
  exhaustively, adding `..` there is the only allowed change.
- The API names in the WP are binding.
- `UtilityScorer::score` takes `&UtilityView<'_>`, a read-only view (entity, tick, blackboard,
  perception memory, position, the brain's `UtilityState`), not the spec sketch's `&BrainCtx`.
  `BrainCtx` holds `&mut` blackboard, actions and rng, and the spec requires a scorer to be pure.
  The spec's API sketch is updated to match.

**R10. Settings.** None added, and none changes `live`. Inertia, top N, ranks, weights, ranges and
curves are utility set data in the brain asset (spec, Data formats: "Utility set asset ... inertia"),
and the civilian task parameters are tree data, as `wait` and `engage`'s are.
`ai.lod_distances_m.*` stay not live (BEH-13). `check-settings` must pass unchanged.

**R11. Tests and the plaza gate.** These are in the WP. The plaza is the spec's civilian plaza test:
the P5 pedestrian mix of 1,000 civilians, a gunshot at the centre, the spec's ≥ 95% within 60 m
reacting within 0.5 s, and zero running toward the shot.
- The test asserts 100%, stricter than the spec, because hearing is deterministic and everyone
  within 60 m hears. A miss between 95% and 100% is a stop-and-report: it means a wake or
  transition bug, not noise.
- Determinism runs with no `SimJobs` resource and with `SimJobs` of 0, 4 and 14 workers, the
  spec's "1/4/14 workers" read on today's pool.

**R12. Bench and budget.**
- `bench_utility_12x4` times `UtilityBatch::score` plus `select` for 1,000 brains on one 12 × 4
  set. Each sample is recorded twice:
  - under `euc_behavior::bench_utility_12x4_batch` in ms (no budget row, so the perf gate gives
    it no verdict);
  - under `euc_behavior::bench_utility_12x4` in µs per brain (the batch's ms × 1000 / 1000, which
    is the same number). The row judges this one.
- The gate is `gate.perf` on the existing row: 2 µs target, 5 µs hard limit. The baseline file
  does not change.
- A median over 5 µs on the implementer's machine is a stop-and-report, not a reason to change the
  row.

**R13. Open questions.** The behaviour spec's "Risks and open questions" holds risks and two Decided
items. None bears on utility or civilians, so no reading is needed to leave anything open. The
compensation-factor reading (R3) and the `UtilityScorer` view (R9) clarify Decided design text. The
animation spec's Open question (who chooses PhaseOnly clips) is untouched: BEH-11 writes no
animation data, and a civilian's crouch reaches animation through gameplay as a player's does.

**R14. Size.** L stands, about 3 to 4 agent-days. If it runs past L, split it at R7 into two PRs on
the same WP:
- **PR 1**: the utility runtime, asset version 2, the batch, selection, hosting, `Decider`, the
  utility tests, the alloc test and the bench.
- **PR 2**: the civilian tasks, `CallPolice`, the threat keys, the example brain and the plaza tests.

The WP goes to `review` only after PR 2.

No person check is needed: no protected path, setting, budget or baseline changes.

## The full WP (replaces the BEH-11 outline in `docs/game-engine/build/game-ai/behavior.md`)

````markdown
### BEH-11 Utility runtime and civilians

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | BEH-08 | todo |

**Goal.** A brain state can host a utility set as well as a tree. Considerations go through response
curves and are scored SoA across every brain sharing the set, the same bits as one at a time. Dual
utility picks an option with inertia and commitment, and the option runs a tree. A neutral
civilian brain (wander, idle, notice, flee, cower, call police) passes the spec's civilian plaza
test: 1,000 civilians in the P5 mix, a gunshot at the centre, everyone within 60 m fleeing or
cowering within 0.5 s, nobody moving toward the shot, deterministic at any worker count. The
evaluator allocates nothing once warm, and `bench_utility_12x4` is judged against the 2 / 5 µs
row. Ruling: `reviews/p5/beh11-ruling.md` (R1 to R14).

**Read first.** `reviews/p5/beh11-ruling.md`. Module spec: What to build items 3, 16 and 18;
"Utility AI"; "Tick timeline and budgets"; "Perception" (hearing, awareness, memory); the API
sketch (`UtilityScorer`, `ResponseCurve`, `UtilitySet`, `BrainActions`); Data formats (brain
asset, utility set asset); Performance budgets (the utility and allocation rows); Testing and
acceptance criteria (civilian plaza); Task slicing step 10; Invariants; Known traps (unclamped
curves). Code: `euc_behavior` `src/lib.rs` (`ResponseCurve`), `src/runtime.rs` (`think`,
`run_brains`, `BehaviorPlugin`), `src/hsm.rs`, `src/asset.rs`, `src/tree.rs` (`BrainCtx`,
`BtTaskRegistry`, `BtRunner`), `src/tasks.rs`, `src/actions.rs`, `src/scheduler.rs`,
`src/perception.rs` (`hear`, `remember`, `most_threatening`), `src/combat.rs` (how `squad_*`
keys are written where a layout declares them), `src/debug.rs` (`running_tree`); tests
`brain.rs`, `combat.rs`, `perception.rs` (`sight_is_the_same_at_any_worker_count` for building
`SimJobs`), `perceive_alloc.rs` (the counting allocator), `fuzz.rs`, `tree.rs`
(`bench_bt_resume`); `euc_verify_harness::bench` (`exclusive`, `measure`, `record`).

**Change.** `euc_behavior` only, plus docs:
- `src/utility.rs` (new): the utility types, cook and validation, `UtilityBatch`, selection.
- `src/civilian.rs` (new): the six civilian tasks, `CallPolice`, the threat key consts and their
  writer.
- `src/lib.rs`: `ResponseCurve` gains serde, `validate`, `eval_column`; `MAX_CURVE_POINTS`;
  exports; crate docs.
- `src/hsm.rs`: `StateDef::utility`, `State::utility`, `StateHost`, `Hsm::running_host`;
  `Hsm::cook` takes a `utility_index` resolver.
- `src/asset.rs`: format version 2 (R8), `BrainAssetDef::utility`, `BrainAsset::utility`,
  `BrainAsset::utility_set`.
- `src/runtime.rs`: `BrainRuntime::utility`; `think` with threat keys and utility hosting;
  `Decider`; `run_brains` runs a fresh `Decider`; `BehaviorPlugin` keeps one; `CallPolice` sent in
  pass 3.
- `src/tree.rs`: `BtTaskRegistry` holds scorers (`register_scorer`, `scorer_index`) and registers
  the civilian tasks.
- `src/actions.rs`: `BrainActions::call_police`.
- `src/debug.rs`: `inspect_brain`'s `tree` and `running` show a utility state's current option tree
  (no new field).
- `examples/civilian.brain.ron` (new, text below).
- Tests:
  - new: `tests/utility.rs`, `tests/civilian.rs`, `tests/utility_alloc.rs`
    (`[[test]] harness = false` in `Cargo.toml`);
  - edited: `tests/brain.rs` (R8), `tests/combat.rs` (the digest), `tests/fuzz.rs` (the civilian
    brain as a seed).
- Docs as Steps 9 lists.

No new crate, crate edge, dependency or setting. No baseline or protected-path change. Outside
`euc_behavior`, only a `..` in an exhaustive `BrainActions` pattern if one exists.

**API.**

```rust
// lib.rs
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ResponseCurve { Linear { m: f32, b: f32 }, Logistic { k: f32, x0: f32 },
    Exponential { k: f32 }, Piecewise(Vec<(f32, f32)>) }        // variants unchanged
pub const MAX_CURVE_POINTS: usize = 8;
impl ResponseCurve {
    pub fn eval(&self, x: f32) -> f32;                  // unchanged
    /// `eval` of each element in place, bit-identical; matches the variant once.
    pub fn eval_column(&self, xs: &mut [f32]);
    /// Finite parameters; `Exponential` k >= 0; 1 to 8 piecewise points, x non-decreasing, y in [0, 1].
    pub fn validate(&self) -> Result<(), BehaviorError>;
}

// utility.rs
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum UtilityInput { Key(String), DistanceTo(String), ThreatAwareness, ThreatDistance,
    TicksSinceChosen, Scorer(String) }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConsiderationDef {
    pub input: UtilityInput,
    #[serde(default = "unit_range")] pub range: (f32, f32),       // (0.0, 1.0)
    #[serde(default = "identity")] pub curve: ResponseCurve,      // Linear { m: 1.0, b: 0.0 }
    #[serde(default)] pub missing: f32,                           // 0.0
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UtilityOptionDef {
    pub name: String,
    pub tree: String,
    #[serde(default)] pub rank: u8,
    #[serde(default = "one")] pub weight: f32,                    // 1.0
    #[serde(default)] pub considerations: Vec<ConsiderationDef>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UtilitySetDef {
    pub options: Vec<UtilityOptionDef>,
    #[serde(default = "tenth")] pub inertia: f32,                 // 0.1
    #[serde(default = "one_u8")] pub top_n: u8,                   // 1
}
pub const MAX_OPTIONS: usize = 32;
pub const MAX_CONSIDERATIONS: usize = 8;     // per option
pub const MAX_UTILITY_SETS: usize = 64;      // per brain asset
/// A cooked set, stored SoA: considerations flattened, per-option ranges, weights, ranks, trees.
#[derive(Clone, Debug, PartialEq)]
pub struct UtilitySet { /* private */ }
impl UtilitySet {
    pub fn cook(name: &str, def: &UtilitySetDef, layout: &BbLayout, registry: &BtTaskRegistry,
        tree_index: impl Fn(&str) -> Option<u16>) -> Result<Self, BehaviorError>;
    pub fn name(&self) -> &str;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn option_name(&self, option: usize) -> &str;
    pub fn option_tree(&self, option: usize) -> u16;
    /// R4. `scores` is this brain's, in option order (`len()` long).
    pub fn select(&self, scores: &[f32], state: &mut UtilityState, running: bool, tick: u64,
        rng: &mut Rng) -> Option<UtilityPick>;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UtilityPick { pub option: u8, pub start: bool }
/// One brain's place in one set; `last_chosen[i] == u64::MAX` means never.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UtilityState { pub current: Option<u8>, pub last_chosen: Vec<u64>, pub last_scores: Vec<f32> }
/// What a scorer and the inputs may read: only the brain's own data and perception.
pub struct UtilityView<'a> {
    pub entity: Entity, pub tick: u64, pub bb: &'a Blackboard,
    pub perception: Option<&'a PerceptionMemory>, pub pos: Option<WorldPos>,
    pub state: &'a UtilityState,
}
pub trait UtilityScorer: Send + Sync + 'static {
    /// An input value for a consideration; must be pure. Non-finite counts as missing.
    fn score(&self, view: &UtilityView<'_>) -> f32;
}
/// Columns kept across calls, so a warm call allocates nothing.
#[derive(Default)]
pub struct UtilityBatch { /* private */ }
impl UtilityBatch {
    /// Scores every option for `brains` brains (R3); returns brain-major scores, `set.len()` per
    /// brain, inertia not applied. `view(i)` is brain i's view.
    pub fn score<'v>(&mut self, set: &UtilitySet, registry: &BtTaskRegistry, brains: usize,
        view: impl FnMut(usize) -> UtilityView<'v>) -> &[f32];
}

// civilian.rs
pub const KEY_THREAT: &str = "threat";              // Entity
pub const KEY_THREAT_LEVEL: &str = "threat_level";  // I32, 0..=3
pub const KEY_THREAT_POS: &str = "threat_pos";      // Pos
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CallPolice { pub caller: Entity, pub at: WorldPos, pub suspect: Option<Entity>,
    pub seen_at: Option<WorldPos>, pub tick: u64 }
impl Event for CallPolice {}

// hsm.rs
pub struct StateDef { /* ... */ #[serde(default)] pub utility: Option<String> }
pub struct State { /* ... */ pub utility: Option<u16> }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateHost { Tree(u16), Utility(u16) }
impl Hsm {
    pub fn cook(def: &HsmDef, layout: &BbLayout, tree_index: impl Fn(&str) -> Option<u16>,
        utility_index: impl Fn(&str) -> Option<u16>) -> Result<Self, BehaviorError>;
    pub fn running_host(&self, leaf: u16) -> Option<(u16, StateHost)>;
    pub fn running_tree(&self, leaf: u16) -> Option<(u16, u16)>;   // Some only if the deepest host is a tree
}

// asset.rs
pub const BRAIN_FORMAT_VERSION: u32 = 2;
pub struct BrainAssetDef { /* ... */ #[serde(default)] pub utility: Vec<(String, UtilitySetDef)> }
pub struct BrainAsset { /* ... */ pub utility: Vec<UtilitySet> }
impl BrainAsset { pub fn utility_set(&self, name: &str) -> Option<u16>; }

// runtime.rs
pub struct BrainRuntime { /* ... */ pub utility: Vec<UtilityState> }   // one per set
#[derive(Default)]
pub struct Decider { /* kept buffers and batch */ }
impl Decider { pub fn run(&mut self, world: &mut World); }
pub fn run_brains(world: &mut World);   // a fresh Decider; unchanged signature
pub fn think(asset: &BrainAsset, registry: &BtTaskRegistry, p: ThinkParts<'_>) -> Option<BtStatus>; // unchanged

// tree.rs
impl BtTaskRegistry {
    pub fn register_scorer(&mut self, name: &str, scorer: impl UtilityScorer);
    pub fn scorer_index(&self, name: &str) -> Option<u16>;
}

// actions.rs
pub struct BrainActions { /* ... */ pub call_police: bool }
```

**The example civilian** (`examples/civilian.brain.ron`, binding):

```ron
// The engine's neutral example civilian: wanders near home and idles, looks toward a noise it is
// suspicious of, panics when alerted (flees, or cowers when the threat is close) and calls the
// police once it is 70 m away. Games ship their own brains as data.
(
    version: 2,
    name: "example_civilian",
    blackboard: [
        (name: "home", type: Pos),
        (name: "threat", type: Entity),
        (name: "threat_level", type: I32),
        (name: "threat_pos", type: Pos),
    ],
    trees: [
        ("idle", Task(name: "idle", params: {"min_ticks": Num(60), "max_ticks": Num(240)})),
        ("wander", Task(name: "wander", params: {"home": Key("home"), "radius_m": Num(12), "arrive_m": Num(1)})),
        ("notice", Task(name: "notice", params: {"ticks": Num(90)})),
        ("flee", Task(name: "flee", params: {"distance_m": Num(25), "safe_m": Num(70)})),
        ("cower", Task(name: "cower", params: {"ticks": Num(180)})),
        ("call", Task(name: "call_police")),
    ],
    utility: [
        ("ambient", (
            top_n: 2,
            options: [
                (name: "idle", tree: "idle", weight: 0.5),
                (name: "wander", tree: "wander", weight: 1.0),
                (name: "notice", tree: "notice", rank: 1, considerations: [
                    (input: ThreatAwareness, range: (0.0, 3.0),
                     curve: Piecewise([(0.0, 0.0), (0.3, 0.0), (0.33, 1.0)])),
                ]),
            ],
        )),
        ("react", (
            top_n: 2,
            inertia: 0.25,
            options: [
                (name: "flee", tree: "flee", rank: 1, considerations: [
                    (input: ThreatDistance, range: (0.0, 70.0),
                     curve: Piecewise([(0.0, 0.4), (0.15, 1.0), (0.85, 1.0), (1.0, 0.0)])),
                ]),
                (name: "cower", tree: "cower", rank: 1, considerations: [
                    (input: ThreatDistance, range: (0.0, 70.0),
                     curve: Piecewise([(0.0, 1.0), (0.17, 0.0)])),
                ]),
                (name: "call", tree: "call", considerations: [
                    (input: TicksSinceChosen, range: (0.0, 3600.0), missing: 1.0,
                     curve: Piecewise([(0.0, 0.0), (0.999, 0.0), (1.0, 1.0)])),
                ]),
                (name: "watch", tree: "notice", weight: 0.1),
            ],
        )),
    ],
    machine: Some((
        initial: "calm",
        states: [
            (name: "calm", utility: Some("ambient"), transitions: [
                (to: "panic", when: Key(key: "threat_level", op: Ge, value: 2.0)),
            ]),
            (name: "panic", utility: Some("react"), transitions: [
                (to: "calm", when: Key(key: "threat", op: NotSet)),
            ]),
        ],
    )),
)
```

If the RON syntax needs a different spelling for serde (for example of a default), change the
spelling, not the meaning, and say so in the PR.

**Steps.**
1. `ResponseCurve`: serde derives, `validate`, `eval_column` (one `match`, then a loop doing exactly
   `eval`'s operations, clamp and non-finite rule included).
2. `utility.rs`: the defs, then `UtilitySet::cook`. Cook refuses:
   - 0 or more than `MAX_OPTIONS` options, or more than `MAX_CONSIDERATIONS` considerations on one;
   - duplicate option names, or an unknown tree;
   - a `Key` that is not Bool, I32, U32, F32 or Entity, a `DistanceTo` that is not Pos, or an
     unregistered `Scorer`;
   - a range that is not finite or not `lo < hi`, or `missing` outside [0, 1];
   - a curve `validate` refuses;
   - a weight outside [0, 1] or not finite, an inertia outside [0, 1], or a `top_n` outside 1 to 8.

   Each refusal is `BehaviorError::InvalidAsset` naming the set and option. Then
   `UtilityBatch::score` (gather per brain into consideration columns, mark missing, normalise,
   `eval_column`, compensation, product, weight; brain-major output) and `select` (R4).
3. `hsm.rs` and `asset.rs`: hosting (R5) and format version 2 (R8). Before any change, capture the
   neutral example's version 1 cooked bytes on the base commit as a hex constant for the test.
4. `civilian.rs`: the threat key consts and a writer called from `think`, and the six tasks (R7),
   registered in `BtTaskRegistry::default()`. Cook refuses a layout that declares a threat key name
   with another type. `CallPolice`. `BrainActions::call_police`.
5. `runtime.rs`: `BrainRuntime::utility` (built in `new`, rebuilt like `trees` when the asset's set
   count differs). `think` writes the threat keys before taking changes, takes a transition, then
   for a utility host scores with a batch of one, selects, aborts, resets and starts as R4 says, and
   ticks the option's tree. `Decider` with the three passes (R5); `CallPolice` on the rising edge
   of `call_police`; the plugin keeps a `Decider`; `run_brains` runs a fresh one.
6. `debug.rs`: `running_tree` follows a utility state's current option.
7. `examples/civilian.brain.ron`.
8. The tests below. Capture the combat digest on the base commit before step 5.
9. Docs:
   - The module spec:
     - an Implementation status paragraph "Built (utility runtime and civilians, BEH-11)": sets in
       the brain asset version 2, SoA batch, R3 and R4 in a sentence each, threat keys, the six
       tasks and `CallPolice`, the example, the plaza result with its numbers, the bench median,
       and that Minimal and Reduced brains run their whole asset until BEH-13;
     - "Still to do", which drops "utility sets" and names BEH-25 to BEH-29;
     - "Utility AI": compensation applies to each consideration, missing inputs, the commitment
       rule, and ties by option index;
     - the API sketch: `UtilityScorer::score(&self, view: &UtilityView<'_>) -> f32`, `UtilitySet`,
       `UtilityInput`, `CallPolice`, `BrainActions::call_police`;
     - Data formats: "Utility set asset" now lives in the brain asset as `utility`, and the brain
       asset is at version 2 and still loads version 1.

     Do not edit "Risks and open questions", Design decisions or the Definition of done boxes.
   - This build spec: "Where the code stands" (`utility.rs`, `civilian.rs`, `Decider`); BEH-12
     Scope; BEH-13 Depends on; BEH-25 to BEH-29 appended (the ruling's texts).
   - The population build spec: POP-07 Scope gains one sentence.
   - `progress.md`: the Behaviour rows (the ruling's doc list).

**Tests.** All in `euc_behavior`. 60 Hz throughout.

`tests/utility.rs`:
- `curve_columns_match_scalar_eval`: for each of the four curve kinds (two parameter sets each),
  `eval_column` over 10,000 seeded inputs (including 0, 1, −1e30, 1e30, ±∞ and NaN) equals `eval`
  of each, bit for bit.
- `curves_validate`: refused: a non-finite parameter; `Exponential { k: −1 }`; 0 or 9 piecewise
  points; a decreasing x; a y of 1.5. Accepted: the four curves of the example civilian.
- `compensation_and_weight_follow_r3`: one consideration at 0.5 scores 0.5. Four at 0.5 score
  0.6875⁴ (the f32 product of four 0.6875 values computed in the test), and with weight 0.5 half
  that. No considerations scores the weight. All compared with `==` on f32.
- `dual_utility_takes_the_top_rank_then_the_weighted_top_n`:
  - A rank 1 option at 0.1 beats a rank 0 option at 0.9.
  - With rank 1 at 0, rank 0 wins.
  - Three rank 0 options at 0.6, 0.3 and 0.1 with `top_n` 2 and no current option, over 10,000
    seeded selections: the first is chosen 66.7% ± 1.5 points of the time, the second 33.3% ± 1.5,
    the third never.
  - Equal scores with `top_n` 1 pick the lower index.
  - All options at 0 give `None`.
- `inertia_and_commitment`: `top_n` 1, inertia 0.1, current A at 0.5 and running:
  - B at 0.54 → A is kept, `start` false;
  - B at 0.56 → B, `start` true, and `last_chosen[B] == tick`;
  - A's tree finished, B at 0.4 → A restarts (`start` true);
  - A running but its rank bucket loses → the new bucket's option is chosen;
  - with `top_n` 2, A running and still in the top 2 → A is kept with no rng draw (the rng's next
    value is the same as an untouched copy's).
- `missing_inputs_score_their_missing_value`: `ThreatDistance` with no perception, `DistanceTo` and
  `ThreatDistance` with no position, `TicksSinceChosen` for an option never chosen, and a scorer
  returning NaN each give the consideration's `missing` (0.0, then 0.7 in a second set).
- `inputs_read_only_what_the_brain_perceived`: a brain hears a target, then the target's
  `WorldTransform` is moved 30 m with no new percept. `ThreatDistance` and `ThreatAwareness` are
  unchanged; a fresh noise from the new place changes them.
- `utility_sets_refuse_bad_definitions`: each of step 2's refusals, one case each (13 or more).
- `batched_scoring_equals_one_at_a_time`: 1,000 seeded brains, one 12-option set using every input
  kind (a registered scorer included), memory records on some brains, and positions on all but 50.
  `score` over all 1,000, over seeded group splits (sizes 1 to 97), and one brain at a time give
  identical scores bit for bit. `select` with clones of the same rng gives identical picks.
- `utility_states_run_their_option_trees`: a two-option set whose trees are `cower` and `wait`;
  switching from cower aborts it (crouch cleared); a finished option restarts with its tree reset;
  a `TreeDone(Success)` transition from the utility state fires; leaving the state aborts the
  running option and clears `current`.
- `a_state_hosts_a_tree_or_a_set`: a state with both is refused; an unknown set name is refused; a
  parent tree with a child utility state runs the child's set (`running_host`), and `running_tree`
  is `None` there.
- `threat_keys_follow_perception`:
  - with no record, `threat` is none, `threat_level` 0 and `threat_pos` unchanged;
  - after a heard gunshot, `threat_level` is 2, `threat` is the instigator and `threat_pos` is the
    noise point;
  - an observer abort on `threat_level` fires that think;
  - a layout without the keys is untouched;
  - a layout declaring `threat_level` as F32 is refused at cook.
- `bench_utility_12x4` (`#[ignore]`, R12): 1,000 brains, each with a blackboard of 12 F32 keys
  (seeded values) and 2 Pos keys and a position; one set of 12 options × 4 considerations: 40
  `Key`, 4 `DistanceTo` and 4 `TicksSinceChosen`, curves cycling Linear, Logistic, Exponential
  and a 4-point Piecewise, ranks 0 and 1, `top_n` 3, inertia 0.1. The timed body is score plus
  select for all 1,000. It also prints a batch-of-one run's median for the review.

`tests/brain.rs` (edited):
- `the_brain_asset_round_trips`: the version byte check becomes 3 (R8).
- New `the_civilian_brain_round_trips_and_version_1_still_loads`: the civilian's RON and cooked
  bytes round-trip; the base commit's version 1 hex of the neutral example loads, equals the RON
  cook of the same file and thinks the same for 50 thinks; a version 1 RON using `utility` is
  refused.
- `cooked_brains_survive_random_bytes` also runs its 3,000 mutations on the cooked civilian.

`tests/fuzz.rs`: the brain target gains the civilian brain as a seed.

`tests/combat.rs`, new `combat_decisions_match_the_base_commit`: an FNV-1a 64 digest over 600
ticks (seed 7, Normal) of `step`'s `Tick` records (fire, seen, token, and look as f64 bits) equals
the value printed on the base commit before step 5 (that commit's id in a comment). The other
combat tests pass unchanged.

`tests/civilian.rs`:
- Task units:
  - `wander_stays_in_its_radius`: 1,000 starts give goals within `radius_m` of `home` (flat), the
    same per seed, and at least 25% of them past 0.7 × radius.
  - `flee_runs_directly_away`: the goal direction is the flat unit vector away from `last_pos`
    within 1e-5; it succeeds at `safe_m`; with no record it succeeds; with no position it fails; a
    zero-length direction still gives a goal `distance_m` away.
  - `cower_crouches_and_clears_on_abort`.
  - `notice_looks_at_the_last_known_point`.
  - `idle_waits_within_its_bounds`: over 500 starts, the drawn ticks lie in [min, max] and cover
    both thirds of the range.
- `call_police_sends_one_event`: a brain with a record calls. One `CallPolice` arrives, with
  `suspect` and `seen_at` from its memory and `at` its position. A Minimal brain (interval 15)
  holding the flag sends one, not 15.
- **The plaza.** One world shared by the two tests that follow:
  - **Physics and behaviour.** `PhysicsPlugin` (deterministic), `BehaviorPlugin`,
    `BrainClock { seed: 11 }`, and the civilian brain from `examples/civilian.brain.ron`.
  - **The shooter.** An entity at the origin with `WorldTransform` and
    `Perceivable { faction: FactionId(1), visibility: 0.0, .. }`. It is never seen, only heard.
  - **1,000 civilians.** Each has `WorldTransform` at y 0,
    `Perception { faction: FactionId(2), memory_s: 30.0, .. }`, `Brain::new(civilian).with_lod(..)`,
    a `Blackboard` of the asset's layout with `home` set to its start, and default `BrainActions`.
  - **The P5 mix by distance.** Indices 0 to 199 are Full on 2 to 50 m; 200 to 549 are Reduced on
    50 to 150 m; 550 to 999 are Minimal on 150 to 400 m. Within a ring of n, entry k sits at
    radius `sqrt(r0² + (r1² − r0²)(k + 0.5)/n)` and angle `k × 2.399963` rad.
  - **The walker.** A test system `test.walk`, chained after `ai.decide`, stands in for gameplay's
    controller. A crouching civilian stays put. Otherwise it moves flat toward `move_to` at
    4.0 m/s with `sprint` and 1.4 m/s without, stops within `arrive_m`, and sends one
    `ActionOutcome { Reached }` per goal.
  - **The shot.** At tick 120, before that tick's `run_schedule`:
    `Stimulus { kind: Gunshot, pos: (0, 1.5, 0), radius_m: 80.0, instigator: Some(shooter), target: None }`.
  - **Terms.** "Reacting" is: the brain's leaf is `panic`, and either `sprint` with a `move_to` or
    `crouch`. "Within 60 m" and "toward" are flat, measured from the shot point. "Heard" means
    having a memory record of the shooter after tick 120.
- `civilian_plaza_gunshot` (the gate, 1,020 ticks):
  - **Before the shot** (ticks 0 to 119): no civilian is in `panic`, and no `CallPolice` is sent.
    At tick 119, at least 30% of all civilians are 1 m or more from `home`, and `idle` and `wander`
    are each the current ambient option of at least 10%. On every tick, `SchedulerStats.deferred`
    is 0 and `spent_us` is at most 1,000.
  - **Reaction.** Every civilian within 60 m at the shot reacts by the end of tick 149 (0.5 s),
    which is stricter than the spec's ≥ 95% (R11). At least 1 of them cowers, and at least 150 flee.
  - **Nobody toward the shot.** For every heard civilian, on every tick from 120 to 1,019 while it
    is in `panic`:
    - a `move_to`, if present, has `dot(move_to − pos, shot − pos) ≤ 0` (flat);
    - its distance to the shot never falls more than 0.01 m below its distance at tick 120.
  - **Panic holds.** No heard civilian leaves `panic` before tick 1,020.
  - **Calls.** At least 40 `CallPolice` events arrive by tick 1,019, and no caller sends two. Each
    has `suspect == Some(shooter)`, `seen_at` within 0.01 m of the shot point, and `at` at least
    70 m − 1e-3 from the shot.
  - **Print.** Reaction ticks (worst and median), the flee, cower and call counts, and the
    scheduler's worst `spent_us`.
- `civilian_plaza_is_deterministic_across_worker_counts`: the plaza scaled to 256 civilians (50
  Full, 90 Reduced, 116 Minimal on the same rings), the shot at tick 60, and 420 ticks.
  - It runs with no `SimJobs` resource, then with `SimJobs` of 0, 4 and 14 workers.
  - Per tick, an FNV-1a 64 hash over every civilian in entity order is identical in all four runs.
    The hash covers entity bits, the leaf state, each set's `current`, every `BrainActions` field's
    bits and position bits. The `CallPolice` sequences are identical too.
  - Each run has at least 20 civilians in `panic` and at least 1 call.
  - Seed 12 gives a different final hash.

`tests/utility_alloc.rs` (`harness = false`, the `perceive_alloc.rs` counting allocator),
`the_warm_evaluator_allocates_nothing`: the bench's 1,000 brains and set plus one registered
scorer. After 3 warm-up rounds, 100 rounds of `score` and `select` for all 1,000 allocate 0 times.

**Settings.** None added or changed (R10). `cargo run -p xtask -- check-settings` passes unchanged.

**Done when.**
- `cargo test -p euc_behavior`
- `cargo test -p euc_gameplay -p euc_gameplay_weapons -p euc_gameplay_net` (bots through the new
  decide passes)
- `cargo test -p euc_engine_mcp --test ai` (the `ai_*` tools unchanged)
- `cargo test --release -p euc_behavior --test utility -- --ignored --test-threads=1
  bench_utility_12x4` with `EUC_VERIFY_BENCH_LOG` set. The per-brain median must be within 5 µs,
  and the PR reports it against the 2 µs target. Then run the perf gate's judgement:
  `cargo run -p euc_verify --bin euc-verify -- run --trigger nightly --only gate.perf
  --changed-file engine/crates/game-ai/euc_behavior/src/utility.rs`. Log both in the PR.
- `cargo run -p xtask -- budgets-sync --check`, `cargo run -p xtask -- check-settings`,
  `cargo run -p xtask -- check-plan`, `cargo run -p xtask -- check-server`
- `cargo run -p xtask -- ci`
- A reviewer can check four things:
  - a brain without a utility set decides exactly as on the base commit (the combat digest);
  - the batch and single paths share one scoring and one selection code path;
  - no task reads another entity's components;
  - `verify/baselines/` and `behavior.settings.ron` are unchanged.

**Review.**
- Utility scores come only from the brain's own blackboard and perception memory, the brain's
  position, and pure scorers. Considerations never read ground truth. (Invariants 1 and 2.)
- Scoring is SoA by column and bit-identical to scoring one brain. Selection draws only from the
  brain's stream, and only when it chooses among two or more.
- The commitment rule and the inertia match R4. Ties go to the lower option index.
- Every way cook refuses a set gives an error, never a panic. Cooked bytes of any content give an
  asset or an error.
- The warm evaluator allocates nothing. Decide's remaining allocations are BEH-25's, not new ones.
- `CallPolice` carries only what the caller perceived, once per rising edge.
- No game names. The example is `example_civilian`, and its tasks are generic.
- The plaza's walker is test code. Nothing in `src/` moves a transform.

**Spec.** [behavior.md](../../modules/game-ai/behavior.md) (Utility AI; What to build items 3 and
16; Testing: civilian plaza; Performance budgets: utility row; Task slicing step 10).
````

## Changes to existing WPs in the same PR

- **BEH-12** Scope, appended: "The civilian library's ambient actions at smart objects (sit, use),
  as utility options whose considerations read smart-object hints (deferred from BEH-11)."
- **BEH-13** Depends on: "BEH-12, BEH-25".
- **POP-07** Scope (`docs/game-engine/build/game-ai/population.md`), appended: "Turns behaviour's
  `CallPolice` events (BEH-11: caller, its position, the suspect and where the caller perceived it)
  into incidents with the caller as a witness; this needs the `euc_population -> euc_behavior` peer
  edge the population spec's Depends on already names."

## New outline WPs (append after BEH-24 in the behaviour build spec)

````markdown
### BEH-25 Decide without allocation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | BEH-11 | todo |

**Scope.** Filed by `reviews/p5/beh11-ruling.md` (R2). The spec's budget row "Allocations in
Decide/Perceive: 0" and invariant 3 hold for Perceive (BEH-20), not for Decide. `Decider` still
does what `run_brains` did: it collects slots into a fresh `Vec`, clones each chosen brain's
blackboard, runtime, actions, squad blackboard and perception memory and inserts them back, and
reads action outcomes into fresh `Vec`s. Make a warm decide allocate nothing:
- a cached query;
- per-brain work done in place, or in buffers the `Decider` keeps;
- outcomes indexed once a tick into a reused buffer;
- trace buffers untouched when tracing is off.

Behaviour is unchanged: the combat digest from BEH-11 and the civilian plaza's hashes are
identical.

**Tests.** A counting-allocator test (`harness = false`, as `perceive_alloc`): after warm-up, 300
ticks of the civilian plaza (BEH-11) and of the combat arena allocate nothing in `ai.decide`; the
plaza and combat tests unchanged.

**Spec.** [behavior.md](../../modules/game-ai/behavior.md) (Performance budgets: allocations;
invariant 3).

### BEH-26 Utility in traces, inspection and the `ai_*` tools

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | BEH-11 | todo |

**Scope.** Filed by `reviews/p5/beh11-ruling.md` (R2). The spec's debugger shows a utility score
breakdown, and a traced brain should show what its set chose and why:
- `BrainTraceRecord` and `BrainInspection` gain each active set's name, current option and
  `UtilityState::last_scores` by option name;
- `ai_inspect` and `ai_trace` output schemas gain the optional `utility` field, with the tool
  version bump engine-mcp's rule 5 asks for (`xtask surface-check`);
- the spec's civilian plaza trace golden (Testing: Golden row) is recorded from BEH-11's plaza.

Traces still cost nothing when off.

**Spec.** [behavior.md](../../modules/game-ai/behavior.md) (Debugger and tracing; Agent surface;
Testing: Golden).

### BEH-27 Civilian conversation pairs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | BEH-11 | todo |

**Scope.** Filed by `reviews/p5/beh11-ruling.md` (R2). The civilian library's conversation pairs
(What to build item 16):
- a pairing step in `ai.squads`' slot that matches idle civilians within a few metres, in entity
  order, deterministically, and writes a partner key;
- a `converse` option and task that face the partner and take turns;
- `BrainActions::bark` (the spec's dialogue key for narrative), set on a turn;
- breaking off at once when either partner's `threat_level` rises.

No dialogue content in the engine. Test keys only.

**Spec.** [behavior.md](../../modules/game-ai/behavior.md) (What to build items 7 and 16).

### BEH-28 Brains request paths

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | BEH-11 | todo |

**Scope.** Filed by `reviews/p5/beh11-ruling.md` (R2). Brains' `move_to` reaches the pawn through
navigation (`PathRequests`, `MoveTarget`, `Crowd`) instead of a straight line:
- wander and flee goals snap to the navmesh (`nearest_poly`) and, where loaded, the sidewalk
  graph;
- a flee goal that is off the mesh or unreachable takes the next direction away from the threat;
- gameplay's bot controller follows the corridor.

Re-run BEH-11's plaza on a baked plaza with obstacles: the same gate, and no civilian ends inside
an obstacle. Coordinate with NAV-22 (hierarchical paths in `PathRequests` and crowds).

**Spec.** [behavior.md](../../modules/game-ai/behavior.md) (What to build item 7; Integration
points: navigation); [navigation.md](../../modules/game-ai/navigation.md) (Crowds; sidewalk graph).

### BEH-29 Civilians react to vehicles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | BEH-11, POP-02 | todo |

**Scope.** Filed by `reviews/p5/beh11-ruling.md` (R2). The civilian library's "react to vehicles
(dodge)" (What to build item 16):
- moving vehicles perceived as threats with a velocity (sight, and horn and crash noise through
  `GameplayLoudness`);
- a `dodge` option and task that step out of the predicted path;
- a test with a scripted vehicle crossing a sidewalk crowd: no civilian is inside the vehicle's
  swept footprint, and everyone off its path keeps walking.

**Spec.** [behavior.md](../../modules/game-ai/behavior.md) (What to build item 16; Perception).
````

## Doc changes in the BEH-11 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/game-ai/behavior.md` | BEH-11 replaced by the full WP above (status `doing`, then `review` with a `Built` paragraph); "Where the code stands" (`utility.rs`, `civilian.rs`, `Decider`); BEH-12 Scope sentence; BEH-13 Depends on; BEH-25 to BEH-29 appended |
| `docs/game-engine/modules/game-ai/behavior.md` | Implementation status paragraph and Still to do; "Utility AI" clarifications (R3, R4); API sketch (`UtilityScorer` over `UtilityView`, `UtilitySet`, `UtilityInput`, `CallPolice`, `BrainActions::call_police`); Data formats (utility sets in the brain asset, version 2). Not "Risks and open questions", Design decisions or the Definition of done boxes |
| `docs/game-engine/build/game-ai/population.md` | POP-07 Scope sentence |
| `progress.md` | Status table row (Behaviour): add "utility sets and a civilian library (BEH-11, review)". Matrix row 30: the same in its built list. Section 30: a Done line "Utility sets in the brain asset scored SoA across brains, dual-utility selection with inertia and commitment, a civilian library (wander, idle, notice, flee, cower, call police) and the civilian plaza test: 1,000 civilians, everyone within 60 m reacting within 0.5 s, nobody toward the shot (BEH-11, review)", and the P5 To do line drops "utility sets" |
| `docs/game-engine/modules/game-ai/behavior.settings.ron` | No change (R10) |
| `verify/baselines/` | No change (R12) |

No `docs/guide/` page or `make-a-game` skill step describes brains or AI today, so neither changes.

## Notes for the implementer

- Capture the two base-commit values first: the combat digest, and the neutral example's version 1
  cooked bytes as hex. After the decide passes exist, a mismatch is a bug in the passes, not a
  golden to re-record.
- If the plaza takes more than about 60 s in a debug build on the CI host, stop and report the
  time. Do not shrink the gate: it is the spec's scenario at P5 scale.
- Wakes: perception wakes a brain the tick it crosses Alerted, and the scheduler takes pending
  wakes in the same tick's select. If a woken Reduced or Minimal civilian reacts later than its
  wake tick, that is the bug the 100% assertion exists to catch.
- `notice`'s curve relies on `ThreatAwareness / 3` for Suspicious (0.333) lying past the 0.33
  point. Keep it so if you respell the curve.
- Report `bench_bt_resume`'s unit mismatch (finding 7) in the PR description as an out-of-scope
  finding. Do not change it here.
