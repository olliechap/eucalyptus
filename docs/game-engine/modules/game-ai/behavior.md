# Behaviour (`euc_behavior`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | game-ai |
| Layer | L3 World and systems; `euc_inference` sub-crate at L2 |
| Crate(s) | `euc_behavior` (runtime), `euc_behavior_intent` (on-device intent layer, feature `intent`), `euc_inference` (planned, L2: the engine's one ONNX runtime wrapper; also used by `euc_post_ml` and verification's learned bots) |
| Depends on | [navigation](navigation.md), [physics](../simulation/physics.md), [animation](../simulation/animation.md), [audio-engine](../audio/audio-engine.md) (`euc_audio_types` only: `GameplayLoudness`), core/* ([kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [math](../core/math.md), [ecs](../core/ecs.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md)) |
| Used by | [population](population.md), [gameplay-framework](../gameplay/gameplay-framework.md), [narrative-cinematics](../gameplay/narrative-cinematics.md) (gated intent API), [verification](../ai-tooling/verification.md) (bot brains; learned bots use `euc_inference`), [post-upscaling](../rendering/post-upscaling.md) (`euc_post_ml` uses `euc_inference`), graph-tools (studio) (tree and state machine editors) |
| Phase first needed | P2 (stub), v1 combat bots by P3, v2 by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** A crowd score with `ResponseCurve` (linear, logistic, exponential, piecewise) and `CrowdScore::judge` to score a moment such as a landing. Combat is off. The `ai_*` surface lives in `euc_behavior` behind its `tools` feature and reaches a session through `euc_agent_surface`'s session access; `euc_engine_mcp` registers it (BEH-19).

**Done (brain scheduler, BEH-01).** `Brain` (asset, `AiLod`, optional interval, faction, squad, flags, next and last think) and the `BrainScheduler` resource. Full brains decide every tick, Reduced every `ai.reduced_interval`, Minimal every `ai.minimal_interval`, at a phase mixed from the entity index; `wake(entity, reason)` runs a brain at once. The decide budget (`ai.decide_budget_ms`) is spent against a fixed cost model in estimated microseconds per brain asset, not the wall clock, so the order is the same everywhere: wakes, then combat brains, then the most overdue, then the rest in entity order. Wakes and combat brains are never skipped, and deferred brains go first next tick. The three keys are live. With 5,000 brains (200 Full, 1,800 Reduced, 3,000 Minimal at 1 µs each) every brain thinks on its slot inside the 1 ms budget.

**Done (blackboard, BEH-02).** `BbLayout::cook` resolves key names to indices and byte offsets; `Blackboard` holds the values inline (bool, i32, u32, f32, `Vec3`, `WorldPos` in f64, `Option<Entity>`), typed `BbKey<T>` access checked against the layout, per-key change ticks (`changed_since`) and change bits an observer drains once per change (`take_changes`). A squad blackboard is a `Blackboard` on the squad entity. Property-tested against a `BTreeMap` model.

**Done (behaviour trees, BEH-03).** `BtNodeDef` (sequence, selector, condition decorator on a blackboard key with an abort mode, invert, succeed, task with parameters) cooks to a flat depth-first `BehaviorTree` with subtree ends, and to a versioned binary form that rebinds tasks and keys by name and refuses malformed bytes without panicking. `BtRunner` resumes the running branch through each composite's cursor; `Self` aborts fail a running branch whose condition stops holding when its key changes, `LowerPriority` aborts let an earlier condition under a selector take over. Tasks are data plus registered Rust functions (`BtTask`, `BtTaskRegistry`, with `wait`, `set`, `succeed` and `fail` built in) and get a `BrainCtx` with the blackboard, the squad blackboard read-only, perception memory, action requests, a seeded stream and eight bytes of scratch; there is no world access. Checked against a naive recursive interpreter on 300 random trees with observer aborts. `bench_bt_resume`: 1,000 brains resuming a 121-node tree in about 0.06 ms on the 4-vCPU CI machine (release).

**Done (state machines and the brain asset, BEH-08).** `HsmDef` states with parents, initial children, hosted trees and transitions on blackboard conditions, `TreeDone(status)` or `Always`; outer states' transitions are checked first, leaving states interrupts their trees, and the deepest active state with a tree runs it. `BrainAssetDef` (`.brain.ron`, `version: 1`) holds the blackboard layout, named trees and the machine; `BrainAsset::to_bytes` and `from_bytes` round-trip a versioned cooked form. `BrainLibrary`, `BrainRuntime` (active state, tree states, per-brain `Rng` stream split from `BrainClock::seed`, optional trace) and `BehaviorPlugin`, which installs `ai.decide` (`run_brains`): scheduled brains think in the scheduler's order. `examples/neutral.brain.ron` is the engine's neutral example.

**Done (perception, BEH-05).** `Perception` on an observer (faction, cone, sight range, eye height, look direction, hearing and awareness scales, rise and decay rates, memory time) and `Perceivable` on a target (faction, three aim heights, visibility). `perceive` (`ai.perceive`, before `ai.decide`) gathers hostile targets in range and cone, orders them nearest and most threatening first, and spends `ai.perception_rays_per_tick` (live) at three rays a target: the tick's rays, across all observers, are cast as one `SceneQuery::batch_raycast_by` on the simulation's `SimJobs`, each with a filter that ignores its observer's own body (`PhysicsPlugin` inserts `SimJobs` with `physics.sim_workers` workers when a game gives none, so perception uses workers by default; with no `SimJobs` the rays run serially, with the same results, BEH-23), and targets past the budget keep their memory until a later tick. A `Perceiver` keeps its queries and buffers across ticks, so a warm tick allocates nothing (BEH-20). Hearing comes from audio's `GameplayLoudness` events and direct `Stimulus` events, with loudness radii scaled by the observer's hearing; damage puts the victim straight into combat with its attacker. Awareness rises while a target is seen or heard and decays when it is not, crossing Suspicious, Alerted and Combat; memory keeps the last known point, velocity and aim point and forgets after `memory_s`. Reaching Alerted wakes the brain (`NewHostile`), damage wakes it (`Damaged`), and combat sets the brain's `COMBAT` flag. Brains read only `PerceptionMemory`; the information-hiding test checks that a target behind a wall never reaches it. Built-in tasks `move_to`, `attack`, `reload` and `find_threat` write `BrainActions` and read perception and `ActionOutcome` events. `bench_perceive` (64 observers, 64 targets, 4,096 candidates, all in range and in view) measures medians of 0.50 to 0.58 ms for a warm `Perceiver` on a 4-vCPU cloud host in release (0.805 ms before BEH-20), at the 0.5 ms hard limit but not reliably inside it, and over the 0.35 ms target. The limit is set for the reference runner, so whether it passes is a Person check there (BEH-23, review; carried to VER-20; `reviews/beh23-limit-ruling.md`); a broad phase for city load is BEH-24 (P5).

**Done (actions through gameplay, BEH-04).** `euc_gameplay::BotsPlugin` adds `gameplay.bot_controllers` before `gameplay.controllers`: for each `Bot` or `NpcBrain` controller it turns the pawn's `BrainActions` into the same `ControllerInput` a player's device writes (steering flat towards `move_to`, looking at `look_at` or along the walk, fire, aim, reload, use, crouch, sprint, jump), reports `Reached` once and `Blocked` after 45 ticks without progress as `ActionOutcome`, and turns `Damaged` events on perceiving pawns into damage stimuli. The arena test (`euc_gameplay_weapons/tests/arena.rs`) has a bot walk to a point on the standard course, perceive a target and shoot it through movement, the weapon and the damage pipeline, with no transform or health writes.

**Done (cover and position queries, BEH-06).** `cook_cover` walks the navmesh's wall edges (`NavMesh::boundary_edges`) every 1.5 m and keeps a point where collision blocks rays at knee and at 0.9 m within reach of the edge: `High` when it also blocks at 1.6 m, else `Low`. Each `CoverPoint` has where to stand, which way the cover faces, and whether a brain can lean out left or right; ledges and kerbs give none. `CoverIndex` buckets points in 8 m cells, answers radius queries with protection against a set of threats, lets one brain claim a point at a time (`claim`, `release`, `release_all`), marks points destroyed inside a box when geometry changes, and round-trips a versioned `.mcover` byte form that refuses damaged bytes. The position query runtime (`EqsQueryDef`, `.eqs.ron`) generates ring, grid or cover candidates around the querier or target, snaps them to the navmesh, then runs distance, line of sight, path cost, view cone and cover-facing tests as filters or normalised scores. `EqsRun::step` is sliced, and `EqsScheduler` shares `ai.eqs_evals_per_tick` (live, 256) across queries in flight, at most 64 at a time each, with the same result as a whole run. `EqsLibrary::builtin()` has the neutral `cover_from_threat`, `flank_point` and `retreat` queries from `examples/eqs/`. The golden scenarios on the navmesh test arena: cover picks the nearest high cover that faces the threat and hides from it, flank finds a point outside the target's view cone that sees it, and retreat backs off out of sight. `bench_eqs_flank` (32 points, five tests) measured about 45 µs in release, inside the 60 µs budget. The brains reach `euc_nav` through the `euc_behavior -> euc_nav` peer edge.

**Done (squads, combat library and difficulty, BEH-07).** `Squad` (a member list on an entity, with an optional squad `Blackboard`) and `coordinate_squads` (`ai.squads`, between perceive and decide). Each tick it gives members roles in order (leader, then rifleman, flanker and suppressor in turn), spreads them over the targets they know in combat so they do not all pile on one, and hands out attack tokens per target. At most the difficulty's `attack_tokens` brains (`ai.attack_tokens.normal` and `.hard`, live) hold one at once, and only members who see the target ask. A holder keeps its token while others wait for up to `token_hold_s` (4 s), then the member who has waited longest takes it. The result goes to a `SquadMember` component and, where a brain's layout declares them, the `attack_token`, `squad_role`, `squad_target` and `squad_target_pos` keys (and `shooters` on the squad's blackboard). `CombatTuning` holds `Difficulty` (Easy, Normal, Hard) and a `DifficultyTier` for each: tokens, reaction time (Normal 280 ms ± 60 ms, drawn from a bell curve on the brain's seeded stream), an aim error cone (Normal 3°, settling to 0.5° over 1.5 s on target, plus 4° per radian a second the target crosses the view), and how much recoil the brain pulls against. Difficulty changes only those, never the rules. Two new built-in tasks use them: `engage` fires at a seen target once its reaction time has passed, only while it holds the token when given one, and aims with the error cone; `suppress` fires bursts at the last known point while the target is out of sight and holds fire while it is in sight. Bots pull against recoil through gameplay's `ViewKick`, the same view correction a player's hand makes. `examples/combat.brain.ron` is the neutral combat brain. Perception changes with this work: combat awareness now holds until the meter falls below Alerted, and a target with zero visibility is not seen. The combat arena test (six brains against a player walking behind a wall) checks that shooters never exceed the tokens on Normal or Hard, that every member gets a turn, and that reaction times match the configured distribution within 2 ticks. In the gameplay arena, a bot pulling fully against the rifle's recoil keeps at least 90% of a two-second spray on target, against under half without. The 10-minute soak (six bots patrolling crossing paths, the target showing itself 10 s in every 25 s) has no bot still for more than 4 ticks while asked to move, never more than 2 shooters, and every bot walks and fires.

**Done (traces, inspection and agent surface, BEH-09).** A brain with `BrainFlags::DEBUG_TRACE` keeps a `BrainTrace`: a `BrainTraceRecord` per think (state path, transitions, the tree nodes that started, ticked, aborted or finished with their labels, actions, perception, squad role and token), up to 3,600 records. `ai.decide` moves each think's tree events out of the brain's runtime into it, so brains without the flag record nothing. `inspect_brain` returns one brain's whole state (asset, LOD, faction, squad, state, running nodes, every blackboard key and value, perception, actions, role and token), and `debug_draw` draws traced brains into a `DebugDraw` (view direction, a line to each target it knows, its move goal, its aim while firing). The engine server's `ai` namespace has `ai_list_brains`, `ai_inspect`, `ai_trace`, `ai_set_blackboard`, `ai_emit_stimulus`, `ai_squad_info`, `ai_stats` and `ai_validate_asset`, plus `ai_spawn_brain`, `ai_spawn_target` and `ai_make_squad` to set up a headless session. The combat arena's trace is the same on every run, and tracing a brain does not change what any brain does. Not yet: `ai_step_brain`, `ai_set_brain`, `ai_run_eqs` and `ai_run_arena`, and the studio's debugger panel.

**Done (bounded path cost, BEH-18).** The `PathCost` test runs navigation's bounded cost query (`PathCostQuery`, NAV-12) instead of a full path search. Its value is the search's cost (metres through polygon edges, weighted by area cost), it stops at `EQS_PATH_MAX_NODES` (64) polygons, and a filter's `max` is its cost limit, so a candidate that is too far, or behind a shut door, comes back as infinite without an unbounded search. Each polygon it expands spends one evaluation of `ai.eqs_evals_per_tick` on top of the test's own; a test may end a tick over the budget by at most 64, and `EqsScheduler` takes that out of the next tick, so the spend never runs ahead of the budget. Each query keeps one reused search. The cover, flank and retreat golden scenarios are unchanged, and `unreachable_targets_stay_within_the_budget` (a room behind a shut door) shows the node limit and the budget holding. `bench_eqs_flank` now measures about 16 µs in release.

**Done (smoke in sight checks, GAME-32).** `SightBlockers` is a resource of plain `euc_math::SightVolume`s and a blocking depth that gameplay writes each tick, since this crate sits below gameplay. Perception does not see a sight point when the volumes' summed optical depth from the eye reaches the blocking depth, and the EQS `LineOfSight` test fails there too (`EqsEnv::sight_blockers`). Tests are in gameplay's `tests/sight.rs`.

**Done (server bot fill, BEH-10).** A fill bot plays on one of the dedicated server's own seats: a `ConnectionId` in the range transport never allocates (`ConnectionId::local_seat`, with a generation per seat number), listed in netcode's `LocalSeats`. Its pawn's `Owner` is the seat, so netcode's server prediction steps it like a client's pawn. `gameplay_net.bot_frames` (`BotSeatsPlugin`) runs after netcode's take and `gameplay.bot_controllers` and before the first server prediction system, and turns each bot's controller intent into the seat's input frame with `euc_gameplay::frame_from_intent`: quantised as a client's frame is, with `BOT` set and the device kind its turning model matches (`Mouse`). An idle seat gets an empty `BOT` frame. A bot moves, fires (spending its weapon's `FireBucket`) and is recorded through the one server step, so a replay reproduces it without its brain. Anti-cheat judges seats with every validator and puts their findings in a seat tally, never a case. `seat_bot`, `unseat_bot`, `hand_to_client` and `hand_to_seat` move a pawn between a seat and a client. `ai.bot_fill` is the participant count to fill to (Session scope); nothing reads it yet. In `euc_gameplay_net/tests/bot_fill.rs`, 12 bots and 4 clients run 60 s with no stuck bot, every bot walking at least 10 m and firing, and no `Review` or `Restrict`.

**Done (bounded transition log, BEH-22, done).** A brain keeps its 16 latest state changes, so the log no longer grows for a server session's life.

**Done (the bot soak runs nightly, BEH-21, done).** The ten-minute combat bot soak (`bot_soak_ten_minutes`) is the nightly and release gate `gate.bot_soak`, in release; `cargo test` still skips it.

**Built (utility runtime and civilians, BEH-11, review).** A brain state can host a utility set instead of a tree: sets live in the brain asset as `utility` (format version 2; version 1 still loads), and `Hsm::running_host` names the deepest state's tree or set. `UtilityBatch::score` gathers each consideration's input into a column, normalises, shapes it with `ResponseCurve::eval_column` and multiplies with the compensation factor applied to every consideration, across all brains sharing a set, the same bits as one brain alone. `UtilitySet::select` takes the highest rank with a score above 0, keeps a running option still in its bucket's top N (inertia raises the current option's score), and otherwise draws among the top N by weight from the brain's own stream. The chosen option runs its tree, whose result is the state's for `TreeDone`. `ai.decide` runs a `Decider` in three passes (load and transition; one batch per asset and set; trees and write-back), so a brain without a set decides exactly as before. Where a brain's layout declares `threat`, `threat_level` and `threat_pos`, each think writes them from its own memory first. The civilian library (`idle`, `wander`, `notice`, `flee`, `cower`, `call_police`) and the `CallPolice` event, sent once per rising edge with only what the caller perceived, build `examples/civilian.brain.ron`. The civilian plaza (1,000 civilians in the P5 mix, a gunshot at the centre): all 219 within 60 m reacted within 1 tick of hearing it, 242 fled, 3 cowered, 256 called from at least 70 m, and nobody moved toward the shot; the scaled plaza is identical at any worker count. `bench_utility_12x4`: median 0.57 µs per brain. Minimal and Reduced brains still run their whole asset until BEH-13.

**Still to do.** The dedicated server's session start reading `ai.bot_fill` and opening and closing seats as clients join and leave, and backfill of a living bot by a human (BEH-16). Taking cover and flanking from squad orders, threat maps, the studio debugger panel, GOAP and the intent layer. Brains do not request paths yet (BEH-28). Decide without allocation (BEH-25), utility in traces and the `ai_*` tools (BEH-26), civilian conversation pairs (BEH-27) and civilians reacting to vehicles (BEH-29).

## Purpose and scope

Behaviour is the NPC brain framework. It decides what every non-player character wants and does
next: the shopkeeper closing up, the pedestrian who flees a gunshot, the squad flanking the
player, the bot filling a session soak. It gives designers four complementary
decision models (behaviour trees, utility AI, GOAP planning, hierarchical state machines) on one
shared runtime, plus perception, memory, tactical reasoning and squad coordination. It also hosts
an optional on-device intent layer for ambient conversation and reactions, under hard budgets and
safety filters, so the city can feel alive without letting a language model touch gameplay
authority. README D13 limits it: it runs only through `euc_inference`, only after a person
approves the feature, and never in deterministic or competitive modes.

Brains are ECS data. Thousands run per tick at mixed fidelity: full brains near the player,
simplified brains in the mid-range, and nothing at all off-screen (population takes over).

**In scope**

- `Brain` component and the brain runtime: tick scheduling, AI LOD, budgets, deterministic mode.
- Decision models: behaviour trees (BT), utility scoring, GOAP planner, hierarchical state machines (HSM), composable inside each other.
- `Blackboard` key/value memory per brain and shared per squad/faction.
- Perception: sight (cones, occlusion via batched raycasts), hearing (stimulus events), touch/damage, custom senses; awareness levels; memory with decay.
- Tactical layer: cover point generation and scoring, flanking, suppression, threat maps, position evaluation queries (EQS-style).
- Squad and faction coordination: roles, formation slots, shared targets, token-based attack permissions.
- Combat AI for shooters: target selection, engagement ranges, aim error models, reaction times, weapon use via gameplay actions.
- Driver task: NPC drivers follow navigation's lane graph and emit a `Drive` request in `BrainActions`; gameplay-framework turns it into `VehicleInput`. No vehicles edge.
- On-device intent and dialogue layer for ambient NPCs (`NpcIntentModel`), strict budgets and safety filters, behind one gated API (`IntentGate`) that narrative's mission slots also use.
- `euc_inference` (planned, L2): the engine's one ONNX runtime wrapper (README §7.2), owned here. `euc_behavior_intent`, `euc_post_ml` and verification's learned bots use it; none wraps `ort` itself.
- Bot brains for playtests, soaks and session fill (same runtime, bot-specific behaviours).
- Debugging, replay and agent surface for brains.

**Out of scope (owned elsewhere)**

- Path planning, avoidance, lane following: [navigation](navigation.md).
- Spawning, density, schedules across the city, emergency response dispatch: [population](population.md) (it creates brains and hands them goals).
- Executing actions (moving the pawn, firing weapons, using abilities, damage): [gameplay-framework](../gameplay/gameplay-framework.md). Brains *request* actions; gameplay *executes* them with the same rules as players.
- Pose selection and locomotion animation: [animation](../simulation/animation.md).
- Authored dialogue lines, barks content, missions: [narrative-cinematics](../gameplay/narrative-cinematics.md); behaviour triggers barks by key and supplies context.
- Graph editing UI for trees and state machines: graph-tools (studio).
- Model training and hosting: none in the engine (README D13). Model files are made outside the engine, imported as assets by [asset-pipeline](../assets/asset-pipeline.md), and approved by a person; there is no server inference fallback.
- Audio playback and acoustic propagation: [audio-engine](../audio/audio-engine.md); hearing reads its server-safe `GameplayLoudness` events (AUD-D6), not the audio thread.

## What to build

1. **`Brain` component and runtime**: per-entity brain with a root decision asset, LOD tier, tick interval, and state; a scheduler system that selects which brains tick this tick under a budget (round-robin with priority).
2. **Behaviour tree runtime**: compiled flat node arrays (SoA), composites (sequence, selector, parallel, random-weighted), decorators (condition, cooldown, timeout, loop, inverter), leaf tasks; event-driven re-evaluation (observer aborts) rather than full re-tick.
3. **Utility AI**: `UtilityScorer` trait, response curves (linear, logistic, exponential, piecewise from assets), considerations combined by product with compensation factor (Dave Mark's "Infinite Axis" style), dual-utility selection (rank buckets, then weighted random).
4. **GOAP planner (`GoapPlanner`)**: world state as bitset + small numeric facts, actions with preconditions/effects/costs, backward A* regressive search with depth and node limits, plan caching and replanning on invalidation.
5. **Hierarchical state machines**: states with enter/update/exit, transitions with guards, nested sub-machines; used for high-level modes (Idle, Investigate, Combat, Flee) whose states host BTs or utility sets.
6. **`Blackboard`**: typed keys declared in assets (`BbKey<T>`), fixed-layout storage per brain archetype, change notifications for observer aborts, shared blackboards for squads/factions.
7. **Action interface**: `BrainAction` requests (move, look, aim, fire, use ability, interact, play bark, play animation tag, enter vehicle, drive) written as components consumed by gameplay; completion/failure fed back as events. Game code registers custom actions via trait objects at startup. The driver task (v2, P5) turns navigation's `lane_follow_target` into a `Drive` request; gameplay-framework converts it into `VehicleInput` (behaviour has no vehicles edge).
8. **Perception (`Perception`)**: sense configs per archetype; sight cones with peripheral falloff, light-level and stance modifiers, occlusion via batched raycasts; hearing from `Stimulus` events built from audio's `GameplayLoudness` (loudness and propagation radius); damage and touch senses; awareness meter per target (unaware → suspicious → alerted → combat).
9. **Perception scheduler**: amortises raycasts across ticks (budgeted queue, priority by distance and threat), batches through physics `batch_raycast`.
10. **Memory**: per-brain target memory (last seen position/time/velocity, confidence decaying over time), shared faction memory for "known player positions" with propagation delays.
11. **Position evaluation queries (EQS-class)**: generate candidate points (grid, ring, navmesh samples, cover points), run tests (distance, line of sight, path cost, threat exposure), score and pick; sliced and budgeted.
12. **Cover system**: cover points generated offline from navmesh edges and collision (low/high cover, lean directions), stored per cell; runtime occupancy, scoring vs threat directions, invalidation on physics `GeometryChanged`.
13. **Threat and influence maps**: coarse per-squad 2D grids (4 m) of threat and control, updated incrementally, used by tactics and EQS tests.
14. **Squad coordination**: squad entity with roles (leader, suppressor, flanker, medic), formations, shared target allocation, attack tokens (max N simultaneous shooters on the player), callouts (bark triggers).
15. **Combat behaviours library**: engage, suppress, flank, retreat, peek-shoot from cover, grenade usage, chase/search, surrender; aim error model (spread grows with target speed, shrinks over time on target) and reaction time distribution per difficulty.
16. **Civilian behaviours library**: idle/ambient actions at smart objects, conversation pairs, panic/flee, cower, call police (a `CallPolice` event that population turns into an incident), react to vehicles (dodge).
17. **Smart objects**: world objects advertising interactions (bench: sit; ATM: use; car: enter) with slots, animation tags and utility hints; queried spatially.
18. **AI LOD**: tiers Full (≤ 50 m or engaged), Reduced (≤ 150 m: lower tick rate, perception amortised harder, no EQS), Minimal (≤ 400 m: HSM only, scripted motion), handed to population's virtual simulation beyond that.
19. **Intent layer (`NpcIntentModel`, `IntentGate`)**: optional per-NPC conversational/intent model; input is a structured context (persona, mood, recent events, player utterance or action), output is a constrained intent enum + optional dialogue text; runs async with deadlines; on-device only, through `euc_inference`; never on the tick critical path. `IntentGate` is the only entry point (budget gate, model, `IntentSafetyFilter`); ambient NPCs and narrative's mission slots both use it.
20. **Safety and budget filters for intent**: output schema validation, allow-listed intents per archetype, content filters (profanity, slurs, out-of-world references), rate limits per NPC and per player, global token budget, deterministic fallback to authored barks.
21. **Bot brains**: playtest, soak and session-fill bots built on the same runtime, driven through the same input path as players via gameplay (bots produce actions, never bypass server rules).
22. **Debugger and tracing**: per-brain timeline (decisions, scores, blackboard diffs, perception events), BT/HSM live highlight, utility score breakdown, GOAP plan view; recorded into replays.
23. **Agent surface**: inspect and edit brains, step a brain, force stimuli, run EQS, list decisions, validate assets (see Agent surface).
24. **Test scenarios and benchmarks**: standard AI arenas (cover arena, stealth yard, civilian plaza, bot soak) with scripted players and seeded outcomes.

## How it works

### Brain architecture

A brain is layered: perception feeds memory and the blackboard; a decision layer (HSM at the top,
hosting BTs, utility sets or GOAP plans inside states) picks behaviour; behaviour writes action
requests; gameplay executes them and reports back. The intent layer is a side channel that can
suggest goals and dialogue, filtered before the decision layer sees them.

```mermaid
flowchart LR
    subgraph Inputs
        ST[Stimulus events<br/>noise, damage, calls] --> PER
        RC[Batched raycasts<br/>physics SceneQuery] --> PER
        PER[Perception<br/>senses + awareness]
    end
    PER --> MEM[Memory<br/>targets, decay]
    MEM --> BB[Blackboard<br/>brain + squad + faction]
    SQ[Squad coordinator<br/>roles, tokens, targets] <--> BB
    INT[NpcIntentModel<br/>async, filtered] -.suggested intents.-> BB
    BB --> DEC
    subgraph DEC[Decision layer]
        HSM[HSM modes] --> BT[Behaviour trees]
        HSM --> UT[Utility sets]
        HSM --> GP[GOAP plans]
    end
    DEC --> EQS[EQS / cover / threat maps]
    EQS --> DEC
    DEC --> ACT[BrainAction requests<br/>components]
    ACT --> NAV[navigation<br/>PathQuery, MoveTarget]
    ACT --> GF[gameplay-framework<br/>execute: aim, fire, ability, interact]
    GF -->|ActionOutcome events| BB
```

### Tick timeline and budgets

Brains run in the fixed `Tick` schedule (server-authoritative in networked games; client-only for
cosmetic single-player civilians). Order inside a tick:

```text
Tick N (BehaviorSet ordering):
  Perceive   drain Stimulus events; dispatch budgeted raycast batch; update awareness   ~0.5 ms
  Coordinate squad target allocation, attack tokens, threat-map increments            ~0.1 ms
  Decide     tick selected brains: HSM -> BT/utility/GOAP; EQS slices                 ~1.0 ms
  Act        write BrainAction components; enqueue PathQuery via navigation           ~0.1 ms
  (gameplay-framework executes actions later in the same tick; outcomes arrive next tick)
  Intent     poll completed NpcIntentModel futures; filter; post to blackboards       ~0.05 ms
```

- **Brain scheduler**: each brain has `tick_interval` (Full = every tick, Reduced = every 4th,
  Minimal = every 15th at 60 Hz) and a phase offset derived from the entity index so load spreads
  evenly. A per-tick decide budget (cvar `ai.decide_budget_ms`, default 1.0 ms of critical path on
  14 workers) caps work; brains that miss their slot get priority next tick. Combat-engaged brains
  are never skipped.
- **Event-driven wake-up**: a brain also ticks immediately when its blackboard receives a
  high-priority change (damaged, new hostile target, squad order), regardless of interval. This
  keeps reaction times correct while sleeping brains cost nothing.
- **Parallelism**: brains are independent within a tick (they write only their own blackboard and
  action components; squad blackboards are written in `Coordinate` only). `Decide` uses
  `par_iter_mut` over brain chunks. Deterministic mode iterates in entity order and uses per-brain
  `Rng` streams split from the world seed.

### Behaviour trees

- Trees are cooked to a **flat node array** in depth-first order with child offsets, so ticking is
  a linear walk with no pointer chasing. Per-brain runtime state is a compact array of node states
  (status + small scratch, 8 bytes per node) stored in the `Brain` component's state pool slot.
- **Event-driven evaluation**: running trees resume from the active leaf instead of re-ticking from
  the root. Decorators observing blackboard keys register **observer aborts** (self / lower
  priority / both, as in Unreal's BT model); a key change marks the brain dirty, and the next tick
  re-evaluates from the aborting decorator.
- **Leaf tasks** are Rust types implementing `BtTask` (registered by name) or WASM tasks via
  [scripting](../gameplay/scripting.md) for mods. Async leaves (wait for path, wait for animation)
  return `Running` and are resumed by outcome events.

### Utility AI

- A utility set is a list of options, each with considerations. Each consideration maps an input
  (blackboard value, distance, health, ammo, time since last used) through a **response curve**
  to [0, 1]. Option score = product of considerations with the **compensation factor**
  `score + (1 - score) * (1 - 1/n) * score` to avoid penalising options with many considerations.
  The factor is applied to each consideration before the product, and then the product is
  multiplied by the option's weight. A consideration with no input (no perception record, no
  position, an option never chosen, a scorer returning a non-finite value) takes its `missing`
  value instead of the curve, and the factor still applies.
- **Dual utility**: options carry a rank; the highest non-zero rank bucket wins, then weighted
  random among the top N within it (seeded). Inertia bonus (+10% default) for the current option
  prevents dithering. Commitment: an option whose tree is still running is kept, with no draw,
  while it stays in its bucket's top N. Equal scores order by option index, so a tie with a top
  N of 1 goes to the lower index.
- Considerations are evaluated SoA across all brains sharing a utility set where possible, so the
  common case (many civilians with the same set) vectorises.

### GOAP

- World state is a 64-bit fact bitset plus up to 8 small numeric facts (ammo, health bucket).
  Actions declare preconditions/effects as masks plus numeric deltas, and a cost (static or scorer).
- Planner: **regressive A*** from the goal state (Jeff Orkin, F.E.A.R., 2006), heuristic = number
  of unsatisfied goal bits, hard limits 256 node expansions and plan length 8. Plans are cached
  per (archetype, goal, start-state hash) and invalidated when an executing action fails or a
  precondition-relevant fact changes.
- GOAP is used for mid-level problem solving (get a weapon, reach cover, open a path, call backup);
  moment-to-moment combat stays in BTs and utility for predictability.

### Perception

- **Sight**: per target candidate (from a spatial query of nearby relevant entities), test cone
  (FOV 120° default with peripheral falloff), distance, stance/light modifiers, then occlusion via
  raycasts to 2–3 points on the target (head, chest, pelvis). Raycasts go through a per-tick budgeted
  queue (default 4,096 rays/tick across all brains) submitted as one physics `batch_raycast`.
  Priority = threat × (1 / distance) × time since last check.
- **Hearing**: sounds go out once, as audio's server-safe `GameplayLoudness` events (AUD-D6),
  emitted by gameplay. `Perceive` drains them and builds a `Stimulus` (`kind`, `pos`,
  `loudness_db`, `instigator`) for each; non-sound stimuli (damage, touch, squad calls) are
  `Stimulus` events directly. Propagation is a cheap model: distance attenuation plus an occlusion penalty from
  a single raycast for loud events, plus an interior/exterior penalty when emitter and listener
  stand on navmesh polys with different `Interior` area flags. This runs on the server and links
  only `euc_audio_types`, never the mixer (server builds have no audio).
- **Awareness**: per (observer, target) meter rises with stimulus strength and decays without
  input; thresholds define states unaware → suspicious → alerted → combat. Designers tune rise/decay
  curves per archetype and difficulty.
- **Memory**: last known position/velocity/time and confidence; predicted position for search
  extrapolates along last velocity for ≤ 3 s, then the brain searches using EQS on the navmesh.
- **Information hiding**: brains never read the true position of a target they have not perceived
  (enforced by the perception API returning only memory records). This keeps NPCs fair and is the
  same rule [anti-cheat](../networking/anti-cheat.md) applies to clients.

### Tactics: EQS, cover and threat maps

- **EQS queries** = generator + tests + scoring, defined as assets. Example "find flank position":
  generate 32 navmesh points on a ring 10–25 m around the target, filter by path cost < 40 m and
  no line of sight from target's facing ±45°, score by distance to cover and threat map value.
  Queries run sliced (≤ 64 test evaluations per slice) and return asynchronously.
- **Cover points** are cooked per cell from navmesh boundary edges adjacent to tall collision
  (height ≥ 0.9 m low cover, ≥ 1.6 m high cover), with facing normals and lean/peek flags.
  Runtime state: occupant, last-used tick, destroyed flag (from physics `GeometryChanged`).
- **Threat maps**: per squad, a 64 × 64 grid of 4 m cells around the squad's area of operation;
  known enemies stamp line-of-fire cones; decays per tick. Used for "exposed?" tests.

### Squads and attack tokens

A squad is an entity with a `Blackboard` and member list. The squad coordinator runs before
`Decide`: assigns roles, allocates targets to minimise overkill, and hands out **attack tokens**
(default 2 concurrent shooters at the player on Normal difficulty, 4 on Hard). Members without a
token suppress, reposition or take cover. This is the main lever for fair, readable combat and is
directly tunable per encounter.

### Combat responsiveness

For a responsive feel against bots and NPCs: reaction time is sampled from a per-difficulty
distribution (e.g. Normal: 280 ms ± 60 ms) from first sighting to first shot; aim error starts as a
cone (e.g. 3°) that shrinks over 1.5 s on target and grows with target angular velocity; all of it
is deterministic per seed. Bots fire through the same gameplay weapon step as players on the
server; their shots resolve by the server's own trace at the live tick, as a client's damage does,
with no claim and no rewind. They never get hitscan shortcuts.

### Driver task

NPC drivers (police, traffic brains in active vehicles) run a driver task like any other leaf.
It asks navigation for a `LaneRoute`, calls `lane_follow_target` each tick, and writes a
`DriveRequest` (follow target, target speed, brake, horn) into `BrainActions::drive`.
[Gameplay-framework](../gameplay/gameplay-framework.md) converts it into `VehicleInput` through
the same writer players use. Behaviour never reads or writes vehicle types; the vehicle
footprint reaches navigation through the caller's `LaneCost`.

### Intent layer

```text
 Trigger (player speaks / acts near NPC, notable event, narrative mission slot)
   -> IntentGate::submit (the only entry point; refused if the feature is not approved, or in
      deterministic or competitive modes)
   -> Context builder: persona asset, mood, last 8 memory events, location tag, allowed intents
   -> Budget gate: per-NPC cooldown, per-player rate, global tokens/s, frame/tick deadline
   -> Model, called only by the gate (async; on-device NpcIntentModel through euc_inference, else none)
   -> Output: { intent: AllowedIntent, line: Option<String>, emotion }
   -> Safety filter: schema validate, intent allow-list, content filters, length limits
   -> Accepted: post intent to blackboard; line to narrative bark system (subtitled, TTS optional)
   -> Rejected / timeout: deterministic authored fallback bark keyed by intent
```

- The model **never** issues gameplay actions directly. It proposes one of an archetype's
  allow-listed intents (`Greet`, `Refuse`, `GiveDirections`, `Flee`, `CallPolice`, `Haggle`, …);
  the decision layer treats it as a utility consideration input, so authored logic keeps control.
- Inference runs off the tick on kernel `Background` jobs, on-device only; results are applied
  at the next tick boundary. Deadline default 1.5 s for dialogue, 300 ms for reactions; on timeout
  the authored fallback bark runs.
- In competitive and deterministic modes the intent layer is disabled (cvar forced off); bots never
  use it. In replays, accepted intents are recorded and replayed instead of re-inferred. A game
  turns it on only after a person approves the feature (README D13).
- Narrative's mission slots call `IntentGate::submit` with `max_chars` and `banned_topics`, so
  they share the budget gate and `IntentSafetyFilter`; only `IntentGate` calls the model trait.
- On-device models are delivered as assets (quantised weights) under a memory budget (default
  ≤ 1.5 GB across all loaded models on console baseline) and use the platform's NPU/GPU through
  `euc_inference`, the one ONNX runtime wrapper.

### Memory layout

| Data | Size | Notes |
|---|---|---|
| `Brain` component | 64 B | Asset handle, LOD, interval, phase, state pool slot, flags |
| BT node state | 8 B per node, typical tree 120 nodes | Pooled per brain archetype |
| Blackboard | Fixed layout per archetype, typically 256 B | Keys resolved at cook time to offsets |
| Perception memory | 16 records × 48 B | Ring buffer, decays |
| Awareness table | Sparse per observer, ≤ 8 targets | Sparse-set ECS storage |
| EQS query state | ≤ 4 KB per in-flight query | Pool of 512 |

Budget for 2,000 active NPC brains: ≤ 24 MB (tag `MemTag::Ai`), excluding intent models.

## Public API sketch

Signatures only. Canonical names owned here: `Brain`, `BehaviorTree`, `UtilityScorer`,
`GoapPlanner`, `Perception`, `Blackboard`, `NpcIntentModel`.

```rust
// ---------- Brain ----------
/// The NPC brain component. One per AI-controlled entity.
#[derive(Component, Clone, Debug, Reflect)]
pub struct Brain {
    pub root: AssetRef<BrainAsset>,        // HSM root (states host BTs / utility / GOAP)
    pub lod: AiLod,
    pub tick_interval: u8,                 // ticks between decides; derived from lod unless overridden
    pub faction: FactionId,
    pub squad: Option<Entity>,
    pub flags: BrainFlags,                 // Paused, DebugTrace, IntentEnabled, Bot
    state: BrainStateSlot,                 // pooled runtime state; not reflected
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Reflect)]
pub enum AiLod { Full, Reduced, Minimal, Virtual }   // Virtual = handed to population

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct FactionId(u16);

// ---------- Blackboard ----------
/// Typed key resolved to a fixed offset at cook time.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct BbKey<T: BbValue> { offset: u16, _t: PhantomData<T> }

pub trait BbValue: Copy + Send + Sync + 'static {}   // f32, i32, bool, Entity, WorldPos, Name, enums

#[derive(Component, Debug)]
pub struct Blackboard { /* layout handle + inline bytes + change bits */ }

