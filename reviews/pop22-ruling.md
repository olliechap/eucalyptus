# POP-22, Claims that end where the ways part: the full text (2026-12-28)

Decision Maker (delegated by the project owner). Read: `7e640d3b` on `traffic`. Nothing in the repository was built or
run.

**Ruling: build POP-22 next, from the text below, but first fix a fault in POP-16 that I missed in review (F1). The
outline had the weight in the wrong place: ending a claim early brings almost nothing by itself. Starting before the
other car is gone brings nearly all of it. Size M, not S. No protected file, crate edge, code pin or new crate.**

## First: F1, two cars that have waited 20 s take each other's turn

`Place` puts the car with the larger `gave_way_s` first. `step` lets that time grow only while a car is *held* by
`Way`. So take two cars that conflict and have both waited more than 20 s:
1. The longer one is let in. Its time stops. The other is held, and its time grows.
2. A few ticks later the other has the larger time. It is let in, and the first, still before its line, is held again.
3. And so on. Each time one of them creeps a few centimetres, and nobody crosses until one has crept over its line.

This is what a busy junction without lights does, since there many a car at a line reaches 20 s. It may also be
why "longest waiting first among equals" and S2 of the review came out so badly; both make this case more common. I
saw it in a model (below) and then read it in the code. I have not seen it in the engine.

**Fix.** Once a car has waited 20 s, its time grows in every tick until it enters, held or not. The difference between
two cars then never changes, so neither does their order.

```rust
let stands_for_way = /* the condition of today */;
if stands_for_way || has_waited_enough(car.gave_way_s) {
    car.gave_way_s += self.dt;
}
```

**Test.** `two_that_have_waited_do_not_swap`, a unit test in `src/traffic.rs`: two cars at their lines, ways that
cross, no lights, `gave_way_s` set to 20.02 and 20.00. The first enters within 3 s and is never held on the way; both
are through in 20 s. It fails on today's code. If it does not, F1 is wrong: tell me.

**Do it as its own commit, and measure the towns again** (150 and 225 cars, all lights). Those numbers are the
"before" of POP-22. Then try S2 of the review once more, and `a_full_town_keeps_moving` with 250 cars.

## What I tried

A model of one junction (`/tmp/char/p22.py` and `p22c.py`; no engine code): the cook's curves, four arms that are
always full, one lane each way, a quarter of the bodies 12 m at 1 m/s², the rest 4.5 m at 1.5 m/s², no lights, turns
drawn. Eight seeds of 5 minutes. The streets behind the junction are empty, so it flatters all three.

| Rule | Through, as built | Longest stand | Through, with F1 fixed | Longest stand |
|---|---|---|---|---|
| Whole way, until the rear is out (now) | 592 | 158 s | 736 | 33 s |
| Until the rear is past the shared place | 600 | 165 s | 733 | 35 s |
| And start before that (D3) | 1,016 | 119 s | 1,070 | 27 s |

No bodies met in any run, and with F1 fixed nobody stood inside the junction. In a town the gain will be less, because
streets fill too.

## Decisions: your questions

**D1. The shared place (question 1).** For two ways that conflict there is, *on each of them*, a first and a last
point nearer to the other way than POP-16's distance: `min(3.0, 0.9 × width) + bend(a) + bend(b)`. Call them *start*
and *end*, in metres from the line. Both are needed.
- *How*: from the same nine points. Each of the eight pieces is cut in four; start is where the first near part
  begins, end is where the last near part ends. That is under a metre of error at 28 m, and always to the safe side.
- *The bend* is in the distance already, for both bodies and over the whole curve. So a long lorry on a tight turn has
  a longer shared place, up to its whole way.
- *The rear* of a stiff body lies further back than its length along a curve. Count it at
  `front - length - length³ / (24 × radius²)`: 0.04 m for a car, 0.7 m for 12 m on a radius of 10 m.
  And 0.5 m of slack at both ends.
- *Ways that join one lane*: the end is the end of the connector. That is today's rule.
- *Ways that are near from the line on* (arms close together): start is 0, so the later car waits at its line, as today.

**D2. Who is held, and by whom (question 2).** Between two cars whose ways conflict:

| The first car | The other one |
|---|---|
| Let in, but its front is still before its line; also when it can no longer stop | Held at its line. As now |
| Reserves its way after 20 s | Held at its line. As now |
| Its front has crossed its line, its rear is not past the end | May be let in, but must be able to stop before the start (D3) |
| Its rear is past the end | Free, even if the first one stands with its tail still in the junction |

