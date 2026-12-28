# POP-16, Busier junctions: the full text (2026-12-28)

Decision Maker (delegated by the project owner). Read: `1bb2b25e` on `traffic`. Nothing was built or run.

**Ruling: POP-16 is the right next package, and it is split. The first part, below, is size M and can start now: arms
that are green together, giving way, junctions with no lights, and lights that do not change in step. Longer greens,
green waves and `force_phase` become POP-19. Congestion becomes POP-20. Lights and priority from the road cook become
POP-21. I approve no protected edit, because none is needed: no baseline, no crate edge, no code-pin row.**

POP-15, 17 and 18 do not come first. POP-15 makes cars change lanes into queues that one arm at a time makes. POP-17
and 18 change nothing on a moving street.

## What the code has today

| There | Not there |
|---|---|
| One arm green, amber, then red until the junction is empty | Two arms green: `SignalPhase` has one `arm: u8` |
| Room: a car enters only if it fits in the street behind the junction | Anything between two cars of different arms |
| Cars of one arm that join one lane follow each other (`beside_mps2`) | The same for two arms |
| A connector's curve (`connector_at`), its arm and its tightest radius | Turn classes, priority, or which connectors cross |
| `LaneGraph::junctions`: centre and radius | Whether a junction has lights: every arriving arm gets a slot |
| `SignalState::Off`: cars go as if nobody else were there | A plan that means "no lights" |
| `set_congestion`, which `route` reads | Anybody who calls `route` for traffic (POP-15) |

**The geometry works on our test roads.** I sampled the cook's curves in a small model (`/tmp/char/geo.py`; no engine
code), for two opposite arms, right-hand traffic, lanes 3.5 m wide. The number is the least distance of the middle
lines.

| Pair | Lines 14 m from the centre | 8 m |
|---|---|---|
| Straight and straight | 3.5 m, apart | 3.5 m, apart |
| Straight and the near turn (right) | 3.5 m, apart | 3.5 m, apart |
| Straight and the turn across (left) | 0, they cross | 0, they cross |
| Near turn and turn across, one lane each way | 0, one lane to join | 0, one lane to join |
| Near turn and turn across, two lanes each way | 3.5 m, apart | not tried |
| Turn across and turn across | 7.9 m, apart | 3.0 m: too close with the bend (D2) |

So a rule on distance finds what a driver would say. It needs no turn class and no side of the road.

## Decisions

**D1. The split.** Claims (D3) are the heart of this package. They make several green arms, and junctions with no
lights, safe by the same few lines, so those stay together. Actuation, offsets and `force_phase` only change *when* a
light changes; they are safe on top of claims and wait for POP-19. Congestion has no reader before POP-15 calls
`route`, so POP-20 depends on it.

**D2. Which ways conflict.** Two connectors of one junction conflict when they leave *different arms* and their middle
lines come closer than `min(3.0, 0.9 × mean width of the two lanes they leave) + bend(a) + bend(b)` metres, with
`bend = length² / (8 × min_radius_m)` for the car that is on it. 3 m is one lorry of 2.5 m and half a metre. The bend is
how far the middle of a body cuts the corner: 0.2 m for a car, 1.5 m for a lorry of 12 m on a radius of 11.8 m. So a
long lorry that turns right takes turns with oncoming traffic, as it does in life. Ways that join one lane end at one
point and so conflict. Ways out of *one* arm do not count: the cook keeps them from crossing (NAV-19) and
`beside_mps2` orders a join.
- *Where*: in the flow, for the pairs that matter in this tick, from nine points of each curve. It is not cooked and not
  kept. A table for 2,025 junctions would cost more at each chunk change than the 2.1 ms the match costs now, and a new
  `.mlane` version would change a golden for nothing.
- *Which arms get green together by default*: opposite arms, by direction only (their headings within 30 degrees of
  opposite). Every other arm has a phase of its own. A junction of three streets gets two phases, a cross two. A game
  may put any arms in one phase, even arms that cross: the lights then only say who *may* go, and claims say who does.

