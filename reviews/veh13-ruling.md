# VEH-13 Boats: plan ruling

Decision Maker (delegated), 2026-12-25: the plan and the split into VEH-13, 23, 24 and 25 are **approved, with these
conditions**. `done` by delegated review once each has its test, the specs, the guide and `progress.md` change
together, the Decision Maker has read the code, and `xtask ci --affected --test-jobs 4` passes on the merged
tree with cargo-deny and cargo-vet.

1. VEH-D6 gets a note: the step takes the trait, only the plugin reads `WaterWorld`; layer and server checks pass.
2. `sea_level_m` is an `Option`. A `WaterWorld` without a body at a point is dry there, not the flat sea. The guide says to
   insert `WaterWorld` as a resource, and that an ocean body also covers land below its level.
3. One documented rule for the tick a step samples, for the simulation, `VehicleStepper`, `predict_path` and two-tick
   steps. A `WaterWorld` with another `tick_hz` is refused or converted, and tested.
4. Drag coefficients are totals of the hull, shared by volume: 8 and 64 points have the same top speed within 2 %.
   `height_m` is over 0, and the docs say where on the column `position` is.
5. The water's speed up and along is held separately. A 1.5 m/s river raised 3 m in 0 ticks is a test. The 10 m/s is a
   documented public constant.
6. No throttle and no brake is no thrust: under 5 cm in 60 s on still water.
7. A held brake drives the boat astern, documented. Thrust times speed never exceeds the shaft's power.
8. Planing lifts by forward speed, from zero at the threshold, with the share under water, and not when overturned. At top
   speed for 10 s it heaves under 5 cm and pitches under 2 degrees. Without thrust no hull gains energy.
9. The points are solved together. Extreme values stay finite, and no push turns the motion round.
10. `waterline_m` solves the trim as well as the height.
11. Top speed and 0 to 40 km/h within 5 %.
12. Course within 2 degrees over 30 s; half a turn at full rudder in a time written before; 60 s at full throttle in a
    wind sea, finite and upright.
13. Hulls get a calm test for two-tick steps, or take none.
14. Kinematic to Reduced to Full and back: 2 cm and 0.2 m/s on still water; on 1 m of swell the boat is on the surface before it
    gets a body, and jumps no 2 cm in a tick.
15. A hull asleep on dry land wakes on the tick water reaches it. Repairing an overturned boat rights it at its waterline or refuses.
16. `sea_level_m` is in the agreement hash. One session through `NetVehiclePlugin` on swell at 100 ms with loss:
    ticks run again read their own tick's water; corrections are reported.

Also: a boat's capabilities; `bench_boat` at 12 µs, 20 hard, a miss reported for VER-20 and not loosened; what a hull on
another class does. Moored boats that never sleep are accepted, documented. VEH-23 is size M.

## Code review for `done`

Decision Maker (delegated), 2026-12-26. First look, on `9da3b9fe5`: conditions 7 and 9 not met, 8 in part; seven fixes
named. Second look, on `a4bde7a31`: **approved for `done`**, with one small fix, without coming back.

1. Thrust is held to the engine's power at that moment, ahead, astern, at part throttle, worn, and in a car that swims.
2. Planing lift was along the hull's up axis and added energy. It is now a skew term of the solve: square to the motion at the
   end of the step, so it does no work. 600 random hulls gained at most 0.0093 %. No cap on `planing_lift` is needed.
3. A description that validated could hang or panic on a lake. `has_water` saturates, hulls over 1 km and points over 1,000,000 m3
   are refused, and `immersed` is finite. 1,500 random extreme descriptions gave no fault.
4. The tests for creep, course, waking and repeats measure what they say, and the docs give the one 1 cm correction with loss.
5. Last fix: a swimming car in reverse gear was driven ahead. Reverse gear now drives it astern, and the docs say that its
   propeller does not load its engine.

`done` holds on `xtask ci --affected --test-jobs 4` passing on the merged tree. If it fails in anything VEH-13 touches, the
package returns to `review`. VEH-23 stands as size M. VEH-24 and VEH-25 are outlines, each to be expanded before it starts.
