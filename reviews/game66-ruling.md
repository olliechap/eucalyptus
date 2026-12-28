# GAME-66 ruling: ability target trace (2026-12-28)

Decision Maker (delegated by the project owner). Read: `e35b2d8e` on `saves-batch`, after GAME-60.
Nothing was built or run. Expands the GAME-66 outline and the GAME-66 point of `reviews/saves-batch-ruling.md`.

**Ruling: GAME-66 stays one WP, size M. One new task, `TraceTarget`, sits in the linear task list. It looks along the
owner's aim as a weapon does, sets the activation's target when it finds one, and does what `on_miss` says when it
does not. It never waits.** No `engine/layers.ron` edit, new crate, third-party crate, setting, bench or golden. Old
ability files load as before.

## Findings that shape the ruling

- **The eye alone is not where the reticle points.** A pawn with an `AimRig` aims from over the shoulder.
  `solve_aim` turns that into a direction from the eye, and weapons use it (`aim_of`). A trace along the plain look
  would miss what the reticle covers.
- **`solve_aim` meets every layer.** `solve_aim_with` takes the trace of the aim line as a closure, so the ability's
  own layers can be used for it. `first_hit` and `pawn_query` in `aim.rs` are private.
- **`ShotPasses::sweep` does the rest.** It takes a radius of 0 (a ray) or more (a ball), leaves out the owner's body
  and hit zones, and goes through the owner's own mount and those aboard.
- **What is hit is often not the target.** A hit zone's collider is an entity of its own, whose `HitZoneCollider`
  names the owner. A wall may have an entity too, so "the hit has an entity" does not make it a target.
- **A wide ball is stopped by things that the ray clears.** A ball swept past a pillar meets the pillar while the
  reticle is on the enemy beyond it. A ball that starts in contact is a hit at 0 m.
- **`ResolvedTask` is `Copy`, and a `TagSet` is not.** The resolved filter needs a place of its own.
- **`AbilityTaskEvent` derives `Eq`.** A hit point holds floats. `ActiveAbility` derives `Eq` too, and is what a
  snapshot restores.
- **The cost is paid before the first task,** so a miss has been paid for (GAME-18).
- **An instance's key is its tick and slot.** Logic that cancels its own ability and starts it again in the same tick
  makes a new instance with the same key. Code that ends "the instance with this key" after calling the logic could
  end the new one.
- **`CombatPlugin` works without physics,** and `tests/abilities.rs` uses it so. That has to stay.
- **`gameplay.abilities` runs after `physics.sync_out`,** so the query and the transforms are of the same step. It does
  not declare that it reads physics.
- **With no `tags.ron`, the validator collects tag names from the tasks** (`scenario.rs`). A task it does not know
  would give false "unknown tag" findings.

## Decisions

**D1. One task, `TraceTarget`,** with its reach, width, layers, tag filter and miss behaviour as data. It runs in the
call that reaches it and goes on to the next task. An ability may have several, and each works on the target that
the one before left.

**D2. Where it looks.** From `eye_of`, at the moment the task runs, not at activation. With an `AimRig` the direction
is that of `solve_aim_with`, its aim line traced on the task's layers. Without one it is `look_of`. `reach_m` is
measured from the eye.

**D3. The ray first, then the ball.** The ray is always cast. If it finds a target, that is the answer. Otherwise, with
`radius_m` above 0, a ball is swept along the same line, and counts only if it finds a target. So width makes aiming
easier and never harder.

**D4. The first thing met decides.** The trace does not go on behind it. A wall blocks, and so does a character that
the filter refuses. `layers` is how something is looked through. The owner, and its own mount with those aboard, are
passed as by a shot.

**D5. What counts as a target.** The hit's entity, or the owner of the hit zone. It must be alive, have an
`AttributeSet` or a `TagSet`, have all of `required_tags`, and none of `blocked_by_tags`. Tags match by hierarchy, as
in `TagSet::has_all`.

**D6. A miss is data.** `on_miss` is one of:

| Value | What follows |
|---|---|
| `End` (default) | The ability ends as `Completed`. No later task runs. |
| `Keep` | The target stays as it was, and the next task runs. |
| `Clear` | There is no target, and the next task runs. A later `ApplyEffect(to: Target)` interrupts, as today. |
| `Owner` | The owner becomes the target, and the next task runs. For "heal whom I look at, or myself". |

With no `PhysicsWorld`, no transform or no `PawnInput`, the trace is a miss, not an error or a panic.

**D7. The cost stays paid.** Nothing is refunded. A game that wants to refuse first, or to light up the target under
the reticle, asks `preview_target`, which runs the ability's first trace and changes nothing.

**D8. The logic is told the point.** `AbilityTaskEvent::Traced(TargetTrace)` is sent on a hit and on a miss, after the
target is set, so `ctx.target` is already the new one. On a miss it carries where the ray met the world, if it did,
which is what a blink or a grenade needs. `AbilityTaskEvent` loses its `Eq` derive and keeps `PartialEq`. The point is
not stored in `ActiveAbility`, which stays `Copy` and `Eq`.

**D9. `End` on a miss goes through the task index.** Set `inst.task` past the last task before `write_back`, then call
the logic. The loop's next pass ends whatever instance has run out of tasks. Do not call `end_instance` after the
logic.

**D10. The live world only.** On a server the trace meets things where the server has them now. Rewinding it to what
the player saw belongs with predicted abilities (GAME-65).

## Replacement text for the build spec

### GAME-66 Ability target trace

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-18, GAME-12, GAME-27 | todo |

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
| Docs | Below, under Changes elsewhere. |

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
3. Write `trace(world: &World, owner, &ResolvedTrace) -> TargetTrace` by D2 to D5. Cast both ray and ball with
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

## Changes elsewhere

- `docs/guide/abilities.md`: a `TraceTarget` row in the tasks table; a short section "Aim at something" with the
  example below, the miss table, `preview_target`, and that the cost is paid on a miss; the GAME-66 clause out of
  "Limits and what is not built". Say that `radius_m` should be less than the pawn's own radius, or the ball catches
  the walls beside it; and that dead characters are targets until `blocked_by_tags` names a tag the game gives them.

  ```ron
  (
      id: "mend",
      cost: Some("mend_cost"),
      tasks: [
          TraceTarget(reach_m: 20.0, radius_m: 0.3, required_tags: ["Team.Friend"], on_miss: Owner),
          ApplyEffect(effect: "mended", to: Target),
      ],
  )
  ```

- `docs/what-to-use.md`: the abilities row also says "or aim one".
- Module spec: a **Built (ability target trace, GAME-66, review)** paragraph; `TraceTarget` in the GAME-18 task list;
  GAME-66 out of that paragraph's "Not built" and out of "Still to do". `progress.md`: the module's row.
- GAME-65's outline gains one sentence: "A predicted `TraceTarget` is traced on the server where the shooter saw the
  world, as hitscan is."
- Built says `Provisional on: GAME-18` while that is at `review`.
- The agent tools take no new argument, so `catalogue.json` and `verify/surface_contract.ron` should not change. If
  `doc_freshness` says otherwise, follow it.

## Must not

- Edit `engine/layers.ron`, `verify/`, `goldens`, `engine/ci` or `engine/supply-chain`.
- Store the hit point, the normal or a collider handle in `ActiveAbility`.
- Make `CombatPlugin` need a `PhysicsWorld`.
- Change `solve_aim`, `first_hit` or `ShotPasses` for weapons.
- Read the camera, or anything else that only a client has.
- Mark the WP `done`, or GAME-18 with it.