**D3. Claims keep cars apart; gaps only make it look right.** In each tick the flow decides, for each junction, who is
let in.
1. A car *is in* when its front or any of its body is on the connector, or when it can no longer stop before the line.
   Every car that is in *claims* its connector until its rear has left it.
2. Every other car is decided once, in order (D4). One that is *near* is let in only if its way conflicts with no
   claim, and then it claims too. One that is not near may drive on, but claims nothing.
3. *Near* is `max(4 v + 8 a, 1.5 × stopping_m(v) + 1)` metres to the line, with `a` the driver's `max_accel_m_s2`:
   where a car can be in about 4 s. It is always more than what a car needs to stop, so no car can become *in* without
   having been near, and let in, the tick before.
4. A car that was held at a line in the last tick is never *in* by rounding: it stays held or is let in by rule 2.

So of two conflicting cars that are near, at most one is let in per tick, and the other can still stop. That is why two
cars never meet inside a junction. It does not depend on lights, on gaps, on who has priority or on what a plan says.
A car waits *before* the line and never inside, and it still enters only if there is room behind the junction. So every
car that is in leaves, its claim ends, and two cars that turn across each other cannot lock: one of them is first in the
order.

**D4. Who goes first.** The order in a tick is the smallest of:
1. a car that has given way for 20 s in all (longest first);
2. where the slot is `Off`: the higher speed limit of the lane it comes from. With lights this step is equal for all;
3. straight on (within 30 degrees), then a turn, then a turn back (the dot product of the headings is below -0.7);
4. the nearer to its line, then the id.

A car behind another one in its lane is never decided before it, and never let in when the other is not. Without this
two cars that turn across, each with one that goes straight behind it, would wait for each other's follower for ever.

**A gap.** A near car also waits for a car earlier in the order that is let in, conflicts, and would reach its line
before this one is out of the way: the time from here to the end of the connector and a body length more, from its
speed, its acceleration and the speed of the bend. That is 4 to 7 s from standing, the critical gap of the spec, and
it is right for a lorry too. So oncoming traffic does not brake for a car that turns across it.

**Nobody waits for ever.** Two ways out: at amber, a car that has given way and stands first at its line may still go
once its way is clear (one per lane and change, as drivers do), and after 20 s step 1 puts it first.

**D5. Junctions without lights.** `SignalPlan::none()` is a plan with no phases. The controller writes `Off` in every
slot, and D4 decides: the faster road first, then straight before turning, then who is nearer. The data is what lanes
have already: the speed limit. Two roads of one speed work as an all-way stop without the stop. There is no
right-before-left. **By default every junction still has lights**, since the lane data does not say otherwise; POP-21
gets that from the road cook.

**D6. `set_plan` and `force_phase`.** `set_plan` stays as it is: kept while unloaded, starts when the phase that is on
is done, through amber and an empty junction. It must name each arriving arm once, or name none at all. Anything else
gives way to the default. A plan of one phase stays green; a new plan ends it at once. `force_phase` is POP-19, settled
there.

**D7. Lights that do not change in step.** A junction that loads starts in a phase, and with a part of its green left,
that both come from `mix64` of its id: `phase = h % count`, and a first green of 3 s to the whole green. No seed is
needed: the same junction gives the same start in every session, on the server and in a tool. Clearing times then
spread them further. Offsets along a road are POP-19.

**D8. `pop.signal_actuation`.** Settled now, built in POP-19 (text below). Neither setting goes live here.

**D9. Congestion** does not belong here. Settled below in POP-20: the traffic writes it, each lane once a second.

**D10. Cost.** The signals get cheaper in the worst tick (0.15 ms when all 2,025 change at once) and equal in the
others. The cars pay for claims: about nine curve points for each near car and a few pairs. I expect 0.03 to 0.06 ms for
150 cars, under the 0.15 ms target of `bench_minimal_traffic`. That is a guess until it is measured.

---

# Replacement text for the build spec

### POP-16 Busier junctions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-13 | todo |

**Goal.** Opposite arms of a junction are green together. A car that turns across oncoming traffic waits for a gap. A
junction can do without lights. Lights of a town do not change in step. No two cars touch, whatever the lights
say, and a full street cannot lock the town.

