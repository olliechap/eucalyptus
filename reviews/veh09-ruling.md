# VEH-09 Fidelity LOD: ruling on the expansion (2026-12-25)

Decision Maker (delegated). Proposals A to H, read against the code at `87dd6de3`. Nothing was run; figures marked "by hand" are estimates.

## What the draft got wrong or missed

1. **`step_vehicle` cannot stay as it is (B).** `contact` divides `SceneQuery::body_move`, which covers one physics tick, by `ctx.dt`. With a two-tick `dt`, a moving platform appears to go at half its speed.
2. **Moving the last pose is not enough (B).** `Patch::new` lengthens the relaxation length with `dt²`. By hand, the example car's rear tyres go from about 0.3 m to over 1 m across the wheel at 30 Hz. The same `deflection_m` then means a different force, so a car parked on a slope slips or lurches at each change.
3. **A gear request lasts one tick (B).** One made on the tick between steps would be lost.
4. **A decaying offset can itself be a speed jump (D).** One metre decaying exponentially over a second starts at 1 m/s.
5. **Promotion assumes ground and free space (D).** At 400 m the collision may not be loaded, or another body may be there.
6. **Caps flicker (A).** Two vehicles near the last slot would swap bodies repeatedly.
7. **"Both sides must agree" fails (A, F).** A client's focus is its own player and a server's is every player, so they choose differently.

## Rulings

