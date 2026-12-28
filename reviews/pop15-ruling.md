# POP-15, Lane changes: the full text (2026-12-28)

Decision Maker (delegated by the project owner). Read: `7e9d0178` on `trees`. Nothing in the repository was built or
run.

**Ruling: build POP-15 next, from the text below. It is split. Lane changes with their two reasons (the lane leads
nowhere, or another lane is quicker) are POP-15 and come first, at the upper edge of M. Cars with a place to go, and
`LaneGraph::route`, are a package of their own, POP-23. No protected file, crate edge, golden, setting, code pin or new
crate.**

## What is there

| There | Where |
|---|---|
| The lane to the left and right a car may change into. The cook sets it for lanes of one road, one way and one span, side by side, in the same cell | `Lane::left`, `Lane::right`; `link_neighbours` |
| `politeness` and `change_threshold_m_s2`, checked; nothing reads them | `DriverParams` |
| A list of who is on which piece, in which a car may stand on several pieces | `note_pieces`, `Car::touches` |
| The rule for a new car between two others: `min_gap_m`, and nobody has to brake harder than 3 m/s² | `insert`, `clear` |
| Paths of vehicles made from the flow's road, with a key that says when to make a new one | `Road`, `RoadKey`, `path_of` |

| Not there | What follows |
|---|---|
| Lane ids that run on: a street is cut at each cell edge, and each cut has its own ids and neighbours | D2 |
| What comes *into* a lane: the graph knows only what follows one | The last check looks from every car forward (D1) |
| A car with a goal. Every car wanders | "The wrong lane for its route" has no meaning yet (D5) |
| A test street with a dead lane beside a live one | The tests make one: two lanes one way to a junction with one lane out to the left |

Where dead lanes come from: at a corner, two lanes into a street of one (`Turn::Left` and `Turn::Right` join only as
many lanes as go on), and where a lane ends between junctions. Straight on, the cook joins every lane.

## What I tried

A model of one street of 300 m (`/tmp/char/p15.py`, no engine code): the flow's own driver model, a fifth of the bodies
12 m long, two or three lanes, 8 minutes for each run. No bodies met in any run. It has no junction behind the street
and no bends.

| Case | Longest stand of a car, without cars that let one in | With them |
|---|---|---|
| One lane dead, the other at a light with 12 s green in 40, both full | 435 to 442 s | 62 to 118 s |
| The same, no light, 12 cars a minute in each lane | 146 to 202 s | 8 to 24 s |

It changed my mind four times:
- **Without cars that let one in, the first kind stands for seven minutes.** So D3's "ask" is not an extra.
- **Asking 20 s and resting 20 s failed**, because the lights had the same 40 s: 541 s. The ask has no clock; it ends
  only when a gap was open and not used.
- **A driver who lets one in must keep to it.** With one rule for starting and going on, it flickered and let nobody in.
  It starts if 2 m/s² is enough and goes on while 3 is.
- **"The one that waited longest goes first" is worse than first come** when two lanes want into a third (391 to 431 s
  in four of five runs, against 100 to 403). A turn for each car on the live lane changed nothing. Neither is in the
  package.

It costs something: with no light, the live lane moves 4 to 15 % fewer cars than when nobody lets anyone in. Where all
lanes are live, changes that pay bring cars through in 35 to 37 s instead of 36 to 40.

## Decisions: your questions

**D1. No two cars touch (question 1).** One idea: **from its first tick to its last, a car that changes is on both
lanes, for everybody.** Then the rules of a single lane keep it apart from the others, and only the first tick needs a
rule of its own.

*It may begin* only if all of this holds, at the place it would have on the new lane:

| Towards | Needs |
|---|---|
| The one ahead on the new lane | `clear`: the car's own `min_gap_m`, and it can stop behind it at 3 m/s² |
| The one behind on the new lane, and every car whose way leads there | `clear` for that car, and its driver model brakes it no harder than **2 m/s²** for a change that pays, **3 m/s²** for one that is needed |
| The one ahead on the old lane | Its back, and what it needs to stop, are at least 0.9 of the change's length and `min_gap_m` ahead. Or the car would swing into it, or stand across two lanes behind one that waits |
| The one behind on the old lane | Nothing. It follows the same car as before |
| Cars that are in the junction behind, or have their tail there | The room they were promised is still there (below) |