A body behind the front (`covers`) is the third or fourth row: its rear counts, wherever its front is. A tail that
stands on the shared place holds the other one, for as long as it stands.

*Who is first*: the one whose front crossed its line first. That never changes. So **a car waits only for cars that
crossed before it**, no ring of cars waiting for each other can form inside a junction, and the first of them always
has room to drive out.

**D3. Two rules, one for safety and one for looks (question 3).** As in POP-16, safety does not depend on a guess.
- *Safety, only where things are now.* While the first car's rear is not past the end, the other may never drive
  faster than it can stop from before the start: at most `stopping_speed(start - 0.5 - front)`, the same formula as
  for a bend, with a speed of 0. It is let in only if the start is at least `1.5 × stopping_m(v) + 1` m away. If the
  first car slows down or stops for any reason, the other one stops before the shared place. **Nothing about the first
  car's future is assumed.**
- *Looks, a guess.* It is let in only if the first car should be past the end half a second before it could be at the
  start itself. Its own time: `takes_s` with its full acceleration, so the earliest. The first car's time: `takes_s`
  with the acceleration it *had in the last tick*, and none if it was braking. One that stands never gets there. So a
  car behind a slow queue is not taken for a fast one.

That changes one sentence of POP-16. "A car that is let in never stops inside" becomes "**a car that is let in never
stops where it is in the way of one that crossed before it**". It can stop inside when the guess was wrong. The tests
count how often.

**Why both bodies are apart.** The later one is wholly before its start until the first one is wholly past its end.
Before its start no part of its way is near *any* part of the first one's way. Past its end no part of the first one
is near *any* part of the later one's way. So it does not matter where in the junction the two are.

**D4. A lock to avoid.** Today, of two cars that join one lane, the one further from it follows the nearer
(`beside_mps2`). If the later car has the shorter way and waits before its start, the first one would now follow it
and stop, and both would wait for ever. So a car with a stop inside is not followed by cars of other arms. For cars of
its own arm it still counts.

**D5. The gap for a car that is still far off stays.** `gives_way` compares `comes_s` with the time until the rear is
out of the whole junction. Do not shorten that to the end of the shared place: the oncoming car asks about 5 s before
its line and goes first, so a turner that starts into a shorter gap would be stopped again before its line. What does
get better is the oncoming car: today it is held, and brakes, from the moment it asks until the turner's rear is out.
Now it is let in as soon as the turner has crossed its line and will be gone in time.

**D6. The scene in the film (question 4).** In the model: a lorry of 12 m at 1 m/s² from the east straight on, a car
from the west that turns across, a car from the south straight on, each standing 2 m before its line. Times at which
the fronts cross the lines:

| Rule | Lorry | South | West |
|---|---|---|---|
| Now | 2.0 s | 10.8 s | 17.7 s |
| End only | 2.0 s | 9.4 s | 16.3 s |
| POP-22 | 2.0 s | 5.6 s | 9.3 s |

That is a test below, with room for what the model leaves out.

---

# Replacement text for the build spec

### POP-22 Claims that end where the ways part

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-16 | todo |

**Goal.** A car starts into a junction while another one is still leaving it, if it cannot reach the place their ways
share before the other is past it. No two cars touch, no two wait for each other, and more cars get through.

**Read first.** `reviews/pop22-ruling.md` and `reviews/pop16-ruling.md` (D2 to D4). `src/junctions.rs`. In
`src/traffic.rs`: `list_joining`, `gives_way`, `claim`, the join at the end of `decide_entries`, `next_speed`,
`Car::advance`.

**Change.**

| File | What |
|---|---|
| `src/junctions.rs` | `Curve::shared`: start and end on both ways, in place of `conflicts`. `rear_m`: where a body's rear counts |
| `src/traffic.rs` | When a car crossed its line; where its rear is in a claim; the stop inside; who follows whom into a lane |
| `tests/traffic.rs`, `tests/traffic_vehicles.rs`, `tests/traffic_alloc.rs` | Below |
| `docs/guide/traffic.md`, the module spec, `progress.md` | See "Changes elsewhere" |

**API.** Nothing public but one count:

```rust
pub struct TrafficStats {
    /* as before, and */
    /// Cars that stand inside a junction.
    pub standing_inside: u32,
}
```

Inside the crate:

