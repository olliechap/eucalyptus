# VEH-16 wheels on dynamic bodies: ruling

Decision Maker (delegated), 2026-12-25, on the plan, read at `a9c11e6b`; nothing was run, figures by hand. Approved as
amended.

## Wrong or missed

1. **B uses speed, not change of speed.** A plank on a truck climbing at 3 m/s counts as 18 kg, so the car sinks. A free
   10 kg body at zero speed counts as ground and is shot off at 5.5 m/s.
2. **`FALL_LOADS` weighs `corner_kg`.** At 10 kg, any load over 294 N is cut as a fall.
3. **State is needed.** `VehicleNetState` carries neither compression nor load. Without the ground's mean motion in
   `went`, a car creeps on a tilted bed.
4. **F is wrong.** `step_subset` keeps an unlisted body's pose still, so ground "moving at its velocity" drags the car off
   it. Impulses pile up in its velocity.
5. **E misses arrivals and carriers.** Pairing precedes contacts. A carrier turned Kinematic loses its body and drops its
   load.
6. **Assists read world velocity**, so they brake a car driving straight on a turning truck.
7. **Tests.** A loaded spring may throw a body faster than the wheel closes; air drag and wheel spin break momentum sums.

## Rulings

**A. Accept the live world.** `query()` is rebuilt from current poses, so hits and velocities share one instant; reads
precede impulses. The context gets a narrow read-only view, not `&PhysicsWorld`, of bodies the coming step will move;
`None` is today's behaviour. Update invariants 1 and 3. Read velocity and push at `contact.point`.

**B. Amend.**
- **Mass.** The ground's part is its effective mass at the point, per direction, divided by the wheels on it, joined
  reciprocally to the chassis' part. It bounds spring, damper, anti-roll bar and tyre. `FALL_LOADS` uses the chassis' part
  alone.
- **Memory.** Each such wheel keeps in `Wheels` the body, its pose, and its velocities before and just after all vehicles'
  impulses.
- **Held share.** Next tick, per direction, `h = 1 - (speed change since before) / (speed change by the impulses)`, clamped
  to 0..1; 0 on a new body or negligible push.
- **Use.** Load is at most `h` times the last plus what the pair's own mass allows. For the tyre, the ground's part is
  divided by `1 - h`; force beyond `h` times the last changes the contact's speed by at most its slip.
- `went` subtracts the ground's motion since the kept pose; assists, that of the body under most wheels.

**C. Accept.** One public function, shared with VEH-17, applies impulses and opposites in entity order, then fills the
memory.

**D. Decided.** The divisor is this vehicle's wheels there now plus other vehicles' last tick.

**E. Amend.** A two-tick step meeting a dynamic body is redone as one tick. A vehicle carrying another steps every tick and
may not become Kinematic.

**F. Replace.** A body the step will not move is today's ground: still, endless, never pushed. Under `StepMode::External`
the scheduled system passes `None`. The net layout stays; `h` restarts at 0, a documented exception to invariant 2. VEH-17
lists the ground body and its carriers, or drives it as kinematic, and measures drift. VEH-11 predicts relative to the
ground body.

**G. Accept.**

## Acceptance criteria

`done` by delegated review when VEH-09 and VEH-12 are `done` and:

1. Plan tests 1 and 4 to 9 pass; test 1 also with a bed accelerating at 3 m/s2 (under 2 cm) and parked 60 s on a 10 degree
   bed (under 1 cm once settled).
2. The pair's linear and angular momentum holds within 0.1 %, excluding air and wheel spin.
3. Bodies of 10, 50 and 200 kg, free, lying, on a climbing truck or reversing in mid-air: pair energy, springs included,
   stays within existing gates.
4. A car on a lying plank settles within 1 cm; crossing at 10 m/s it dips at most 3 cm more than on a static one.
5. Four cars on rafts of 200 to 5,000 kg settle, as does one on a jointed plank bridge.
6. A ragdoll under a car gives no NaN or energy gain.
7. Tested: Reduced arrival on either tick, refused carrier demotion, a body removed underneath, an unlisted body's velocity
   unchanged.
8. Misses are reported, not loosened. Specs, VEH-11, VEH-17, VEH-18 and `progress.md` are updated.
9. `cargo run -p xtask -- ci --affected --test-jobs 4`, after fetching main, passes on the final commit.

**Size:** L.
