# POP-31, parked cars drive off: split, and the full text of the first part (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: `e5a9af58` in `/home/claude/wpart45`: `parked_cars.rs`,
`parking.rs`, `kerb.rs`, the kerb part of `traffic.rs`, `traffic_vehicles.rs`, `traffic_density.rs`, `trips.rs`,
`road_users.rs`, `plugin.rs`, `store.rs` and the tier plan of `euc_population`; `path_body.rs`, `follow.rs`, `lod.rs`,
`place.rs` and `plugin.rs` of `euc_vehicles`; the rulings of POP-17 and POP-25 and the review of POP-25. Nothing was
built or run. "Estimate" marks what comes from small models of my own (the way out of a spot, and dice for which spots
are free).

**Ruling: split. POP-31 (M) is the half a player sees from the pavement: a parked car starts and drives off. POP-32
(M, outline below) is traffic that parks for good, with the records. POP-31 stands alone, because the kerb keeps its
share without POP-32. A car leaves the list only in the tick in which its whole way out is free, so it never stands
between the two. The same entity goes on where there is one. The rate is a new number in the profile, 0 by default,
and at 0 nothing changes, to the bit. No baseline entry, golden, setting, crate edge, file version or new crate.**

## Why this half first

- Today no parked car ever moves. One that starts next to you is new. A car that pulls in and stands is there already
  (POP-25), and one that parks for good looks the same until you wait to see whether it leaves.
- POP-32 needs more that is not there: something that sends wandering traffic to park, what the list keeps of a car
  the dice do not know, and the records. POP-31 needs one hand-over, one way.
- Without POP-31 a street that POP-32 fills would only get fuller.

## What I found

| There | What follows |
|---|---|
| A car at the kerb whose time is up pulls out by `pulls_out` and `may_pull_out`, and is over whatever the others do | A parked car is such a car from its first tick. No second model |
| `euc_vehicles` can already take a vehicle from its body to a path: `VehicleLod` does it, and `Follow::taking_over` lets what it is off the path die away | One entity can be both in turn. What is missing is a call that asks for it and refuses, the other way round from `leave_path` |
| `Follow` is taken over only if the vehicle had its collider put away. One with a `PathBody` keeps it, so it would be put on its path in one tick | The new call sets `Follow` itself |
| A new car of the flow is on the middle of its lane; a parked car stands up to 0.2 m beside that | The way out is drawn from where it stands: `aside_m` (D2) |
| `sweeps_m`: 7.1 m ahead of a car of 4.5 m, 7.5 m for 5.2 m | It is enough for a parked car too. The most I find, with both cars at the worst edge of their places, in a car lane of 3.0 m, and 0.1 m free: 6.8 and 7.2 m (estimates) |
| `gone`: 256 spots at most, 20 minutes | Not for these cars. They would push out the stolen ones, and the same car would come back (D5) |
| `TrafficDensity` takes cars away above 1.1 times the target, and only made ones | It is the account that a leaving car goes on, and without it nothing would take them away again (D4) |

How many can leave at all, by the dice (estimate): about 3 in 4 at a share of 0.2, half at 0.4, 3 in 10 at 0.6 and 1
in 7 at 0.8. That is enough. Reverse can wait.

## Your points

1. **Split** as above.
2. **Bit for bit**: see D7.
3. **The default is 0**, in the population profile, `parked_leave_per_h`, beside `parked`. A profile without it reads
   as 0, its version stays 1, and nothing in it changes.
4. **What a player can disturb**: D3 and D6.
5. **The order in a tick**: D6.
6. **Costs**: D8.
7. **Tests**: in the package.
8. **POP-26, POP-06, POP-08**: D9.

## Decisions

**D1. All in one tick, or not at all.** A car that wants to leave stays a parked car of the list, on its brakes, until
a tick comes in which its way out is free. In that tick it leaves the list, joins the flow and begins to pull out.
*Rejected*: to hand it over first and let it wait at the kerb as a car of the traffic. It may wait 40 s and more, or
for good if somebody parks in front of it, and then it would have to be handed back, which is POP-32.