*Room that was promised.* `fits` lets cars into a junction when the lane behind it has room for them. A car that then
changes into that lane takes the room, and one of them would stand with its tail in the junction. So: over the cars
behind the new place on that lane, and those already in the junction on their way to it, the sum of `needs_m` may not be
more than the road from the lane's start to the new car's back, with what that needs to stop. Asked only when one of
them is still in the junction.

*Two that go for the same gap.* The cars are looked at one after the other in one tick, first those that need a change,
then the others, each by id. The first one that begins is on both lanes at once, so the next one finds it there. That is
one place in the tick, before junctions are decided, so there is no second rule and no tie. Two that swap lanes side by
side both refuse: each is beside the other.

*After it began* it follows the nearest of: the one ahead on the new lane, and the one ahead on the old lane until 0.9
of the change is done. Cars behind it on both lanes follow it. All waiting is for cars further along the street, on
lanes that count the same way, so no ring forms inside a street.

**D2. Where it is meanwhile (question 2).**
- *Its lane is the new one from the first tick.* `lane`, `s_m`, `covers` and `ahead` are those of the new lane. For each
  piece its body is on, it also keeps the piece **beside** it on the old lane. `s_m` goes over by the share of the
  lane's length, for lanes in a bend differ (`route` does the same).
- *How long.* The change is a length, not a time, so a car that stops, stops moving sideways: `max(12 m + its own
  length, 3.5 s × its speed)`, fixed at the start. At 50 km/h 49 m, from standing 16.5 m for a car and 24 m for a lorry
  of 12 m. It stays on both lanes for that length **and its own**, until its back is over too.
- *Its pose.* The point on the new lane, moved towards the point beside it on the old one by `1 - (3p² - 2p³)`, with p
  the share of the length that is done. `forward` turns with it. The first pose is the old one to the centimetre.
- *A junction.* A change begins only when no part of the car is in the junction behind, and when the line ahead is at
  least the change's length and `1.5 × stopping + 1 m` away. So the front is over before the line, and the car has not
  asked for its way yet. Its back may still swing over while the front is in the junction: it is on the old lane's last
  piece like any body that covers a piece.
- *It counts at both lines.* A car behind it on the old lane must come after it, and is held when it is held. Without
  this rule the one behind would claim its way through the junction and stand still behind the car that changes: a claim
  that never ends, and a new way to lock a town.
- *A cell edge.* A change goes over it: the piece beside goes on by its own `Continue`. Before the start, both lanes are
  followed for the change's length and must stay beside each other, and every piece under the body must have a neighbour
  on that side.
- *The end of the lane.* The same check: the old lane must go on for the change's length too. If the road ahead unloads
  in the middle of a change, the car stands between two lanes at the edge and goes on when it loads.

**D3. Needed, or only quicker (question 3).**
- *Needed.* The lane, followed over its cell edges, ends and has no way on for cars, and a lane to the side of it does.
  If several do, the nearest; if equal, left. It may take two changes.
- *It stops in time.* Such a car does not drive to the end, where it could no longer turn out. It stops where the
  shortest change still fits, with a metre to spare (17.5 m before the end for a car), once for each change it needs.
  `fits` counts a dead lane only up to there.
- *It asks.* After 2 s of standing it asks the first car whose front is behind its back on the new lane. That one keeps
  behind it as if it were on its lane, if 2 m/s² is enough, and goes on doing so while 3 is. It is held at its line as
  if behind another car, so it claims nothing while it waits. A car beside the one that asks drives on.
- *It cannot lock a street.* A car asks only when its own lane does not hinder it. Once the road ahead of the gap is
  free and the change has still not begun after 10 s, it is **given up**: it asks no more and drives to the end, as
  today. So the live lane loses 10 s to a car at the most, and otherwise only waits when it would stand anyway. A car
  that is given up, or that came too late to stop, counts as the end of the lane for the ones behind it, or they would
  stand behind it for good.
- *Only quicker.* MOBIL: the gain in the car's own acceleration, and `politeness` times what the two behind it gain or
  lose, must be more than `change_threshold_m_s2`. Only to a lane that leads on. Not within 6 s of its last change. And
  only if the change can be finished even when the one ahead on the new lane stops now, so no car stands across two
  lanes for a gain.
- *When.* Each car looks four times a second, in a tick that comes from its id.
- *There is no keep-right.* Lanes are equal, as in MOBIL's symmetric form. Overtaking into oncoming traffic is not in
  it.

