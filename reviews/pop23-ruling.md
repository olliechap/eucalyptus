# POP-23, cars that drive to a place: the full text (2026-12-29)

Decision Maker (delegated by the project owner). Read: `defb9581` on `trees`. Nothing was built or run. The figures
for `LaneGraph::route` are the coordinator's. "Estimate" marks what I worked out and did not measure.

**Ruling: build POP-23 as one M, at its upper edge, from the text below. A car whose record is on a trip drives there,
and a game sends any car somewhere with one call, to drive on or to stop there. Cars that `TrafficDensity` made go on
wandering unless a game sends them. No car ever waits because of its route, so no new lock can form. One baseline
entry is approved. No change in `euc_nav`, no crate edge, setting, golden, file format, code pin or new crate.**

A planner that keeps its lists is a package of its own in navigation, NAV-27, filed below as an outline. POP-23 does
not wait for it.

## Your questions, in short

| Question | Answer |
|---|---|
| 1. Which cars | Those with a trip in their record, and those a game sends. Made ones wander: they have no errand, and nobody can tell |
| 2. The API | `send_member(world, id, errand, stops)`. It writes the record, so it works for a live car and for one that is only a record. `MemberHooks::arrived` says that a live car got there, or gave up |
| 3. What is kept | For each junction ahead the street it leaves by: junction, road, way. No lane ids and no counts. The lanes that lead there are looked up when needed, so chunks may come and go |
| 4. Who plans | Traffic, on the tick, with `LaneGraph::route` as it is: one car at a time, 20 plans a second at most, 800 m ahead at most |
| 5. Two that need each other's lane | Neither waits. A car gets over if there is a gap. If not, it takes what its lane offers and plans again from the next street. Six plans that bring it no nearer end the trip |
| 6. The end | It drives on and wanders, or, if sent with `stops`, stands in its lane for as long as the errand says, 60 s at most. The kerb is POP-25 |
| 7. Tools, guide, example | `pop_agent` shows the trip. A section "Send a car somewhere". Key 7: a taxi is called, stops, and drives off |

## What is there, and what follows

| There | What follows |
|---|---|
| `Car::draw` picks from what a lane offers; one function, used after a change, a passed street and a changed graph | The route goes in there and nowhere else (D2) |
| `Car::need` stops a car before the end of a dead lane, makes it ask, and gives it up. All waiting in a street hangs on it | A turn never becomes such a need (D3) |
| `begun` draws the whole way anew, and `move_to` says when that is safe: the line is far enough that the car has not asked for its way | A new route is put on by the same rule (D4) |
| `behind = line.held \|\| c.lets_in.is_some()`: a car that waits claims no way through the junction | A car that stops at its goal is held in the same way (D5) |
| A record's trip survives coming alive and going back: `demote` goes on from where the car is | The record is the only place where a trip is kept (D1) |
| `LaneKey` with road and way. It is the same in every cell and after every reload | What a route is made of (D2) |
| The hooks run while `TrafficVehicles` is out of the world, but `crashed` runs while the store is in it | A game may send a car from `arrived` (D1) |

`route` plans one change of lanes for each piece of road, over 20 m. Traffic needs 17.5 m for a car, 25 m for a lorry,
and a gap. So a route's lanes are only a hint. Its streets are good, and only those are kept.

## Decisions

**D1. The record is where a trip lives.** A trip is already in it: `VirtualMotion::Travel`. If a game's order were a
component or a call on `TrafficVehicles`, it would be a second truth, lost when the car goes back to a record, and of
no use for a taxi that is still 2 km off. `send_member` writes the record. Live cars look at theirs when they come
alive and when something was sent. The errand type is the one that planners use.

**D2. A route is a list of streets.** At each junction it names the road and the way that it leaves by. A lane leads
right if a connector at its street's end goes to that road and way. Where several lanes of that street can be entered,
the car takes the one from which the turn after that needs the fewest changes. That does most of the work: a car
mostly enters a street in the lane it needs. A route longer than 800 m is planned in parts.