**D2. The same entity.** Within 80 m the parked car has an entity with a body. That entity gets the path and becomes
the member. So nothing that is on it is lost: paint, dents a game keeps, what is stuck to it. The step is nothing, as
the path begins where it stands: beside the middle of the lane by `aside_m`, and that dies away over the curve. What
is left (it settled, or somebody nudged it) fades in the follower. One nudged by more than 5 cm or 1 degree from its
place on the list does not leave. Further off a car has no entity. It gets one at the place the list has, in the tick
it goes from the list.

*Hooks*: a new one, `drives_off`, because the entity changes its role. By itself it calls `unparked` and then
`spawned`, so a game that paints in `spawned` or puts a driver in needs nothing new. The comment of `unparked` has to
say that the entity may stay.

*Colour*: the record's seed is the list's `appearance_seed`, not `agent_seed`. It is a `MADE` record, which no save
regenerates.

**D3. Who may leave.** A car
- whose model drives in the traffic with the same archetype and the same vehicle, and whose lane has a car lane beside
  it that leads on;
- that stands whole, settled and where the list has it; within 80 m only if it has its entity;
- with the road ahead that its way out sweeps free of parked cars. Others are asked by `may_pull_out`;
- with nobody within 1.5 m of its box: no person, no vehicle that is not population's. So it does not go from under a
  player who walks up to the door, leans on it or stands on it. It asks again and goes when they are gone;
- if its lane keeps enough: after it, at least 3 of 4 of the cars the hour wants on that piece of lane, rounded down;
- if its district may have one more car of the traffic (D4).

Seen or not does not matter, for nothing appears or goes.

**D4. Its place in the count.** It joins if its district then has no more cars than `TrafficDensity` leaves alone: 1.1
times the target, rounded up. So a district at 0 at night has none that leaves. It is a made car like any other: it
wanders, and goes when it is far off or there are too many. Without `TrafficDensity` in the world nobody leaves.

**D5. The spot after it** is empty for 2 minutes, and then until nobody looks. Then **another** car stands there: the
dice are thrown again for the model, the place and the colour, not for whether the spot is taken. The list remembers
that in its own memory of 256 spots, and forgets a spot when it goes out of reach. So the street a player comes back
to is the one from before, as in POP-17. With 2 minutes a rate of 1 costs about 3 % of the cars and a rate of 4 at
most 12 % (estimates). While a player looks on, D3's three quarters hold.

**D6. The order in a tick.** The parked cars have their step last, after the flow, the plan and the new members. In
it:
1. `let_go`: who was moved, damaged or taken since is off the list. So a car that somebody got into, hit or shot this
   tick cannot leave.
2. Bodies, spots, who goes and who comes, as now.
3. At most one car leaves: ask everything of D3, make its path, take the entity over or make one, put it into the flow
   (which holds its spot from there on), take it off the list and note the spot. All in one function. If anything
   refuses, nothing has changed.

The flow holds three spots until the car is out: its own and the two ahead of it, as for a long car at the kerb. The
vehicles' own step comes after population's, so in this tick it stands, and moves in the next.

**D7. Bit for bit.** With the rate 0 nothing is drawn, asked or kept. `Car` gets no new state that is hashed when it
is 0: `aside_m` goes into the hash only for one that is not on the middle. No car of POP-25 has one. The dice for
generation 0 are the old ones. What shows it: the tests that are there, and the hashes of the town with trips and of
the town with stops before and after (by hand).

**D8. Costs.** The wish: each car of the list is looked at once in half a second already (`some_go`); one more `mix64`
there. At most four cars wish at a time, each for 20 s. At most one of them is tried in a tick, each 10 times a second
at most. A try looks at one lane's list, the road users and the cars of the flow once, as a change of lanes does. At
most one car changes over in a tick. Print beside `bench_parked_cars`; no entry.

**D9. What comes later.**
- *Online (POP-26)*: `ParkedCars` is not for online games yet, and stays so. The entity goes on, so a server that made
  it networked as a parked car has nothing to do. A client's own list must learn of the spots that a car left, and
  which car came after: the same message as for the gone ones, with a number. That goes into POP-26's outline.
- *People (POP-06)*: nobody gets in, the car just starts. A person who walks to a car needs a wish that waits for
  them. The list of wishes is where that goes; keep it a thing of its own.
