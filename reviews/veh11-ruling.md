# VEH-11 AI interface and tools: ruling

Decision Maker (delegated), 2026-12-25, on the plan and prototype on `63e37d5f3`, by reading. Nothing was run; figures marked * are by hand. **Approved as amended.**

## Wrong or missed
- The worst one-tick error is **0.717 m** (cart, loose slab, handbrake, 126 km/h), not 0.57. Five cases exceed 0.45 m. Heading errors reach 30 degrees at one tick and 95 at two, and the plan does not mention them.
- The body is not integrated "as physics does it": Rapier's gyroscopic term is on by default and is missing here.
- Changes 1 to 5 below.

## Rulings
1. **Plan: approved with the changes below.** Reusing `step_vehicle` keeps one handling model.
2. **Budget: A.** A second model would be another thing to keep true. The 40/80 µs row stays, neither loosened nor derived anew; note beside it that 60 steps at the step's own budget are already 120 to 180 µs. `done` may stand with the hard limit missed and reported, as an open miss for VER-20.
3. **`compare_to` and `difference`: accepted.** No approved feel golden exists, and none may be invented. `golden_diff` leaves the table until a person has approved goldens.
4. **`capabilities(model, damage, grip)`: accepted.** The model holds what is needed, and grip changes the answer.
5. **`done`:** see the end.

## Required changes
1. **Carrier's path.** `Carrier::later` moves the centre in a straight line while the body turns. A truck at 10 m/s turning at 0.2 rad/s is then 4 m off after 2 s*; a turntable at 0.5 rad/s, 5 m from its pivot, 2.4 m*. Turn the velocity with the body (constant twist). Extrapolate only the turn about gravity, so that a rocking raft does not tip the path over.
2. **Which body carries.** Use `carrier_motion`'s rule: more than half of the grounded wheels, and no dynamic body lighter than the vehicle. Share the code. Also read `MovingGround::carried`, which the prototype drops. Document that a path is good only while the vehicle stays on that body.
3. **Mid-pair start.** A Reduced vehicle between its two ticks has a half impulse waiting, and `Wheels::step_s` says two ticks when one has passed. Ignoring this costs up to 0.16 m/s at 1 g*. `predict_vehicle` first gives the waiting half over one tick, as the simulation does, and keeps the poses' times right.
4. **Two-tick steps only where the simulation pairs.** Share its stiffness and tick-length test. Otherwise, and on dynamic ground, take each two-tick input as two one-tick steps, with its gear request in the first only. By the log this leaves two misses: the car lock to lock on strips, at 72 and 126 km/h.
5. **Bad arguments.** Clear `out` first. A `dt` other than one or two ticks, or non-finite gravity or chassis motion, gives an empty `out`. Today NaN poses can leave (invariant 6), and a huge `dt / tick_dt` loops for ages.
6. **Gyroscopic term** added, with an airborne tumbling test against physics.
7. **`predict_vehicle`** returns false for vehicles that are Kinematic, `Followed`, held or without a body. It uses `VehicleRules` where present.
8. **Capabilities.** Define each field in rustdoc: speed, downforce, standard gravity. `min_turn_radius_m` is an `Option`, `None` if it cannot steer. Bad `grip` counts as 0.
9. **`run_manoeuvre`.** The rig panics on a one-axle description (`axles[1]`), which validates, and unwraps throughout. Refuse what it cannot drive, and cap ticks for each manoeuvre. The handling gate's numbers stay bit identical after the move.
10. **Tools.** `world.read` tools leave the session's state hash unchanged, telemetry recording included. `set_input` refuses `ExternalVehicle`, and a restore during a hold is bit identical. `tune` keeps a loaded collider, says when damage was reset, and its inverse restores the description exactly.
11. **Cost.** State it for one-tick and two-tick steps, and tell callers to spread their predictions over ticks.

