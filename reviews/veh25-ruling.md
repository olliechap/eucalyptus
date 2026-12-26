# VEH-25 The launch vehicle list: plan ruling

Decision Maker (delegated), 2026-12-26, on the plan at `99ba39400`: **approved with these conditions**. The list is right
for P5; trailer and aircraft stay in VEH-15, the helicopter stays unscheduled. Rough drafts of all seven were driven in a
scratch crate. Three axles work through the step, Reduced, Kinematic and the net state; the `electric` engine can be a
cyclist's legs. Not measured: a Full step's cost, the truck's `predict_path`, small changes.

1. **Split.** VEH-25 (P5, M): hatchback, sports car, SUV, truck, harness. VEH-27 (P5, M, after VEH-25): bicycle,
   speedboat, jet ski. Each has its own gate and code review.
2. **Slalom.** Sports car 62 km/h. Truck 36 m at 60 km/h, cones passed by 1.45 m. Eased: 54, 59, SUV 49, truck none.
3. **Truck step steer.** 90 % in 0.45 s, overshoot 15 %, settled in 1.2 s; 0.6 and 2 s were a loosening (draft: 0.37 s).
4. **Truck understeer.** Target 3.0 on the brush, 1 to 4 on both; 1 to 6 was a loosening (draft: 3.1).
5. **Truck rollover**, in place of both dwells and the power slide: full steer held 4 s, then the other way 4 s, at 40, 60
   and 80 km/h, assists on and off, grip 1.0 and 1.1, both tyres: least cosine of roll 0.9. A draft overturned.
6. **Power slide.** Not sliding is no pass. Hatchback and SUV try throttle, lift, then handbrake for up to 1 s; one passes
   10 degrees and is caught in 3 s.
7. **Method.** Circle to 0.8, 0.9, 0.7 and 0.5 g (hatchback, sports car, SUV, truck). Truck's skid-pad starts at 0.35 g.
   Sports car's top speed after 45 s. Truck's `max_lateral_g` on 80 m, entered at 0.45 g. On tilted seams the truck's
   slalom keeps 95 % of its speed there driven straight: the hill takes more than its 260 kW.
8. `src/manoeuvre/rig.rs` and the harness take more than four wheels; the 151 traces stay the same to the byte.
9. No chassis box is nearer than 0.1 m to level ground at rest, tested for every wheeled example.
10. The 48 bytes of net state hold for the truck on one surface; 56 with six grounds is accepted and written down.
11. **Bicycle, also:** 0.45 g at full steer at 8 and 11 m/s; circle at a crawl at most 3 m in radius; stands 60 s on the
    level and on 10 degrees within 1 degree and 1 cm; braked turns at 4, 6, 8 and 11 m/s without a fall, sideslip under
    20 degrees; 90 N s at 0.4 m does not fell it. The RON says that the mass has the rider in it and the rpm is the cadence.
12. **Speedboat.** Half round at full throttle and rudder from 60 km/h: 9 s within 5 %, both sides.
13. **Jet ski.** Half round at full throttle from 40 km/h: 5 s within 5 %, heel under 25 degrees. Coasting: at most
    15 degrees round in 5 s.
14. **Both hulls.** VEH-13's wind sea, 60 s at full throttle, least cosine 0.5. Fidelity: no jump over 2 cm in a tick.
15. All other bounds of VEH-06, VEH-10 and VEH-13 hold as they stand. A miss is reported with its number, never loosened.
    A field that is missing needs its own ruling.

`done` by delegated review of each package once every condition has its test, the specs, tables, tools' list and
`progress.md` change together, the traces are recorded and read, the Decision Maker has read the code and the
descriptions, and `xtask ci --affected --test-jobs 4` passes on the merged tree with cargo-deny and cargo-vet. A Full
step's cost is reported for each. Approved on traces: nobody has driven them, and the module spec's feel goldens and
blind test stay open for people.

## Review of VEH-25, 2026-12-26

Decision Maker (delegated), on `11b36aa45`: **done, once the seven fixes below are in** and `xtask ci --affected --test-jobs 4` passes on the
merged tree with cargo-deny and cargo-vet. No second review, unless a trace misses that is not listed or a listed miss grows beyond what fix 1 allows.