- *The player's car (POP-08)* is never on the list, because it was moved or has no `ParkedCar`. So it never drives
  off. Nothing here is saved: made records are not, and a street after a load is that of the dice.

## Approved, and not

| | |
|---|---|
| `PopulationProfile::parked_leave_per_h`, `MemberHooks::drives_off`, `ParkedStats::drove_off` | Approved |
| `euc_vehicles::take_path`, with a test there | Approved. Nothing else in `euc_vehicles` |
| `insert`, `pulls_out` and `may_pull_out` split so that a car that is not in the flow yet can use them | Approved, if the hashes stay |
| A new field in literals of `PopulationProfile` and `ParkedStats` in tests | Approved |
| A changed assertion in a test that is there, a blessed golden, a baseline entry | No. If one fails, send it to me |
| Reverse, a car that parks for good, a change in `euc_nav` | No |

## For the build spec: POP-31

Replace the outline by this.

```markdown
### POP-31 Parked cars drive off

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-25 | todo |

**Goal.** Now and then a parked car starts, pulls out when there is a gap, and drives away in the traffic. It is the
same car: nothing about it jumps, changes colour or is lost. The streets stay as full as the hour wants. A world whose
profiles do not ask for it runs as before, to the bit.

**Read first.** `reviews/pop31-ruling.md`, `reviews/pop25-ruling.md`, `reviews/pop25-review.md`. In `euc_population`:
`src/parked_cars.rs` (`step`, `some_go`, `some_come`, `take_body`), `src/kerb.rs`, `src/traffic.rs` (`insert`,
`pulls_out`, `may_pull_out`, `change_road`, `on_lane`), `src/traffic_vehicles.rs` (`come_on`, `path_of`),
`src/plugin.rs` (how a member comes). In `euc_vehicles`: `src/path_body.rs`, `src/follow.rs` (`taking_over`),
`src/lod.rs` (`may_leave`).

**Change.**

| File | What |
|---|---|
| `euc_vehicles` `src/path_body.rs`, `src/lib.rs`, `tests/` | `take_path` |
| `src/profile.rs` | `parked_leave_per_h` |
| `src/leaving.rs` (new, private) | Who wishes to leave and for how long; the road ahead; how many a lane keeps. Pure functions with unit tests |
| `src/parked_cars.rs` | The wishes, the tries, the change-over, the memory of spots that a car left |
| `src/parking.rs` | The dice of another car in the same spot |
| `src/kerb.rs`, `src/traffic.rs` | A car that begins at the kerb, beside the middle of the lane |
| `src/traffic_vehicles.rs` | A `Run` and a path for it, with the body if it had one |
| `src/traffic_density.rs` | Whether a district may have one more, its id, and its place in the count |
| `src/plugin.rs`, `src/member.rs`, `src/lib.rs`, `AGENT.md` | A member from a car of the list; the hook |
| `tests/leaving.rs` (new), `tests/parked_alloc.rs`, `tests/bench.rs` | Below |
| `euc_client` `examples/traffic.rs` | A rate of 4 in its town |
| Module spec, `docs/guide/traffic.md`, `progress.md`, POP-26's and POP-32's outlines | Below |

**API.**

    // euc_vehicles
    /// Lets a vehicle with a body of its own go along a path: it is Kinematic from this tick on, with a body
    /// that its path moves, as after `give_path_body`. It goes on from where it is; what it is off the path
    /// fades. Call it before `VehicleSet::PREPARE`.
    ///
    /// Refuses one that is Kinematic, that a network moves, that is too broken to follow a path, that does not
    /// stand or roll upright on its wheels or stands on something that moves, that is too far off the path, and a
    /// place where something that moves, or may, is in the way. Then nothing has changed.
    pub fn take_path(world: &mut World, vehicle: Entity, path: KinematicPath) -> Result<(), VehicleError>;

    // euc_population
    pub struct PopulationProfile {
        // ... after parked:
        /// How often a parked car that can get out drives off, a real hour: 0 to 12, 0 for never. 1 is a busy
        /// street. The world clock's speed does not change it.
        #[serde(default)]
        pub parked_leave_per_h: f32,
    }
    pub struct ParkedStats {
        // ...
        /// Cars that drove off since the resource was made.
        pub drove_off: u32,
    }
    pub trait MemberHooks {
        // ...
        /// A parked car drives off: the vehicle on `entity` is a car of the traffic from now on, `member`. It is the
        /// same entity if the parked car had one. Else it is new, and `was_parked` is false. If you do not say
        /// otherwise this is `unparked`, for one that had an entity, and then `spawned`.
        fn drives_off(&self, world: &mut World, entity: Entity, car: &ParkedCar, member: &PopulationMember,
            was_parked: bool) { ... }
    }

**Steps.**
1. **The wish.** In `some_go`, for each car it looks at that stays: with a rate above 0, a number from 0 to 1 from the
   world's seed, the spot and which half second it is. Below `rate * 0.5 s / 3600 s` it wishes to leave. Keep at most
   four wishes, each for 20 s; with four there, or a second one in the same tick, the new one is dropped. A wish goes
   when its car goes from the list.
2. **A try.** One wish a tick at most, in turn, each no more than 10 times a second. First what is cheap: the archetype
   is in `TrafficVehicles` with the same vehicle; the car is `ours`, `is_whole`, settled and within 5 cm and 1 degree of
   its list place, or has no entity and is further than `BODY_M`; its lane has a `car_lane` that `goes_on`.
3. **The road ahead.** Along the parking lane from its front to the rear of the next car of the list, both from where
   they stand: at least `sweeps_m`. On the car lane the curve, its length and the way out's end (`out_m`) fit before the
   lane ends.
4. **Nobody near.** No road user of this tick (a person, or a vehicle that is not population's) with a point within
   1.5 m of its box, over the ground and within 3 m of height.
5. **The street keeps its cars.** Of the spots of its piece of lane, those whose dice say taken at this hour are what it
   wants. After it, the piece has at least `floor(0.75 * wanted)`.
6. **The count.** `TrafficDensity` says whether the district at its place may have one more: `live + 1` is no more than
   `ceil(1.1 * target)`. If the car goes, it counts there at once.
7. **The flow.** The car stands on the parking lane, its front where it is, `aside_m` to the right of the lane's line
   (its middle, measured at the lane), and pulls out: `pulls_out`, `may_pull_out`. It holds its spot and the next two
   the way it goes, until it is out. `change_road` and `on_lane` move the lane it leaves by `aside_m`, so that the
   offset shrinks with the change. There is no way in to draw (`came_m`).
8. **The change-over**, all or nothing. The path is made from the flow's road, at speed 0. With an entity: only if one
   more body is allowed (`TrafficVehicles::max_bodies`); `take_path`; `ParkedCar` goes, `VehicleInput` is the default,
   `Body` goes from the list's. Without: a new entity with the vehicle at the path's place, as a member that comes has.
   Then the record (`MADE`, the seed is `appearance_seed`, the next free id), its tier by distance, `LiveMembers`,
   `MemberPose`, `Run`. The car goes from `shown`, and `revision` goes up. `PopulationStats::made` counts it. Last the
   hook. If the path, the flow or the body refuses, take back what was put in: the wish stays.
9. **The spot.** Remember it with how often a car has left it. For 2 minutes nobody comes. After that `some_come` throws
   the dice for the model, the place and the seed with that number mixed in; `taken` stays. 256 spots; the oldest goes
   first. One further off than where cars go from the list is forgotten.
10. **Without lanes, sources, `TrafficVehicles` or `TrafficDensity`** nobody wishes.

**Tests.** `tests/leaving.rs`, on `parked_grid` or one street, unless said. `Watch` and the real boxes of all cars, also
those of the list. A test may set the rate to 12, and wait: a given car then wishes once in 5 minutes on average, so
choose the seed.

| Test | Shows | By hand, must fail |
|---|---|---|
| `a_parked_car_drives_off` | A viewer 10 m off. In the tick it goes: the same entity, colour seed, model; its chassis is within 1 mm of the tick before, and over the next 60 ticks no step sideways of more than 2 mm more than its speed explains. `drives_off` once. It is a car of the flow, and later in the car lane | The path without `aside_m`: it steps or slides |
| `a_far_one_too` | 120 m off: the list has it in one tick and an entity in the next, within 5 cm and 1 degree, never both, never none, seen or not | |
| `the_way_out_is_free` | Every pair of the two lengths 3.9 to 5.2 m and both edges of their places, lanes of 3.0 and 3.5 m, and a bend of 60 m: a car with exactly the road that step 3 asks: no corner nearer than 0.05 m to the next car. Print the least, and how far the tail goes over the parking lane's outer edge | `sweeps_m` less 1.5 m: it touches |
| `one_that_begins_gets_over_from_the_list` | 2,000 random cases like POP-25's: parked cars at random, others brake hard and stand, change lanes, pull in to places ahead of it and come alive. Each is over within 8 s | Hold only its own spot: a car pulls in, or one of the list comes, on its way |
| `who_does_not_leave` | One case each: a person 1 m from the door, on the roof, or in front; the car boxed in; nudged by 10 cm; damaged; taken (`Full`) in the same tick; without its model in the traffic; the player's car parked in the row; a district with target 0; no `TrafficDensity`. None leaves in 5 minutes at 12, and in the same run without the reason the car does. Once the person has gone, it does too | Without step 4: it goes from under them |
| `somebody_gets_in_its_way` | A person steps before it half way out: it stops, nobody is touched, and it goes on. The player gets in, hits it and shoots it (crippled) in the tick after it left: it is the game's or a wreck as any car of the traffic, once, and its spot stays empty | |
| `a_spot_has_one_holder` | A town at 0.6 and 12, 150 cars with stops at the kerb, 10 minutes, each tick: no spot is on the list and held by the flow, no two boxes touch, no spot of a car that left is taken within 2 minutes, none is taken in view. As many entities as cars | Do not take it from the list until the next tick |
| `the_share_holds` | An hour (10 minutes unoptimised) at 0.3 and 0.6, rate 4, nobody looks: the cars on the list are at least 0.85 of those at rate 0, at every minute. And somebody who sees a whole street for an hour: each piece of lane has at least the three quarters. Print how many left | Without step 5: the seen street empties |
| `the_traffic_keeps_its_count` | The same hour with a traffic target: the live cars are never more than `ceil(1.1 * target)` because of it; print the density error with rate 0 and 4 | Without step 6 |
| `another_car_comes` | The spot of one that left has another model, place or seed later. Away 1,650 m and back: the first car again | |
| `none_leaves_unasked` | Rate 0: list, flow and store tick for tick as in a world without the wish at all, on the town of stops. A profile without the field reads as 0; -1, 12.1 and not a number are refused | |
| `the_same_with_workers_when_they_leave` | 0 and 3 workers: the same flow, store and list | |
| `euc_vehicles`, `a_standing_vehicle_takes_a_path` | From its springs to a path 4 cm and 0.8 degrees off: no step over 1 mm in a tick, off by less than 1 mm after 10 s; it has a body in every tick. And each refusal leaves it as it was | |
| `tests/parked_alloc.rs` | A tick in which cars wish and are refused allocates nothing | |

Every test that is there passes unchanged. By hand: the flow's hashes of `the_same_with_workers` (`tests/trips.rs`) and
of `the_same_with_workers_at_the_kerb`, before and after.

**Bench.** No entry. Print beside `bench_parked_cars` the same town with rate 0 and with 12, four wishes that are all
refused: what a tick takes more. More than 0.03 ms: send me the figures. `bench_parked_cars`, `bench_trips` and
`bench_traffic_vehicles` at rate 0 within 5 %, or 0.002 ms.

**Settings.** None. **Goldens, file formats, crate edges.** None.

**The rest.**
- *Guide*, "Parked cars": the rate and what to choose (1 for a city, 4 to see it often); it needs `TrafficDensity`, and
  the same archetypes in `TrafficVehicles` with the same vehicles; `RoadUsers` keeps a car from leaving while somebody
  stands at it, so name the player there; remove `ParkedCar` to keep one for good; `drives_off`. "The same car stands in
  a spot every day" gets "unless it drove off while you were near". "What is not built yet": traffic does not park for
  good (POP-32).
- *Module spec*: "Parked cars that drive off" after POP-25's text, with the limits. *Example*: rate 4.

**Limits to write down.**
- Nobody gets in: an empty car starts (POP-06). No lights or engine before it moves; a game can add them in
  `drives_off`, which runs in the tick before.
- It only drives forwards. One that is boxed in stays: at a share of 0.6 some 7 in 10, so the number of cars that leave
  is lower there than the rate says.
- In view a street loses up to a quarter of its cars and gets none back (POP-32). A piece of lane with one car may lose
  it, and one with two or three keeps all but one.
- A car longer than 4.7 m that stands at the kerb's edge goes up to some 0.25 m over it with its tail as it leaves.
- Those that leave come on top of the traffic, up to 1.1 times the target.
- After it has left, a car is as any made one: it wanders, and goes unseen.
- 256 spots are remembered. With more the first car may stand there again.
- Not for online games (POP-26). Nothing is saved.

**Not in it.** POP-32. Reverse. A car that leaves because the hour wants fewer: those still go unseen.

**Done when.** The tests pass and every change by hand fails as told; the hashes at rate 0 are those from before; the
bench is as said; the example shows it; the usual gate passes.

**Review.** The Decision Maker, with the printed figures and eight pictures, two a second, from the pavement beside a
car that leaves, with one parked ahead of it. Look for a slide or a step in the first second. Person check:
`cargo run --release -p euc_client --example traffic`, then 3, and stand still for a minute.

**If it grows past an M**, leave the cars without an entity (step 8) for last. If that is what is too much, say so: cars
within 80 m only are still worth having.
```

