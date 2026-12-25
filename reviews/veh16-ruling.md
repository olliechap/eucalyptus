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

## Review of the code (Decision Maker, 2026-12-25)

By reading, with probe tests and three runs of the traffic bench. **Approved with four required changes.**

| | Required | Done |
|---|---|---|
| R1 | The assists went by the velocity of a light body: a 5 kg sheet on the road turned the front wheels by 0.47 rad | A body lighter than the vehicle does not carry it; `a_loose_sheet_does_not_turn_the_wheel` fails without that |
| R2 | The 10 kg plank on a lift or truck was understated and hidden by a test bound of 0.15 m | 50 and 200 kg are held to 10 mm on both, at rest and climbing; 10 kg is an ignored test at 10 mm in PHYS-11's gate; the figures are in both specs |
| R3 | The lag of the dampers lets a car sink further while the ground gathers speed upwards | Recorded in both specs; the lag stays, since rafts need it |
| R4 | Documents | Done |

**Deviations accepted:** `push_vehicles` and `Pushed::keep` as two functions; the ground's velocity from its change of pose;
the lag; the weight for pushes that cancel and the tyres' tenth a tick. **Exception:** criterion 3 is not met for a body of
10 kg between a car and a lift or truck. It is an open miss for PHYS-11 and does not block `done`.

**`done`** for VEH-09, VEH-12 and VEH-16 may stand in the pull request, on these conditions: it merges only after
`cargo run -p xtask -- ci --affected --test-jobs 4`, after `git fetch origin main`, has passed on the exact merged tree,
with cargo-deny and cargo-vet; if that fails or the pull request leaves the batch, nothing is `done`; a conflict that
changes code in `euc_vehicles` or `euc_physics` goes back to the Decision Maker.

Suggested and not taken, for whoever needs them: the held share falls by at most a fifth a tick (10 kg planks then stay on
the truck, 20 to 100 mm low); the lag only for changes that do not go on; jumps of a body compared as vectors; the raft at
30 Hz; the bench names every tick over 1.0 ms. Taken: a free body's speed is asserted.