Conditions 1 to 8, 10 and 15 are met; 9 is met but for the cart (below); 11 to 14 are VEH-27's. Checked in the code, the descriptions and the traces,
and in a scratch copy: the crate's main suites, the tools' vehicle tests, the benches, and drives of changed trucks and SUVs. The car's and the
cart's traces are the same to the byte.

**Required.**

1. `descs/suv.vehicle.ron`: yaw inertia 3,500, not 3,260. It is under the pitch inertia, which a body wider than it is tall cannot have, and light for the
   class. With 3,500 the suites pass and the cone miss on the Magic Formula goes, so take it off `missed`. The other SUV misses stay: slalom 94.8 %,
   the lifted throttle up to 0.45 %, understeer 10.01 %. From 3,600 the slide with 10 % more grip fails. Record the SUV again and correct its numbers.
2. Build spec, "What misses": the truck's skid-pad with 10 % more grip is not its tyres. The stability assist holds it: 0.566 g with it, 0.618 g without
   (-2.5 %). A `stability_yaw_rad_s` of 0.06 cures that and breaks braking in a turn (21 to 24 % against 20), so the miss stays.
3. Build spec, "Found on the way": a sideslip limit of 0.1 rad holds the final truck to 0.54 g and 0.15 to 0.576, as much as without the assist. The
   0.57 and 0.63 written there are not of this description.
4. Build spec and the module spec's budget row: the Reduced step of the sports car (3.6 µs), the SUV (4.6) and the truck (4.1) is over its 3 µs hard limit,
   as the example car's is (3.8 on the same machine). Say so as an open miss for VER-20.
5. `descs/truck.vehicle.ron` and "Built": say that the centre of mass, 1.17 m up, is low for a loaded lorry, on purpose: it slides before it
   overturns. The least cosine of 0.998 comes from that.
6. Build spec: 148 traces and 78 of small changes, not 151 and 75. 151 counted the two tables and a folder; condition 8 had it wrong too.
7. `tests/net.rs`: assert that bytes with nothing left of a shift and no gear asked for are refused. The code does it; no test names it.

**Ruled.**

- **Misses.** All accepted as reported, none loosened. The seams are the car's known miss; the rest are small changes, small in size and without a slide.
- **Cart, 0.06 m.** Accepted: it stands 7.6 cm up on wheels of 15 cm radius and was not to change. 0.1 m was wrong for it and holds for every other.
- **Tyre peak 1.24.** Accepted. At 1.2 the skid-pad on the Magic Formula would, by proportion, be 1.03 g, under its 5 %.
- **Net state.** Right, and no larger. Nothing else read `left` as never 0; rest, telemetry and gameplay's mirror read the unpacked state or the bytes whole.
- **Descriptions.** Plausible and usable, but for fixes 1 and 5. The rear tyres are stiffer than the front beyond what a tyre gives, as the example car's are.
- **Full step.** SUV 12.4 µs and truck 13.7, measured again: over the 10 µs target, under the 15 µs limit. Accepted, for VER-20.

## Review of VEH-27, 2026-12-26

Decision Maker (delegated), on `431612124`: **approved with required fixes; `done` without a second review once fixes 1 to 6 are in**, no bound is loosened, every suite
passes, the specs and `progress.md` agree, and `xtask ci --affected --test-jobs 4` passes on the merged tree with cargo-deny and cargo-vet. A new miss other than those named in
fixes 3 and 4 comes back to the Decision Maker. The speedboat is accepted as it is.

**What was wrong with the bicycle.** At Reduced on the Magic Formula its handlebars jumped up to 23 degrees from one tick to the next, at 28 of 29 speeds from 4 to 11 m/s. The
0.512 g at 8 m/s was luck: of 81 speeds from 7 to 11 m/s, 61 held under 0.45 g. Its front tyre was 1.55 times as stiff as the same tyre at the rear.

**Required.**

1. Tune the bicycle again, with the same tyre front and rear. A set of numbers was given to start from.
2. Test turns and flips from 4 to 11 m/s in steps of 0.25, both tyres, Full and Reduced: once settled the steering moves under 2 degrees a tick, and 0.45 g holds from 8 m/s.
   Report changes of 5 % in the build spec.