impl Blackboard {
    pub fn get<T: BbValue>(&self, key: BbKey<T>) -> T;
    pub fn set<T: BbValue + PartialEq>(&mut self, key: BbKey<T>, value: T) -> bool; // true if changed
    pub fn changed_since(&self, tick: u64) -> BbChangeMask;
}

// ---------- Behaviour trees ----------
/// Cooked, flat, immutable tree shared by all brains that use it.
pub struct BehaviorTree { /* nodes: Box<[BtNode]>, task table, decorator observers */ }

impl BehaviorTree {
    pub fn node_count(&self) -> usize;
    pub fn validate(&self, registry: &BtTaskRegistry) -> Result<(), BehaviorError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum BtStatus { Success, Failure, Running }

/// Leaf task implemented in Rust (or bridged from WASM by euc_script).
pub trait BtTask: Send + Sync + 'static {
    const NAME: &'static str;
    type Params: Reflect + Default + Clone;
    fn start(&self, ctx: &mut BrainCtx<'_>, params: &Self::Params) -> BtStatus;
    fn resume(&self, ctx: &mut BrainCtx<'_>, params: &Self::Params, event: &ActionOutcome) -> BtStatus;
    fn abort(&self, ctx: &mut BrainCtx<'_>, params: &Self::Params) {}
}

pub struct BtTaskRegistry { /* name -> vtable */ }
impl BtTaskRegistry {
    pub fn register<T: BtTask>(&mut self, task: T);
}

/// Everything a brain may touch during decide. No direct World access.
pub struct BrainCtx<'a> {
    pub entity: Entity,
    pub tick: u64,
    pub bb: &'a mut Blackboard,
    pub squad_bb: Option<&'a Blackboard>,  // read-only in Decide
    pub perception: &'a PerceptionView<'a>,
    pub actions: &'a mut ActionWriter,
    pub paths: &'a mut PathRequests<'a, 'a>,   // from euc_nav
    pub eqs: &'a mut EqsRequests,
    pub rng: &'a mut Rng,
}

// ---------- Utility ----------
pub trait UtilityScorer: Send + Sync + 'static {
    /// An input value for a consideration. Must be pure: it reads only the brain's own data and
    /// perception through the view. Non-finite counts as missing.
    fn score(&self, view: &UtilityView<'_>) -> f32;
}

/// Entity, tick, blackboard, perception memory, position and the brain's `UtilityState`.
pub struct UtilityView<'a> { /* read-only */ }

pub enum UtilityInput { Key(String), DistanceTo(String), ThreatAwareness, ThreatDistance,
    TicksSinceChosen, Scorer(String) }

#[derive(Clone, Debug, Reflect)]
pub enum ResponseCurve {
    Linear { m: f32, b: f32 },
    Logistic { k: f32, x0: f32 },
    Exponential { k: f32 },
    Piecewise(SmallVec<[(f32, f32); 8]>),
}

/// Cooked SoA: options (name, tree, rank, weight), considerations flattened, inertia, top N.
pub struct UtilitySet { /* ... */ }
impl UtilitySet {
    pub fn select(&self, scores: &[f32], state: &mut UtilityState, running: bool, tick: u64,
        rng: &mut Rng) -> Option<UtilityPick>;
}

/// Sent by `ai.decide` when a think turns `BrainActions::call_police` on.
pub struct CallPolice { pub caller: Entity, pub at: WorldPos, pub suspect: Option<Entity>,
    pub seen_at: Option<WorldPos>, pub tick: u64 }

// ---------- GOAP ----------
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub struct GoapState { pub facts: u64, pub numeric: [i16; 8] }

#[derive(Clone, Debug, Reflect)]
pub struct GoapAction {
    pub name: Name,
    pub pre_mask: u64, pub pre_value: u64,
    pub eff_mask: u64, pub eff_value: u64,
    pub numeric_effects: SmallVec<[(u8, i16); 2]>,
    pub cost: f32,
    pub task: Name,                        // BtTask or sub-tree that executes it
}

pub struct GoapPlanner { /* actions, limits, plan cache */ }

impl GoapPlanner {
    pub fn new(actions: Arc<[GoapAction]>, limits: GoapLimits) -> GoapPlanner;
    pub fn plan(&self, start: GoapState, goal: GoapState, goal_mask: u64) -> Result<GoapPlan, PlanFailure>;
}

pub struct GoapPlan { pub steps: SmallVec<[u16; 8]>, pub cost: f32 }

// ---------- Perception ----------
/// Per-entity sensing component.
#[derive(Component, Clone, Debug, Reflect)]
pub struct Perception {
    pub senses: AssetRef<SenseConfig>,
    pub eye_offset: Vec3,
    pub awareness_scale: f32,              // difficulty multiplier
}

/// Read-only view given to brains: only perceived information, never ground truth.
pub struct PerceptionView<'a> { /* memory records, awareness table */ }

impl PerceptionView<'_> {
    pub fn known_targets(&self) -> impl Iterator<Item = &TargetMemory>;
    pub fn awareness(&self, target: Entity) -> Awareness;
    pub fn last_known(&self, target: Entity) -> Option<&TargetMemory>;
}

#[derive(Clone, Debug, Reflect)]
pub struct TargetMemory {
    pub target: Entity,
    pub last_pos: WorldPos,
    pub last_vel: Vec3,
    pub last_seen_tick: u64,
    pub confidence: f32,
    pub sense: SenseKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Reflect)]
