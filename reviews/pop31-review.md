# POP-31, parked cars drive off: review (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: `d3fc0845` in `/home/claude/pop31`: the sources and
tests of `euc_population` and `euc_vehicles` that it changes, the code of the flow, the count and the follower that
they use, the texts, and both films. Nothing was built or run. The figures are the coordinator's.

**Ruling: accepted, with changes 1 to 3 made first. Change 1 is code: a parked car that is kept back only by the count
of its district asks for room, and made cars that nobody sees go, down to the target. Without it the thing that this
package is for stops after some minutes in any town that is wholly in reach. Changes 2 and 3 are tests and texts. By
reading I found no lock, touch, leak or half-done change. No second look is needed if the figures are as below and the
checks that run now pass. The WP stays `review`; a person marks it done.**

## Change 1: room for one that wants to leave

Four cars in four minutes and then none is not "now and then a parked car starts". A small map, an island or a level
is such a town, and the engine's own example is one. A written limit is not enough. It belongs here and not in POP-32,
because it is about who leaves, and it is small.

The traffic already has the rule: above 1.1 times the target it lets unseen made cars go, down to the target. It only
never gets above. So:

1. **`TrafficDensity`** gets `asked: Option<u32>`, a district of its tables, none at first, and `pub(crate) fn
   asks_room(&mut self, map, pos)`, which sets it to the district at a place. The last that asks counts. No list, so
   nothing is allocated.
2. **`choose_leaving`** also counts a district as having too many if it is the one that asked and still has no room:
   `live + 1 > most()`. All else there stays: only made cars, unseen, on no trip, from the fullest area, the farthest
   first, down to `target.round()`. At its end `asked` is none again.
3. **`may_drive_off`** asks `has_room` last, after `may_leave_kerb`, so that only a car that could go in this very
   tick asks. It still only reads: it tells its caller that the count alone was against it, and `one_drives_off` calls
   `asks_room`. The wish stays, asks again ten times a second for its 20 s, and goes when there is room. The marks of
   `set_leaving` are made anew at each count, so they last as long as somebody asks.

At a rate of 0 nobody asks, and nothing changes, to the bit. The ceiling stays `ceil(1.1 * target)`. No car goes in
view. A target of 0 still lets none leave.

*Rejected*: to raise 1.1, which only moves the end; to let the traffic fall to its target at all times, which changes
towns without the rate; to wait for POP-32, which will take cars off the road one day but is not there.

**Tests.**

| Test | Shows | By hand, must fail |
|---|---|---|
| `a_closed_town_goes_on` (new) | The town of `the_traffic_keeps_its_count`, rate 4, an hour (20 minutes unoptimised): at least 40 leave, and at least 5 in the last quarter of the time. No car that goes from the traffic is seen as it goes. The live cars are never over `ceil(1.1 * target)` | Without `asks_room`: none in the last quarter |
| `the_traffic_keeps_its_count` | As it is. Print the error again: I expect it under 0.11 | |

The 40 is an estimate. If it is less, send me how many wished and what kept them back, and do not lower the number.
The four refused wishes once more, as the count is asked last now: still under 0.03 ms. The hashes at rate 0 once
more, and the example for ten minutes: how many left in each.

## Change 2: `a_spot_has_one_holder`

**16 is not enough**, for this is the only town with list, stops and flow together. The 4,200 of the random streets
show that cars do not touch in the flow, not that the change-over is clean in a town. With change 1 more leave by
themselves. Ask for **at least 60 in the 10 minutes** (6 in the 2 unoptimised ones) in place of one a minute. If it is
fewer, run it with three seeds until there are 60 together.

## Change 3: texts

- *Guide*: paint a car by `appearance_seed`, when it is parked and in the traffic, and not by its id or its entity, or
  it changes colour as it leaves. Your first film shows that a game will do this. "Paint and drivers come by
  themselves" is true only then.
- *Limits, build spec and module spec*: take out that in a town that few cars drive out of no more leave until some
  have gone. In its place: "Where the traffic is full, one that wants to leave waits until a made car that nobody sees
  has gone. If somebody sees them all, it stays."
- *A limit that is missing*: at most four cars wish at a time, for 20 s each. That is 12 a minute at worst for all
  that is in reach, boxed-in ones too. So where many hundreds are parked, fewer leave than the rate says.
- *A limit*: a car starts without a sign (see 3 below).
- `one_drives_off`: "One car that wishes to leaves" lacks a word. `ParkedCars`' comment has a line that runs far over.

## Your points

1. **The closed town**: change 1, here.
2. **16 cars**: not enough. Change 2.
3. **No warning: accepted**, as a limit. In the film it moves by less than its own bumper in the first half second and
   turns away from the pavement. Nobody within 1.5 m is there, and whoever stands in its way before it keeps it from
   starting, as `may_pull_out` wants no road user on the lane that it leaves. For somebody 2 m beside it, it is a car
   that drives off. Lights and sound for a second before it are better, but they need a car that has decided to go and
   still stands, and what happens if somebody then steps in. That is the wish of POP-06, where somebody gets in. Add
   there: "the wish can be told to the game a second before the car goes".
4. **`take_path`: both accepted.** A half step that waits belongs to the body, so to refuse for one tick is right, and
   `VehicleLod` does the same. For one that stands the half is dropped, and what stood goes on standing: right too.
   Velocity 0 in the tick of the change is true for a parked car. For one that rolls it is a false reading for one
   tick, which `give_path_body` has already; the comment of `take_path` must say so, as the module spec does.
5. **By reading**:

| Looked at | Found |
|---|---|
| All or nothing | `may_drive_off` only reads. In `drives_off` the flow and the `Run` come first, then the entity. If that refuses, `forget` takes both back and the body count is untouched. The record, the count and the list come only after the last thing that can refuse |
| Two holders, or none | The list lets go and the flow holds in one call. A spot ahead that the flow holds refuses; one that the list has ends the row. `some_come` asks `holds` and the two minutes |
| Taken, hit or moved in that tick | `ours` is asked again in the try itself, not only in `let_go` |
| Somebody else's car parked just ahead | A road user on the old lane: refused. A wreck and a car that went from the list are road users too |
| The flow's own cars next tick | `let_go` finds the member with its path and Kinematic, and puts it among its own, so the traffic does not brake for it as for a stranger |
| `aside_m` | In the points, the pose, the slope and the hash, and 0 again when the change is done. No division by the length of a way in that is not there (`way_in`) |
| The body count | `note_body` counts once; `forget` and `let_go` take it off again |
| Ids | `next_id` skips those in the store, and `joined` moves on. `joins` would silently do nothing for an id that the flow has; that cannot be, as every car of the flow has a record |
| A made car that goes half way out | With change 1 this can happen: unseen, tripless, just left. `forget` frees its spots. Nothing to do |

**The films**: no step, no slide and no change of colour in either. The next car ahead is passed with room.

## Before the merge

- The checks that run now, all through; then `cargo run -p xtask -- ci --affected --test-jobs 4` on the final code
  after `git fetch origin main`.
- This file as `reviews/pop31-review.md`, and "Built, and what differs" with the new figures.
- **Send back to me** only if a figure above is missed, a hash at rate 0 moves, the live cars go over the ceiling, or
  a test that is there needs another limit.

## Not checked

- That the marks last long enough in a town where a car is seen and unseen by turns. The new test shows it.
- How it looks when ten in a minute leave a small town. Person check, as in the package: the example, 3, and stand
  still for some minutes.
- The three benches and the 0.02 ms: I take your word.