**D4. Long vehicles and real ones (question 4).** Nothing special for long ones but the length of the change. On paper a
lorry of 12 m by 2.5 m that passes a standing one at 0.9 of its change has 0.69 m to spare in lanes of 3.5 m and 0.24 m
in lanes of 3 m; 25 m has none in 3 m lanes. At 0.8 it would be 0.46 and 0.04, hence 0.9.

A real vehicle follows a path, so the path holds the curve, a point for each metre. `RoadKey` gets a count of changes,
so the path is made anew when one begins; not when it ends, for the way on is the same. One fault to avoid: the curve is
longer than the lane (0.45 m at 16.5 m), and `Run::stretch` would spread that over the whole piece, so vehicles would be
up to that far from their place. The stretch is worked out for the parts before, in and after the change. Cars with no
entity and those with one have the same flow, so there is no other difference.

**D5. A place to go (question 5): POP-23, not here.** Three reasons:
1. No car has a goal in the flow. Someone must say what one is, when it is reached, and what then.
2. `LaneGraph::route` makes four new lists the size of the whole graph at each call. `step` allocates nothing, and a
   town plans many. That is a job, or a planner of its own, with its own bench.
3. It opens a lock that POP-15 cannot have: two cars side by side that each need the other's lane. Here only a dead lane
   gives a need, and nobody needs a dead lane. POP-23 must answer that first.

POP-15 leaves the place for it: the need of a car is one function that gives a side and how many lanes.

**D6. Saves, hashes, peers (question 6).**
- *Saves*: traffic is not saved, now or after this. Nothing changes.
- *State hash*: all new state goes in: how far the change is, its length, the pieces beside, the tick of the last
  change, the count, the time a gap was open, and whether it lets one in.
- *Peers*: only the server runs traffic; clients see where the vehicle is. No format changes. Order comes from ids,
  ticks and places alone. No draws are added; the way ahead is drawn again on the new lane, from the same stream.

---

# Replacement text for the build spec

### POP-15 Lane changes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-22 | todo |

**Goal.** A car whose lane leads nowhere gets into one that goes on, and cars that let it in. A car behind a slow one,
or behind one that waits to turn, goes round it where there is a second lane. No two cars touch, and no street locks.

**Read first.** `reviews/pop15-ruling.md`. In `euc_population`: all of `src/traffic.rs`, `src/traffic_vehicles.rs`
(`drive`, `path_of`), `tests/traffic.rs` (`Watch`), `tests/support/roads.rs`. In `euc_nav`: `Lane::left`, `successors`.
In `euc_nav_build`: `link_neighbours`.

**Change.**

| File | What |
|---|---|
| `src/lane_change.rs` (new, private) | How long a change is, its curve, MOBIL's sum, which lane is needed. Pure functions with unit tests |
| `src/traffic.rs` | The state of a change, the pieces beside, when one begins, following on both lanes, asking and letting in, both lines, the hash, two counts |
| `src/traffic_vehicles.rs` | The path through a change, and the stretch in three parts |
| `tests/traffic.rs`, `tests/traffic_vehicles.rs`, `tests/traffic_alloc.rs`, `tests/bench.rs` | Below |
| `tests/support/roads.rs` | Three lanes one way; a grid with its own lanes along x and along z; two lanes in a bend, by hand |
| `docs/guide/traffic.md`, the module spec, root `progress.md` | See "Changes elsewhere" |

**API.** Two counts, nothing else public:

```rust
pub struct TrafficStats {
    /* as before, and */
    /// Cars on their way from one lane to the one beside it.
    pub changing: u32,
    /// Cars that stand in a lane that leads nowhere until they can leave it.
    pub waiting_to_change: u32,
}
```

`DriverParams::politeness` and `change_threshold_m_s2` do what their comments say. Inside the crate:

```rust
/// The least length of a change is this and the body; it takes this long at speed.
const LEAST_M: f32 = 12.0;
const TAKES_S: f32 = 3.5;
/// So much of it is done before the car is past the back of one ahead on its old lane.
const PAST: f32 = 0.9;

pub(crate) fn change_m(length_m: f32, speed_mps: f32) -> f32;
/// The part of the way across at `p`, 0 to 1, and how fast it grows there.
pub(crate) fn across(p: f32) -> (f32, f32);

pub(crate) enum Side { Left, Right }
/// The side to go to and how many lanes, for a car in a lane that leads nowhere.
pub(crate) fn needs(lanes: &LaneGraph, lane: LaneId) -> Option<(Side, u8)>;

/// In `Car` and in `Covered`: the lane beside the piece, while the body is on both.
struct Beside { lane: LaneId, length_m: f32 }
struct Change { done_m: f32, length_m: f32 }

pub(crate) struct RoadKey { /* as before, and */ changes: u32 }
```