```rust
/// The part of a way where a car on it could touch one on the other, in metres from the line.
pub(crate) struct Shared { pub start_m: f32, pub end_m: f32 }

impl Curve {
    /// The part of each of the two ways, or None where they stay apart.
    pub fn shared(&self, length_m: f32, other: &Self, other_length_m: f32) -> Option<[Shared; 2]>;
}
```

**Steps.**

1. *Before anything else*, F1 of the ruling, as its own commit, with its test and new numbers for the towns.
2. *`shared`.* D1. The box check first, as now. If both ways lead to one lane, `end_m` is the whole length on both;
   the claim knows the lane. Only `sqrt`.
3. *When it crossed.* The flow counts its ticks. A car notes the tick in which its front passes a junction's line, and
   `Covered` keeps it for a connector behind the front. Of two cars that conflict, the one with the smaller tick is
   first, then the smaller id; the tie cannot happen between arms, but the order must be whole. The tick goes in
   `state_hash`.
4. *What a claim holds.* Also the tick (none before the line), how far along the connector the rear is (`rear_m`, D1),
   the speed, the speed gained in the last tick, and the most it wants there. A car's gain in the last tick is a new
   field, in the hash too.
5. *Asking.* In `gives_way`, for each claim that conflicts: past the end, go on to the next. Not over its line, or a
   reservation: held. Else both rules of D3: held if one fails; if both hold, note the stop `start_m - 0.5` and go on.
   The car is let in if no claim holds it. Its `Entry` keeps the nearest stop, as metres from its front.
6. *Cars that are in.* Each tick, each car that is in gets its stop again, from the claims of cars that crossed before
   it (all that have crossed, if it has not). When the first one is past the end the stop is gone. No guess here: only
   the place.
7. *Driving.* `next_speed`: `most = most.min(stopping_speed(stop))`. Nothing else. No new kind of hold.
8. *Joining.* D4. For each car, look for the nearest one ahead of it in the join order that has no stop, or is of its
   own arm.
9. *Unchanged*: signals, `occupies`, clearing until the junction is empty, the order of D4 of POP-16, the gap (D5),
   room, followers, the 20 s and its reservation, `held_at`.
10. *Keep it cheap.* Work a pair out once a tick. Over the numbers under "Bench", keep a pair's places while both cars
    and the graph stay, in scratch that does not allocate.
11. *Docs* and the film.

**Tests.** In `tests/traffic.rs` unless said. *By hand*: make the change, see it fail, put it back, and say so in the
PR.

| Test | Shows | Control |
|---|---|---|
| `shared_places` (unit, `junctions.rs`) | Two straight ways that cross at 14 m lines: 5.5 to 8 m long, with the crossing inside. Longer for 12 m on a turn. To the whole length for ways that join. None for ways apart. The same for (a, b) and (b, a) | Each point of a way outside the place is at least the distance from the whole other way; one part further in is not |
| `the_next_one_starts_in_time` | D6's scene, no lights. The second front is over its line by 7.5 s and the third by 12 s; nobody touches; no car goes below 0.1 m/s after it crossed | *By hand*: hold until the rear is out. The third then takes over 15 s |
| `a_car_that_stops_inside_is_not_hit` | A second car has started behind a first. Then a car is put in the first one's way out, so that it stops on the shared place. The second stops before it, no touch in 30 s. Once the way is free both get through | *By hand*: no stop inside. They touch |
| `a_tail_past_the_place_holds_nobody` | The same, but the first one stops with its rear past the end and still in the junction. The second drives through | *By hand*: hold until the rear is out |
| `two_that_join_do_not_lock` | The first one turns across from the west, the second takes the near turn from the east into the same lane and is nearer to it. Both through in 20 s, no touch | *By hand*: follow a car that has a stop |
| `oncoming_cars_do_not_brake_for_a_turner` | `a_turn_across_waits_for_a_gap`, with one more car that comes as soon after the turner as the gap allows. It keeps 0.9 of its wanted speed | *By hand*: hold until the rear is out |
| `ten_minutes_without_a_touch`, `drivers_of_every_kind_do_not_touch`, `a_skew_junction_keeps_cars_apart`, `a_full_town_keeps_moving` | As now. The 150 cars with no lights pass at least 1.1 times the junctions they did after F1; with lights not fewer. Cars stand inside for less than 1 % of all standing | *By hand*: no stop inside; and `end_m` 3 m too small. Each must fail at least one |
| `vehicles_do_not_touch` (`traffic_vehicles.rs`) | Real boxes, lights and none | *By hand*: `end_m` 3 m too small, or say that this one does not fail |
| `cars_behind_do_not_lock_two_turners`, `two_turners_that_cross_do_not_lock`, `a_long_line_does_not_shut_a_turn_out`, `a_full_street_does_not_block_the_one_that_crosses_it` | As now. In the last, still nobody stands inside. In the second, "one after the other" at 8 m may be less than a second apart: ask that the later front stays before its start | As now |
| `the_same_seed_gives_the_same_traffic`, `traffic_alloc.rs` | As now, lights and none | As now |

