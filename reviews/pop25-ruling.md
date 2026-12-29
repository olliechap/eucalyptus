# POP-25, cars that park and leave: split, and the full text of the first part (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: 2cdeb433 on `trees` with POP-30 staged; `traffic.rs`,
`trips.rs`, `lane_change.rs`, `parked_cars.rs`, `parking.rs`, `traffic_vehicles.rs`, `plugin.rs`, and how a vehicle
follows its path in `euc_vehicles`. Nothing was built or run. "Estimate" marks what I worked out and did not measure;
the lengths of the curve are from a small calculation of my own.

**Ruling: two packages. POP-25 (M) goes first: a car that is told to stop pulls in to the kerb, stands there as long
as it was told to, and pulls out again. POP-31 (M, outline below) comes after it: parked cars that drive off, and
traffic that parks for good. In POP-25 a car leaves its line only when the whole way over is free, and it keeps it
free. So no other car ever stands half way over because of it, and no car ever waits for one at the kerb. No baseline
entry, golden, setting, crate edge, file format or new crate.**

## Why this one, and why in this order

I looked at the packages of gameplay, world and game AI whose dependencies are done or in review. POP-25 is worth most
now. A game that calls a taxi, sends a delivery or an ambulance has it stand in the middle of the lane today, 60 s at
most, and one behind it may stand half way between two lanes. The others:

- **POP-14** (cars that go round what stands there) needs BEH-12 split first.
- **POP-20** (congestion) makes a town of trips drive more evenly. Nobody sees a car do something new.
- **PROC-32** (parking lanes in generated streets, S) is the one to take next: without it a generated city has no kerb
  to pull in to. Authored streets have, so POP-25 does not wait for it.
- **NAV-28** is small and seldom noticed.

The first part is of use by itself, as the car stays a member of the population all the time: the same entity, record
and colour. The second part needs a hand-over between the list of parked cars and the traffic, and everything in the
first.

## What is there, and what follows

| There | What follows |
|---|---|
| `Change`: a car that changes lanes is on both of them for everybody until its back is over. Its path is drawn from that | Pulling in and out is a change to and from the parking lane. No second model (D1) |
| A change begins although the one ahead may stop; a needed one can end half way behind somebody who stands | Not here. It begins only if it ends (D3) |
| `Lane::left` and `right` join only lanes of one group, and a parking lane is in none | The parking lane knows the car lane beside it, found once when its spots are made (D2) |
| Both axles are on the path, and the path has no reverse | Forwards in and out, so it needs three free spots in a row and stands in the middle one (D2) |
| The list never puts a car where one can see it, but also does not know traffic at the kerb: `Others` leaves out what has a `KinematicPath` | The list asks the flow which spots are held. One truth, nothing to keep in step (D4) |
| `STANDS_S`: 60 s, because it stands in the way | No such limit at the kerb |
| `fits`: what is 5.2 m long at most and 0.2 m narrower than the lane | The same. A lorry stops in its lane, as now |

## Decisions

**D1. A change of lanes, from a stand or to one.** `Car::lane` is the lane it goes to and `beside` the one it leaves,
as in POP-15. On its way in, the car lane is `beside` and those behind it follow it there. On its way out it is on the
car lane from the first tick, so those behind stop for it. While it stands it is on the parking lane only, and nobody
in the car lane knows of it.

**D2. The place.** Three spots in a row, all free: it swings in over the first, stands in the second, and swings out
over the third. The curve is 9 m of road long. With lanes of 3.5 and 2.3 m its tightest radius is about 4.7 m, and it
takes 3 m/s.

| For a car of | 4.5 m | 5.2 m |
|---|---|---|
| Straight on after the curve, 0.6 of its length | 2.7 m | 3.1 m |
| Needs free behind it, coming in | 5.2 m | 5.3 m |
| Needs free ahead of it, going out | 7.0 m | 7.4 m |
| Its front stands before the end of the third spot | 7.3 m | 7.3 m |
| Then has behind it, and ahead of it to the next parked car | 6.5 and 7.6 m | 5.8 and 7.6 m |
| Off straight when it stands | 1.8 degrees | 1.7 degrees |

