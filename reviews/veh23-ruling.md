# VEH-23 400 vehicles in a city: code review for `done`

Decision Maker (delegated), 2026-12-26, on `bbf61a4f8`: **approved with six named fixes**; `done` without coming back once
they are in and `xtask ci --affected --test-jobs 4` passes on the merged tree. If that fails in anything VEH-23 touches,
the package returns to `review`. No target is loosened.

1. **No result changes.** Old source and new were run through the same 3,180 ticks of 120 cars and motorbikes, with 0, 3 and
   4 workers: paths taken and given, components removed, vehicles stepped from outside, despawned and spawned, models removed
   and reloaded, teleports, crippling damage. Every tick's world and physics hash and all 1,674 events in order are the same.
   Boats and an outside `VehicleStepper` were not in it. The 151 handling traces do not reach `vehicles.follow` or
   `vehicles.lod`.
2. **The misses are reported honestly**: 0.5 ms is missed everywhere, 1.0 ms hard on average while the player jumps and by the
   worst tick. Three runs of the review gave 0.74 to 0.84 ms driving along and 1.15 to 1.26 jumping.
3. **Their cause was not only the machine.** With 4 workers the step is 1.9 to 2.3 times as fast as with none, where four
   separate copies at once get at least 3.4 times the work done. The first jobs of the first four threads begin some 35, 70,
   110 and 135 us after the call: the pool sleeps between ticks (KERN-11e).

Required:
- **R1.** A row for `bench_city_traffic_400` in VER-20, the worst tick and the jumping player included. It had none.
- **R2.** The docs give the cause as in 3.
- **R3.** Jobs of 8 vehicles again, or three runs that show what 4 gain: the review saw 390 against 387 us, and 480 against 468.
- **R4.** The docs say what the traces do not reach and give the comparison in 1; the bench also times `vehicles.damage`
  (5 to 6 us); the job pool's allocations are named as not counted.
- **R5.** `vehicles.follow` writes `Velocity` without a comparison that no longer spares its change mark, or spares it again.
- **R6.** VEH-26, "The city's tick in its budget", is filed: P5, M, after VEH-23 and KERN-11e, before the P5 gate. Workers that
  are awake when the step begins, collecting on the workers, physics' first query, and what a jumping player costs. Its bound
  is this package's: 0.5 ms, 1.0 hard, the worst tick included.

**Why it may close.** The bench, the split, no allocation in a steady tick and the cheaper serial work are done. What is left
needs the kernel's wake-up first and the reference machine to judge it. The P5 gate waits for VEH-26 and VER-20, not for this.

**Order.** VEH-25 before VEH-24: pursuit is tuned and judged on the launch classes. Each is expanded before it starts.
