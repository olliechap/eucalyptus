# VEH-12 damage states: ruling

Decision Maker (delegated), 2026-12-25, on the plan for VEH-12 read against VEH-09's code. Approved with the amendments
below. Nothing was run for it; its figures are by hand.

## What the plan got wrong or missed

1. **Repair launches the car.** A burst tyre restored lengthens the wheel by 0.096 m in one tick; a lost one compresses its
   spring far into the bump stop.
2. **The default reach missed the crash it was tested with.** The example's front hubs are 0.85 m behind the front face.
3. **The braking test had the wrong sign.** A burst tyre at 0.4 grip saturates early: under hard braking the car pulls
   towards the intact side, and to the burst side when coasting.
4. **A dead engine restarted.** `DriveStep::advance` brings the engine to idle in a shift, and `at_rest` starts it idling.
5. **The stability assist would fight bent steering**, reading the pull as oversteer and braking all the time.

## Rulings

**A. State.** Health is stored as a share. There is a phase (whole, burning, exploded), a burn timer in ticks and a hash of
the ordered (name, part) list; a reload with another hash starts whole. One function makes the byte: 0 only at zero health,
255 only at full, otherwise 1 to 254. Effects read only bytes, phase and side. If several components name one part, the
lowest function counts.

**B. Effects.** A pure function and a field of the step's context. The type is public with private fields, and invariant 1
lists it.
- **Description.** What the plan had as constants are documented, validated fields: `DamageDesc.misalign_rad` (0.05),
  `WheelDesc.rim_radius_m` (optional, 0.7 of the radius, from 0.5 to 1 of it), `WheelDesc.rim_rolling_resistance` (0.1,
  an absolute value).
- **Steering.** The reduced lock and the misalignment go inside `Stability::asked`, so the assists expect them. The final
  clamp uses the reduced lock.
- **Engine.** A dead engine idles nowhere: not in `advance`, `at_rest` or `cruising`. It still drags through the clutch.
- **Burst tyre.** The effective radius applies to contact, spin, brake and slip alike. Its grip factor also enters the axle
  grip the assists read. `VehicleNetState` keeps packing rim speed with the described radius.
- **Lost wheel.** A wheel in the air with no brake and no bend, whose axle's anti-roll bar gives nothing.
- **Stability limits.** `share_kg` and `wheel_count` stay the description's: counting only the wheels left would loosen them.

**C. Sources.**
- `reach_m` 0 means every impact. Wheels and tyres default only their position, to the hub. The example car has positions
  and reaches (about 1.5 m for tyres). The threshold is taken off before the falloff.
- `damage_vehicle` takes a `DamageComponentId`, looked up by name on the model, health points, and an optional world point
  that sets the struck side; without one the side stays, and with no side nothing is misaligned. It returns the health left
  or an error, and refuses negative and non-finite amounts. Impacts and calls share one function.
- `repair_vehicle` restores a burst or lost wheel only by placing the chassis on its springs. It answers with an error and
  changes nothing if the vehicle is not upright, lacks ground under a wheel or lacks room.
- `vehicles.impact_damage_scale` is a setting. The client's switch is a runtime field, not a setting: with it off, impacts,
  timers and both calls do nothing, and the calls return an error.

**D. System and events.** `vehicles.damage` runs after `vehicles.telemetry` and writes `DamageSummary` itself. `CaughtFire`
joins the event list. Each transition is raised once. VEH-11's `capabilities` takes `DamageEffects`.

**E. Fidelity.**
- A waiting half of a Reduced step is given unchanged. A change of radius or a lost wheel resets `Pairing.calm`.
- With a path, a vehicle with a burst tyre, a lost wheel or a dead engine may not become Kinematic; one damaged while
  Kinematic is promoted to Reduced under the change budget.
- Without a path, a damaged vehicle that has stood for a second may park as Kinematic, counting only the wheels it has.
- Promotion passes the effects to `Wheels::rolling`.

**F. Network.** Approved: a mask as wide as the component count, a byte per damaged component, a side and a phase. A 255
under a set bit, an unknown side or phase and trailing bytes are refused. The burn timer is not sent. Carried to VEH-17:
damage and `VehicleNetState` are restored for the same tick, tested with a burst during re-simulation.

**Size** L. VEH-19 "Kerbs and landings damage wheels" (P5, S) is filed. The `vehicles.damage` tool stays with VEH-11.

## Acceptance criteria

VEH-12 may be marked `done` by delegated review when VEH-09 is `done` and all of these hold:

1. An intact vehicle's step is bit identical to before, and the existing suite passes unchanged.
2. Each effect matches a by-hand figure, including engine pull in each gear and a dead engine that stays dead through a
   shift, a restore and a promotion.
3. Bent steering changes yaw rate as calculated, and the stability assist does not brake against it on a steady straight.
4. A burst front tyre pulls to its side when coasting and to the other side at the ABS limit, with the stability assist on
   and off.
5. Bursting or losing a wheel, parked and at 30 m/s, at Full and Reduced and on either tick of a pair, gains no energy
   beyond the drop and gives no NaN.
6. After a repair the vehicle is within 2 cm of its ride height and never exceeds 0.3 m/s vertically. Refused repairs change
   nothing.
7. A 15 m/s head-on crash damages the engine and both front tyres and neither rear tyre. A corner hit damages only the near
   front tyre.
8. Fire, explosion on its exact tick, repair while burning, and each event raised once are tested.
9. All 256 bytes round trip to identical effects, and malformed input is refused and fuzzed.
10. A restore on any tick, including mid-pair and while burning, is bit identical, as are 1, 4 and 14 workers.
11. Predicted drift with a damaged car, and with a burst received mid-run, stays within 5 cm and 0.5 degrees after 1 s from
    the restored tick.
12. Tests cover demotion, promotion, parking and damage while Kinematic, as E rules.
13. 10,000 random damage states and inputs give no NaN. There is no allocation when warm. The intact step costs at most 2 %
    more, and the damaged step is reported; figures name their machine.
14. The schema, examples, settings, both specs, `progress.md`, VEH-11, VEH-17 and VEH-19 are updated in the same change.
15. `cargo run -p xtask -- ci --affected --test-jobs 4`, after `git fetch origin main`, passes on the final commit with
    cargo-deny and cargo-vet run.

## Review of the code

Decision Maker (delegated), 2026-12-25, on commit 5f885bbe: approved with six required changes, and `done` once they are
in, VEH-09 is `done` and criterion 15 passes. A check of the diff is enough.

| | Required | What was done |
|---|---|---|
| R1 | An exploded vehicle could still drive if its engine had something left at zero health or no health at all | The engine is dead once it has exploded; `an_exploded_vehicle_does_not_drive` |
| R2 | A lost front wheel at speed on terrain catches on inner edges: physics' defect, to be recorded, filed with physics and held by an ignored test | Recorded in the build spec. PHYS-09d's gate already names a box that slides on its belly, so the test is added there and no new package is filed |
| R3 | The by-hand figure for bent steering was wrong | 0.0567 rad/s by hand, 0.0534 measured |
| R4 | Brake share, burst grip and rim resistance had no by-hand test | `worn_wheels_and_burst_tyres_slow_a_car_as_by_hand` |
| R5 | The worker test ran one vehicle, which is one job | `damaged_traffic_is_the_same_on_any_number_of_workers`: 40 cars, 0, 1, 4 and 14 workers |
| R6 | A changed test was not listed | Listed in the build spec |

**`done` (Decision Maker, 2026-12-25)** on the conditions in `reviews/veh16-ruling.md`: the merge check passes on the merged
tree.