The rows "needs" are for car lanes of 3.0 m; with 3.5 m each is some 0.6 m less. They count 0.2 m to the side of the
next car. All are estimates; `the_way_in_and_out_is_free` measures them. With two spots only the small ones would fit.
A place counts only if the way in begins with the car's back out of the junction behind, and the way out ends before
the line, with its back over. And all of it lies on one piece of lane, not over a cell edge.

**D3. It begins only if it ends.** That is the answer to the locks. Four rules:

1. *Before*: a car begins to pull in or out only if it would be over even if everybody ahead of it stopped at once and
   for good. Coming in it must be clear of the one ahead in the car lane; going out it needs room there for the curve,
   its length and its distance. Nobody else, traffic, parked or a road user, is in the three spots or on the way over.
2. *Meanwhile*: nobody takes that room. A car that changes lanes, or that pulls out itself, does not begin if it would
   come nearer ahead of such a car than the road that one still needs. Nor does a new car come alive there. For
   these cars that closes what POP-23 left open ("a third car may move into the gap").
3. *Waiting to come in* is in the lane, straight, in front of the place, for 8 s in all. Then it gives the place up
   and drives on. If it finds no other in time, it stops in its lane as today.
4. *Waiting to go out* is at the kerb, and there it is in nobody's way. It never asks to be let in, so nobody ever
   waits for it.

With 1 and 2 the road a car needs is free when it begins and stays so until it is over, whatever the traffic does. So
each way over ends after a few seconds: 5 s in and 5 s out (estimate). What is left is somebody who is no traffic: a
person or the player's car that comes in between when it is half way. Then it stands until they go, as every car does
behind them. If they do not go within 20 s, the car goes as soon as nobody sees it, by the way of `leaves`. Its record
stays.

**D4. Who holds a spot.** The car of the flow, by the key of the lane and the number of the spot. The list reads it:
no car comes to a held spot. It lets the first go when it stands, the others when it is out. If the car crashes, is
taken or goes back to a record, it is in the flow no more and holds nothing. A wreck is seen by the list as any
vehicle that stands there.

**D5. Where.** Within 30 m of the place it was sent to, along its street, the nearest that is free. Else it stops in
its lane, level with the place, as today. At a share of 0.4 taken spots that finds one in about four of five cases, at
0.6 in fewer than half (estimates; `at_the_kerb` prints them). A game that wants its taxi at the kerb keeps `parked`
low there. No spots are kept free by themselves: that would be a rule for the game.

**D6. The outer lane.** Before its place a car that is to stop gets over to the lane beside the kerb where there is a
gap, as for a turn, and never waits for it. One that is not there in time stops where it is, as today. Only in a
street that has a parking lane, so towns without them stay as they are, bit for bit.

**D7. After its stop** it pulls out and wanders, or goes where it was sent meanwhile. Its way is planned once it is on
the car lane: a parking lane leads nowhere. If it is sent to a place within 30 m while it stands at the kerb, it stays
where it is and is there.

**Not split further.** In without out strands the car; out without in has nobody to do it.

## Approved, and not

| | |
|---|---|
| `CarTrip::at_kerb`, `TrafficStats::{at_kerb, pulling}` | Approved |
| `src/kerb.rs` in `euc_population`, new and private | Approved: `traffic.rs` has 3,957 lines |
| Other behaviour in streets with parking lanes for cars sent with `stops` | Approved: that is the package |
| A new baseline entry | No. What it costs is printed beside `bench_trips` and `bench_parked_cars` |
| A change of `Lane::left` and `right`, of `.mlane`, or anything in `euc_nav` or `euc_vehicles` | No. If you need one, ask me first |
| Reverse, or a car that turns on the spot | No |
| A changed assertion in a test that is there | No. If one fails, send it to me |

## For the build spec: POP-25

Replace the outline in `docs/game-engine/build/game-ai/population.md` by this.

### POP-25 Cars that stop at the kerb

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-17, POP-23 | todo |

**Goal.** A car that a game sends somewhere to stop pulls in to the kerb there if there is room, stands as long as it
was told to while the traffic drives by, and pulls out again when there is a gap. No street locks for it. A town
without parking lanes runs as before, to the bit.

**Read first.** `reviews/pop25-ruling.md`, `reviews/pop23-review.md`. In `euc_population`: `src/traffic.rs` (`Change`,
`begun`, `may_begin`, `next_speed`, `Car::road`, `Car::advance`), `src/trips.rs`, `src/parked_cars.rs` (`Streets`,
`some_come`), `src/parking.rs`.