## `done` by delegated review when
1. VEH-09 is `done`, and changes 1 to 11 are in, each with a test where there is behaviour.
2. All 280 cases are run once and reported with heading. The committed subset includes every case over 0.45 m at one tick or 1 m at two. The bound is 1 m; only the two named misses may exceed it, with their figures.
3. Also tested: steady and turning truck, lift, turntable; Reduced vehicles through the schedule from either tick of a pair; damage; Magic Formula. Raft and braking truck are reported.
4. Purity, an unchanged world hash and no allocation with a reserved `out` are tested.
5. Capabilities are within 10 % for car, cart and damaged car; misses are reported, not loosened.
6. Every tool goes through a session, with malformed and out-of-range input. `check-server` and the layer check pass.
7. Specs, budget note, tool table, `docs/agents.md`, catalogue and `progress.md` change together.
8. The Decision Maker has reviewed the code.
9. `cargo run -p xtask -- ci --affected --test-jobs 4`, after `git fetch origin main`, passes on the final merged tree with cargo-deny and cargo-vet.

# Code review

Decision Maker (delegated), 2026-12-25, on `97477dde4` against `63e37d5f3`. **Changes required:** the planner, the capabilities and the tune inverse are sound; three defects could be reached from the tools.

1. **`vehicles_run_manoeuvre` panicked on a cart that tips**, and gave metrics such as 124 g short of that. A run ends once the vehicle lies on its side, leaves the ground or nears physics' limit; what never came about is null. The handling gate's numbers stay bit identical.
2. **Valid descriptions could panic the step** through `f32::clamp` with NaN bounds: rear `cornering_stiffness` 1e25, `peak_mu` 1e-20, `aero.centre_of_pressure[1]` 1e25. Bounds in `validate` or clamps that survive NaN, and a test that sets each number of the car and the cart to extremes.
3. **A restore to a snapshot from before physics kept the old bodies.** Empty the physics world then, and test it.
4. **Tests missing:** `vehicles_set_input` on an `ExternalVehicle`, `vehicles_tune` on a loaded collider, `predict_path` with `MovingGround::carried`.
5. **Documentation:** name the burst driven tyre where the capabilities say "within a tenth"; a `vehicles` row in `euc_engine_mcp`'s tool table.

Confirmed by running: planner 18 of 18 with the 280 cases, capabilities 8 of 8, tools 12 of 12, 606 patches each undone exactly, restores exact from either tick of a Reduced pair and after a change to Kinematic.

## Decisions
- **A.** Both rows for `VehiclesSurface` in the protected `engine/ci/code-pins/allow.ron`: approved, on the owner's delegation.
- **B.** The physics in a session's snapshot stays in this package: ruled change 10 cannot hold without it.
- **C.** The differences from the plan are accepted.
- **D.** VEH-20 is accepted as filed (P4, S). VEH-11 may be `done` with it open; do it before a game relies on networked cars on moving decks.
- **E.** Acceleration with a burst rear tyre, 20.9 % too high, is accepted as a named miss.
- **F.** `done` by delegated review once 1 to 5 are in with their tests and in the build spec; the Decision Maker has read that diff; the handling gate is bit identical and `check-server` and the layer check pass; the affected gate passes on the final merged tree with cargo-deny and cargo-vet; and the time over the hard limit stays listed as an open miss for VER-20.

# Second review

Decision Maker (delegated), 2026-12-25, on `64f959675` against `97477dde4`. **Approved, with one required change.** Items 1 to 5 are done but for this. `within` is right: it gives what `f32::clamp` gives for valid bounds, and bounds in `validate` would have been guesses. 1,202 descriptions with one extreme number each were also stepped, Full then Reduced: no panic, every pose finite. The cart's push by ground speed past 45 degrees is accepted, and the optional items may stay open.

**Required: ground behind the start on large circles.** It ended 150 m behind, but a circle reaches its radius behind, so the car's skid pad at 150 m drove off the edge and reported 0.75 g and 52 degrees of roll in place of 0.98 g and 4. Level ground at least the radius plus 50 m behind, the handling tests' ground unchanged, and a test at 150 and 200 m (0.9 g or more, under 10 degrees of roll). The 151 traces stay byte identical.

**`done`:** in the commit that makes this change, without another reading, if it is confined to the ground, its test and their documentation. The merge still waits for the affected gate on the final merged tree, with cargo-deny and cargo-vet, and the time over the hard limit stays listed as an open miss for VER-20.