Do not loosen a touch test. If one fails, make the slack larger and tell me by how much.

**Bench.** No new row, no baseline changed. Nothing else running.

| Bench | Now | Look into it over | Hard limit |
|---|---|---|---|
| `bench_minimal_traffic` | 0.034 ms | 0.06 ms | 0.3 ms (target 0.15) |
| `bench_traffic_density` | 0.17 to 0.18 ms | 0.22 ms | 1 ms (target 0.5) |
| `bench_traffic_vehicles` | 0.077 to 0.082 ms | 0.11 ms | 1.5 ms (target 1) |
| `bench_signals` | 0.002 ms | no change expected | 0.1 ms (target 0.05) |

**Settings.** None. The half metre, the half second and the part's length are constants with a comment each.

**Goldens.** None.

**Done when.** The tests pass and each control by hand fails as told; the benches are under their targets; the guide
and the spec say what is built.

**Review.** The Decision Maker, with:
- junctions passed, least per car and longest stand for 150 and 225 cars, with and without lights: at `7e640d3b`,
  after F1, and at the end;
- `two_arms_at_once_move_more`, both cases;
- the three times of `the_next_one_starts_in_time`;
- seconds that cars stood inside, and how often a stop inside made a car brake;
- pairs looked at in the mean tick, the four benches, and what each control gave;
- the same film as for POP-16: the middle junction over the whole time, and one light with a turner.

**Not in it.** Green before the junction is empty. Creeping over the line to wait for a gap. Cars the game took,
parked cars and the player (POP-14). Two lanes that let a turner be passed (POP-15).

**Limits to write down.**
- A car may stop inside a junction, before the place it shares, when the one that crossed before it slows down.
- While it stands there it holds its own way, so others wait for it too.
- A car that joins a lane still waits until the one before it is out of the junction, but may roll up to it.
- The first car holds a place that it has not reached yet, however far off. There is no going through ahead of it.
- As before: a street that loads or goes with a car at its line, and blocks shorter than a car.

**Spec.** "Traffic": junctions; what to build item 11.

---

# Changes elsewhere, in the same package

- **Module spec.** A "Built, in review (POP-22)" paragraph after POP-16's. In POP-16's: "until its rear is out"
  becomes "until its rear is past the place the ways share", and its first limit goes. New numbers.
- **Build spec.** POP-16's "Built": F1 in one point, with the new town numbers, and a line that "longest waiting
  first" and S2 were measured before it. POP-16's own text is not rewritten.
- **`docs/guide/traffic.md`.** One sentence: a car may start while another is still leaving. `standing_inside` beside
  `held_by_way`.
- **`progress.md`.** The row of population.

# Approvals

- **Protected files, crate edges, code pins, new crates: none.** If one turns out to be needed, stop and ask, with the
  row.
- `TrafficStats` gets one field. Approved.
- `two_turners_that_cross_do_not_lock` changes as in the table. Approved. No other existing check may be loosened.

# If it does not fit, or does not pay

- If the 150 cars with no lights gain less than a tenth after F1, stop before the docs and send me the numbers. The
  scene and the film then decide.
- If stops inside show up often in the film, raise the half second to one second first.
- Never leave out the stop inside (step 7), step 6 or step 8. The guess alone is not safe.
- "End only" is not a fallback. It is most of the work for almost none of the gain.

# What I did not check

- Nothing ran in the engine. F1 comes from the code and a model; its test decides.
- The model has one square junction, one lane each way, discs of 1.8 m for bodies, and empty streets behind. The 1.1
  and the bench numbers are my estimates.
- D4's lock is an argument from reading `decide_entries`. The model did not have that rule, so it could not show it.
- Whether real trucks cut in more than the bend allows once ways are released earlier: `vehicles_do_not_touch` decides.
