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