**Change.**

| File | What |
|---|---|
| `src/kerb.rs` (new, private) | A place at the kerb and its measures; when a car may begin; the states of a car there. Pure functions with unit tests |
| `src/parked_cars.rs` | The car lane beside a parking lane; which places are free; held spots stay empty |
| `src/traffic.rs` | A car that pulls in, stands and pulls out; rule 2 of D3 in `may_begin`; the hash |
| `src/trips.rs` | Where a stop is; its time at the kerb; `CarTrip::at_kerb` |
| `src/traffic_vehicles.rs` | Asks for places, one a tick; a car that is shut in half way `leaves` |
| `src/agent_surface.rs`, `src/lib.rs`, `AGENT.md` | `at_kerb` in `pop_agent`, the two counts in the stats |
| `tests/kerb.rs` (new), `tests/traffic_alloc.rs`, `tests/bench.rs` | Below |
| `euc_client` `examples/traffic.rs` | The taxi of key 7 pulls in |
| Module spec, `docs/guide/traffic.md`, `progress.md` | Below |

**API.**

```rust
pub struct CarTrip {
    /* as before, and */
    /// It has a place at the kerb: it pulls in, stands there or waits to pull out.
    pub at_kerb: bool,
}

pub struct TrafficStats {
    /* as before, and */
    /// Cars that stand at the kerb.
    pub at_kerb: u32,
    /// Cars on their way to the kerb or from it.
    pub pulling: u32,
}
```

`send_member` keeps its form. Its comment gets: with `stops` it pulls in to the kerb within 30 m of the place if there
are three free spots in a row and it fits; there it stands for the whole `dwell_s`. Else it stands in its lane for 60
s at most. This needs `ParkedCars` with at least one model in the world, though no spot need be taken.

**Steps.**

1. **The car lane beside a parking lane.** When `Streets` makes the spots of a lane it also notes the car lane beside
   it: the same road and way, on a piece over the same road, edge to edge within 0.3 m. None if a bike or bus lane
   lies between, or if the pieces differ in where they begin or end by more than 0.1 m.