**Read first.** `reviews/pop16-ruling.md`. In `euc_population`: `src/signals.rs`, `src/traffic.rs` (`decide_entries`,
`fits`, `next_speed`, `note_occupied`), `tests/traffic.rs`, `tests/support/roads.rs`. In `euc_nav`: `connector_at`,
`LaneConnector`, `signal_state`.

**Change.**

| File | What |
|---|---|
| `src/signals.rs` | `ArmSet`; phases of several arms; the default pairs; `SignalPlan::none`; starts from the id |
| `src/junctions.rs` (new, private) | Conflict of two connectors, near, time to a line, the order. Pure functions with unit tests |
| `src/traffic.rs` | `decide_entries` in the order of D4 with claims; `Hold::Way` and `Hold::Behind`; two new fields of a car |
| `src/lib.rs` | Export `ArmSet` |
| `tests/traffic.rs`, `tests/traffic_alloc.rs`, `tests/traffic_vehicles.rs`, `tests/bench.rs` | Below |
| `tests/support/roads.rs` | A junction with its own radius, and a street with its own limit |
| `euc_client/examples/traffic.rs` | The middle junction has no lights and no posts |
| `docs/guide/traffic.md`, the module spec, `population.settings.ron` | See "Changes elsewhere" |

**API.**

```rust
/// Arms of a junction, 0 to 63.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArmSet(u64);
impl ArmSet {
    pub const fn none() -> Self;
    /// None for an arm over 63.
    pub fn with(self, arm: u8) -> Option<Self>;
    pub fn of(arms: &[u8]) -> Option<Self>;
    pub fn has(self, arm: u8) -> bool;
    pub fn iter(self) -> impl Iterator<Item = u8>;
}

/// The arms that have green together. They may cross: cars give way to each other.
pub struct SignalPhase { pub arms: ArmSet, pub green_s: f32 }

/// The phases in order. With no phases the junction has no lights.
pub struct SignalPlan { pub phases: Vec<SignalPhase> }
impl SignalPlan {
    pub fn none() -> Self;
}

pub struct TrafficStats {
    /* as before, and */
    /// Cars that wait for another one's way through a junction.
    pub held_by_way: u32,
}
```

`SignalPhase::arm` goes. Nothing outside `euc_population` uses it.

**Steps.**

1. *Phases.* `validate` refuses an arm in two phases, a phase with no arm and a green outside 1 to 120 s. It takes an
   empty plan. `fits`: no phases, or the phases hold exactly the arriving arms. Amber lasts as long as the longest of
   the phase's arms. A phase's slots change in one tick. A junction with an arm over 63 runs as one without lights.
2. *Default plan.* For each arm, the heading at the end of its first lane (lowest `LaneKey`). Going up through the
   arms, pair an arm with the one still free whose heading is the most opposite, if the dot product on the ground is
   -0.866 or less. Read headings only for a junction that is new or whose arms changed.
3. *Starts.* D7. A junction that stayed keeps its phase and time, as now.
4. *No lights.* The slots are `Off`. A plan with phases that follows one without starts with red for all until the
   junction is empty. A plan with none that follows one with phases starts after amber and clearing.
5. *One phase* stays green. `set_plan` ends it in the next tick; today `u64::MAX` would keep the old plan.
6. *Claims.* In `decide_entries`: list as now, but out to `look_m` or near, whichever is farther. First, for each car
   that is in: claim and promise room. A body that still covers a connector claims it too; look the connector up as
   `Car::road` does. Then work out the order of D4. In a sweep by distance to the line, a car's place in the order is
   the later of its own, that of the car ahead in its lane for this junction, and its own at the junction before. Sort
   once by place, distance, id, hop. Decide each car once.
7. *What holds a car*, first that is true: `Signal` (amber or red; not at amber for a car that has given way and stands
   first), `Room`, `Behind` (the car ahead is held at this line), `Way` (a claim, or a car with no gap). A car that is
   held promises nothing and claims nothing. A held car is not decided at junctions further on.
