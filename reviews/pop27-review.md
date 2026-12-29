# POP-27 review: traffic sees what is in the road (2026-12-29)

Decision Maker (delegated by the project owner). Read: the staged work over `c12d8639` on `trees`. Nothing was built or
run; the numbers of runs are the coordinator's. "Estimate" marks what I worked out and did not measure.

**Verdict: approved after M1 and M2. Do S1 to S3 in the same go.** I need not see it again if the new tests pass, each
of them fails on the staged state, and no limit moves. The status stays `review`; a person marks it `done`.

## Must

**M1. A player who stops beside a car that waits to change lanes locks that car in for good.** A car at the end of a
lane that leads nowhere asks to be let in. `let_in` counts `open_s` while it could go and does not: the lane ahead is
clear, the car behind is far enough, and somebody lets it in. That count does not ask about road users beside or
behind it. `may_begin` does, through `nobody_comes_behind`, and refuses. So:

- the player's car stands in the through lane beside the waiting car's back, or less than 2 m behind it;
- a car behind the player lets the waiting car in, and `open_s` runs though the place is not free;
- after 10 s in all (`GIVEN_UP_S`) the car `stays`. Only a change sets that back, and a car that stays never changes.
  It stands at the end of its lane, with those behind it, until nobody sees it.

A player in the queue beside such a lane does this at one red light. Fix: count `open_s` only if `nobody_comes_behind`
also holds for the car as it would begin (`begun`); with no road users nothing changes. Test: a lane that ends, a car
that asks, a player's car beside its back for 30 s with a car behind it that lets in; then the player drives on, and
the car changes within 30 s. On the staged state it must stay for good.

**M2. One that drives ahead must not hide one that stands.** You know of it; it is not a limit to keep. A player cuts
in 5 m ahead at 25 m/s and swerves round a person who stands 15 m ahead of the car. The car sees only the player until
he is past, and then hits somebody it could have stopped for from 14 m/s (estimate: 6.5 m/s²). The same single value
also makes a car that changes lanes forget the nearer trouble of its other lane: `note_users` keeps the nearer of the
two by distance, and the other may stand while that one drives. And `stops_inside` is asked of the one that drives on,
so the car goes into a junction where the hidden one stands.

- Keep two for each car, from its own way and its old lane together: the nearest, and the one with the least
  `gap_m + stopping_m(mps)`. Often they are one and the same.
- The walk ends at the first one that is slower than 0.1 m/s. Behind one that drives it goes on, to the look at most.
- `next_speed` takes the lower of the two accelerations. `stops_inside` and "is it past the line" ask the second.
  `blocked_s` asks the nearest.
- `on_piece` must then give both too, for two of them may be on one straight piece.
- `fits`, `lead_on`, `may_begin` and `insert` also take the one with the least `gap_m + stopping_m(mps)`, and the
  nearest for `min_gap_m`.

Tests: the case above, no touch; a car that changes, with one that drives in its old lane and one that stands further
on in the new one; and one that drives out of a junction in which another stands: nobody stands inside. If
`bench_road_users` goes over 0.1 ms, send me the number.

## Should, in the same go

**S1. No horn at a red light.** A player who waits properly at red has a car 2 m behind him, and `blocked()` counts
its seconds: the guide tells a game to sound the horn by that. Do not count while the signal at
the next line of the car's way is red or amber. Ask the signal, not `Hold::Signal`: a standing car looks only about 8 m
for its line, and behind a lorry the line is further off. Test: the player first at a red light, in a car and in a
lorry: `blocked` is empty at red, and counts once it is green and he stays.

**S2. The guide's reason for "leave out who sits in a vehicle" is wrong.** The player's own vehicle is not traffic and
brakes for nobody. The one that suffers is a passenger in a traffic car, a taxi for instance: that car stops for the
person inside it and never drives. Say that.

**S3. A limit is missing.** A car looks along the way of its front. The back of a long lorry cuts the corner of a
bend, and can pass over somebody who stands at the inside of it. Write it down.