**D3. A turn is wished for, never waited for.** From 300 m before the line a car that is in the wrong lane tries four
times a second to get over, and takes a gap for which the one behind brakes at 3 m/s², as for a change that is needed.
It does not slow down, stop or ask. When the last change no longer fits, it drives on in its lane, takes what that
lane offers, and plans again in the next street. So the outline's lock cannot be: two cars side by side drive on side
by side. It costs a detour now and then. If too many miss their turn, making room is a package of its own; the test
prints the share. Within the same 300 m a car does not leave the right lane for a gain.

**D4. Planning is on the tick, and spread.** 0.33 ms in the middle and 0.54 at worst for 1 km in a town of 2,025
junctions is affordable once in three ticks, and not for 2 km (up to 1.98 ms). Hence 800 m: about 0.3 ms (estimate). A
job would need a rule for when its answer is used, so that all worker counts agree, and a sliced search needs a new
planner. Both are more than this package needs. A plan is put on in the tick that makes it, and only while the line is
far, so no claim is ever taken back.

**D5. Stopping in the lane is in.** Without it a game can send a taxi but not use it, and it is a small addition: one
more place to stop at. A car that stands for its goal claims no way through the junction ahead. It stands 60 s at
most, so even in a street of one lane nobody waits for ever.

**D6. It gives up.** A plan that starts less than 50 m nearer to the goal than the nearest plan before it, or that
finds no way, counts. After six of them in one trip the car wanders and the game is told. The record keeps its trip,
so once nobody is near it gets there as a record.

**Not split.** The parts are useless alone: without the end the route has no test, and without sending no player sees
it. If it grows past an M, stop after step 5 with the tests that belong to it, and tell me. Then steps 6 and 7
(stopping, the example) are the second half.

## Approved, and not

| | |
|---|---|
| Baseline entry `bench_trips`, 0.05 ms, limit 0.15 ms, by `budgets-sync --write` | Approved |
| `VirtualFlags::STOPS`, bit 5 | Approved. Flags are not in a file format yet |
| Other baselines, goldens, settings, code pins, crate edges, new crates | None |
| A change in `euc_nav` | Not here. NAV-27 |
| Changed assertions in tests that are there | None. A town without trips runs as before, bit for bit |

---

# Text for the build spec

Replace the outline of POP-23 with this.

### POP-23 Cars that drive to a place

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-15 | todo |

**Goal.** A live car whose record is on a trip drives there. A game sends a car somewhere with one call, hears when it
is there, and can have it stop there. No street locks for it, and a town without trips runs as before, to the bit.

**Read first.** `reviews/pop23-ruling.md`. In `euc_population`: in `src/traffic.rs` `Car::draw`, `draw_again`, `link`,
`begun`, `move_to`, `change_lanes`, `decide_entries` and `next_speed`; `src/lane_change.rs`; `src/traffic_vehicles.rs`
(`step`, `come`); `src/store.rs` (`promote`, `demote`, `apply`); `src/plugin.rs` (`tell_of_crashes`). In `euc_nav`:
`LaneGraph::route`, `LaneRouteStep`, `LaneKey`.

**Change.**

| File | What |
|---|---|
| `src/trips.rs` (new, private) | A route as streets, which lanes lead to a turn, when a plan counts, the plan itself. Unit tests |
| `src/traffic.rs` | A car's trip: the draw, the change for a turn, the stop, the hash, two counts |
| `src/traffic_vehicles.rs` | Who has a trip, who plans in this tick, who is there |
| `src/store.rs`, `src/agent.rs`, `src/virtual_sim.rs` | `STOPS`, sending, arriving |
| `src/plugin.rs`, `src/member.rs`, `src/lib.rs` | `send_member`, the hook `arrived`, `PopulationError::UnknownAgent(AgentId)` |
| `src/traffic_density.rs` | A made car on a trip is not chosen to leave |
| `src/agent_surface.rs` | `pop_agent` shows the trip |
| Tests: `tests/trips.rs` (new), `tests/traffic_alloc.rs`, `tests/streaming.rs`, `tests/bench.rs`, `tests/agent_surface.rs` | Below |
| `euc_client` `examples/traffic.rs` | Key 7 |
| `docs/guide/traffic.md`, both specs, `AGENT.md`, `progress.md` | Below |
| `verify/baselines/reference/euc_population.json` (protected) | One entry, by `budgets-sync --write` |