8. *Two new fields.* `gave_way_s`: grows while a car stands held by `Way` at its first line, and is 0 again when it
   enters. `held_at`: the lane at whose end it was held in the last tick (D3, rule 4). Both go in `state_hash`.
9. *Room.* `Hold::Room` and drawing another way after 2 s stay as they are, for a car behind another one too. A car held
   by `Way` or `Behind` does not draw again.
10. *The curves.* Nine points of each connector, on the ground, as f64, in scratch that is kept; only for claims and
    near cars, and only at a junction with cars of two arms. Two lines cross or their pieces are nearer than the
    limit. Only `sqrt`. If real vehicles touch in the test, make the 3.0 m or the bend larger. Never loosen the test.
11. *`occupies`* and "green waits for an empty junction" stay. Claims make them no longer needed for safety, but a new
    green into an empty junction is quicker for everybody.
12. *Docs*, the example and the pictures.

**Tests.** In `tests/traffic.rs` unless said. The ones marked *by hand* have a control that needs a change in the code:
make it, see it fail, put it back, and say so in the PR.

| Test | Shows | Control |
|---|---|---|
| `ten_minutes_without_a_touch` | 150 cars, 16 junctions, 10 min, nobody touches. Three runs: default lights; every plan `none`; every arm of every junction green for ever | *By hand*: no claims. The second and third run must fail. This replaces today's control with the lights off |
| `drivers_of_every_kind_do_not_touch` | The same for 100 drivers, 3 to 15 m, with default lights and with none | *By hand*: `bend` is 0, or say that this alone does not fail |
| `vehicles_do_not_touch` (`traffic_vehicles.rs`) | Real boxes, with trucks, opposite arms green, and once with no lights | *By hand*: no claims |
| `a_full_town_keeps_moving` | 250 cars on `grid(4, 100)`, 20 min, default lights and none. No car stands for 240 s, and each passes 5 junctions | *By hand*: cars enter without room. It must lock |
| `a_full_street_does_not_block_the_one_that_crosses_it` | As now, and with no lights | As now: `held > 0` and the count in the street |
| `opposite_arms_are_green_together` | On `cross`: phases {0, 2}, {1, 3}; on three streets a pair and one alone; all slots of a phase change in one tick; never a slot of the other phase | A game's plan of four phases shows one arm at a time, in its order |
| `two_arms_at_once_move_more` | 40 cars on each of two opposite arms and 5 min: at least 1.4 times the cars through than with four phases of one arm | The run with four phases is the control |
| `a_turn_across_waits_for_a_gap` | One car turns across a line of ten at green. It enters after the last one near. No oncoming car goes below 0.9 of its wanted speed | The same car alone does not stop |
| `cars_behind_do_not_lock_two_turners` | Two opposite cars turn across, each with one behind that goes straight. All four are through in 20 s | *By hand*: decide a follower without its leader |
| `two_turners_that_cross_do_not_lock` | Lines 8 m from the centre: the two ways conflict, one goes and then the other, no touch | At 14 m both go at once |
| `a_long_line_does_not_shut_a_turn_out` | Oncoming traffic never ends. With lights the car is through by the end of the second amber; with none within 40 s | *By hand*: neither the amber rule nor the 20 s |
| `the_faster_road_goes_first` | No lights, 50 against 30 km/h, both arrive together: the faster one keeps its speed | With equal limits, moving the other car 5 m nearer changes who goes first |
| `a_lorry_takes_more_room` (unit test in `junctions.rs`) | D2's table: each pair at 14 m and 8 m, 4.5 m and 12 m long | The two lengths differ for straight and near turn |
| `lights_do_not_change_in_step` | `grid(20, 100)`, 400 junctions, 5 min from loading: at most 5 % change in one tick, and the same ticks in a second run | *By hand*: start with full greens. All change at once |
| `a_plan_is_kept_and_checked` | As now with `ArmSet`; none is taken, and comes and goes in a loaded junction; one phase ends for a new plan | The refused plans in the list |
| `one_arm_at_a_time_has_green` | As now, with a plan of one arm a phase set first | As now |
| `green_waits_for_an_empty_junction`, `a_lone_arm_stays_green` | As now | As now |
| `the_same_seed_gives_the_same_traffic` | As now, and with no lights; the hash has the two new fields | Another seed gives another hash |
| `traffic_alloc.rs` | No allocation in a warm minute, with default lights and with none | As now |

