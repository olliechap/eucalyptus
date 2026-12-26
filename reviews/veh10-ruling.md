# VEH-10 Two-wheelers: ruling on the plan

Decision Maker (delegated), 2026-12-25, on the plan and its prototype. Measured by running the prototype and variants of it in a scratch copy. **Approved as amended.** The structure is right: intent, rider, pure step, chassis impulses. The control law is not ready.

## Wrong or missed
1. **The countersteer does nothing.** With its share at 0, leans and kicks are the same; at 0.6 and above, a full left-right flip at 25 m/s crashes. Without the couple, every full-steer turn falls. The handlebar law has no lean-rate term. With one, and 0.5 g of authority, the tyres alone held and flipped the bike at 10 and 15 m/s (not at 25).
2. **The couple is too strong.** 1500 N m is 1.1 times weight times height, so it can lift a bike lying flat. It recovers a 58 degree lean.
3. **Braking in a turn is not one case.** On road, 17 of 36 braked turns spun past 45 degrees of sideslip or fell, even at 0.3 steer and 0.2 brake (30 m/s). On ice, 14 of 45 turns slid past 45 degrees, held upright for seconds; none fell.
4. **VEH-06's recorded targets are missed.** Full brake from 28 m/s stops in 43 m, but the rear wheel is unloaded for 180 of 184 ticks. 0 to 100 km/h takes 4.27 s against 4.0, with the front off for 151 ticks. The target says "without lifting a wheel for good".
5. **Lean overshoots its aim.** At a held 15 m/s it reaches 52 degrees for an aim of 46, with 15 degrees of sideslip.
6. **Reduced falls**, not merely overshoots: at 10 m/s under full steer it is down within 2 s. The cause is the paired tick: stepped every tick it matches Full within 1 degree.
7. **Nobody says whether there is a rider.** Until it falls, a bike left at speed rides on.
8. **Smaller gaps.**
   - `UPRIGHT` (0.7) refuses fidelity changes past 45.6 degrees of lean.
   - `repair_vehicle` refuses a fallen bike.
   - After a crash the chassis' velocity is no longer the rider's.
   - VEH-04 left camber thrust to this package.
   - Nothing pedals a bicycle.

## Rulings
**A. Split.** P4's mount "is on the character controller", which `euc_gameplay::riding` is. VEH-10 becomes "Two-wheelers" (P4, L). File VEH-21 "Mounts as vehicles" (P6, M, after VEH-10, before VEH-14); its plan first asks whether it is wanted. GAME-15 depends on VEH-10 alone and takes the mount's feel test. The module spec's v1 lines name `riding`.

**B. Couple plus countersteer**, with changes 1 and 2.

**C. Latched.** One bit in `VehicleNetState`, written only when the wheel count is 2: 22 bytes, 24 in a shift, and a car's bytes unchanged. One bit in `NetVehicleShown`. **Both layouts are approved.** The angle latches inside the pure step. A hit latches after physics, only where damage is decided; a client learns of it by correction. `is_near` compares the bit.

**D. Accepted** without `rider`. `velocity` is the driver's seat's, from **before** the physics step in which it fell. Raised once per fall, from a tick's first run only.

**E.** A Reduced two-wheeler steps every tick, never paired; `predict_path` follows the same rule. Kinematic leans by speed and curvature.

**F.** `lean_rad` and `fallen` are enough. Leave out the rider's share: it is a controller's torque, not a pose. Remotes take the lean from the pose.

**G. Both are in.** A metric with no meaning on two wheels is null.

**H.** Accepted with the bounds below.

## Required changes
1. The handlebars ask for the lean acceleration from missing lean **and** lean rate, limited by grip. The couple does only the rest. At low speed, too, the steer builds no faster than the lean can follow.
2. The couple's cap is a multiple of weight times height, at most 0.8 by default (1000 N m sufficed with change 1). In the air it has its own, smaller cap.
3. Lean, brake and throttle share one friction budget at the grip under the wheels. Brakes ease so that the rear keeps load, throttle so that the front does.
4. Past a sideslip limit in the description, above `slow_mps`, the rider lets go and the bike falls.
5. `AssistMask` gains `balance`, with its setting; `NetVehicleRules` goes to 0..=63, approved. A parked bike keeps it on, as its stand. Gameplay clears it for one left moving.
6. `stand_up_vehicle` works with burst tyres. `repair_vehicle` stands a fallen two-wheeler up, or refuses and changes nothing.
7. Fidelity changes judge upright against the lean its motion calls for.
8. All tuning is in `LeanDesc` and validated, including the 0.9 grip share and the blend. Document that a loaded collider is not checked for scraping.
9. Camber thrust is declined for P4: slip gives 1.0 g. Close VEH-04's note. Pedalling is out of scope; say so.

