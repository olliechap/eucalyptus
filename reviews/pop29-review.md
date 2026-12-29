# POP-29 review: a crash takes a car out of the traffic (2026-12-29)

Decision Maker (delegated by the project owner). Read: the staged work over `63c720b8` on `trees`, and the sixteen
pictures of key 6. Nothing was built or run; the numbers of runs are the coordinator's. "Estimate" marks what I worked
out and did not measure.

**Verdict: not yet. M1 to M3 first, S1 to S5 in the same go.** The design holds and the crash itself is right. I need
not see it again if the new tests pass with the limits written here. If M1 cannot meet its limit, that comes back to me.
The status stays `review`; a person marks it `done`.

## Must fix

**M1. A car that leaves its path where the road is not exactly at the lane's height.** `follow.rs` puts a car at the
height of its path and never asks the ground. All tests have the lane on the ground to the millimetre; a game's lanes
over terrain do not. `leave_path` gets from `stand` how far the car is off its springs' balance (`stand.settle`) and
drops it. `promote` eases by it first, up to 0.3 m. If the lane is 0.25 m under the road, the springs start far past
their stops, and the car is thrown up at about 4 m/s without a blow (estimate, from a bump stop of 200 kN/m).

- Test in `path_body.rs`: a car at 14 m/s whose ground is 0.1 and 0.25 m above its path, and as much below, leaves with
  nothing pressed. It never goes up faster than 1.5 m/s, never stands more than 0.3 m over its settled height, and is
  settled within 2 s. Print the numbers.
- If it fails: when the ground is too high, put the car up by `stand.settle` as it leaves, all at once. A step of a few
  centimetres at a blow is not seen; a hop is. A car too high may drop.
- If it passes as it is, change nothing and keep the test.

**M2. A wreck that falls out of the world takes its record with it.** A car on a path needs no ground; a wreck does.
A member lives to 400 m, and a game may well stream its ground colliders nearer than that. A player who drives on
within the minute leaves the wreck without ground. It falls, and `keep_wrecks` writes that height to `MemberPose`. On
demotion the record is stored there. `come` measures to the nearest lane in three dimensions and gives nothing beyond
12 m, so that member gets no car until an errand takes it elsewhere.

- Fix: keep the height of the crash in `Wreck`. Once the wreck is more than 10 m under it, `MemberPose` stays as it was
  last, and the wreck counts as old at once, so it goes as soon as its last place is unseen.
- Test: a wreck, then take the ground away and nobody looks. It goes within a few seconds, long before its minute. The
  ground comes back, and the record has a car again.

**M3. The guide's advice for a blast is wrong in two ways.** "Call `leave_path` on it first and then push its body".

- The dynamic body comes only when `vehicles.chassis` runs in the world's schedule. Before that there is a kinematic
  body, which takes no push, or none. Say what works: call it before the schedule, and push after it, in the next tick.
- Such a car is not a wreck. Traffic lets go of it as of any car the game took: no `crashed`, nobody keeps its
  `MemberPose`, and it does not go after a minute. Say that it is the game's from then on, as in "Take a car", and that
  the game takes it away. The same sentence belongs in the limit in both specs.

## Should fix

**S1. "Stood for a minute" is not what it does.** The minute counts from the crash, moving or not. Correct the text of
`MemberHooks::crashed` and the guide: "a minute after the crash, once nobody looks".

**S2. Say how far down ground may be.** `leave_path` looks 20 m down. On a bridge whose deck has no collider it finds
the road below and the car falls through the deck. That is right for physics, but its text only says "without ground
under a wheel". Add "within 20 m" and one sentence on bridges to the limits.

**S3. Assert something about damage at the side.** `within(..) || from == "its side"` lets any two numbers pass there,
0 too. Ask that both are more than 0 and within a factor of 4.

**S4. A limit that is missing.** Nothing caps the wrecks. The density counts the cars of the flow, so new ones come for
those that crashed, while wrecks in view stay. A player who stays in one square and goes on ramming fills it. Write it
down; no cap now, for taking one away in view is worse.

