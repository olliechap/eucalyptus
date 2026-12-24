# PHYS-57 and VEH-06: review and ruling (Decision Maker, 2026-12-23, read on 1fb2e8e7f)

Delegated review under the owner's standing instruction, by `claude-opus-5-6` at high effort. Read from the
code and the recorded traces; nothing was built or run. Neither package may be `done` yet. Paths are under
`engine/crates/simulation/`.

## Findings

PHYS-57. For one convex pair the proof is right: the gap is concave over the tick, the turn error is at most
half the turn squared times the radius, and gravity's half-step error fits in the 5 mm margin.

1. **Medium, `euc_physics/src/world.rs` (the hook), `unreached.rs`.** On meshes and height fields the backend
   merges triangles within 5 degrees and keeps 4 points before the hook. With more points, all over 2 cm
   away, only the deepest survives. The hook tests that point's own triangle, so dropping it can take away
   the support of a triangle that is reached. The tests use large flat triangles only.
2. **Medium, `world.rs`.** A kinematic body's velocity is last tick's when the hook runs. One that starts,
   stops or is held by `step_subset` is proven with the wrong motion.
3. **Low.** The random-velocity harness is not kept.

VEH-06. The assists are deterministic, allocate nothing and add no energy.

4. **Medium, `euc_vehicles/src/assists.rs`, `grip.min(1.0)`.** The slip target does not rise with grip. This,
   not weak brakes, is the main cause of the 1.079 stop: at slip 0.12 the brush gives 1.044 of the ideal at
   normal grip and 1.072 at 10 % more; a target of 0.132 gives 1.044 again.
5. **Low, `assists.rs`.** Steering assist and the expected yaw rate assume grip 1, so on ice the angle is not
   the best. The stability tests cover no low grip.
6. **Low, `tests/assists.rs`.** The energy test leaves out lift's second-order term and an offset centre of pressure.

## A. PHYS-57

1. **Thrown bodies: accepted, no package of its own.** 2 in 102,000, only at 60 m/s and over. Keep the harness
   as a test: none deeper up to 29 m/s; at most 5 in 100,000 deeper by over 1 cm at 60 to 90 m/s, and none
   through a wall; a row with jointed pairs. PHYS-11's swept CCD runs it with none allowed.
2. **Starts under 2 cm may wait for PHYS-09d.** In the traces the car's box never comes nearer than 9.8 cm, nor
   the cart's than 4.3 cm. PHYS-09d adds the gate: `a_fast_box_passes_over_every_seam` at 0, 0.5, 1 and 1.9 cm
   and sliding on its belly, all five roads, 0 to 20 degrees, 20 to 80 m/s, 0 of 60 caught. Until then the
   module spec states the limit.
3. **Golden `no_grid_world_is_unchanged`: accepted.** The old values still come out with the change off.
4. **Before `done`:** finding 1 by paired ticks on flat and rough meshes and fields in cells of 0.25 to 0.5 m, 5
   to 90 m/s, under the 1 cm bound, and if that fails, prove every part the swept box meets; finding 2 by the
   next position of a kinematic body, with a test; the harness kept; a fresh review of any change to the
   proof; then the full gate.

## B. VEH-06

1. **Lift-off: the check was badly put.** At 1.5 s: yaw rate at most 105 % of before (the method's own
   "settled") and not rising since 1.0 s; acceleration across no higher than before; sideslip within 2
   degrees. The untuned car (107.6 %) still fails. The likelier cause is weight moved forward by 0.08 g of
   engine braking, not the lower speed.
2. **Understeer 1.69: accepted.** The earlier ruling asks for 1 to 4; 5 % was the package's own. The target
   binds on the default tyre, the brush; the range on both.
3. **The four `AssistDesc` fields: accepted.**
4. **Reduced on a mesh: a recorded miss, not a blocker.** The limit stays 3 us; it was 3.1 to 3.3 before this
   package and the reference machine decides (VER-20). Record how the time splits between rays, tyres and
   assists. A miss there means culling triangles first.
5. **Small changes.** Commit these checks before any new run; a miss after that is the car's.

| Miss | Fault | To do |
|---|---|---|
| Slalom | check: a sine past the cones needs 0.95 g at 60 km/h and the car holds 0.96 | grip rows at 60 times the root of grip, 5 % of speed round 57 km/h, all bounds hold. Unscaled rows fail gently: sideslip under 8 degrees, back within 0.5 m of the axis 3 s after the last cone |
| Stop, 10 % more grip | car | the slip target rises with grip; if it still misses, more front brake torque. 1.05 stays |
| Power slide, 10 % more grip | check: second gear lacks the force | enter at 0.6 g times grip; at 10 % more, throttle, lift or a handbrake of 0.5 s may start it. Past 10 degrees and caught in 3 s |
| Straight, noise | check: nobody steers | the bot holds the line: drift under 0.5 m, RMS yaw rate of the last 30 s at most 1.25 times the first |
| Step steer and lift, noise | check: one seed, noise a sixth of the step | the mean of 16 seeds, then the normal bounds; every seed reaches 90 % in 0.35 s |

## C. Handling

Sound for a driver in ordinary use: quick, mild understeer, no spin, easy to catch. To settle:

- **The brush slalom grows**: peaks from 1.20 to 1.51 m, steer from 0.25 to 0.61 of lock. Add 20 cones at 57
  km/h: the last three peaks within 10 % of cones 3 to 5.
- **The cart hops**: 14 cm with all wheels off for 0.3 s after a 0.3 m drop, and a 3 cm bump throws it clear.
  Check the damping at the bump stop; fix it or explain it.
- **Braking in a turn** drops the car's yaw rate 12 %, then lifts it 13 % over within 0.2 s. Explain it.
- **Slab and terrain traces are the same.** Add rolling ground and tilted seams.
- **Sine with dwell** shows the gentlest amplitude only. Record 6.5 times too, with sideslip and sideways movement.
- **The cart's stop** "moves" 9.99 % only because distance is divided by grip. Without ABS compare distance.

**Video.** A rendered chase video is not needed before approval; this amends the earlier method. A drawn
animation will do, made from the new traces, in real time, from a chase view, showing heading, roll, pitch,
wheel steer, each wheel's travel, and cones or seams. It covers slalom, lift, braking in a turn, slide and
catch, dwell at 6.5, bump, drop and tilted seams, and the cart's slalom, braking and drop. A rendered video
goes with the P4 blind feel test.

## D. Order

1. PHYS-55, VEH-04, VEH-02, VEH-03, VEH-05, each under its own ruling.
2. PHYS-57, after A4 and the full gate with cargo-deny on the final commit.
3. VEH-06, after PHYS-57: the checks committed first, then finding 4, a stability test at grip 0.3, and the
   cart's hop; every trace recorded again, no unexplained miss, and the animation; a fresh Decision Maker
   review of those traces, recorded as "approved on traces; not driven by a person"; then the full gate.

## Code-pin rows

The eight rows added to `engine/ci/code-pins/allow.ron` after fb475f78c (seven in `euc_physics/src/narrow/`,
one for `DriveStep::limit_slip`) are approved as `call-only`: each function was read, and none keeps its closure.
