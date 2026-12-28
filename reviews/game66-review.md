# GAME-66 review: ability target trace (2026-12-28)

Decision Maker (delegated by the project owner). Read: `25b1f9d6` on `saves-batch`, against
`reviews/game66-ruling.md`, with the parts that answer `reviews/game60-review.md`. Nothing was built or run by me;
the test results are the implementer's. The dependants' tests and the rest of the gate were still running.

**Ruling: accepted for `review` after one small change to the schedule, with its test, and one corrected sentence.
The gate must pass.** The trace, the tasks and the guides are as ruled.

## Must change

1. **Order `gameplay.abilities` against vehicles too (`src/combat.rs`).** The new read has a second gap of the kind
   you found. `vehicles.telemetry` and `vehicles.damage` declare that they write physics and transforms, and run
   after `physics.sync_out`. Only `GameplayPlugin` chains them before `gameplay.effects`. So a world with
   `CombatPlugin` and `VehiclesPlugin` but no `GameplayPlugin`, which planned before this commit, is now refused.
   Under `#[cfg(feature = "vehicles")]`, chain `[euc_vehicles::TELEMETRY, euc_vehicles::DAMAGE, EFFECTS]` in
   `CombatPlugin::install`. It is the order `GameplayPlugin` has, so nothing else moves.

2. **Test both orders without `GameplayPlugin`.** Today only the seat test covers the animation one, by accident. Add
   to `tests/ability_trace.rs` a test that installs `PhysicsPlugin`, `CombatPlugin` and `AnimationPlugin`, and with
   the feature `VehiclesPlugin`, in either order, and asserts that `schedule_report(Tick)` has no ambiguities and no
   cycles. Control: it fails without each chain.

3. **The Built note says "which a debug build refuses".** The check is not tied to the build: every world in the
   default `Deterministic` executor refuses such a schedule, in release too. Say that, and name the vehicle order.

## What was asked about: the chain before `anim.evaluate`

**Right.**
- It is the order that `GameplayPlugin` already gives, by way of `gameplay.saves` and the animation parameters. So a
  world with that plugin plans as before.
- It makes no cycle. Nothing in the engine runs after `anim.evaluate` and before the combat systems, and a chain
  skips names that a world does not have.
- It covers all three. `anim.motion_match`, `anim.mounts` and `anim.sockets` all run after `anim.evaluate`.
- Tracing before riders are put on their seats is what weapons do as well, so an ability and a shot of one tick agree.

I looked for other systems that write physics or transforms without also declaring gameplay access. Netcode's
server step ends before `physics.sync_out`. `euc_gameplay_net`'s vehicle systems are chained around
`gameplay.effects` and `gameplay.interaction`. The hit zones are posed before the step. Only the vehicle pair above is
left.

## The rest, against the ruling

- **D1 to D5:** as ruled. The ray comes first, the ball counts only with a target, and on a miss the point is the
  ray's. The aim line uses the task's layers. A zone is its owner.
- **D6 to D8:** as ruled. The target is set before the logic is told.
- **D9:** right, and better tested than I asked. You are right that only the case without a wait gives the new
  instance the old key.
- **Checks and the validator:** `NaN`, infinities and an empty mask are refused with the task's index. The tags are
  collected when there is no `tags.ron`.
- **Tests:** all 19 ruled tests are there, and the seeded runs, the restore, the validator and the allocation case.
  Keeping the seeded runs in the file that has physics is fine.
- **Protected files:** none touched.
- **From the GAME-60 review:** the hitch is now said in `docs/guide/saving.md`, with both switches. The storage and the
  codec are dropped inside the catch. The list of what is saved is right. GAME-83's outline is extended.

## Optional

1. `docs/guide/abilities.md` gives the wrong reason for a small `radius_m`: "or walls beside the target get in the
   way". They do, but the limit of a character's own radius comes from walls beside the *owner*, since the ball starts
   at its eye. "or it catches on the walls that the owner stands beside" is the reason. My ruling's "beside it" was
   unclear.
2. A game's own system that writes transforms after `physics.sync_out` without `GAMEPLAY_ACCESS` can now be refused
   until it is ordered against `gameplay.abilities`. The panic names the pair, so this is a line for the pull
   request's text, not a guide.
3. The line in GAME-83's outline that was extended is over 120 columns. `reviews/game83-ruling.md` replaces it.