**Steps.**

1. *Pure parts* with their unit tests. `needs` follows `Continue` for up to `WAY` pieces; a lane that has not ended by
   then leads on. Only car lanes count. Keep the answer in the car: worked out when its lane changes, when it draws, and
   when the graph does.
2. *On both lanes.* `touches` gives the pieces beside too, with the front as far along as on its own piece, by the share
   of the length. So `note_pieces`, `last_on`, `fits` and `insert` see it at once. `gap_to` looks along both lanes when
   *this* car is the one that changes, and gives the smaller gap.
3. *Begin.* `change_lanes`, in `step` after `note_pieces` and before `decide_entries`; if anyone began, `note_pieces`
   again. The cars that look are those with `(tick + id) % max(1, hz / 4) == 0`. First with the list alone: the line,
   the pieces ahead and behind, the ones ahead on both lanes, the one behind on the same piece, MOBIL. Only a car that
   passes all of that asks every car, with the live state and not the list: D1's second row and the promised room.
4. *What begins.* Lane, `s_m` and covers become the new lane's, with the old ones beside. The way ahead is drawn anew.
   `gave_way_s`, `waited_s` and `held_at` are as for a new car. `turns` stays, `changes` goes up.
5. *Go on.* `advance` adds to `done_m`. Over a `Continue`, the piece beside goes on by its own, if it is still a
   neighbour. Into a connector, the front has none and the covers keep theirs. At `length_m` and the car's own, all are
   dropped.
6. *Follow.* `next_speed` takes the nearest car ahead on the old lane too, while less than `PAST` is done, over a cell
   edge if need be. It needs the graph for that.
7. *Both lines.* In `order_joining` and `decide_entries`, a car that changes sets the place, `began` and `held` of the
   line its old lane leads to as well.
8. *MOBIL*, for cars that need nothing. Accelerations are the least of the free road and following, on the lane's own
   limit; the line and the signal are the same for both lanes and stay out. The follower's part counts the car behind on
   the same piece only. The better of the two sides; if equal, left.
9. *Needed.* The stop before the end, `fits` up to there, "came too late" and "given up", the ask, letting in, 10 s of
   an open gap. The ones that ask are a small sorted list like `pieces`; `next_speed` looks at it on its way ahead, and
   only when it is not empty. A car that let one in in the last tick is held as `Behind` at its first line.
10. *`come_on`* puts no car where it needs a change that no longer fits. `insert` allows it.
11. *Pose, road and path* (D2, D4). In the change a point every metre on both lanes' lines, mixed by `across`. The
    pieces behind the front take part too.
12. *Hash and counts*, docs, pictures.

Only `sqrt`. No closure kept in a field. If a check is asked of all cars more than once a tick on average, find out why.

**Tests.** In `tests/traffic.rs` unless said. *By hand*: make the change, see it fail, put it back, and say so in the
PR. Do not loosen a touch test; if one fails, tell me which rule was short and by how much.