pub enum Awareness { Unaware, Suspicious, Alerted, Combat }

/// Perceivable event. Sounds are built by Perceive from audio's `GameplayLoudness`;
/// damage, touch and squad calls are emitted as `Stimulus` directly.
#[derive(Event, Clone, Debug, Reflect)]
pub struct Stimulus {
    pub kind: StimulusKind,                // Gunshot, Footstep, Explosion, Shout, VehicleHorn, Damage, Custom
    pub pos: WorldPos,
    pub loudness_db: f32,
    pub instigator: Option<Entity>,
    pub faction: Option<FactionId>,
}

// ---------- Actions ----------
/// Requests written by brains, executed by gameplay-framework (L4) under game rules.
#[derive(Component, Clone, Debug, Default, Reflect)]
pub struct BrainActions {
    pub move_to: MoveRequest,              // translated into euc_nav MoveTarget
    pub look_at: Option<LookTarget>,
    pub aim: Option<AimRequest>,           // target + error cone
    pub fire: bool,
    pub ability: Option<ActionId>,         // opaque id registered by gameplay
    pub interact: Option<Entity>,          // smart object or vehicle
    pub bark: Option<Name>,                // dialogue key for narrative
    pub stance: Option<StanceRequest>,
    pub drive: Option<DriveRequest>,       // driver task; gameplay turns it into VehicleInput
    pub call_police: bool,                 // a rising edge sends `CallPolice`; gameplay ignores it
}