**S5. Small.** The first sentence of "Take a car" in the guide is over 120 characters since this change. In the
example the constants of the queue stand between `CRATE_M` and `CRATE_KG`; move them below.

## Your nine points

1. **Damage into a side: accepted.** My factor of 2 supposed equal parts on every side. The same impulse on both is the
   better measure of the blow. With S3.
2. **The network: accepted, with your limits.** 50 and 100 ms there and back is how POP-28 has it. 5 cm was meant for
   a blow, not for pushing on: there the client pushes what it sees a moment late. 7.3 cm while pushing is no jump, and
   it closes to 2.2 cm. Keep 10 cm while pushing and 5 cm after 3 s; do not widen them.
3. **Near by reach: accepted.** It cannot miss one that `strikes` would find: the spare of 0.6 of the length and 2 m
   covers half the length, the width, two ticks of the car's own way up to 40 m/s, and a bend. The slow part is the
   same.
4. **`bench_crash_watch`: the target becomes 0.015 ms; the limit stays 0.03 ms.** My 0.01 rested on an estimate of
   0.002 to 0.008, which was wrong. A target in the middle of the spread says nothing. Change the row in the module
   spec, run `budgets-sync --write`, and change the build spec's line with the reason. 0.37 ms for a tick with a crash
   is accepted: it is one tick and below the limit of the whole of traffic.
5. **171 cars passed: accepted.** The number was only to have many; both directions are there.
6. **A hatchback into the lorry is a wall: accepted as a limit.** 0.8 m/s is under the threshold, as ruled. Lower
   thresholds would take lorries out of the traffic for a nudge.
7. **Compared with a town without bodies: accepted.** It is stronger than a stored number, for it stays true when the
   flow changes.
8. **The minute counts from the crash's own tick: accepted.** See S1.
9. **The baseline file: confirmed**, one new entry and nothing else changed, with the target of point 4.

## What you asked me to look for

- **Slope.** Tested up and down, and right. Height off the lane: M1. A bridge without a deck: S2. No ground at all:
  refused, the car stays on its path and is asked again on the next tick. Accepted.
- **Saves and demotion.** Population has no save yet. Demotion writes the wreck's place back: right but for M2. One that
  population made goes for good.
- **A game that takes the wreck in the hook.** Right. The hook runs before the tiers. If `PopulationMember` goes there,
  the member is lost in the same tick and the wreck is forgotten on the next; it cannot leave in between, for it is not
  old. If the same member comes again at once, its new car is on a path, so the old wreck's entry goes. An entity that
  the hook despawns is skipped for the others.
- **Order against worker counts.** The search reads the world and runs in id order on one thread. All changes come
  after it. Your test at 0 and 3 workers says the same.
- **Two strikers in one tick.** One blow is enough and the search stops there; the car leaves once.
- **Parked cars.** One in its spot is no striker. A parked car that a wreck hits is let go of by POP-17's rule and
  cleared away unseen. A parked car that was pushed is a striker from then on, as it should be.
- **A wreck for ever.** Only while somebody looks or stands within 25 m, or while there are no lanes, for then the clock
  of the traffic stands. Accepted. If its model is unloaded population forgets it, and distance still takes it.
- **A wreck that goes in view.** Both ends are asked, on the plan's own rule. Right.
- **Others that come onto a wreck.** `insert` asks the road users, and wrecks are among them. Right.

## The pictures: accepted

The orange car meets the white one, which is the bigger, and both roll on together for well over a metre, on their
wheels. The white one stops just short of the next, which stays in the traffic. None is seen inside another, and
the queue ahead keeps its gaps. From the ninth picture on nothing moves in that lane. How far the white
car goes fits their weights and full brakes (estimate). They do not show anybody stopping behind the orange car; the
test `the_others_stop_behind_it` does.

## Not checked

- No run of mine: not the tests, the controls by hand, the benches or the checks. The full suites were still going.
- How high the car of M1 really goes; whether a game streams its ground nearer than 400 m.
- Motion between the pictures.
