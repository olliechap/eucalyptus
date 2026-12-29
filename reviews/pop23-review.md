# POP-23: review of what is staged (2026-12-29)

Decision Maker (delegated by the project owner). Read: `git diff --cached` against `defb9581` in
`/home/claude/wpart45`: all of `src`, `tests/trips.rs`, the example, the guide, both specs, the baseline entry; and
the pictures. Nothing was built or run. The faults below are found by reading. Prove each with its test before you
mend it.

**Verdict: not yet. Four things must be mended first (M1 to M4), all small and in rules that are there. M1 is a car
that stands for good. The design holds: the record is the truth, a route is streets, nobody waits for a turn. The two
rules for a blocked lane are right.**

## Must be fixed

**M1. A car that stops more than 15 m past its place stands there for good.** `Trip::moves` counts it as there only
within `STANDS_WITHIN_M` to either side. `stops_in_m` keeps it standing, for the place is behind it and the least is
0. So it is never there, `arrived` never runs, and nothing ends the stop. Two ways to it:

- It is sent to a place just ahead at speed. At 13.9 m/s `stop_at_mps2` takes 32 m; with the place 5 m ahead it stands
  27 m past. That is the taxi that is called as it drives by, the most likely call of all.
- The place is at the beginning of a street and the car is long. It stops its length and a metre in, so one of more
  than 14 m can stand more than 15 m past.

*Mend*: a car that stands past its place in the place's street is there, however far: `left_m <= STANDS_WITHIN_M` in
place of `left_m.abs() <= ...`. *Tests*: 13 m/s, place 5 m ahead, `stops`, 5 s: `There` once, and it drives on. The
longest model to a place 1 m into a street behind a junction: the same. *Control*: today's rule; both stand after 2
min. *Limit*: "One that is called at speed stops as soon as it can, up to 32 m past at 50 km/h."

**M2. What is sent from the hook keeps its old activity.** `tell_of_trips` runs inside `with_live`, which takes
`LiveMembers` out of the world. So in `arrived`, `send_member` finds no entity. Then:

- `PopulationMember::activity` is not set. When the car goes back, `demote` writes the member's old activity into the
  record, over the one that the game has just given.
- After `GaveUp` the start of the new trip is `position_at`, which is where the record would be by time, perhaps the
  old destination. The new trip's time is reckoned from there.

`who_is_told` does not see it: every errand in the tests has activity 2. *Mend*: have `LiveMembers` in the world while
the hook runs, for instance by looking up each entity first and calling the hooks after `with_live`. *Tests*: from the
hook, send with another activity, demote, read the record. After `GaveUp`, the new record begins within 1 m of the
car. *Control*: today's code.

**M3. A car that queues in the street of its place gives its trip's way up.** `decide_entries` asks for room before it
asks whether the line is held, so every car near enough to look at the line gets `Hold::Room`, not only the first:
standing, that is about 8 m, so mostly the second one too. After 2 s `draw_again` calls `give_up_the_way`. In the last
street there is no turn left to give up, but `off` is set all the same. Then `note` has no `goal_m`: the car drives
past the place, nobody is told, and it plans again from the next street, with a plan that counts as in vain. It hits
those whose place is in the last few metres before the line, so it may be a part of the 13 %. One that stops is
spared, for its hold is `Behind`.

*Mend*: `give_up_the_way` does nothing where `ends_after(passed)`. *Test*: a queue that stands for want of room, a car
second in it, its place 3 m ahead of its front: `There` as it passes, in that street. *Control*: today's code. Then
take the figures of all towns again and put the new share into the three places that say 13 % (guide, module spec,
build spec) and the table. If it does not fall, say so; I have not shown that it will.

**M4. A car may stand across two lanes at its stop.** `keeps_lane` holds back only a change that pays. `needed_change`
does not ask. In a lane that ends, a car begins its change a few metres before its place and stops half way; or it
stands at its place already and begins at speed 0, which `needed_change` allows. It holds up both lanes for up to 60
s, and for as long as a game sends it there again. The same holds for a car that is in the middle of a change when it
is sent.

*Mend*, two parts. In `stops_in_m` the least is also what is left of a change under way: it stops when it is over. And
while `stands()`, no needed change begins, and it neither asks nor counts `open_s`, or it would give up its way out.
*Test*: a street whose lane ends, a place 3 m after a car's front, 10 seeds: standing, no car has a `change`;
afterwards it leaves the lane and drives on. *Control*: today's code.