/// Written by the driver task. Gameplay-framework converts it into `VehicleInput`; no vehicles edge.
#[derive(Clone, Debug, Reflect)]
pub struct DriveRequest {
    pub follow: LaneFollowTarget,          // from euc_nav `lane_follow_target`
    pub target_speed_mps: f32,
    pub brake: f32,                        // 0..=1: stops, signals, hazards
    pub horn: bool,
}

#[derive(Event, Clone, Debug, Reflect)]
pub struct ActionOutcome { pub entity: Entity, pub action: ActionKind, pub result: ActionResult }

/// Registered by L4 gameplay to expose game-specific actions to brains without a dependency.
pub trait BrainActionProvider: Send + Sync + 'static {
    fn actions(&self) -> &[ActionDesc];
}

// ---------- Tactics ----------
pub struct EqsRequests { /* per-thread queue */ }
impl EqsRequests {
    pub fn request(&mut self, query: AssetRef<EqsQueryAsset>, ctx_target: Option<Entity>) -> EqsTicket;
}

#[derive(Component, Clone, Debug, Reflect)]
pub struct EqsResult { pub ticket: EqsTicket, pub best: Option<WorldPos>, pub score: f32 }

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct CoverPointId(u32);

pub struct CoverIndex { /* per-cell cover points + occupancy */ }
impl CoverIndex {
    pub fn query(&self, center: WorldPos, radius_m: f32, threat_dirs: &[Vec3], out: &mut Vec<CoverCandidate>);
    pub fn claim(&mut self, id: CoverPointId, by: Entity) -> bool;
    pub fn release(&mut self, id: CoverPointId, by: Entity);
}

