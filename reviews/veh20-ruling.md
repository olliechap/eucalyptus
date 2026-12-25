# VEH-20 Assists on kinematic ground: code review for `done`

Decision Maker (delegated), 2026-12-25, on `5ae10ef3c`. **Code accepted; four fixes, to tests and documents.** `done` without
coming back "once fixes 1-4 are in, test 1 is shown to fail under the mutation, and the affected gate passes on the merged tree.
If fix 4 changes the step, that change must come back."

**Scope.** One rule for dynamic and kinematic carriers, shared by the step and the planner: met. The path error on kinematic
decks (at most 0.092 m, bound 0.2) and the network figures were reproduced. A motorbike without the kinematic carrier falls on
the turntable; with it, it drives and turns on all four decks.

**Answers.**
1. `Wheels` remembering the body, and rays after a state from the network: **sound**. Restores of full snapshots on five
   kinematic decks repeated bit for bit. One rounding, over a deck's edge too, costs under 1 mm after 30 ticks.
2. Going by where a turning deck brought a point from: **accepted**. It matches the backward difference that the tyres go by.
   Without it 0.27 m of creep come back. Ground that only translates is unaffected beyond rounding.

**Required, all in.**
1. A test of the look by rays: `a_rounded_state_still_knows_its_deck`. With `Under::Unknown => None` it fails, by 1.0 m on the
   first deck.
2. The motorbike is in it, in gear, and must not have fallen.
3. The comment of `a_parked_vehicle_rides_along` claimed more than it tests; corrected.
4. A Reduced car still creeps on a turning deck (0.13 m in 8 s on the truck, 0.08 m on the turntable). Listed as open in the
   build spec, and the module spec says so; the step is unchanged.

Of the optional remarks, a carrier lighter than the vehicle and the motorbike's path on trucks are recorded in the build spec.