| Test | Shows | Control |
|---|---|---|
| Unit tests in `lane_change.rs` | The length for 4.5, 12 and 25 m at 0, 8 and 33 m/s. `across` is 0, 1/2, 1 with no slope at the ends. `needs`: none on a live lane, over two cell edges, two lanes over, none when all lanes end, not across a bus lane | Each names a case with the opposite answer |
| `nobody_stays_in_a_lane_that_ends` | Two lanes one way, one lane out to the left, 20 cars in each lane, lights and none. All 40 are through, nobody touches | *By hand*: `needs` gives none. 20 stand at the end |
| `a_full_street_lets_them_in` | The same street, fed so that both lanes stay full for 10 min. No car stands for 180 s, and at least one car leaves the dead lane for every three that pass. Print both | *By hand*: nobody lets one in. A stand of over 300 s |
| `a_slow_car_is_overtaken` | A fast car 60 m behind one at half the limit, 600 m of two lanes: it is ahead at the end and never below 0.8 of its speed | The same with one lane: it stays behind |
| `a_car_that_waits_to_turn_is_passed` | Two lanes each way, oncoming traffic that never ends, one car waits to turn across. A car that comes from 80 m behind goes straight on and is through first | One lane each way: it waits |
| `two_go_for_one_gap` | Three lanes, a slow car ahead in both outer ones, two cars side by side that look in the same tick. The one with the lower id goes, the other finds it there. No touch | The same cars put in the other order: the same hash. Ids swapped: the other goes |
| `the_one_ahead_may_stop` | In a change, the one ahead on the new lane, then on the old one, brakes at 3 m/s² to a stand, begun at ten places of the change. No touch; when it drives on, the change ends | *By hand*: follow the new lane only. The old one's back is hit |
| `the_one_behind_is_not_cut_up` | A change that pays, with the next one behind at 13.9 m/s: in 200 gaps from 5 to 80 m, that one never brakes harder than 2.2 m/s² for it, and for the largest the change happens | *By hand*: leave out the last check. It brakes harder |
| `a_change_keeps_its_line` | Over a cell edge and in the bend: from tick to tick the pose moves no further than the speed says and 2 cm, turns no more than 3 degrees, and ends on the new lane | *By hand*: `s_m` is not turned into the new lane's. It jumps in the bend |
| `promised_room_stays` | Cars in the junction on their way to a lane with room for just them, and one beside that would gain by it. It waits, and nobody stands inside | *By hand*: no such check. `standing_inside` is over 0 |
| `a_car_between_two_lanes_holds_both` (unit, `traffic.rs`) | A car stands in a change, held at its line, with one behind it on the old lane. That one is held and claims nothing; one from another arm that crosses its way goes | *By hand*: one line only. The other arm waits |
| `one_that_comes_too_late` | A car is put 10 m before the end of the dead lane. It stands at the end and is in `at_end`; two behind it still get out | *By hand*: it does not count as the end. The two stand for good |
| `nobody_is_asked_for_ever` (unit, `traffic.rs`) | A car asks with the gap open and is kept from going. After 10 s the other drives on | The one that may go does, before that |
| `a_street_goes_in_a_change` | The next cell unloads and comes back. The car stands, nobody touches, and it ends the change | A car on the piece that went is in `lost`, as now |
| `ten_minutes_without_a_touch`, `a_full_town_keeps_moving`, `drivers_of_every_kind_do_not_touch` | As now with their numbers, and once more on a grid with two lanes each way along x and one along z, whose corners have dead lanes. Drivers of every kind have every politeness and threshold too. Each run prints and asserts how many changes it made | *By hand*: a car that changes is on its new lane only. The new runs must fail |
| `vehicles_do_not_touch`, `a_car_is_where_the_flow_says` (`traffic_vehicles.rs`) | Real boxes with lorries on the new grid, lights and none. In a change from standing, the nose is within 0.1 m of the flow's front | *By hand*: one stretch for the whole piece. Over 0.1 m |
| `a_new_path_moves_nothing` (`traffic_vehicles.rs`) | As now, where a change begins and at a cell edge in the middle of one | As now |
| `the_same_seed_gives_the_same_traffic`, `traffic_alloc.rs` | As now, on the new grid too | As now |

**Bench.** No new row, no baseline changed. Nothing else running.

| Bench | Now | Look into it over | Hard limit |
|---|---|---|---|
| `bench_minimal_traffic` | 0.040 ms | 0.06 ms | 0.3 ms (target 0.15) |
| `bench_traffic_density` | 0.177 ms | 0.21 ms | 1 ms (target 0.5) |
| `bench_traffic_vehicles` | 0.093 ms | 0.12 ms | 1.5 ms (target 1) |
| `bench_signals` | 0.002 ms | no change expected | 0.1 ms (target 0.05) |

The bench's town has two lanes each way in one row of streets only. So also print, without a limit, a tick of the same
150 cars on the new grid, the changes a minute, and how often all cars were asked. Over 0.09 ms there, find out why
before review.

**Settings.** None. The 12 m, 3.5 s, 0.9, 6 s, 10 s and the quarter of a second are constants with a comment each.
`nav.lane_change_length_m` stays what `route` plans with; this does not read it.

**Goldens.** None.

**Done when.** The tests pass and each control by hand fails as told; the benches are under their targets; the guide and
the spec say what is built.

