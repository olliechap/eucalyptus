# POP-28: the sleeping crate on the Rapier step (2026-12-29)

From the Decision Maker, delegated by the project owner. Read in `/home/claude/wpart45`: `a_crate_in_the_road`,
`advance_backend`, `choose_proxies`, `wake_up` and `PhysicsWorldDesc` of `euc_physics`, `xtask/src/physics_step.rs`,
the physics and vehicles specs, `docs/guide/bodies.md`. The speeds are the coordinator's measurements. Nothing was
built or run.

**Ruling: B, with one change. The test keeps every case that it has, asleep, on both steps, and gets one more on both:
the crate of 0.5 m kept awake. "Thrown" is asked of the awake one on both steps, and of the sleeping one on the
in-house step only. No change to `euc_physics`. The late waking is a known limit of `rapier` and is filed as PHYS-87.
PR 1216 may go on with this when its merge check passes whole.**

## Why

- It is no fault of POP-28. The kinematic body has its velocity on both steps: with the crate awake Rapier throws it
  at 15.2 m/s. What is late is the waking of a sleeping body, for any fast kinematic body.
- What a game loses is small: only with `physics.backend: rapier`, a loose thing that sleeps before a fast car is
  pressed under it in place of being thrown. At the 1 to 3 m/s of doors and lifts one tick late is 2 to 5 cm.
- **A is refused here.** It may be right, but it changes what is awake on that step for every game that chose it, with
  snapshots, rollback, region copies and held bodies to look at, and it has a cost in each tick. That is a package
  with its own tests, not a mend in a traffic PR.
- *Rejected too*: to leave the test out on that step, which would prove nothing there; to wake the crate only just
  before the car comes, which hangs on a tick count; and to have `euc_vehicles` wake what is ahead, which hides a
  fault of the step in one of its users.

## The test

**How it knows the step**: `PhysicsWorldDesc::default().in_house_step`, a public field, as `is_in_house` in
`euc_gameplay_net`'s `tests/vehicle_world.rs` does. Not the environment variable: the test's worlds are made from that
default, so it is what they run on.

In `a_crate_in_the_road`:

```rust
    // On the backend's step what sleeps wakes a tick late, and a fast car is over it by then (PHYS-87).
    let in_house = PhysicsWorldDesc::default().in_house_step;
    let car = [0.25f32, 0.15, 0.1, 0.05].map(|half_m| (HATCHBACK, half_m, false));
    let others = [(HATCHBACK, 0.25, true), (TRUCK, 0.35, false), (TRUCK, 0.4, false)];
    for (model, half_m, kept_awake) in car.into_iter().chain(others) {
```

At the top of each tick, before the schedules run:

```rust
            if kept_awake {
                let physics = worlds[0].resource_mut::<PhysicsWorld>().unwrap();
                for thing in &things {
                    // None before the first tick.
                    if let Some(body) = physics.body_of(*thing) {
                        physics.wake_up(body).unwrap();
                    }
                }
            }
```

At the end:

```rust
        assert!(fastest < 28.0, "{half_m} m: {fastest} m/s");
        if half_m == 0.25 && (kept_awake || in_house) {
            assert!(fastest > 10.0, "it was not thrown, kept awake: {kept_awake}");
        }
```

Name `kept_awake` in the printed line too. All else stays: the limits, the path that is the same to the bit, and
always finite, for the sleeping crate on Rapier too. Do **not** assert that Rapier fails to throw the sleeping one:
PHYS-87 would have to undo that.

**By hand**: with `EUC_PHYSICS_STEP=backend`, take the `wake_up` out: the awake case must fail with "it was not
thrown". On the default step, print the speed of both cases: both are asked there.

## To file and to write

1. **This file** as `reviews/pop28-crate-ruling.md`.
2. **PHYS-87** in `docs/game-engine/build/simulation/physics.md`, after PHYS-86 (the highest number I found; take the
   next free one if another branch has it):

```markdown
### PHYS-87 A sleeping body before a fast kinematic one, on the backend's step

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PHYS-11c | todo |

**Scope.** Outline, filed by `reviews/pop28-crate-ruling.md`; expand before starting. With `physics.backend: rapier` a
sleeping dynamic body that a fast kinematic body meets is only woken in the tick of the first overlap, and pushed in the
next. A car on its path at 14 m/s is 0.45 m into a crate of 0.5 m by then and presses it down: 2.9 m/s at most, for
15.2 with the crate awake and 14.0 asleep on the in-house step. One way: before the step, wake what sleeps and meets the
swept box of a moving kinematic body, as `choose_proxies` works them out for `step_subset`. To settle: what it costs a
tick with many movers and thousands asleep; that what lies on a slow lift or beside a door still comes to rest; region
copies and held bodies; that a restore and a subset step wake the same ones; whether a fast dynamic body has the same
fault. When it is done, `a_crate_in_the_road` asks for "thrown" asleep on both steps. Not before a game that chooses
`rapier` needs it.
```

3. **`docs/guide/bodies.md`**, under "Not built yet": "On `rapier`, a loose thing that sleeps is pushed a tick late by
   a fast kinematic body: a car on its path at 14 m/s goes over a crate that it would throw on `engine` (PHYS-87)."
4. **Physics module spec**, in the list "What a game should know" after the PHYS-11c text: the same in one line.
5. **POP-28 in `population.md`**: in the row of `a_crate_in_the_road`, "On the backend's step only a crate that is
   awake is thrown (PHYS-87)"; and the same after "A crate of 0.5 m is thrown ahead by a car" in what was built.
6. **`progress.md`**: PHYS-87 in the physics row, if that row names the open packages.

## Before the merge

- `a_crate_in_the_road` on both steps, with the printed speeds in the PR. All others of `path_body.rs` on both.
- The whole of `cargo run -p xtask -- ci --affected --test-jobs 4` again after `git fetch origin main`. If the check
  stopped at
  this failure, nobody has seen what comes after it.
- **Send back to me** if the crate kept awake is not between 10 and 28 m/s on either step, if the sleeping one is not
  finite or over 28 m/s on Rapier, or if any other test fails on the second step. No other limit may be moved under
  this ruling.

## Not checked

- Why Rapier is a tick late, inside its pipeline. I take it from your measurements; PHYS-87 begins there.
- The awake crate on the in-house step: you gave no figure. I expect about the 14 m/s of the sleeping one.