**API.**

```rust
/// Sends a member somewhere: its record goes on `errand`, whatever it was doing. If it has a car in the traffic, that
/// drives there. With `stops` it stands in its lane there for `errand.dwell_s`, 60 s at most, before it drives on;
/// without, it only passes. Refuses a member without a record (`UnknownAgent`), and a place or a time that is not a
/// number (`Invalid`).
pub fn send_member(world: &mut World, id: AgentId, errand: Errand, stops: bool) -> Result<(), PopulationError>;

impl VirtualFlags {
    /// Its car stands in the street where this trip ends.
    pub const STOPS: u8 = 1 << 5;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TripEnd {
    /// It is there. One that stops has come to a stand.
    There,
    /// It found no way, and wanders. Its record goes on with the trip once the car is gone.
    GaveUp,
}

pub trait MemberHooks {
    /// A car of the traffic came to the end of its trip. Send it on from here with [`send_member`], or take it. Not
    /// called for a member that has no car.
    fn arrived(&self, world: &mut World, entity: Entity, member: &PopulationMember, end: TripEnd) { /* nothing */ }
}

impl TrafficVehicles {
    /// Where a car is driving to, if it is on a trip.
    pub fn trip(&self, id: AgentId) -> Option<CarTrip>;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarTrip {
    pub to: WorldPos,
    /// Junctions left on the road planned so far; none while it waits for a plan.
    pub junctions_left: Option<u32>,
    /// It stands there.
    pub stands: bool,
}

pub struct TrafficStats {
    /* as before, and */
    /// Cars on a trip.
    pub trips: u32,
    /// Cars that left their planned road in this step.
    pub missed: u32,
}
```

Inside the crate:

```rust
/// The street a car leaves a junction by. The same in every cell and after a reload.
struct Exit { junction: JunctionId, road: u32, reverse: bool }

/// In `Car`, boxed or shared so that `Car` does not grow by the list, and none for a car that wanders.
struct Trip {
    to: WorldPos,
    stops: bool,
    /// The way planned so far, and how many of its exits are behind the car.
    exits: Arc<[Exit]>,
    passed: u16,
    /// The street it ends in, and whether the goal itself is in it.
    last: (u32, bool),
    is_last: bool,
    /// The car left the planned way, or gave a turn up: it draws at random until it has a new plan.
    off: bool,
}

/// How a lane lies to a turn at the end of its street.
enum Leads { Here, Over(Side, u8), Nowhere, NotYet }
```

**Steps.**

1. **The record.** `send_member` sets `Travel` from where the member is, timed as a direct trip by the simulation's
   own speeds, with the errand's activity and dwell. It adds one to the cursor, and sets or clears `STOPS`. The store
   counts what was sent, so that traffic looks at its cars' records only when the count has changed. A new errand from
   the planner clears `STOPS`. Arriving alive turns the record into a `Dwell` that begins now.
2. **Exits from a route.** `route` with car lanes only, from the car's lane and place. Each step reached through a
   junction gives an `Exit` of that junction and of the lane's key. The goal is the nearest car lane to the place, if
   it is within 50 m. (Where its chunk is not loaded there is none yet, and the next plan asks again.) If not, or if
   the place is more than 800 m off, it plans to the lane nearest to the point 800 m towards it, and that is not the
   last part.