3. VEH-10's other rows for the bicycle: flips on rolling ground and terrain; braked turns on ice; kerbs while leaning; a jump; a wall; one left moving. Misses are reported.
4. The jet ski floated 2.5 degrees nose down. Between level and 3 degrees nose up, with a test.
5. `tests/capabilities.rs`: a range for each hull, the boat's as before. `max_accel_mps2` within 10 % for the two new hulls; the old boat's is an open miss.
6. Correct "Built" after the tuning.

**Ruled.**

- **Path at 6 and 11 m/s**: accepted; it covers the bicycle's range.
- **The circle begun at 0.4 of the grip**: accepted. It is where the search starts, not a bound.
- **A hull's height after a change of fidelity, for the boat only**: accepted, as condition 14 says. The check of 2 cm a tick covers every hull.
- **Descent, 10 degrees of lean**: accepted as a guard; its comment says that it was set after measuring. The bound is no fall, also at Reduced and from four starting places.

**Not confirmed.** The full gate, the ignored path battery, and the feel: nobody has driven them.

**Fixed, all six.** The implementer's report is VEH-27's "Built". The tuning began at the numbers given, with `ease_rear` 0.9 and `slow_mps` 2.45, which cured the one braked turn on ice
that they missed. The jet ski was trimmed by its buoyancy, not by its centre of mass, so neither its top speed nor what is said of it misses.

**Second ruling, on the parked bicycle, 2026-12-26** (Decision Maker, delegated; on `eaa2dbce2`). **Accepted as an open miss; VEH-27 may be `done` once 1 and 2 are in.** The cause is
VEH-10's rider code, and the first tuning had it too. The miss is wider than was reported: on 20 degrees it shuffles for some seconds, sleeps and stays put; 16 degrees is worse at the
tested heading, 36 mm and 2.4 degrees; the row of 10 degrees holds only at the tested heading, and nose uphill and aslant it moves 32 mm and leans 2.9 degrees; straight uphill on 16
degrees with both brakes on it rolls away backwards. The rider rations the brakes, so stronger ones change nothing.

1. Correct "Open miss", the row of 10 degrees and "Every target is met". The shipped `couple_share` lies outside the grid that was searched; say so.
2. File a work package before the P5 gate: a two-wheeler standing braked, 5 to 20 degrees, eight headings, both tyres, Full and Reduced, within 1 cm and 1 degree. Its test is added now, ignored, and names it.

Both are in; the package is VEH-28.

## VEH-28, two-wheelers that stand braked on any slope (2026-12-26)

Decision Maker, delegated; on `570dd6e5b`. **Approved with fixes.** `done` once the five are in, without a second review, and `xtask ci --affected --test-jobs 4` passes on the merged tree with
cargo-deny and cargo-vet.

1. The comment on `STANDS_MPS` and the notes said that the slope counts only below 0.3 m/s. Up 20 degrees it counts up to 1.33 m/s. The formula stays.
2. 66 cases missed before, not 68.
3. VEH-27's row of 10 degrees and its "every target" sentence say that VEH-28 closed the miss.
4. The limits go in "Built": the bicycle's edge at 20 degrees, rolling back aslant, sloping carriers that speed up, a light brake held while pulling away. What got worse is accepted.
5. Status in the build spec, the module spec and `progress.md`.

**The three constants stay in code.** `STANDS_MPS` and `STANDS_SLOPE` say which way the vehicle goes, as `LEAST_WAY_MPS` does; half and double of each pass the lean tests. `MISJUDGED` bounds the
error of the rider's own estimate. A two-wheeler that needs its own value makes it a field of `LeanDesc`.

**The bicycle's rear brake of 110 N m is right.** Holding 89 kg on 20 degrees by the rear wheel takes about 102 N m. Stopping distances on the level and downhill are the same as with 33.

**Optional.** Drop the division by `ahead` in `brakes_and_pulls`; a test that rolls back 0.3 s and brakes; the bicycle in `a_parked_vehicle_rides_along`; say that `MISJUDGED` was measured.

**Not checked.** The affected gate, clippy, cargo-deny, cargo-vet, a real client and server, dynamic carriers on a slope, other two-wheelers, burst tyres and wet ground on slopes, the cost of a step, the feel.

**Fixed, all five.** Of the optional ones, the comment on `MISJUDGED`.