If 250 cars lock the town at `1bb2b25e` too, lower the number to what passes there, and tell me both numbers.

**Bench.** No new row. In `tests/bench.rs`, measured with nothing else running:
- `bench_minimal_traffic` (150 cars, 16 junctions): target 0.15 ms, limit 0.3 ms, both as now. Print how many cars were
  near and how many pairs were compared in the mean tick. Over 0.08 ms, find out why before review.
- `bench_signals` (2,025 junctions): target 0.05 ms, limit 0.1 ms. The worst tick, printed, is to be under 0.05 ms;
  today it is 0.15 ms. The tick after a chunk came, printed, may not go over 3 ms; today it is 2.1 ms.
- `bench_traffic_vehicles` and `bench_traffic_density` stay under their targets.
- `the_fixtures_do_their_work` counts green slots; it now counts junctions that have green or are changing, and says
  that every junction has changed after `TICKS` or a longer run.

**Settings.** None goes live. The 4 s, the 20 s, 3.0 m and the first green of 3 s are constants with a comment each.

**Goldens.** None.

**Done when.** The tests pass and each control by hand fails as told; the benches are under their targets; the example
runs with no lights at the middle junction; the guide and the spec say what is built.

**Review.** The Decision Maker, with the numbers of all four benches, the ratio of `two_arms_at_once_move_more`, the
longest stand of `a_full_town_keeps_moving`, what each control by hand gave, and three pictures of the example from
above: opposite arms at green with a car waiting to turn across; the same street a cycle later, to see how long the line
is; the junction without lights with cars from two streets. Keep them out of the repository.

**Not in it.** Greens that grow with the line, green waves, `force_phase` (POP-19). Congestion (POP-20). Which junction
has lights, right-before-left, stop signs (POP-21). Lane changes (POP-15). The player, people on the road and emergency
vehicles (POP-14 and dispatch). Lights for people on foot (with POP-06).

**Limits to write down.**
- A car claims its whole way through until its rear is out, so one that turns waits a little longer than a driver would.
- Claims know the traffic's own cars only. A car the game took, a parked one and the player are not seen (POP-14).
- With no lights a car does not slow down to look. It brakes only for a car that is there.
- Equal roads have no right-before-left.
- A long lorry that turns the near way takes turns with oncoming traffic.
- Where a street loads or goes with a car already at its line, the car may get another way and claims that. This is at
  the edge of what is loaded.
- In a block shorter than a car, the car stands with its tail in the junction behind it, as before. Two of these in a
  ring can lock. Do not build such blocks.

**Spec.** "Traffic": signals and junctions; what to build items 10 and 11; the API sketch; Performance budgets.

---

# Changes elsewhere, in the same package

- **Module spec.** A "Built, in review (busier junctions, POP-16)" paragraph after POP-11's; correct the POP-02
  paragraph's "one arm at a time". In the API sketch: `ArmSet`, the new `SignalPhase`, `force_phase` to POP-19 and
  `congestion` to POP-20. Lines 74 and 182 name POP-19 to POP-21. In "Traffic", the critical gap is the time the car
  needs, 4 to 7 s for a car.
- **Build spec.** In POP-02's text: "stay not live until POP-16" becomes POP-19, and its list of what is left names the
  new packages. POP-03's line on congestion names POP-20. Do not rewrite old rulings in `reviews/`.
- **`population.settings.ron`.** No change. Both actuation settings stay without `live`.
- **`docs/guide/traffic.md`, "Signals".** Opposite arms go together; how to write a plan with `ArmSet`; how to turn
  the lights off, and who then goes first. `signal_state` gives `Off` there: draw no lamp. "What is not built yet"
  loses POP-16.
- **`progress.md`.** The row of population.