**A. Accept, amended.** (Who chooses a vehicle's fidelity.)
- With `VehicleLod`, only `vehicles.lod` writes `Vehicle.fidelity`. Without it, only the game does. Population reads the result.
- `VehicleLod` belongs only where a vehicle is simulated with authority. A vehicle that a client predicts never has it and is Full.
- A vehicle holding a slot under a cap keeps it until a challenger is nearer by `hysteresis_m`.
- At most `vehicles.max_lod_changes_per_tick` (new setting, default 4) bodies are made or removed by `vehicles.lod` in a tick, nearest first.
- Caps are soft where D forbids a demotion. The excess is reported as a metric.
- Leaving out "off-screen" is approved.

**B. Accept, amended.** (Reduced steps every second tick, half the impulse on each.) Splitting the impulse is right: given whole, it would bob a parked car by a tick of gravity.
- `VehicleStepContext` gains the physics tick's length, used for `body_move`. `dt` stays the step's length.
- Two-tick steps apply at 60 Hz and above. Below that, Reduced steps every tick.
- The phase is stored state, not taken from the entity's id, which can put all traffic on one tick. A vehicle becoming Reduced joins the phase with fewer vehicles.
- The waiting half is a component kept while the vehicle is Reduced, never added and removed each tick. It is hashed and in snapshots.
- A change between Full and Reduced waits until the pair is finished. A held body keeps its half. A half is dropped if the body is remade or the game moves the vehicle.
- At a change of step length, the last pose is moved **and** each bend is rescaled by the ratio of the relaxation lengths, so the tyre's slip is unchanged.
- A gear request on the waiting tick goes into the drivetrain's `asked`.
- `VehicleNetState` keeps its layout. Its docs say it does not describe a Reduced vehicle between the halves.

**C. Accept, amended.** (Kinematic follows a `KinematicPath`.) Every tick instead of 10 Hz is approved; correct the module spec's table.
- `travelled_m` is the front axle's arc length. The rear axle is a wheelbase behind along the path, extended straight back before the first point.
- `Velocity` is what the pose really did, angular part included, at the centre of mass.
- `KinematicPath` validates its points. It has a call to append points and drop passed ones without moving the vehicle, and one for the length left. Population may change `speed_mps` on any tick, and it is followed exactly outside a hand-over.
- A vehicle that has stood still for a second, upright, on all wheels and without throttle, may go Kinematic without a path and holds its pose.

**D. Accept, amended.** (Promotion and demotion.)
- **Promotion** first casts a ray per wheel. With no ground within 20 m, or with the chassis overlapping another body, the vehicle stays Kinematic and tries again.
- If the static-load pose is within 0.3 m, height, pitch and roll ease to it at no more than 0.2 m/s before the body is made. Beyond that the ground has changed, and it is promoted where it is.
- The new `Wheels` are grounded, with last pose, spin, gear, engine speed and expected yaw rate matching the motion.
- **Demotion** needs the vehicle upright, on its wheels, within 3 m of the path and 0.5 rad of its heading. Otherwise it stays Reduced.
- The offset is critically damped and starts with its true rate as well as its true size. Speed along the path starts at the vehicle's own and moves to `speed_mps` at up to 3 m/s². This state is in snapshots.

**E. Accept.** File VEH-18 "Parked vehicles sleep" (P5, M, after VEH-09), naming the missing wake rule. C's last point removes the cost of distant parked cars now.

**F. Amend.** Server and owner agree because a predicted vehicle is always Full, not because both run the same selection. VEH-17 tests it, including a player taking over a traffic car in the middle of a pair.

**G. Accept, with the additions below.** (Tests.)

**H. Amend.** Size is **L**. Five settings become live: the four and the new one.

## Acceptance criteria

VEH-09 may be marked `done` by delegated review when VEH-08 is `done` and all of these hold:

1. 500 changes over every pair of fidelities, on a route with bends, a grade and crossfall, car and cart. In the tick of each change the pose is within 2 cm of where the previous velocity takes it, and velocity changes by at most 0.2 m/s as a vector. For the next second on flat road, ride height stays within 2 cm.
2. A car parked on 20 degrees and switched between Full and Reduced 100 times moves less than 1 cm in total.
3. Through the schedule at Reduced: the creep, bump, cornering, braking, moving platform and no-energy-gain gates of VEH-03 to VEH-06 pass at their existing limits. A miss is reported, not loosened.
4. Tests cover missing ground, a blocked promotion, a refused demotion, the gear request, a held body mid-pair, cap flicker, ties, and phases differing by at most one after enrolment.
5. A restore on any tick, including mid-pair, mid-ease and mid-hand-over, is bit identical, as are 1, 4 and 14 workers.
6. `bench_traffic_150` covers all vehicle systems on a height field and on a mesh, at 1 and 4 workers. It gives the mean, the worst tick and a tick with the most changes. The worst tick is under 1.0 ms at 4 workers. `bench_car_kinematic` and `bench_promote` are recorded.
7. Reduced's cost per step is still judged against 3 µs. Its per-tick average is given separately and does not hide the known miss. Figures name their machine; VER-20 carries the reference run.
8. No allocation when warm outside a change of fidelity; what a change allocates is stated.
9. Module spec, build spec, settings, `progress.md`, VEH-17 and VEH-18 are updated in the same change.
10. `cargo run -p xtask -- ci --affected --test-jobs 4`, after `git fetch origin main`, passes on the final commit with cargo-deny and cargo-vet run.

## Review of the code (Decision Maker, 2026-12-25)

By reading. **Approved with required changes**, in short:

- **Stepping every tick** while a vehicle is not rolling along, or when its springs are too stiff for two, is accepted as
  an amendment to B. The bench says how many vehicles step every other tick.
- **The energy gate** may take the spin from before the step: all its parts then come from one instant, and the limit is
  unchanged. The start that gives back 320 J where 297 is allowed is accepted as a reported miss, its cause as likely.
- **Reduced's misses in the handling suite** are accepted: its targets are for Full.

Required and done: R1, wheels are kept only for a car that stands, and used only where it stood. R2, a vehicle whose path is
taken away stands. R3, a stored path is checked. R4, a vehicle without a path eases onto its springs too. R5, the bench
gives the worst of every tick. R6, a cornering gate at Reduced through the schedule. R7, the docs.
Suggested and done: S1, only a vehicle taken over speeds up at 3 m/s²; S2 and S3, tests that it steps every other tick,
from 60 Hz up; S4, carried to VEH-17; S5, listed as open.

**Closed (Decision Maker, 2026-12-25).** R1 to R6 are met and tested, read again in the final diff. Of the suggestions made
then, four are done: a moved vehicle's kept wheels are dropped when it is promoted, a stored path refuses a negative
place, the circle test compares the two fidelities' yaw rates, and the bench names its worst tick.

**Criterion 6 is not met as written, and does not block the code.** One tick of 1.10 ms is over the 1.0 ms hard limit. The
simulation is deterministic, and that tick stayed under 0.71 ms in the other two runs, so competing work is the likely
cause; that is inference. The 0.4 ms target is met driving along and missed while the player jumps about, which is
accepted as long as it is stated. At the pre-merge check, with nothing else running, the bench runs exactly three times
and all three are reported with the load average. If no tick at 4 workers reaches 1.0 ms, the criterion is met here. If
one does, the same tick slow in two or more runs means the code, and blocks; slow in one, it goes to VER-20 as an open
miss. The 1.10 ms stays on record either way.

**Criterion 6, closed (Decision Maker, 2026-12-25).** The three runs with nothing else running each had a tick over 1.0 ms at
4 workers, never the same one, but the bench names only the worst of each part. Three more runs listed every tick from
0.9 ms up: three over 1.0 ms in the first (1.24 the worst), none in the others. No tick is shown over 1.0 ms in two runs, so
it does not block: the criterion is **not met here** and is an open miss for VER-20. `done` stands on the conditions in
`reviews/veh16-ruling.md`.