// ---------- Intent ----------
/// Implemented by an on-device backend over euc_inference. Never called on the tick thread,
/// and never called directly from outside this crate: callers use `IntentGate`.
pub trait NpcIntentModel: Send + Sync + 'static {
    fn id(&self) -> &str;
    fn infer(&self, req: IntentRequest) -> BoxFuture<'static, Result<IntentResponse, IntentError>>;
    fn max_context_tokens(&self) -> u32;
}

#[derive(Clone, Debug, Reflect)]
pub struct IntentRequest {
    pub npc: Entity,
    pub persona: AssetRef<PersonaAsset>,
    pub allowed_intents: SmallVec<[IntentId; 16]>,
    pub context: IntentContext,            // mood, memory events, location tag, player utterance
    pub deadline_ms: u32,
    pub seed: u64,
    pub max_chars: Option<u16>,            // narrative's request: one filter for NPCs and mission slots
    pub banned_topics: SmallVec<[TopicId; 8]>, // added to the persona's list; checked by IntentSafetyFilter
}

#[derive(Clone, Debug, Reflect)]
pub struct IntentResponse { pub intent: IntentId, pub line: Option<String>, pub emotion: Emotion }

pub trait IntentSafetyFilter: Send + Sync + 'static {
    fn check(&self, req: &IntentRequest, resp: &IntentResponse) -> FilterVerdict;
}