## `done` by delegated review when
1. Changes 1 to 9 are in, with tests where there is behaviour.
2. **Standing:** 60 s within 1 degree, and under 1 cm of creep a minute once settled, on level ground and a 20 degree slope.
3. **Turning:** full steer and flips at 5 to 35 m/s, Full and Reduced, on slabs, rolling ground and terrain. No fall; after 1.5 s within 3 degrees of the aim and under 10 degrees of sideslip at held speed.
4. **Countersteer:** opposite steer first above twice `slow_mps`. With the couple off, 10 and 15 m/s turns and flips hold.
5. **Targets:** 0 to 100 in 4.0 s, 100 to 0 in 45 m, 1.0 g at 45 degrees, each within 5 %. No wheel unloaded for over 0.3 s at a stretch.
6. **Braked turns:** the 36 road cases do not fall and stay under 20 degrees of sideslip. On ice, no case passes 45 degrees without being fallen within 0.5 s.
7. **Kicks** 0.4 m up: 200 N s is within 1 degree after 1.5 s, standing and at 15 m/s; 800 N s gives exactly one `RiderEjected`. A wall at speed gives one, with the velocity before the hit.
8. **Also tested:** kerbs and drops while leaning, a jump, a burst tyre, a bike left moving.
9. **Repeats:** bit-exact re-simulation at any worker count. One second rounded every tick drifts under 5 cm and 0.5 degrees, or the miss is reported. One drive goes through VEH-17's loop with loss.
10. `predict_path` is within 1 m over 2 s and capabilities within 10 %. Fidelity changes stay within 2 cm and 0.2 m/s.
11. A Full step takes at most 15 µs and a Reduced one 3 µs, reported with the machine; no allocation.
12. Existing car and cart traces are byte identical.
13. Misses are reported, never loosened. The blind feel test stays open for people.
14. Specs, schema, settings and `progress.md` change together. The Decision Maker has read the code. The affected gate passes on the final merged tree, with cargo-deny and cargo-vet.

## Code review for `done`

Decision Maker (delegated), 2026-12-25, on `3ce083f54..1bdd2c048`: read in full, with the release suites, the benches and
scratch experiments. Six small fixes were required; "VEH-10 may be marked `done` without my seeing it again once fixes 1 to 6
are in with their tests, no bound or other default changes, and the affected gate passes on the merged tree; otherwise it
comes back to me."

Conditions 2 to 12 met (12 on the implementer's trace comparison). 1, 13 and part of 3 met with the fixes. 14 waits for the
affected gate, cargo-deny and cargo-vet on the merged tree. The blind feel test stays open for people.

**The crawl form of the net state is approved at its real size:** 23 bytes, 25 in a shift, and 25 and 27 on ice, 2 bits over a
drift. 240,000 corrupted states gave no panic, no impulse that is no number, and none that failed to round-trip.
**The cap on the slip that the rider steers by** is accepted as physics, but it is tuning and belongs in `LeanDesc`, as
does the engine braking that the rider lets through.

Required, all in:
1. A light brake slowed the motorbike less than none did. More brake never slows it less
   (`a_light_brake_slows_it_too`).
2. `LeanDesc::slip_share` (0.8, below 1) and `coast_share` (0.5) in place of two literals.
3. The crawl's real sizes in the documents and in `a_crawl_takes_two_bits_more`; `a_crawl_of_a_car_is_refused`.
4. Telemetry made anew for a fallen motorbike raised `RiderEjected` again (`a_fall_is_told_once`).
5. The turns at 35 m/s left their ground. They start 100 m further back and assert that they are still on it.
6. A two-wheeler with its rear axle first is refused (`validate_refuses_a_rider_that_cannot_ride`).

Of the optional remarks: the need for 60 Hz and the ferry are recorded, a bicycle is ridden in a test, a steering angle that
is no number becomes 0, and the tool says what leaving out `balance` does.