**Review.** The Decision Maker, with:
- junctions passed, least by a car and longest stand of the towns of 150 and 250 cars, before and after, and on the new
  grid;
- both numbers of `a_full_street_lets_them_in`, changes needed and changes that paid, how many cars were given up (0
  expected in the towns);
- the longest time a car stood between two lanes;
- the benches, and what each control gave;
- pictures from above, not in the repository: a change at speed in six steps; a queue in a dead lane beside a full one;
  a car going round one that waits to turn.

**Not in it.** Cars with a place to go, and the lane for a turn that comes later (POP-23). Overtaking against the
traffic. Keeping to one side. Lanes that join on a slip road, beyond "the lane ends". Bus lanes. Indicators. The player
and parked cars (POP-14, POP-17). A driver who swerves for an emergency vehicle.

**Limits to write down.**
- A car that has closed up to one that waits cannot go round it: it needs 15 m and more. It changes on the way there or
  waits.
- In a queue, a car may stand across two lanes until the queue moves.
- A dead lane too short to turn out of still ends in a stand, as before. Do not build one under 30 m.
- A lane that ends is known only within eight pieces of road.
- A car that lets one in slows the lane it is on.
- Two cars from both sides into a full middle lane are not fair: one side can wait for minutes.
- A body of 25 m has no room to spare beside another one in lanes of 3 m.

**Spec.** "Traffic": driver model; what to build item 11.

---

# Changes elsewhere, in the same package

**Module spec** (`docs/game-engine/modules/game-ai/population.md`).
- After POP-22's paragraph: "Built, in review (lane changes, POP-15)", with what is built, the numbers and the limits
  above.
- POP-13's limit "A car with no other way than a lane that leads nowhere stands at its end" goes. It is true only where
  no lane beside it goes on.
- POP-16's limit on a street of one lane: it names POP-19 alone.
- "Still to do": lane changes go, "cars that drive to a place (POP-23)" comes.
- "Driver model", the point on lane change: add "Symmetric: no lane is kept to. A change is a length of road, and the
  car is on both lanes until it is done."
- **Leave the performance row of `bench_minimal_traffic` word for word as it is**, with "(lane changes with POP-15)".
  The baseline in `verify/baselines` holds that text, and it is protected.

**Build spec.** The text above. "Level now" and "Where the code stands": POP-15 in review. POP-02's "Not in it": "routes
to a place" is POP-23. POP-23 below, after POP-22.

**`docs/guide/traffic.md`.** Under "What is not built yet", "do not change lanes or overtake (POP-15)" goes, and "It
does not drive to where its record was going" gets "(POP-23)". The sentence on one lane stays. A new section after
"Signals":

```markdown
## Lanes

Where a street has two lanes or more one way, cars change lanes by themselves: out of a lane that ends, and round a
slower car or one that waits to turn. `DriverParams::politeness` (0 to 1) is how much a driver minds holding up the
others, and `change_threshold_m_s2` how much quicker the other lane must be: 0.3 and 0.1 by default. For a town that
rarely changes lanes, 1 and 2.

- **Leave 30 m** where a lane ends or only one of two goes on. Cars stop before the end and are let in one by one.
- Lanes are equal. Nobody keeps to one side, and nobody overtakes against the traffic.
- `traffic.flow().stats().changing` counts the cars between two lanes, `waiting_to_change` those that stand until they
  are let out of a lane that ends.
```

**Root `progress.md`.** Row 31 and section 31, one phrase each.

**New outline**, after POP-22:

```markdown
### POP-23 Cars that drive to a place

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-15 | todo |

**Scope.** Outline, filed by `reviews/pop15-ruling.md`; expand before starting. A live car drives to where its record
was going, and a game can send one somewhere. To settle:
- *Two cars side by side that each need the other's lane.* POP-15 cannot have this; here it locks a street. Settle it
  first. One of them must take what its lane offers and get a new route.
- *What a car keeps*: for each junction ahead, the lanes that lead the right way, not one lane. The draw then picks
  among them, and POP-15's `needs` gives the side.
- *Who plans.* `LaneGraph::route` allocates four lists the size of the graph at each call. Measure it at 2,000
  junctions. A job, a few a tick, or a planner that keeps its lists. It counts 20 m for a change, traffic more.
- *A new route*, not a new draw, for a car that has waited 2 s for room, and when a street on the way goes.
- *The end*: reached, out of what is loaded, or no way there. Then it wanders, or parks (POP-17).
```