## For the build spec: POP-32, new

```markdown
### POP-32 Traffic parks for good

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-31 | todo |

**Scope.** Outline, filed by `reviews/pop31-ruling.md`; expand before starting. A car of the traffic pulls in, stays,
and is on the list of parked cars. To settle:
- *The hand-over*: the same entity, by `leave_path`, on its brakes. It stands up to 2 degrees askew, and the list takes
  the place it has, not that of the dice. Only one that is whole.
- *Who*: made cars that wander, as many as leave (`parked_leave_per_h`), where the street has fewer than the hour wants.
  A game's own by an errand.
- *Where*: two free spots in a row are enough, in over the first, and its front near the end of the second. By dice
  alone there is such a pair within 30 m at a share of 0.4 nearly always, at 0.6 in 8 of 10 cases and at 0.8 in 3 of 10
  (three in a row: 8, 4 and under 1 in 10). In towns it is less; count them there before choosing.
- *What the list remembers*: a car the dice do not know, as long as it is in reach. `some_go` must not take it for one
  that nobody wants while it is seen. What stands in its spot afterwards.
- *The share*: with this, a street in view can get back what it lost, and POP-31's three quarters can be looked at anew.
- *Who holds the spot*: the flow until the list has it, in the same tick. It leaves the count of its district.
- *Records*: a member that parks for good is `PARKED` in that spot, and the drawn car gives way to it. A made one's
  record goes. A member that dwells comes alive at the kerb and not in the lane.
- *Owners*: a record with a home has its car near it. Nobody walks to it before POP-06.
```

## Other texts

- **POP-26's outline**, "To settle": which spots a car left lately, and the number of the car that came after it
  (POP-31).
- **Where POP-31 is named for traffic that parks for good**, or for a record that dwells and comes alive in the lane,
  write POP-32: module spec (POP-25's limits and "Still to do"), guide, `progress.md`.

## Not checked

- That `take_path` can set `Follow` before `PREPARE` as I say, with the previous place that is drawn between ticks
  kept. `Follow::taking_over` and `may_leave` have what it needs; how they join is for whoever builds it. If the
  vehicle steps in the first tick, look there.
- How an empty street looks at a rate of 4, and whether a car that starts with no warning is too sudden for somebody 2
  m off. If it is, tell me, and I will rule on a second of lights before it.
- The figures for the way out and for the free spots are from my models. The first differs from what you measured for
  the tail by some centimetres. `the_way_out_is_free` measures it.
- Whether an hour of `the_share_holds` is fast enough for the suite. If not, make it 20 minutes and say so.
- Whether an agent tool or a golden writes out a whole profile. I found none in `euc_population`. If one changes, send
  it to me.
