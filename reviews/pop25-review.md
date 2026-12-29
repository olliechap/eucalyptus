# Review of POP-25, cars that stop at the kerb (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: `git diff trees` on branch `kerb` (source, tests, docs,
example), the code of the flow, the trips and the list of parked cars around it, `reviews/pop25-ruling.md`, and both
pictures. I built nothing and ran no test. The numbers of the runs are yours. What I say of faults is found by
reading, M1 also with a sum, so prove each with a test that fails before you mend it.

**Verdict: not yet accepted. Two things must change (M1, M2), both small. The way in and out itself is right, and I
found no lock among the cars of the flow. All eight differences are accepted. Once M1 and M2 are mended with their
tests, and the runs under "After the mending" pass, it is accepted without another review, and the WP goes to
`review`.**

## Must be fixed

### M1. A long car at the kerb stands partly in the spot that it lets go

`AtKerb::holds` lets the first spot go once the car stands. Its front is 7.3 m before the end of the third spot, so
its back is in the first spot if it is longer than 4.7 m: by 0.5 m at 5.2 m, the longest that fits. The list knows
nothing of cars of the flow but what `holds` says (`Others` leaves out vehicles with a path), so it puts a car there.
That was my ruling, and it was wrong for long cars.

The road between the back of the one at the kerb and the front of the list's car, least and in the middle of the dice
(from `place_in`, spots of 6 m):

| At the kerb | List's car 4.5 m | 4.8 m | 5.2 m |
|---|---|---|---|
| 4.5 m | 0.70, 0.95 | 0.55, 0.80 | 0.50, 0.60 |
| 4.8 m | 0.40, 0.65 | 0.25, 0.50 | 0.20, 0.30 |
| 5.0 m | 0.20, 0.45 | 0.05, 0.30 | 0.00, 0.10 |
| 5.2 m | 0.00, 0.25 | -0.15, 0.10 | -0.20, -0.10 |

So two of 5.2 m are in each other every time, and near the player both have a body. The tests miss it:
`the_list_and_the_traffic` has hatchbacks only, and in `the_way_in_and_out_is_free` the list keeps the three spots
empty.

The same spot can also be the third one of another car of the flow. That one then has 12 m less the length of the car
ahead for its way out, and needs `sweeps_m`: 6.8 m against 7.5 m if both have 5.2 m. It waits at the kerb until the
one ahead goes, however long that is.

*Mend*: one that stands or pulls out keeps the first spot too if it is longer than 4.5 m. `Place` has to know the
length, or a flag that `in_spots` sets. At 4.5 m the way out of the one behind just fits for every length (7.5 m
against 7.46 m).

*Test*: `the_list_and_the_traffic` once more with `all_of_size(5.2, 2.1)`: "standing" and "leaving" keep three spots,
and no slab overlaps in 10 s at a share of 1. The unit test `the_first_spot_is_free_once_it_stands` for 4.5 m and 5.2
m. *Control*: without the mend the slabs overlap.

### M2. A car with a place stands for ever behind somebody who stands before it

`change_lanes` passes over every car with `c.kerb.is_some()`, also one that is only on its way (`Coming`). Such a car
has its place up to 150 m ahead. If a car of the game, a wreck or a person stands in its lane before that, it drives
up and stands there:
- it may not change lanes, though the lane beside it is free;
- the 8 s do not count, as they begin 6 m before the place (`LOOKS_M`);
- it is never "there", as `is_coming_to_kerb` sets its time back in every tick, also when it stands right beside where
  it was sent.

So it stands until the other goes, the game never hears of it, and the lane behind it is held up by one more car.
Before POP-25 it went round (`is_blocked` in `paying_change`), or was there if it stood within 15 m. In a street of
one lane it is worse than before too, for that last reason. Behind a car that stands its 60 s in the lane the same
happens for up to a minute. Only to drop the place is not enough: `looks_for_kerb` gives it back in the same tick or
half a second later. The towns miss it, for no road user stands in them.

