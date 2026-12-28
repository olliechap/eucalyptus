# POP-11, Density spawn manager: review (2026-12-28)

Decision Maker (delegated by the project owner). Read: `7edae87b` on `traffic`. Nothing was built or run; the numbers
are the builder's.

**Ruling: not yet. Three things must be fixed before the pull request: `short_in_view` counts the wrong cars, the
guide's 350 m is wrong at the Low and Medium settings, and the example shows the view the guide warns against. The
rest is right. The pictures and the baseline entry are approved. No second look is needed if the new test below passes
and its control fails.**

## Must be fixed

**1. `short_in_view` counts cars that are not missing for want of a hidden place.** `find_slots` lists places only in
districts that are short, and none at all when no district is. `count` then takes every area without a place as "in
view". So in a town that is full, with no view at all, it adds up every area that happens to be a little below its
target, which is noise. When one district is full and another is short, all of the full one's areas count. This is
the number the guide, the spec and a metric tell a game to read.
- List the places of every area with `short() > 0`, whatever its district. `next_area` asks for a short district
  already, so what is made does not change. The early way out, `any(District::is_short)`, goes: a full district with an
  empty road ahead is just the case the number is for.
- The test `short_in_view > 0` cannot find this: by the code it should hold in the good drive too. Add
  `short_in_view_is_about_the_view`: a filled town with a source without a view reads 3 or less at every count of
  a minute; the same source with a view that reaches past 400 m, driving with velocity zero, reads 5 or more
  at its most. Control by hand: the code as it is now fails the first half. If 3 or 5 is wrong, send me the numbers.
- The search now runs at every count. Run the bench again. The worst tick must stay under 1 ms.

**2. "Give `ViewCone` a range of 350 m" is wrong below High.** `pop.tier_distances_m.minimal` is 240 m at Low and 320
m at Medium. There a view of 350 m reaches past where cars come alive, and the road ahead is empty, which is what the
line is meant to prevent. The fault began in my ruling. Say: at most 7/8 of
`PopulationTiers::rules.distances.minimal_m`, which is 350 m at High. Correct the guide, and step 9 of the WP under
"what differs".

**3. The example has a view of 1,000 m**, and the guide says to copy from it. Take the range from the rules as in 2.
Every street of the town is within 350 m of both cameras, so the picture stays the same. No new film is needed; the
example's test is enough.

## Should be fixed in the same change (small)

- **Guide, `set_lanes`, "again when your streets change".** Cells that no lane touches keep what they had, so a street
  that is taken away still wants cars, and its district is short for good. Say: make a new `CapacityMap` when streets
  go. The same sentence in the doc comment of `set_lanes`.
- `choose_leaving` sorts with `sort_by`, which allocates for more than about 20 cars. Both orders end in the id, so
  `sort_unstable_by` gives the same result without it.
- Doc comments to wrap: `population_tick_on_lanes` in `plugin.rs`, `leaving` in `traffic_vehicles.rs`. In the guide, the
  `put_off` line.

## The differences from my text

| Difference | Answer |
|---|---|
| 180 m near the place ahead, not 150 | Right. My text kept a Reduced member Reduced. The upper bound, halfway to `minimal_m`, is right too. |
| Minimum distances from the source only | Right, and what I meant. |
| Leaving cars in turn from the area with the most too many | Better than my text. |
| Places looked for in the tick after the count | Approved. `come_on` asks again whether a place is hidden, so an old list cannot bring a car into view. |
| The gate and its control are two tests | Fine. |
| `a_dense_district_stays_dense` counts for itself | Right. The error follows the accounts, so it cannot find a wrong account. |
| `come` passes over up to 3 short pieces | Approved. The new place is asked about like any other, and only a piece too short for the car is passed over. It belongs in POP-13's text as well: one line under "Built". |

## What I checked and found right

- A record without `MADE` is never marked, removed or sent home by the manager. `MADE` with notable, on duty or in an
  incident goes back to a record. Both ways out, demoted and entity gone, remove a made record.
- A made car is asked about at both ends when it comes and when it goes. A marked car's tail is worked out in the next
  tick before the planner reads it.
- The caps: `COMES_PER_TICK` and `spawns_per_tick` are shared, the game's own members go first, and a refused try
  leaves nothing in the flow or the store.
- Draws, ids and seeds are serial and do not depend on workers. A taken id is passed over.
- With velocity zero, `nearest`, `unseen` and the cells looked at are as before. A bad velocity is zero.
- The error is as ruled: sums over 60 counts, the densest district that wants 10 or more, none in the first 30 s.
- The gate would fail on an empty road: 5 % and 1 % ahead without the look-ahead, 98 % with it. That is better than my
  model gave (69 and 82 %).
- No crate edge, no code-pin row, no third-party crate. `Cargo.lock` gains one line between our own crates.

## Protected file

`verify/baselines/reference/euc_population.json`: the one new entry is what I approved: `bench_traffic_density`, target
0.0005 s, hard limit 0.001 s, the metric's text as in the spec's row, no samples. The four others are unchanged.
**Confirmed.**

## Pictures

**Approved** for look: all 16 frames. The streets are full without a record placed by hand. Cars keep to their lane
and side, queue behind the lines at red, turn without sliding, and none is inside another. From above, I saw no car
appear or vanish between frames. The frames are a second apart, so that part rests on the test. The long queues on the
middle street are the lights, one arm at a time (POP-16). Keep the pictures out of the repository, as with POP-13.

## Before the merge

`xtask ci --affected` on the pull request, as you say. After the fixes: `tests/traffic_density.rs`, the example's
test, the bench, clippy, `check-code-pins` and `doc_freshness`. The package stays in `review`; a person marks it
`done`. The pull request says that `TierSource`, `TierRules`, `PopulationConfig` and `PopulationTiers` have a new
public field.

## What I did not check

I ran nothing: not the gate, the controls or the bench. Point 1 comes from reading `find_slots` and `count`, so I
do not know how large the number gets; the new test will show it.