2. **A place** (`kerb.rs`). For spots `k-1`, `k` and `k+1`, all three on the list of good spots: where the front
   stands (7.3 m before the end of `k+1`), and where on the car lane the front begins to swing in (the curve and 0.6
   of the car's length before that). Leave it out if the way in begins less than the car's length and 1 m into the
   street, or if the way out, the curve and the car's length, ends less than 1 m before the lane's end.
3. **Looking for one.** After the flow's step, at most one car a tick, the one that has waited longest: on a trip that
   stops, in the street of its place, on the lane beside a parking lane, without a place, and still far enough from
   where it would begin to brake to 3 m/s at 2 m/s². It is asked again after 0.5 s. Take the free place nearest to
   where it was sent, within 30 m. Free: no car of the list, nobody else's vehicle (`Others`), no road user, and held
   by no other car.
4. **Coming in.** It drives as to a stop in its lane, to where it begins, at 3 m/s there. It begins in the first tick
   in which it is within 1 m of that and D3 allows. Then it is a `Change` of 9 m to the parking lane that ends where
   the place says, at 3 m/s at most. It claims no way through the junction ahead.
5. **Standing.** When its front is within 0.3 m of its place and it stands, it is on the parking lane only: no
   `change`, no `beside`. It counts as there after 1 s, as in its lane. No rule for lanes that end, for a gain or for
   a turn applies to it, and `at_end` never names it.
6. **Going out.** Once its time is up, or it was sent on. It looks as often as cars look for another lane. The ones
   behind on the car lane must be able to stay behind braking 2 m/s² at most, those in the junction keep the room they
   were promised (`leaves_promised_room`), and D3 holds. Then it is a `Change` of 9 m to the car lane, from its speed
   0. It is planned for from its lane there, by the rules of `may_draw_anew`.
7. **Rule 2 of D3** in `may_begin`, for every car that begins anything, and in `insert`, for one that comes alive: if
   it would be ahead of a car on its way in or out, on the car lane, there must stay as much road as that one needs to
   be over, and its distance.
8. **Shut in.** A car half way over that has stood for a road user for 20 s goes when it is unseen, as one too many
   does.
9. **Held spots.** `some_come` passes over spots that a car of the flow holds. It asks the flow; nothing is written
   down twice.
10. **The outer lane** (D6), from 300 m before the place, with the checks of a change for a turn.
11. **When lanes come and go.** A car whose parking lane goes loses its road like any other. One that has not begun
    gives its place up when the revision changes, and looks again.

**Tests.** In `tests/kerb.rs`, on `parked_grid`, unless said. `Watch` checks that no two touch, at real sizes, with
the parked cars of the list among them.

| Test | Shows | Control |
|---|---|---|
| `a_taxi_pulls_in_and_out` | One car, share 0, dwell 90 s: it stands within 30 m of the place, wholly in the parking lane, within 2 degrees of it, for 90 s to the tick. Another one drives by at the speed it has without it. `arrived` once. Sent on after 10 s it leaves then | |
| `the_way_in_and_out_is_free` | Cars of 4.5 m and 5.2 m in every place of a street, share 1 but for the three spots: the nearest any corner comes to a parked car, in and out. At least 0.1 m. Print it | *By hand*: a curve of 12 m. It touches going out |
| `one_that_begins_gets_over` | 2,000 random cases in and as many out, on one and two lanes: from when it begins until its back is over, the car ahead brakes at 8 m/s² at a random time and stands for good, others change lanes, pull out and come alive near it. Each time it is over within 10 s | *By hand*: rule 1 without the ones ahead; and rule 2 left out. Each leaves one half way |
| `nobody_waits_for_one_at_the_kerb` | A dense street, a car at the kerb whose time is up: those that pass drive as fast as without it. It gets out in the end; print how long it took | |
| `a_queue_beside_the_place` | A red light, the queue reaches past the place: it waits straight in its lane for 8 s in all, then gives the place up. At green all drive on | *By hand*: no limit of 8 s. It waits as long as the queue stands |
| `a_town_of_stops_never_locks` | 150 and 250 cars on `parked_grid(4, 4, 100.0)`, share 0.3, each sent on to a new stop of 5 to 40 s as it arrives, 20 min, with and without lights, 3 seeds: no touch, no stand in a car lane longer than `a_full_town_of_trips_keeps_moving` allows, nobody half way over for more than 15 s. Print stops at the kerb and in the lane | *By hand*: rule 2 left out. Say if it holds without it |
| `somebody_steps_in_between` | A person half way before one that pulls in, and before one that pulls out, for 15 s: it stands, nobody is touched, and it goes on. For good: it goes 20 s later once unseen, and its record is there | |
| `the_player_parks_in_front` | A vehicle put into the third spot while it stands: it stays, the traffic drives by. Taken away: it pulls out | |
| `the_list_and_the_traffic` | Hour from empty to full while cars stand at the kerb: no car of the list comes to a held spot, all come once it is free and unseen. The car crashes, is taken, goes back to a record: its spots fill again | *By hand*: do not ask the flow. Two in one place |
| `no_room_no_kerb` | Share 1; a lorry; a bike lane between; a place 10 m before the line; an edge of a cell: it stops in its lane, 60 s at most, as in POP-23 | |
| `at_the_kerb` | 200 stops each at shares 0, 0.2, 0.4 and 0.6: print how many got a place. At 0 at least 90 % of those whose place is not near a junction | |
| `towns_without_a_kerb_are_as_before` | The hashes of `the_same_with_workers` in `tests/trips.rs` and of the bench's town with trips, before and after, tick for tick (by hand). And `parked_grid` with trips that only pass | |
| `the_same_with_workers_at_the_kerb` | Two runs, 0 and 3 workers: the same flow, store and list | |
| `tests/traffic_alloc.rs` | A tick in which cars pull in, stand and pull out allocates no more than one in which they change lanes | |

Every test that is there passes unchanged.

**Bench.** No new entry. Print beside `bench_trips` the same 150 cars in a town with parking lanes where 20 stand at
the kerb at any time: what a tick takes more, and the worst tick. If it is more than 0.03 ms, send me the figures.
`bench_traffic_vehicles`, `bench_minimal_traffic`, `bench_trips` and `bench_parked_cars` within 5 %, measured in turns
with the old build. If one is over that by less than 0.002 ms, say so and go on.

**Settings.** None. The measures are constants beside the code. **Goldens, code pins, file formats.** None.

**The rest.**

- *Module spec, population*: "Cars that stop at the kerb" after POP-23's text, the limits below, and in POP-23's
  limits "It stops in the lane it is in" gets "where there is no place at the kerb".
- *Guide*, "Send a car somewhere": it pulls in within 30 m if three spots in a row are free, so keep `parked` low
  where taxis stop. Without `ParkedCars` it stops in its lane. In "What is not built yet": parked cars do not drive
  off (POP-31).
- *Example*: key 7's taxi pulls in, waits, and pulls out.
- *POP-26's outline* gets under "To settle": a client's own list must not draw a car where one of the traffic stands
  at the kerb.

**Limits to write down.**

- It only drives forwards, so it needs three free spots in a row. In a full street it stops in its lane.
- It stands up to 30 m from where it was sent. `MemberPose` says where.
- One that waits for a gap in dense traffic may stand for long. Nobody lets it out.
- One that comes in holds up those behind it for some 5 s, and up to 8 s more where a queue stands.
- Somebody who stands in front of it half way over holds up the lane until they go, or until nobody looks after 20 s.
- Within about 15 m of a junction, and at the edge of a cell, there are no places.
- It is a car of the traffic all the time: it counts among them, needs its record, and goes when it is far off. A
  record that dwells comes alive in the lane, driving, as before (POP-31).
- Lorries and buses stop in their lane.

**Not in it.** What POP-31 has. Reverse. Bus stops. Doors, and who gets in or out: the game's. Indicators: a game
reads `CarTrip::at_kerb`.

**Done when.** The tests pass and every control by hand fails as told; the hashes without a kerb are those from
before; the benches are as said; key 7 shows it; the usual gate passes.

**Review.** The Decision Maker, with the printed figures and pictures: eight from above and eight from the pavement,
one a second, of the taxi coming in and of it going out, with parked cars before and behind it and one car driving by.
Look for a car that slides sideways, steps, or cuts a corner of a parked one. Person check: `cargo run --release -p
euc_client --example traffic`, then 7.

**If it grows past an M**, stop after step 9 with the tests that belong to it, and tell me. Step 10 can follow by
itself.

## For the build spec: POP-31, new

### POP-31 Parked cars drive off, and traffic parks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-25 | todo |

**Scope.** Outline, filed by `reviews/pop25-ruling.md`; expand before starting. A car of the list starts and joins the
traffic; one of the traffic parks and joins the list. To settle:
- *The hand-over*: a parked vehicle has a dynamic body and a car of the traffic a path. Whether one entity can be both
  in turn, or a new one takes its place in the same tick; how far it may step (5 cm and 1 degree, as POP-17 has it),
  as the path begins in the middle of the lane and a parked car stands up to 0.2 m beside it. Its colour stays: the
  record takes the list's `appearance_seed`.
- *Who and how often*: a share of the parked cars that changes in an hour, by the profile; how that goes with the
  number of cars the district wants on the road and at the kerb.
- *What the list remembers*: a car that parked where the dice say nobody stands, or another one. For how long, and
  what is saved.
- *Records*: a member that parks for good is `PARKED` in that spot, and the drawn car gives way to it. One that dwells
  comes alive at the kerb and not in the lane.
- *Which can leave*: only one with a free spot ahead of it. Whether to wait for reverse.
- *Owners*: a record with a home has its car near it. Nobody walks to it before POP-06.

## Order

POP-25, then PROC-32 (S), then POP-31. If POP-25 waits for something, PROC-32 can go first: the two do not touch.

## Not checked

- Whether the picture is good at a radius of 4.7 m. If the front looks as if it slides, try a curve of 10 m before
  anything else and see whether `the_way_in_and_out_is_free` still holds; send me both.
- The tail of a car of 5.2 m swings some 0.1 m over the edge of the parking lane as it leaves (estimate). Somebody
  who stands right at the kerb may be brushed; see it in the pictures.
- How often three spots are free in a real street, and how long one waits for a gap.
- How far the height of a path at the kerb is from the ground where the parking lane is drawn beside a crown in the
  road.
- Whether `a_town_of_stops_never_locks` can keep POP-23's limits: stops at the kerb take cars off the road, and that
  should help, but I have not run it.