*Mend*: a place counts only while nobody stands before it who may stand for good. Use the rule of `is_blocked`, but
only as far as where the way in begins:
1. a car on its way gives its place up when there is one (asked in its turn of `look_every`);
2. it is given none behind one.

Then the rules of POP-23 hold again: it goes round, looks for a place on the other side of the obstacle, or stops in
its lane.

*Test*: `somebody_stands_before_the_place`, three cases, each told `There` within a minute:
1. A one-way street of two lanes, a road user standing in the outer lane 70 m before the place. The car is sent from
   150 m off. It goes round.
2. The same, but the road user steps out only once the car has its place (`at_kerb`), 40 m before it. This one needs
   the first half of the mend.
3. A street of one lane in which the only three free spots begin 18 m past where it was sent, and a road user stands 5
   m past that. The car stops behind them and is there.

*Control*: without the mend none of the three is told. If one is, my reading is wrong there: send me what it shows.

## Should be fixed

- **S1. A car taken out at the kerb leaves its spots open for up to half a second.** `holds` ends at once when a car
  crashes or is taken, but `Others` looks only when `turn == 0`, and `some_come` runs in every tick. So the list can
  put a car into a wreck that nobody sees. It goes again at its next turn unless it got a body. Your test with
  "crashes" asks at one phase only, and the street has only some of the 30 turns. *Mend*: in `some_come` also ask the
  road users that `TrafficVehicles` finds in each tick, or look at the others anew in the tick after a car with a
  place left the flow. *Test*: the case "crashes" at each of 30 phases, and look at the list in every tick. Do this
  one now too, it is a few lines; if the test does not fail before the mend, say so and leave the code.
- **S2. The hash does not hold all of the state.** `kerb_asked` decides who looks next, and `kerb_waited_s` counts on
  after a place is given up, but it is hashed only with a place. Add both where they are not 0. Towns without a kerb
  keep their hashes: there nobody asks, as `looks_for_kerb` returns before it.
- **S3. Words.** In the text of `pop_agent` a comma is missing before "whether it stands there". In the guide "Called
  as it drives by, it stops as soon as it can, 20 m further on" now stands under "In dense traffic it waits for its
  gap"; it belongs to "Else it stops in its lane". Wrap the new lines that are longer than 120 characters: in the spec
  the trips limit, "out, each over within 8 s", "Still to do" and "The kerb"; in the guide five.

## The eight differences

1. **Accepted, both halves.** None pulls while another goes round it: needed, a case showed it. None begins to go
   round without room to be over: keep it, and keep the unit test as its only proof, as you say in the message. It
   cannot shut anybody out for good: the one that pulls is over within 8 s, and if a person stops it, that is the
   known limit. A car at the kerb may wait longer in a street of several lanes; that is the limit "may stand for
   long".
2. **Accepted.** The tail is in the lane until the car stands, so it must count.
3. **Accepted.** It is better than my 1 m: the car can stand at the line behind its way out.
4. **Accepted.** One who stands behind the first spot is not swung over.
5. **Accepted.** The limit in the spec says it. A game that needs the side can send its place to a street that has one
   kerb.
6. **Accepted.** 8 s in all, then only what is free at once.
7. **Accepted.** The unit tests show the edge better than the street would.
8. **Accepted.** The example shows another thing now, by the ruling; the assertion says what the new thing is. The
   rule about assertions was for the tests of what must not change, and there none did. Moving the helpers is right.

Also accepted:
- That the town test passes without rule 2. The random test proves the rule, and that is what it is for. Say so in the
  spec, which now reads as if the towns had shown each rule.
- 1.96 degrees askew against a limit of 2. It follows from the curve alone, not from traffic, so the small margin does
  no harm.
- The shares of places found. My estimates for 0.4 and 0.6 were too high. 184 of 200 with no spot taken is over the 9
  in 10 I asked for.
- 3 % in `bench_parked_cars`. No baseline entry.

## What I looked at and found right

- **Locks among the cars**: a car that pulls has its road from everybody ahead stopping hard, and nobody comes into it
  by a change of lanes, a way out or `insert`. Two that pull out from both sides of one lane in the same tick: the
  second sees the first on that lane. One who enters from a junction was promised room, and the way out asks
  `leaves_promised_room`.