3. **The draw.** `draw` counts the junctions among the hops that are drawn and so knows which exit comes next. At a
   line it takes only connectors to that exit: first those to a lane that goes on, then those with the fewest changes
   to the exit after it; among equals it draws as now. If there are none, or the car is off its way, it draws as now.
   `Leads` is worked out on the street's last piece, over the cell edges, and is `NotYet` more than 300 m before the
   line or where the end is not loaded.
4. **Getting over.** In `change_lanes`, a car that looks in this tick and is not `Here` goes in the first round, with
   those that need a change. It uses `move_to`, `has_way_out`, `gap_beside` and `may_begin` with 3 m/s², and begins
   only if all the changes it needs still fit before the line. It never sets `need`, `asks` or `stop_short_m`. A dead
   lane comes first: `need` is as before. `paying_change` leaves out a lane that lies further from the turn than its
   own.
5. **Off the way, and planning.** Entering a street through a junction either matches the next exit, or sets `off` and
   counts as missed. Waiting 2 s for room, or behind somebody in the street behind the line, sets `off` too, in place
   of drawing the same turn again; so does a street from which no lane leads to the exit any more. A car wants a plan
   when it has a trip and is off its way in a new street, when two exits or fewer are left and the plan is not the
   last part, or when it has none yet. At most every third tick at 60 Hz (20 a second at any rate) one car plans: the
   one that has waited longest, then by id, of those whose front is on a lane with the line further off than `move_to`
   asks. The way is put on in that tick: the hops go, and it draws. A car plans once a street at the most. What counts
   towards giving up is in D6 of the ruling. `route` finds no way to a place a little behind the car on its own piece
   of lane, for it enters no piece twice: such a car drives on and plans in the next street.
6. **The end.** When all exits of the last part are passed and the car is in the goal's street: it is there once its
   front is level with the place, in whatever lane. With `STOPS` it brakes for that point like for a line, at least a
   car's length and a metre into the street, or as soon as it can if that is too near. Within 60 m of it there is no
   change of lanes. `decide_entries` holds it like a car that lets another in. It is there when it has stood for 1 s
   within 15 m of the point, for another may stand on it. It stands for the dwell, 60 s at most, and wanders on. A new
   errand ends the wait at once.
7. **Telling.** As with crashes: `step` lists who ended, and the plugin calls `arrived` before the members are
   planned. A car that crashes, is taken or goes back to a record ends its trip in the flow without a call.
8. **Coming alive.** `come` looks for a lane that goes the trip's way first, then for any, as now.
9. **Hash.** A car with a trip adds the place, the exits, `passed`, `off`, the plans counted and the time it stood.
   One without adds nothing.

**Tests.** In `tests/trips.rs` unless said. `Watch` of `tests/traffic.rs` checks for touches in all of them.

