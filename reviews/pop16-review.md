# POP-16, Busier junctions: review (2026-12-28)

Decision Maker (delegated by the project owner). Read: `9f6c088b` on `traffic`, its diff from `1bb2b25e`, and the
pictures. Nothing was built or run. Numbers are the builder's.

**Ruling: passes, once three things are done: one fault in the code (M1) and two gaps in the tests (M2, M3). No second
look is needed if they come out as told below. All eight points are ruled on; none asks for a protected edit.**

## Must be done

**M1. `held_at` can name the wrong lane.** In `TrafficFlow::step` the cars move first, and only then
`car.held_at = e.held.and_then(|(hop, _)| car.leaves_at(hop))` runs. The hop was counted before the move. When the
front passes a cell edge in that tick, `advance` turns `ahead` by one, and `leaves_at(1)` gives the lane *behind* the
junction. Rule 4 of D3 is then off for one tick. A car that was let in and is then held as late as it can be brakes at
3 m/s² all the way, so `to_line_m < stopping` turns on rounding. In that tick it can count as *in* and claim a way
that another car has. It is rare, but the proof that cars never meet rests on it, and the new reservation makes late
holds more common.
- *Fix*: take the lane before the cars move, or keep it in `Entry` when the hold is set (`j.from`).
- *Test*: a unit test in `traffic.rs`: a car held at a line two pieces ahead passes a cell edge; in every tick
  `held_at` is the lane that ends at that line. It fails on today's code.

**M2. The fullest town is not looked at for touches.** `a_full_town_keeps_moving` calls `drive` with `look` false. 225
cars is where bodies stand closest and where the reservation works most. Look at every sixth tick, in both runs. Two
bodies that touch do so for longer than that.

**M3. Every junction in the tests is square.** The ruling left skew ones to the touch tests, and no touch test has one.
Add `a_skew_junction_keeps_cars_apart`: one junction with arms at about 0, 50, 180 and 240 degrees, 14 m, one lane each
way, no lights, cars put in at the ends for 5 minutes with drawn turns and lengths of 4.5 and 12 m. Nobody touches,
and cars from each arm get through. Control by hand: no claims.

If M2 or M3 finds a touch, do not loosen anything: send me the case.

## Should be done, small

- **S1. "All green" is the same run as "lights off".** Both give 2,602 junctions and 158 s, because every street
  has one limit and so the order is the same. The third run proves nothing new. Give it another seed.
- **S2. A leader that is already in still holds its followers back in the order.** `order_joining` sets `line.place`
  from cars with `is_in` too. A car that goes straight on behind one that is turning counts as a turner until the
  leader's front is out. The rule for followers is only about cars that are not in yet. Try `line.place` without them,
  and keep it if the 150-car runs pass no fewer junctions and every test passes. If not, write one line on why.
- **S3. Guide.** "every arm in one phase" reads as if all arms share one: write "each arm in exactly one phase". "So
  nobody waits for ever" is too much, since a full street can still hold a car: write "so nobody gives way for ever".
  Add that oncoming cars brake for a car that has waited 20 s.

## The eight points

**1. The reservation: approved.** My step 1 was wrong. Being first in the order does not help against a line in which
one car is always past stopping. I looked for a way in which it could hurt and found none:
- *Safety*: a held car's claim only holds others. Cars that are in claim first and are never held by it. A car that is
  held can still stop, given M1.
- *Lock*: claims are made anew each tick, in the order. Of two that wait, the longer one is asked first and does not see
  the other's reservation. It waits only for cars that are in, and those have room to leave.
- *Room*: `Room` is asked before `Way`, so a car whose street is full reserves nothing. Right.

The line in the build spec that a held car claims nothing now has this one exception; "Built" says so, and that is
enough.

**2. 1.24 times with drawn turns: accepted**, with the thresholds 1.8 and 1.2. My 1.4 was a guess, and a third of the
cars turning across in one lane explains it. The straight case shows that the lights do their part. 46 against a limit
of 44.4 is tight; if a later package moves it by a car or two for a good reason, 1.1 is fine.

**3. Thresholds: accepted.** 225 cars and not 250: neither code locks at 250, and what fails there is 241 s against
240 and 4 junctions against 5. Those were my round numbers. But say it plainly in "Built": **in a very full town the
unluckiest car does worse than before** (4 junctions against 9 in 20 min at 250), while the town as a whole does not.
`few * 2 < went` is accepted: more cars leave by themselves because they move more, and the test still tells the two
densities apart.

**4. Curves kept between ticks: approved.** They depend on the graph alone, are cleared when its revision changes, are
capped, and are not state. I had ruled out a table for the whole town at each chunk change; this is not that.

**5. Benches: accepted, no baseline changes.** All four are far below target. The tick after a chunk came is at its
printed limit. It is no gate, and 3 ms stands. **POP-19 may add nothing to `match_junctions` until it looks only at
junctions that changed**; put that line in the outline.

**6. Controls: enough.** With `bend` at 0 the town does not touch because 3.0 m has slack at 14 m junctions. The unit
test pins the rule itself, and the long bodies of M3 may show more. Do not build a case only to make it fail.

**7. The order stays as ruled.** 835 against 1,838 junctions settles it.

**8. The outlines POP-19, 20 and 21 are right as filed**, with the line from point 5. Add POP-22, below.

## The pictures

Approved. `left.jpg` shows what the package is for: facing arms green, the green car at the far line giving way, and
its turn at amber (2280). A cycle later the line is about as long as it was, on a street with two lanes one way.

**The middle junction is acceptable for this package.** From 1800 to 2640 two vehicles pass in 14 s while five wait.
It is safe and nobody is stuck, but a player who watches will find it slow, more so since the junction looks empty
while the next car starts. Ending a claim where the ways part is the right cure. It is a package of its own and not a
line in POP-19: POP-19 only changes when lights change, and this changes the rule that keeps cars apart, so it needs
its own touch runs. It would also help every turn at a light.

```markdown
### POP-22 Claims that end where the ways part

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POP-16 | todo |

**Scope.** Outline, filed by `reviews/pop16-review.md`; expand before starting. A car's claim holds another one only
until its rear is past the last place where the two ways are too near, not until it is out of the junction. The place
comes with the comparison of the two curves, for each pair, with the bend of both bodies. Ways that join one lane part
only at its start, so they stay as they are. A car that is held may also start while the other is still leaving, if it
cannot reach the shared place before then. The rule that a car which is let in never has to stop inside the junction
stays. Gate: every touch test of POP-16, real vehicles too, and more junctions passed by 150 cars with no lights than
now.
```

I would build it before POP-19, since it helps with lights and without.

## Before the merge

M1 to M3, then the touch tests, the determinism and allocation tests and `bench_minimal_traffic` again, then the
pre-merge check, which has not been run on this. Status stays `review`; a person sets `done`. File this as
`reviews/pop16-review.md`.

## What I did not check

I ran nothing, so M1 is from reading the order of the calls and not from a car seen to do it. I did not read
`AGENT.md` or `progress.md`. I did not work out why `bench_traffic_density` grew by 0.055 ms and `bench_minimal_traffic`
by only 0.012; both are far below target.