- **Trips**: sent on while coming, swinging in, standing or pulling out; sent nowhere; a passing trip to near the
  place; a trip that ends while the car swings in. In each the car goes on or pulls out. None stands at the kerb with
  no trip and no wish to go.
- **A cell that loads**: a car on its way gives its place up, one at the kerb keeps it, and one whose lane goes is
  lost as before.
- **20 s**: `shut_in` is worked out anew in each step and is not in `run.leaves`, so `set_leaving` and a new errand do
  not undo it.
- **The road behind**: the way out begins on the curve of the way in (`came`), so the rear does not jump.
- **Parking lanes** have no lane beside them for `beside`, so a car there never needs a change, asks, or is let in.
- **Pictures**: the taxi follows its nose in and out, stands straight, passes the parked car behind it clear, and the
  grey car drives by. No step, no sliding. Nothing stands before the place there, so the way out beside a parked car
  is shown by the test only. That is enough.
- No protected path, no new crate, no setting, no golden.

## Limits in the module spec

Those that are there are right. Add these:
- Without `ParkedCars` there is no kerb, and that is not for online games yet (POP-26). So online a car still stops in
  its lane. The guide needs this too, beside "`ParkedCars` with at least one model must be in the world".
- A vehicle that somebody leaves within about 7 m before it keeps it at the kerb until it is gone.
- At the kerb `dwell_s` has no upper limit. One that stands for long still counts as a car of its district, so many of
  them empty the streets.
- A car longer than 4.5 m keeps three spots while it stands (after M1).
- While cells load, a car on its way may lose its place and take another, or stop in its lane.

## What of POP-31 should change

Change the outline, not its order (POP-25, PROC-32, POP-31):
- **Which can leave**: "only one with a free spot ahead of it" is not enough. A car of the list stands in the middle
  of its spot, up to 1 m further on than one at the kerb. With one free spot and a car behind that, the least road
  ahead is 7.0 m for cars of 4.5 m, which need 7.1 m, and 6.6 m for 5.2 m, which need 7.5 m. So ask for the road
  itself (`sweeps_m`), and ask it of the list: the flow does not see parked cars.
- **The way out from the list**: the flow draws it on from the way in, which a car of the list does not have. It
  stands straight, and up to 0.2 m beside the middle.
- **Where one can park for good**: at 0.4 of the spots taken 46 % found three free in a row, at 0.6 only 16 %. One
  that parks for good needs no third spot now, only two; it leaves when the road ahead is free. To settle: whether two
  are enough, or whether reverse comes first. Count free pairs in the example's town before choosing.
- **How often**: more can leave than come. Without a rule the kerbs empty at busy shares. The share of the profile
  must hold over an hour; make that a test.
- **What holds a spot**: the flow holds it until the list has it, in the same tick. S1 is the same gap from the other
  side.
- **Counting**: one that parks leaves the count of its district, and one at the kerb is still in it.

## After the mending

1. `tests/kerb.rs`, the lib tests and `tests/trips.rs`, optimised and unoptimised; `one_that_begins_gets_over` with
   its 2,000 cases, and once with your 48,000 after M2.
2. The 12 towns again. If you can, with three road users that stand in lanes for good: that is what they do not have
   now. Print only.
3. The hashes of the towns without a kerb are the same as before; the determinism double run and
   `tests/traffic_alloc.rs` pass.
4. `cargo run -p xtask -- ci --affected --test-jobs 4` after `git fetch origin main`.
5. This review goes to `reviews/pop25-review.md`, and the build spec's status stays `review`.

If a test for M1 or M2 does not fail before the mend, send me what it shows.

## Not checked

I ran nothing, so all measured numbers are taken from you. M2 and S1 are read, not seen. I did not check bends (the
way in and out in a curve; the tests are on straight streets), slopes, or how two bodies that overlap by 0.2 m behave.
I read `euc_nav` and the vehicles' path code only where the flow calls it.