| Test | Shows | Control |
|---|---|---|
| `src/trips.rs`: `which_lanes_lead_there` | Two and three lanes, over a cell edge, with a turn from one side only: `Here`, `Over` with side and count, `Nowhere`, `NotYet` at 310 m and not at 290 | |
| `src/trips.rs`: `a_route_is_its_streets` | Exits of a route through five junctions and four cells; the same after every chunk was taken out and put back | |
| `a_car_drives_to_a_place` | One car on a grid of 6 by 6, 100 trips of 300 to 700 m: all end `There`, level with the place within 1 m, over the junctions of `route`. And one whose place is 20 m behind it in a street of one lane: it comes round the block | *By hand*: ignore the route in `draw`. Fewer than one in five arrive in the same time (estimate) |
| `it_gets_over_in_time` | Two lanes each way, a turn that only one lane has, a car in the other, 120 m before the line, empty street: it turns off there, 50 of 50 | *By hand*: leave out step 4. None does |
| `it_enters_in_the_lane_it_needs` | Two turns 80 m apart, the second from one lane only: the car comes into the street in that lane, 50 of 50 | *By hand*: drop the choice by the next exit. Some do not |
| `two_that_need_each_others_lane` | Side by side at a red light with cars before and behind both, each in the other's lane. At green neither holds up its lane for longer than the same two without trips, plus 0.5 s. Both end `There` within 5 min | *By hand*: set `need` for a turn. They stand |
| `a_town_of_trips_keeps_moving` | The 250 cars and seeds of `a_full_town_keeps_moving` (`grid`) and of `a_full_town_where_lanes_end_keeps_moving` (`wide_grid`), 20 min, a new trip as each ends: no touch, and those tests' own limits for the longest stand (360 s with lights, at most one run of 240 s or more; under 240 s without). The same `grid` with 150 cars: at least 95 % of the trips that ended are `There`. The mean speed is at least 85 % of the same town's that wanders (estimate). Print missed turns for each trip, and the share given up | |
| `a_blocked_street_is_driven_round` | Somebody stands in the only lane of a street on the way: the cars take another one and arrive | |
| `no_way_there` | The place is in a street that no lane leads into: `GaveUp`, once, within six streets, and the car goes on moving. The record still has its trip | |
| `it_stops_and_waits` | `stops`, 10 s: it stands within 2 m of the place for 10 s, within a tick, then drives on. Sent on after 3 s, it goes at once. A second one to the same place ends `There` behind it. An hour's dwell: 60 s | |
| `the_junction_is_free_meanwhile` | It stops 6 m before a line without lights: 20 cars that cross there lose no more than 0.5 s on the mean | *By hand*: leave out the hold. They wait |
| `those_behind_it` | One lane: all behind it drive on afterwards. Two lanes: at least half go round it | |
| `the_record_of_a_trip` | A record under way comes alive, drives, goes back half way and keeps its trip. One that arrived alive dwells for what its errand said. One sent while it was a record comes alive, drives there and stops | |
| `who_is_told` | `arrived` once for each trip, with the entity alive; sending the next errand from the hook works; not called after a crash, a taken car or a demotion | |
| `a_made_car_is_sent` | It is not taken away for being too many while it drives, and may go once it is there | |
| `the_same_with_workers` | 10 min, 150 cars with trips, 0 and 3 workers, and cars put in in another order: the same hash on every tick | |
| `tests/streaming.rs`: `a_street_ahead_goes_and_comes` | A chunk on the planned way goes while the car is two streets before it and comes back: it arrives, and it needs no plan because of that. A chunk whose way out is gone for good: a new plan, and it arrives. A place that is not loaded: the car drives to the edge, and on when it loads | |
| `tests/traffic_alloc.rs` | 150 cars with trips: a tick in which nobody plans allocates nothing | |

Every test that is there passes unchanged. Print the hash of `ten_minutes_without_a_touch`'s towns before and after,
by hand: they are the same.

**Bench.** `bench_trips` in `tests/bench.rs`: `bench_traffic_vehicles`' 150 cars, in the middle of a town of 45 by 45
junctions, twice: in one all are on trips of 1 to 2 km and get a new one at the end, in the other they wander. Record
by how much population's tick is longer. Target 0.05 ms, limit 0.15 ms (estimate: 0.02 to 0.05). Print plans a second,
the median and worst plan, the longest wait for one, and the worst tick. If a plan takes more than 1 ms or a car waits
more than 5 s for one, tell me and do not widen anything. `bench_minimal_traffic`, `bench_traffic_vehicles` and
`bench_road_users` stay within 5 % of the same machine's numbers from before.

**Settings.** None. **Goldens.** None.

**The rest.**
- *`pop_agent`* gets `trip`: `to`, `stops`, `junctions_left`, `stands`; null without one. No new tool.
- *Guide*, a section "Send a car somewhere" after "Take a car": a taxi in ten lines (pick a car near, `send_member`,
  the hook, send it on), what `stops` does, and the limits a game meets. "What is not built yet" loses its line on
  cars that only wander.