/// The only entry point to intent: budget gate, then the model, then IntentSafetyFilter.
/// Ambient NPCs and narrative's mission slots both use it.
pub struct IntentGate { /* budgets, backends, filter, approval flag */ }
impl Resource for IntentGate {}
impl IntentGate {
    /// Refused when the feature is not approved, in deterministic or competitive modes, or over budget.
    pub fn submit(&mut self, req: IntentRequest) -> Result<IntentTicket, IntentRefusal>;
    pub fn poll(&mut self, ticket: IntentTicket) -> IntentPoll;   // Pending, Accepted(IntentResponse), Fallback(IntentId)
}

// ---------- Plugin and errors ----------
pub struct BehaviorPlugin { pub intent_backends: Vec<Arc<dyn NpcIntentModel>> }
impl EnginePlugin for BehaviorPlugin { /* registers systems in BehaviorSet, registries, agent surface */ }

#[derive(thiserror::Error, Debug)]
pub enum BehaviorError {
    #[error("unknown task {0} in tree {1}")]
    UnknownTask(String, String),
    #[error("blackboard key {0} missing in layout {1}")]
    MissingKey(String, String),
    #[error("brain asset invalid: {0}")]
    InvalidAsset(String),
    #[error("AI memory budget exceeded")]
    BudgetExceeded,
}
```

## Data formats and schemas

- **Brain asset (`BrainAsset`)**, authored as a graph in graph-tools (studio) and saved as RON:
  HSM states, transitions with guard expressions, per-state payload (`Tree(AssetRef)`, `Utility(AssetRef)`,
  `Goap { actions, goals }`), blackboard layout reference, sense config, LOD overrides.
- **Behaviour tree asset**: RON source `{ nodes: [{ id, kind, children, params, observers }] }`; cooked
  to a flat binary (`.mbt`): node array, param blob, resolved task indices, blackboard offsets,
  version and schema hash. Cook fails on unknown tasks or keys (no runtime surprises).
- **Utility set asset**: options with rank, weight, considerations (`input`, `curve`, `clamp`), inertia.
  Utility sets live in the brain asset as `utility: [(name, set)]`, and a state names one with
  `utility: Some(name)` instead of a tree. The brain asset is at format version 2 and still loads
  version 1, which has no utility sets.
- **GOAP domain asset**: fact names → bit indices, numeric fact names, actions, goals with priorities.
- **Blackboard layout asset**: ordered typed keys; cooked offsets; shared layouts for squads/factions.
- **Sense config asset**: sight FOV, range, peripheral curve, light/stance modifiers; hearing
  threshold; awareness rise/decay curves per difficulty.
- **EQS query asset**: generator kind + params, ordered tests with filter/score mode and weights.
- **Cover data (`.mcover`)**: per cell, cooked from navmesh and collision: points (cell-local f32,
  normal, height class, flags), stored with the cell's nav artifacts.
- **Persona asset** (intent layer): name, background summary (≤ 400 tokens), speech style, allowed
  intents, banned topics, fallback bark table keyed by intent, voice id for TTS.
- **Brain trace (`.mbtrace`)**: per-brain decision log (tick, node/option, score breakdown, bb diffs)
  in a compact binary ring; exported as JSON for agents; embedded in replays when tracing is on.
- **Network**: brains run on the server; only their *effects* replicate (pawn movement, animation
  state, barks as events). Debug traces never replicate. No brain state crosses the wire, which
  keeps bandwidth flat as AI counts grow.
- **CVars owned**: `ai.decide_budget_ms` (1.0), `ai.perception_rays_per_tick` (4096),
  `ai.lod_distances_m` ([50,150,400]), `ai.reduced_interval` (4), `ai.minimal_interval` (15),
  `ai.attack_tokens` (per difficulty table), `ai.intent.enabled` (false; a game sets it true in single-player only after a person approves the feature; forced off in MP, competitive and deterministic modes),
  `ai.intent.global_tokens_per_s` (2000), `ai.intent.deadline_ms` (1500), `ai.trace` (off).

## Integration points

| Module | Behaviour consumes | Behaviour provides |
|---|---|---|
| [navigation](navigation.md) | `PathRequests`, `PathQuery`, `PathResult`, `MoveTarget`, `NavMesh` spatial queries, `Crowd` | Movement intent per brain |
| [physics](../simulation/physics.md) | `SceneQuery::batch_raycast` for sight; `overlap` for nearby candidates; `CollisionEvent` for touch; `GeometryChanged` to invalidate cover | — |
| [animation](../simulation/animation.md) | `AnimNotify::ActionFinished { tag }` to resume leaves (e.g. reload done), `AnimGraphInstance` parameters for look-at/aim | Look/aim targets and stance as animation inputs |
| [world-partition](../world/world-partition.md) | None directly (not a listed peer dependency). Candidate targets come from physics `overlap` and an internal per-cell smart-object grid; interior/exterior for hearing comes from the navmesh `AreaId` (`Interior`) | — |
| [population](population.md) | — (population depends on behaviour: it writes goals as blackboard keys and maps tiers to `AiLod`) | `Brain`, `AiLod`, brain assets per archetype, `Stimulus`, `CallPolice` events |
| [gameplay-framework](../gameplay/gameplay-framework.md) (L4) | `ActionOutcome` events; registered `BrainActionProvider`s; `GameplayLoudness` from weapons, footsteps, explosions and horns; `Stimulus` for damage | `BrainActions` component read by gameplay controllers (a `Drive` request becomes `VehicleInput`); bot brains feeding the same action path as players |
| [narrative-cinematics](../gameplay/narrative-cinematics.md) (L4) | Bark playback for `BrainActions::bark`; mission overrides of brain assets | Brain state queries for scripted scenes; `IntentGate::submit` and `poll` (`IntentRequest` with `max_chars`, `banned_topics`) for mission slots; only the gate calls the model |
| [scripting](../gameplay/scripting.md) | WASM-bridged `BtTask` and `UtilityScorer` implementations | Stable task/scorer ABI described by `euc_reflect` |
| graph-tools (studio) | — | BT, HSM, utility, GOAP and EQS node types described through `euc_reflect`; the adapters live in graph-tools (GRAPH-D2) |
| [audio-engine](../audio/audio-engine.md) (`euc_audio_types`) | `GameplayLoudness` events (AUD-D6), the one source for NPC hearing | — |
| [post-upscaling](../rendering/post-upscaling.md), [verification](../ai-tooling/verification.md) | — | `euc_inference` for `euc_post_ml` and learned bots; neither wraps `ort` itself |
| [verification](../ai-tooling/verification.md) | — | Bot brains, deterministic AI arenas and trace exports for its bots and gates |
| [kernel](../core/runtime-kernel.md), [ecs](../core/ecs.md) | `JobSystem` (Background jobs for intent), `Tick` schedule, sparse storage for awareness | Systems in `BehaviorSet::{Perceive, Coordinate, Decide, Act, Intent}` |
| [diagnostics](../core/diagnostics.md) | `DebugDraw`, `Metrics`, `BudgetMonitor` | `euc.behavior.*` spans and metrics |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `ai.*` commands |

**Interface requests**

- **gameplay-framework**: read `BrainActions` in the AI controller path, turn `Drive` into
  `VehicleInput`, and emit `ActionOutcome`; emit gunshots, footsteps, explosions and vehicle horns
  as audio's `GameplayLoudness` only (behaviour builds `Stimulus` from it), and damage as `Stimulus`.
- **physics (answered)**: `batch_raycast` takes caller-provided ray and hit buffers (no
  allocation); each `RayHit` carries the collider's `Collider::user_tag`.
- **narrative-cinematics (answered)**: accepted free text plays only through narrative's
  dynamic-slot path (subtitled, flagged as generated, filtered), and mission slots call
  `IntentGate::submit` and `poll`.

## Performance budgets

Measured on the console-baseline machine (README §2.1). Behaviour's worker-time budget at P7 city load:
≤ 1.8 ms total (perceive 0.5, coordinate 0.1, decide 1.0, act and
intent 0.2). On the critical path, game AI together has 0.85 ms (README §2.3). Server bot fill (P6, 128 Hz sessions of ≤ 48): ≤ 0.6 ms per tick for 48 bots.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Active brains near player (P5, v2) | 200 Full + 350 Reduced + 450 Minimal pedestrians, plus police and driver brains | — | P5 city soak scenario |
| Active brains near player (P7, v3) | 300 Full + 700 Reduced + 1,000 Minimal pedestrians, plus police and driver brains | — | Flagship city soak scenario |
| Decide wall time, P7 mix, 14 workers | ≤ 1.0 ms/tick | 1.5 ms | `euc.behavior.decide` span |
| BT tick, 120-node tree, resume path | ≤ 1.5 µs | 4 µs | `bench_bt_resume` |
| Utility set, 12 options × 4 considerations | ≤ 2 µs | 5 µs | `bench_utility_12x4` |
| GOAP plan, 20 actions, depth ≤ 6 | ≤ 30 µs | 80 µs | `bench_goap_plan` |
| Perception raycasts | ≤ 0.35 ms for ≤ 4,096 rays/tick | 0.5 ms | `euc.behavior.perceive` span; `bench_perceive` (0.46 to 0.87 ms, medians 0.50 to 0.58 over five runs, on a 4-vCPU cloud host, three runs quiet and two noisier, with the wall in physics, rays on `SimJobs` and the nearest-hit ray walk; main before it 0.52 to 0.92 ms (medians 0.57 to 0.66) in the same runs; at the hard limit, not reliably inside it; no reference-runner sample yet, a Person check carried to VER-20: BEH-23) |
| Reaction time accuracy vs configured distribution | ± 1 tick | ± 2 ticks | combat arena test |
| EQS query (32 points, 4 tests) | ≤ 60 µs total, sliced | 150 µs | `bench_eqs_flank` |
| Server bot fill: 48 bots at 128 Hz | ≤ 0.6 ms/tick | 1.0 ms | 128 Hz session soak (server) |
| Intent: on-device inference latency (short reply) | ≤ 600 ms p95 | 1,500 ms | intent bench on console baseline |
| Intent: CPU on critical path | 0 ms (async only) | 0.05 ms (polling) | `euc.behavior.intent` span |
| Intent model memory | ≤ 1.5 GB | 2 GB | `MemTag::AiModels` budget |
| Brain memory, 2,000 brains | ≤ 24 MB | 32 MB | `MemTag::Ai` budget |
| Allocations in Decide/Perceive | 0 | 0 | allocation-counting harness |

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `bonsai-bt` | latest stable; verify current version at implementation time | 0 (P2 prototype) | Quick behaviour-tree runtime for P2 enemies behind `euc_behavior` | Pointer/enum tree per instance (no flat shared trees), no observer aborts, no budgeting | Replace with in-house flat cooked BT by P3; keep API shape learnings |
| `big-brain` | latest stable; verify | Reference | Utility AI design reference (scorers, thinkers, actions in ECS) | Tied to its host engine's ECS; per-entity scorer entities cost too much at 2k NPCs | Reimplement utility SoA in-house from P3; borrow the scorer/action split |
| `dogoap` / GOAP crates | latest stable; verify | Reference | GOAP planner reference | Not budgeted, allocates, no plan caching | In-house regressive A* with fixed limits from P4 |
| `statig` | latest stable | 1 | Hierarchical state machine runtime for v1 HSM modes | Compile-time machines; our HSMs are data assets edited in the GUI | Use for engine-internal machines (brain lifecycle); data-driven HSM runtime in-house by P3 |
| `pathfinding` | latest stable | 0 | Oracle for GOAP search tests | Allocates per call | Test-only |
| `ort` (ONNX Runtime bindings) | 2.x; verify | 1 | On-device inference for small intent models, the ML upscaler and learned bots, wrapped once in `euc_inference` | C++ runtime + FFI (`unsafe` lives in `euc_inference`, not here); console support varies; large binary | Wrap only in `euc_inference` (README §7.2); evaluate pure-Rust `candle`/`burn` backends for consoles; move to platform NPU runtimes per platform. Why: portability and memory control |
| `candle` / `burn` | latest stable; verify | 1 | Pure-Rust backends inside `euc_inference` for quantised small language models | Performance vs vendor runtimes; operator coverage | Use where they meet the p95 latency budget; contribute kernels upstream |
| `rustrict` or equivalent | latest stable; verify | 1 | Baseline profanity/content filter in `IntentSafetyFilter` | English-centric; easily bypassed | Layer with per-locale lists, classifier model, and allow-listed intents; human-reviewed policy |

All licences above are MIT or Apache-2.0 (verify each at adoption). Model weights carry their own
licences; [asset-database](../assets/asset-database.md) `Provenance` must record them and a human
must approve each model before it ships. No open-source BT/utility/GOAP stack meets the
2,000-brain budget, so the decision runtime is in-house from v2.

## Everything needed to be fully operational

- **Gameplay hooks** (L4): AI controller that reads `BrainActions`, executes through the same
  movement/weapon/ability code as players, and emits `ActionOutcome`; `Stimulus` emission from
  weapons, footsteps, explosions, vehicles.
- **Navigation and physics** integration (batched raycasts, path requests, cover cook from navmesh).
- **Content**: default brain assets (`Civilian`, `ShopKeeper`, `Police`, `Gang`, `Soldier`,
  `Bot`), BT task library, utility consideration library, GOAP domains (combat support, civilian
  errands), sense configs per difficulty, EQS query library (cover, flank, retreat, search), persona
  library with fallback barks.
- **Editor tooling** (via graph-tools (studio) and editor-shell (studio) panels):
  - BT / HSM / utility / GOAP / EQS graph editors with live debug highlight during PIE.
  - Brain debugger panel: select an NPC, see HSM state, active BT node, utility scores, blackboard,
    perception (cones drawn in viewport), memory, plan, intent requests and filter verdicts.
  - Encounter tuning panel: attack tokens, difficulty curves, reaction times; one-click "run arena".
  - Persona editor with an "ask this NPC" test console showing raw and filtered output.
- **Intent infrastructure**: `euc_inference` and at least one on-device backend meeting latency
  budget on console baseline; `IntentGate`; safety filter set; a person's approval of the feature
  per game; consent/rating settings exposed to players (toggle generated dialogue off).
- **Verification**: AI arenas as golden scenarios; bot soaks; intent red-team suite.
- **Docs**: rustdoc, `AGENT.md` with invariants; designer guide for choosing BT vs utility vs GOAP.

### Definition of done (v1, P3)

- [ ] Items 1, 2, 5–12, 14–15, 21–24 of "What to build" exist behind the API in this doc.
- [ ] Brains run in the `Tick` schedule with LOD intervals and a decide budget enforced by `BudgetMonitor`.
- [ ] Perception never exposes unperceived ground truth (property test passes).
- [ ] P3: 15 bots fill the 16-client soak on the P3 mission with cover use and attack tokens; zero stuck bots in a 1-hour soak.
- [ ] Deterministic AI arena replays bit-identically across 1/4/14 workers.
- [ ] Brain debugger panel and agent surface work in PIE.
- [ ] All hard-limit budgets met at P3 scale.

v2 (P5) adds: utility and GOAP runtimes, civilian library, smart objects, threat maps,
LOD at the P5 load (1,000 pedestrian brains plus brains for police and drivers in active vehicles,
≈ 1,100 total), the driver task, and the on-device intent layer with safety filters in single-player
once a person approves it. P6 adds server bot fill in
128 Hz sessions of ≤ 48.
v3 (P7) adds: bot fill at 128 Hz with 150 participants, learned behaviour components through `euc_inference` (imitation-trained policies as
`UtilityScorer`s, each approved by a person, off in deterministic and competitive modes), persistent NPC memory across sessions, flagship-scale soak.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | BT composites/decorators/aborts, utility curves and compensation, GOAP search and caching, HSM transitions, blackboard change bits, awareness curves | 100% of node kinds covered; line coverage ≥ 90% for runtimes |
| Property (`proptest`) | Random BTs vs a naive recursive interpreter: identical status sequences for random event streams | 10k cases per CI, 1M nightly; zero divergences |
| Property | GOAP: every returned plan is valid (applying effects from start reaches goal) and cost ≤ oracle optimal × 1.0 within limits | Zero invalid plans |
| Property | Information hiding: brains given random worlds never read positions of targets with `Awareness::Unaware` and no memory | Zero leaks (instrumented `PerceptionView`) |
| Determinism | AI arenas 10k ticks, 1/4/14 workers, deterministic mode | Bit-identical action streams and snapshot hashes |
| Golden | Brain trace JSON for scripted arena scenarios (cover arena, stealth yard, civilian plaza) | Matches approved goldens; diffs need designer approval |
| Integration | Combat arena: squad of 6 vs scripted player; measure shooters at once, time-to-first-shot | Concurrent shooters ≤ attack tokens 100% of ticks; reaction time within ± 2 ticks of configured distribution |
| Integration | Civilian plaza: gunshot at centre | ≥ 95% of civilians within 60 m begin flee/cower within 0.5 s; zero civilians run toward the shot |
| Bot soak | 150-participant server at 60 Hz, 50 bots + 100 simulated players, 1 hour | Zero stuck bots > 10 s; decide budget never exceeded by > 10% |
| Intent red-team | 5k adversarial prompts per locale against each persona | 0 disallowed content shipped to output; ≥ 99.5% schema-valid; 100% intents in allow-list |
| Intent latency | 1k on-device requests on console baseline | p95 ≤ 600 ms; timeouts fall back to authored barks 100% |
| Perf | Bench suite in Performance budgets | Hard limits block merge; > 5% regression blocks unless approved |
| Fuzz | Cooked BT/GOAP/EQS asset loaders; intent response parser | 1 CPU-hour nightly, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: crates and stubs from the API sketch; compile-only. Context: this doc, ECS API, nav `PathRequests`.
2. **Brain runtime and scheduler**: `Brain`, LOD intervals, phase offsets, decide budget, event wake-up. Gate: scheduler unit tests, budget test with 5k brains.
3. **Blackboard**: layouts, cooked offsets, change bits, squad blackboards. Gate: property test vs `HashMap` model.
4. **BT runtime**: cooker (RON → flat binary), interpreter, observer aborts, task registry. Gate: BT property test vs naive interpreter; `bench_bt_resume`.
5. **Action interface**: `BrainActions`, `ActionOutcome`, `BrainActionProvider`; paired task in `euc_gameplay` for the AI controller. Gate: an arena bot moves and fires through the same gameplay path as players.
6. **Perception**: senses, batched raycast scheduler, `Stimulus` hearing, awareness, memory, information-hiding view. Gate: information-hiding property test; perceive budget.
7. **Cover and EQS**: cover cook processor, `CoverIndex`, EQS runtime and library. Gate: flank/cover golden scenarios.
8. **Squads and combat library**: roles, attack tokens, combat BTs, aim error and reaction models. Gate: combat arena integration test; P3 bot soak.
9. **HSM data runtime** and brain asset format.
10. **Utility runtime** (SoA evaluation) and civilian library. Gate: civilian plaza test.
11. **GOAP planner** with caching. Gate: GOAP property tests; plan bench.
12. **Threat maps and AI LOD tiers** at the P5 load (≈ 1,100 brains), then 2,000+ for P7. Gate: P5 city soak budgets.
13. **Intent layer**: `euc_inference`, `IntentGate`, context builder, budget gate, filters, fallback barks, one on-device backend, replay recording. Gate: red-team suite and latency gate; human sign-off.
14. **Debugger, traces, agent surface**; editor panels as separate tasks in editor crates.

### Context to give agents

- This doc; nav, physics query and animation API sections; ECS sparse storage and events; the
  AI arena scenario files and golden traces; for intent tasks the persona schema, filter policy and red-team set.

### Invariants to put in every prompt

1. Brains never mutate the world directly; they write `BrainActions`, blackboards, and requests.
2. Brains only see perceived data through `PerceptionView`; ground truth is never read in decision code.
3. Decide and Perceive allocate nothing and respect the per-tick budget; overflow rolls to the next tick.
4. NPCs and bots act through the same gameplay rules as players (no hitscan or movement shortcuts).
5. The intent layer never runs on the tick critical path, never emits actions directly, and every output passes `IntentSafetyFilter` with an allow-listed intent.
6. Intent is disabled in competitive and deterministic modes; replays use recorded intents.
7. Deterministic mode: entity-ordered iteration, per-brain `Rng` streams, no wall-clock reads.

### Known traps for agents

- Reading another entity's `Transform` inside a BT task to "fix" a perception bug (breaks information hiding and fairness).
- Re-ticking the whole tree from the root every tick (correct but 10× slower; perf gate catches it).
- Utility scores outside [0, 1] or NaN from unclamped curves; validator must reject the asset.
- Tuning difficulty by giving bots perfect aim with a random miss roll instead of the aim error model.
- Letting the intent layer's free text decide gameplay outcomes ("the NPC agreed to give you the car").
- Fixing a flaky golden by loosening the comparison instead of seeding the RNG stream.

### Human review required

- Turning the intent feature on for a game (README D13), intent safety policy, filter lists, persona content, any model added or updated, difficulty
  defaults, attack-token defaults, determinism rules, and budget relaxations.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under `ai.`. World commands take a
`world` argument. Mutating commands need `world.write`; `ai.run_arena` needs `session.manage`.
`ai.intent_test` needs `asset.read` and runs a local backend only, because a remote call is an
`External` side effect that needs human approval. Its audit entry keeps the full prompt and response.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `ai.list_brains` | `{world, bounds?, lod?, faction?, limit}` | `[{entity, asset, lod, hsm_state, awareness_max}]` | None |
| `ai.inspect` | `{world, entity}` | `{hsm_state, bt_active_node, utility_scores, goap_plan, blackboard, perception, memory}` | None |
| `ai.trace` | `{world, entity, ticks}` | Brain trace JSON | Enables tracing for that brain for the window |
| `ai.set_blackboard` | `{world, entity, key, value}` | `{ok}` | Writes key; wakes brain |
| `ai.emit_stimulus` | `{world, kind, pos, loudness_db, instigator?}` | `{ok}` | Emits `Stimulus` next tick |
| `ai.set_brain` | `{world, entity, asset}` | `{ok}` | Swaps brain asset (resets state) |
| `ai.step_brain` | `{world, entity}` | Decision record | Ticks one brain in a paused headless world |
| `ai.run_eqs` | `{world, query_asset, querier, target?}` | `{candidates: [{pos, score, tests}]}` | None |
| `ai.validate_asset` | `{asset}` | `[{severity, node, message}]` | None |
| `ai.squad_info` | `{world, squad}` | `{members, roles, tokens, targets}` | None |
| `ai.stats` | `{world, ticks}` | `{brains_by_lod, decide_ms, perceive_ms, rays, skipped, eqs}` | None |
| `ai.run_arena` | `{scenario, seed, difficulty, ticks}` | `{result_summary, trace_ref, snapshot_hash}` | Runs headless scenario |
| `ai.intent_test` | `{persona, context, utterance}` | `{raw, filtered, verdict, latency_ms}` | Calls the local intent backend (dev only) |
| `ai.intent_stats` | `{world, seconds}` | `{requests, accepted, rejected_by_rule, timeouts, tokens}` | None |

Invariants exposed via `surface.invariants {namespace: "ai"}`: the seven invariants from "Implementing with AI".

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P3–P4 | Brain runtime with LOD intervals; flat BT; HSM; blackboard; perception with batched rays; cover and EQS; squads and attack tokens; bots; debugger | P5 needs civilians at ≈ 1,100 brains (P7: 2,000+), utility/GOAP, smart objects |
| v2 | P5–P6 | Utility SoA runtime, GOAP, smart objects, threat maps, full AI LOD, driver task, on-device intent layer in single-player through `euc_inference` with safety filters (once a person approves it); server bot fill in 128 Hz sessions of ≤ 48 (P6) | P7: 150 participants at 128 Hz, persistent world and long-lived NPC memory |
| v3 | P7 | Bot fill at 128 Hz with 150 participants; learned components through `euc_inference` (imitation-trained combat policies from human play telemetry, plugged in as scorers/tasks, each approved by a person and off in deterministic and competitive modes); persistent NPC memory across sessions; agent-authored behaviours validated by arena gates | — (10-year target) |

10-year notes: designers will mostly describe behaviour in natural language and agents will emit
BT/utility assets; the cooked asset formats, validators and arena goldens are what make that
safe. Learned policies are allowed only behind the same `BrainActions` interface, through
`euc_inference`, with arena gates and a person's approval, and never in deterministic or
competitive modes, so they can never exceed player rules.

## Risks and open questions

- **LLM safety and rating.** Generated lines can break age ratings or tone. Mitigation: allow-listed
  intents, multi-stage filters, generated lines flagged in subtitles, player opt-out, human-approved
  personas, red-team gate per release.
- **Intent latency on consoles.** Small models may not hit 600 ms p95 on console NPUs. Mitigation:
  authored fallback always available; pre-generate common replies at cook time. No server fallback (README D13).
- **Decision model sprawl.** Four models can confuse designers and agents. Mitigation: HSM at top
  level always; designer guide; validator warns on GOAP use for moment-to-moment combat.
- **Perception cost spikes** in big firefights (many shooters, many observers). Mitigation: ray
  budget with priority; hearing-only updates for low-priority observers.
- **Fairness vs challenge** for bots in competitive modes. Mitigation: same rules as players,
  difficulty only via reaction/aim models and tokens; anti-cheat validators also run on bot input.
- **Decided (delegated review, 2026-10-23):** EQS and cover stay in behaviour. Navigation provides
  only semantics-free spatial queries (`boundary_edges`, `nearest_poly`, `find_path`,
  `PathCostQuery`, raycasts, random points) and never depends on behaviour. Cover classification,
  claims, threat scoring and query assets stay in `euc_behavior`. Other consumers (population, a
  game's player cover in gameplay) read `CoverIndex` through their existing edges and do not cook
  their own. Any new query EQS needs is added to navigation's public API as a bounded, budgeted
  query, as NAV-12 did. (project review file `reviews/open-questions-aim-cover.md`).
- **Decided: `euc_inference`** (planned, L2, owned here): the engine's one ONNX runtime wrapper
  (README §7.2), with on-device NPU/GPU/CPU backends, model residency and budgets. The intent layer,
  `euc_post_ml` in [post-upscaling](../rendering/post-upscaling.md) and
  [verification](../ai-tooling/verification.md)'s learned bots use it; none wraps `ort` itself.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| BEH-D1 | HSM on top, with BT / utility / GOAP hosted inside states | Predictable high-level modes; right tool per sub-problem | One model for everything (BT-only lacks scoring; GOAP-only is unpredictable in combat) |
| BEH-D2 | Cooked flat BTs with event-driven observer aborts | Linear memory walk; brains sleep until something changes | Per-instance node graphs re-ticked from root |
| BEH-D3 | Brains write action requests; L4 gameplay executes them | Respects layering; NPCs obey player rules | Brains calling gameplay directly (upward dependency, rule bypass) |
| BEH-D4 | Perception API exposes only perceived memory | Fair, believable NPCs; mirrors anti-cheat information hiding | Direct world reads with "pretend" checks |
| BEH-D5 | Hearing via `Stimulus` built from audio's server-safe `GameplayLoudness` (AUD-D6), not audio voices | One sound event for audio and AI; works on servers without the mixer; deterministic | Hooking audio voices (client-only, nondeterministic); a second gameplay sound event for AI |
| BEH-D6 | Attack tokens as the primary combat pacing lever | Readable, tunable encounters; cheap | Per-NPC aggression randomness only |
| BEH-D7 | Intent is advisory, async, allow-listed and filtered, on-device through `euc_inference` behind `IntentGate`; on only after a person approves the feature; off in competitive and deterministic modes (README D13) | Keeps authority with authored logic; safe; no tick cost | LLM-driven actions; synchronous inference; server inference fallback |
| BEH-D8 | AI LOD tiers with interval scheduling and event wake-up | 2,000 brains in ~1 ms; reactions stay sharp | Uniform tick rate for all brains |