## Notes

- N1. Some lines are longer than the rest: `docs/guide/traffic.md` in "Take a car", the module spec's "Still to do", the
  doc comments of `fits` and `Car::clear`, and `CROSSES` in the example. Wrap them.
- N2. `find_road_users` calls `parked.stats()` to learn whether there is a body; that adds up all the spots each tick.
  Ask `bodies` itself.
- N3. `ten_minutes_with_a_wanderer` has no lane that ends, so it could not show M1. If it costs little, run it on
  `wide_grid` as well.

## Your points

1. **25 m/s with the person 180 m on: accepted.** A look of twice `wants_m` reaches past 400 m at that speed
   (estimate), so a car meets 120 m only when somebody steps out. The model then brakes at 5.1, under its limit of 8,
   as for a car. The limit of 4 m/s² stays where it is. Keep the four measured distances in "Built", as you have them.
2. **The look through each junction whose line is near: right, and approved.** My "twice `wants_m`" was the fault. I
   looked for locks and touches in this and the rest:
   - A car held by `Blocked` claims nothing and is promised nothing, also after 20 s of giving way. Good.
   - One that stops inside for a road user waits for something outside the flow. Others wait only for cars that crossed
     before them, so no ring closes. One of another arm that follows it into a lane is not waited for by it.
   - One that can no longer stop when somebody steps in goes in and stands inside until they leave. That is as it must
   be.
   - A blocked car draws another way only with the user past its line, so one before the line does not make it change
     its turn again and again.
   - What is left is M1, which is no ring but lasts, and M2, which can touch.
3. **Everybody behind, not the nearest: approved.** Mine was wrong.
4. **The control for step 5: accepted as you have it.** Two rules that each keep one street free are no fault.
   `one_in_the_middle_of_a_junction` holds `Hold::Blocked` alone. Nothing holds `fits` alone; say so in "Built".
5. **`the_game_takes_a_car`: approved.** Its old text was the limit that this package ends.
6. **0.088 to 0.090 ms: approved**, and so is 1.7 % by instruction count for the two older benches. On a machine that
   varies by 10 % that is the better measure. Write beside the number how it was counted. The worst tick of 0.64 ms
   stays in "Built".

## Read and found right

- Only movement across the way is looked ahead, and the bend and the tailgating car are compared bit for bit.
- Its own cars are gathered after `let_go`, so a car just taken is seen and does not stop for itself. The shortcut by
  count is sound: every entity in `own` is a vehicle.
- Bodies that `ParkedCars` still has are left out; one that was pushed counts from the next tick.
- What is not a number is left out, and with no road users the state is what it was, by the hash.
- `insert` refuses ahead, beside and behind. A warm tick allocates nothing.
- The baseline has the one approved entry and nothing else. No crate edge, setting or golden.
- Pictures: the lorry stands before the person with a gap and the next car behind it, and both drive on. It stands on
  for about four seconds after the person has reached the other side. I take that for the light, for others cross
  meanwhile; look once which hold it has at frame 1380. If it is `Blocked`, tell me.

## Run again after the changes

`road_users`, `traffic`, `traffic_vehicles`, `traffic_alloc` and `parked_cars` in release and debug, the three benches,
determinism, `doc_freshness`, then the usual gate. The controls again only for what M1 and M2 touch.

## Not checked

I ran nothing and tried no control. M1 and M2 are read from the code, not seen to happen: if a test for one of them
passes on the staged state, tell me, and I was wrong there. I did not read every line of `tests/road_users.rs`.

## Added after the fixes: the clock against the instruction count (2026-12-29)

The approval stands, but not for its old reason: 4 to 6 % in every pair is a real cost, not noise. I accept it for
`bench_traffic_vehicles` as an exception to the 5 % rule, once, because 0.117 ms is far under its target of 1 ms. Keep
both numbers in "Built", the clock's first; the next package compares with 0.117, not with 0.110.
The floor of 200 crossings is for `wide_grid` only: keep 300 for the first town, which had 388.