M1 and M4 change towns with stops only, M3 those with trips. The hashes of towns without trips must stay as they are.

## Your question 3

**A needed change half way behind somebody who stands: POP-23 need not settle it.** Behind a car at its stop it ends
after 60 s at most. Behind a road user who stands for good it is a lock, but it is as old as POP-27, and a trip does
not make it likelier. The rule that you have in `turning_change` would mend it there too, but it would change towns
without trips, which this package must not. So:

- Try it by hand: `wide_grid`, somebody standing in the lane that goes on, no trips. Write down what you find.
- If it locks, write it in both specs' limits, and as a point "To settle" in POP-14: a car goes round what stands in
  its way.
- Write also: "Do not keep a car at its stop for long by sending it there again: one that must leave a lane that ends
  may stand half way behind it. Take it instead." The guide today advises the resending.

A car that has closed up and cannot go round: accepted, it is in the limits.

## Should be fixed

- **S1. "Send it again to where it is" can send it round the block.** `route` finds no way to a place a little behind
  the front on the same piece. Whoever called has stepped back a metre, or the car stood past its place: the taxi
  drives off. For a trip that stops, take a place up to 15 m behind on the car's own lane as here. Test: standing,
  sent again to 2 m behind its front: it stays, and `arrived` runs once more.
- **S2. The experiment on speed is older than the rules for a blocked lane.** Say so beside its figures (0.840 against
  0.824). It need not be repeated: the town of 150 was, at 0.89 and 0.81. POP-20's outline still has 0.90.
- **S3. `PLANS_HZ`'s comment** says that a plan may take half a millisecond. It takes 0.7, 1.1 at worst.
- **S4. The guide on the hook**: `TrafficVehicles` is not in the world while `arrived` runs, so `trip` cannot be asked
  there.
- **S5. One limit is missing**: a car that arrives as a record does not stop in the street. It dwells as a record, and
  drives on if it comes alive then.
- **S6. The build spec**: "Read first" has a line over 120 characters, and there is an empty line in the list of
  limits.

## What I looked at and found right

- *Records.* `send` works for a live car, a record and a parked one. `arrive` changes a `Travel` only. `STOPS` goes
  with the next errand. A made car that is sent from the hook cannot be taken in between: the count comes after the
  step, and the next step reads the errand first and clears `leaves`.
- *Planning.* One car at a time, and only while its line is far; a car near its line does not hold up those who asked
  after it. A plan does not depend on workers or order.
- *No waiting for a turn.* `turning_change` sets neither `need`, `asks` nor `stop_short_m`. A stop does end in time,
  but for M1.
- *The blocked lane.* The check that it can be over before the one ahead stops covers also a queue behind the one who
  stands, whom `is_blocked` does not see. What is left: a third car may move into the gap after the change has begun.
  Short behind a stop; behind a road user it needs both at once. A limit at most.
- *Baseline.* One entry, 0.05 and 0.15 ms, as ruled. No crate edge, golden, setting or file under `euc_nav`.
- *Figures in the docs.* 154 of 1,176 is 13 %, 1 of 2,325, 2.4 and 1.6 %: they agree with the table.
- *NAV-27* is as ruled.
- *Pictures.* The taxi stops with its front level with the person, in its lane, clear of the junction. The pick-up
  behind it passes in the lane beside it, and the taxi drives off in its own lane. The turn that its way needs is out
  of the picture, and the car comes from the same street; the test `a_taxi_is_called` covers the rest. Accepted.

## After the mending

The trips tests again with the new ones, the town figures, `bench_trips` once, determinism, the hashes of towns
without trips, and the usual gate. Since the last full release run `Trip::hashed` was rewritten, so run the release
suite of `euc_population` once more on the final code. Send me the new figures and the diff of the four mends; I need
no new pictures. The package stays `review`; a person marks it done.

## Not checked

- Nothing was run, so I have not seen M1 to M4 happen. M1 and M2 follow from the code in a straight line; M3 and M4
  depend on traffic and I am less sure how often they occur.
- `ended` and the lights with more than four cars that stop in one street at once: read, not worked through.
- The example on a screen, and `wasm32`, doc tests and rustdoc, which you still run.