POP-20 stays as it is and depends on POP-15.

# Approvals

- **Protected files, crate edges, goldens, settings, code pins, new crates: none.** If one turns out to be needed, stop
  and ask, with the row.
- `TrafficStats` gets two fields. Approved.
- `politeness` and `change_threshold_m_s2` go from "checked" to "used" with their defaults. Approved.
- The towns' numbers may move, since one row of their streets has two lanes. The asserted least numbers of the tests
  stay. If one falls under its number, stop and send me both runs.
- POP-23 is filed as an outline. Approved. The status of POP-15 goes to `review`, not `done`.

# If it does not fit

It is as large as an M gets. If steps 1 to 7 and 9 to 11 with their tests are more than that, leave step 8 (MOBIL) for a
package after it, POP-24, with `a_slow_car_is_overtaken`, `a_car_that_waits_to_turn_is_passed`, `two_go_for_one_gap` and
`the_one_behind_is_not_cut_up`. **What is needed comes first**: it mends a fault a player sees today. Tell me before you
split.

Never leave out: the last check of all cars (step 3), both lines (step 7), the promised room, and the 10 s. Each one
keeps cars from touching or a street from locking, and a town test may well pass without them.

# What I did not check

- Nothing ran in the engine. The bench numbers under "Look into it over", the 180 s and the "one for every three" are
  estimates; the last two come from a model of one street. In three lanes with both outer ones dead, the model had
  stands of up to 403 s, so I ask for no number there.
- The model has no junction behind the street, so it did not try the promised room, both lines or the 10 s. Its check
  for touches leaves out a car that is past 0.9 of its change.
- The model's MOBIL runs have 15 % slow cars, no lights and one street. The gain in a town may be nothing: blocks of 100
  m leave 72 m between lines, and at 50 km/h a change takes 49.
- The lock without both lines (D2) is an argument from `decide_entries`; the unit test shows its first step. The two
  tests that need a car held in place can set its fields.
- What bodies have to spare in D4 is from boxes on the curve with two axles on it, not from `follow.rs`.
- Whether a networked car stays as near to the server's place in a change as on a straight (0.066 m today). Print it if
  the test has a street with two lanes.

# After building: the stand of 257 s

Read: the uncommitted change on `7e9d0178`. I ran nothing; the numbers are the coordinator's.

**Ruling: keep seed 7, and measure the run with lights over three seeds.** Not another seed in its place: a run that
fails is not swapped for one known to pass, whatever the comment says.

- With lights: seeds 7, 8 and 9, taken because they follow each other, not for their results. **At most one stands over
  240 s, and none over 360.** Junctions passed (over 3,000), the least by a car (5) and no touch hold for each run.
- With no lights: seed 7 and all its limits as they are.
- The comment gives the reason (one lane, full, its head waits for room in two full streets and other arms go first),
  the 40 seeds with and without changes, and that seed 7 had 97 s without them.
- If 8 or 9 is over 240 s too, stop and send me the runs. Do not look for other seeds.

Two things to see before this counts:
1. *Did the stand end?* If the car still stood when the run ended, 257 s is cut short and says nothing. Then it is a
   lock until shown otherwise. Run seed 7 for 30 minutes, once, and give the second in which it drove on.
2. *The two full streets behind the junction.* No change happens in the street that stands, but if either of those has
   two lanes, a car across both, or one that asks, takes room from `fits`. Say if one did in those 257 s. If one held
   both for most of it, that is a finding about the change, and the limit does not move until we have looked at it.

What the 40 seeds do and do not show: changes do not make the usual run worse (165 s at most in both sets, and 0.3 %
more junctions). They do not show that 257 s belongs to the same tail: it is far past the 165 s of either set. One run
in 41 is too few to tell, which is why seed 7 stays in the test.

**Your two readings: both right.**
1. 0.9 of the change, `min_gap_m` and 1 m. The driver model only nears its standing distance, so without the metre the
   car stands across two lanes just short of being past. My text left that out.
2. While a car asks, `fits` ends the room at its back, and an ask begins only when the promised room is there. My text
   had the second half only for the change itself. Note both in "Built". The review will ask for a test of it: a car
   asks close behind a junction, and nobody stands inside.

Before the commit, `NOCHANGE` in `change_lanes` and `dbg_town` go. An environment variable must not steer the
simulation. For the control, change the code by hand.