New outlines, to file after POP-18 (I checked that 19 to 21 are free in `docs` and `reviews`):

```markdown
### POP-19 Lights that answer the traffic

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-16 | todo |

**Scope.** Outline, filed by `reviews/pop16-ruling.md`; expand before starting. Settled there:
- *Longer greens* (`pop.signal_actuation`, `pop.signal_actuation_queue`). At the end of a green, the flow's count of
  cars in the longest line of an arm that has green: cars within 60 m of the line, not let in, slower than half their
  wanted speed or behind one that is. At the setting's number or more, green goes on for 2 s and is asked again, up to
  twice the plan's green. The controller reads the counts of the tick before. Off: fixed times.
- *Offsets.* `SignalPlan` gets `offset_s: Option<f32>`. With one, the first phase starts when `tick` is at the offset
  in a cycle of the plan's length; a longer green takes its time from the phases after it. By default none. A helper
  gives the offsets of a green wave from places along a road and its speed, so it does not depend on what is loaded.
- *`force_phase(junction, phase, duration_s) -> Result`.* The phase that is on ends through amber and an empty
  junction, then the named phase is green for the time (up to 600 s), then the plan goes on with the one after it.
  Unknown junctions and phases are refused. It is forgotten when the junction unloads.

### POP-20 Congestion

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POP-15 | todo |

**Scope.** Outline, filed by `reviews/pop16-ruling.md`; expand before starting. `Traffic::step` writes
`LaneGraph::set_congestion`, after the cars have moved. Each lane has its turn once a second (its slot modulo the tick
rate), so no tick writes them all. The value is seconds of delay: the lane's length at the smoothed mean speed of its
cars, less its length at the limit; it is smoothed over 30 s and falls to 0 on an empty lane.
`TrafficFlow::congestion(lane)` gives 0 free to 1 jammed for the density field, which makes fewer new cars there. A
game that writes its own value for a closed street needs a way to say so. Virtual members count once they have a lane.

### POP-21 Which junctions have lights

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-16 | todo |

**Scope.** Outline, filed by `reviews/pop16-ruling.md`; expand before starting with the owners of navigation and
terrain. The road cook says for each junction: lights, main road, or equal; and for each arm its rank. This is a new
version of `.mlane` with its golden, so it needs its own ruling. Population takes its default plan from it. Also:
right before left on equal roads with the side the traffic keeps to, stop signs, and slowing down where a driver
cannot see.
```

# Approvals

- **Protected files: none.** No row in `verify/baselines/reference/euc_population.json`, `engine/layers.ron`,
  `engine/ci`, `verify/gates` or `goldens` changes. If the builder finds that one must, stop and ask, with the row.
- **Crate edges: none.** `euc_population` has `euc_nav` and `euc_math`. `euc_nav` itself is not changed.
- **`SignalPhase` changes shape**, a public type in review. Approved; nothing outside the crate uses it.
- **Two tests lose their old meaning**, approved as in the table: the control of `ten_minutes_without_a_touch`, and
  `one_arm_at_a_time_has_green`, which now sets its plan.
- The new files and the review go in `reviews/` as `pop16-ruling.md`. Status `todo` until the builder starts; `review`
  at the end; a person sets `done`.

# If it does not fit

Leave out, in this order, and file it in POP-19: the example's dark junction; `the_faster_road_goes_first` and step 2
of D4. Never leave out claims, the rule for followers, the two ways out for a car that gives way, or the lights-off
runs of the touch test: without them the package is not safe. If claims work and paired arms still lock or touch, keep
one arm a phase as the default and come back with the case.

# What I did not check

- Nothing was run. The cost, the 1.4 times, the 40 s and the 250 cars are my estimates.
- That claims plus "room" never lock the town is an argument, not a proof, where rings of full streets meet. Drawing
  another way is what opens those today. `a_full_town_keeps_moving` is there to find out.
- The model of the curves used square crosses only. Skew junctions are left to the touch tests; if one shows a touch,
  add it to the tests.
- Real vehicles cut corners by their wheelbase, not by the formula for the body. `vehicles_do_not_touch` decides.