- *Example*, key 7: somebody stands at the edge of a street; the nearest car that is not a lorry is sent there,
  painted yellow, and stops. After 6 s it is sent to the far corner of the town. The camera stands across the street
  from them. Its own test: the car stops within 3 m of them within 3 min, and then ends its second trip `There`.

**Limits to write down.**

- A car does not ask to be let over for a turn. In dense traffic it misses one now and then and drives round.
- It stops in the lane it is in, not at the kerb, and those behind it wait or go round (POP-25).
- It stands for 60 s at the most. To keep it, take it, or send it again to where it is.
- A car made by `TrafficDensity` has no trip unless a game sends it, and its record goes when its car does. Mark it
  notable to keep it.
- A place further than 50 m from every lane is never reached. One that is not loaded is driven towards by the straight
  line, 800 m at a time: at a river that can be the wrong bank, and then the car gives up.
- It arrives on the side of the street that is nearest to the place.
- Lights and full streets do not count in the plan before POP-20.
- After a live car has arrived, its record's next errand begins only when the car is a record again.
- A trip that goes on as a record keeps its time of arrival. A car that was late is there at once.

**Not in it.** The kerb and parking (POP-25). Asking for room before a turn. Buses, and streets for some vehicles
only. Following or fleeing somebody (POP-14). A road shown on the player's map: a game has `LaneGraph::route`.
Pedestrians.

**Done when.** The tests pass and every control by hand fails as told; the bench is under its target and the others
hold; the usual gate passes with `check-server`, `check-code-pins`, `check-feature-tests` and `check-plan`.

**Review.** The Decision Maker, with two rows of eight pictures of key 7: half a second apart up to the stop, and a
second apart from where it drives off. Look for: the car stops level with the person, in its lane, not in the
junction; the one behind it stands with a gap or goes round; it drives off into the street that its way needs.

---

# Text for navigation's build spec

After NAV-26. Check first that no other branch has taken the number.

### NAV-27 Lane routes that keep their lists

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-06 | todo |

**Scope.** Outline, filed by `reviews/pop23-ruling.md`; expand before starting. `LaneGraph::route` allocates and
clears four lists of the size of the graph at each call: with 14,784 lanes most of the 0.1 ms that 200 m take. A
planner that the caller keeps, with one list stamped by search, allocates nothing once warm and gives the same routes.
To settle: whether it can also stop after so many steps and go on in the next tick, what then happens when the graph
changes, and a bench with a target (there is none for `route`). It helps population's virtual trips most: they plan up
to 4 routes in a tick, of any length, which at 2 km and 2,025 junctions is up to 8 ms (estimate, from 1.98 ms for
one).

---

# Changes elsewhere

- **Build spec.** The row "Level now" gets POP-23 when it is built. In POP-25, add under "To settle": "What POP-23
  leaves: a car that stops at its goal stands in its lane; here it goes to the kerb."
- **`modules/game-ai/population.md`.** The limit "a live car wanders; it does not drive to its record's destination"
  goes when this is built; "Still to do" loses POP-23. A decision row, the next free number: "A car's route is a list
  of streets, and a turn is never waited for | Ids of lanes do not last, and no street can lock for a route | Lanes
  kept by id; cars that stop until they are let over".
- **Order.** After POP-23 comes POP-25, as planned. POP-20 is worth more once cars plan, for their plans then avoid
  full streets; it stays after POP-25.

## Not checked

- Nothing was built. The 85 %, the 95 %, one in five, and all bench figures but the measured ones are estimates. If
  one of them fails, send me the number and do not move it.
- How often cars miss a turn in dense traffic. If more than one turn in ten is missed in the 150-car town, that is
  worth a package for making room; tell me the figure.
- `nearest_lane` looks at every lane. Its time is in the plan's, but was not in the coordinator's table.
- Whether a real town's road ids are such that one junction never has two exits of the same road and way. If one has,
  the car may take either, and plans again if it was the wrong one.
