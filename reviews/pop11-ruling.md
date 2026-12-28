# POP-11, Density spawn manager: the full text (2026-12-28)

Decision Maker (delegated by the project owner). Read: `9ee9ce97` on `traffic`. Nothing was built or run.

**Ruling: POP-11 can start now, for vehicles, from the text below. It is one package of size M. People go to POP-06 and
hiding behind buildings to a new outline, POP-18. I approve one new baseline entry. No crate edge and no code-pin row
is needed.**

## What the code has today

| There | Not there |
|---|---|
| `DensityField`: a target for each 32 m tile round a set of sources (POP-01) | Anything that calls it, except tools and tests |
| `CapacityMap` and `DistrictMap`, filled by streamed cells (POP-10) or by hand | Lane length for a game that streams nothing |
| `PopulationProfile::pick`: an archetype by weight | Anything that calls it, except tests |
| `TrafficVehicles::come`: a car on the lane nearest to a record | A car on a lane that is already chosen |
| `leaving()`: cars that go once both ends are unseen (POP-13) | A car that leaves because there are too many |
| `lookahead_samples` in `euc_world`, for cells | A speed on `TierSource`, or any look-ahead in population |
| `pop.density_scale`, `pop.min_spawn_dist_m.vehicle` in the settings file | Code that reads them |

A tile holds about one car (32 m of street, two lanes, 10 to 20 cars a km), and a car crosses it in 2 to 3 s. So a rule
for each tile would make and remove cars all the time. The text below counts by district and only places by area.

I tried the rules in a small model (`m2.py` and `m3.py` in `/tmp/char`: points on a street grid, no engine code): 150
cars, a 100 m grid, a view 100 degrees wide with the margin, and reach 400 m. "Ahead" is the share of the wanted cars
that are in the view within 300 m.

| Source | View reaches | Ahead, no look-ahead | Ahead, 4 s |
|---|---|---|---|
| 14 m/s | 400 m | 0 % | 69 % |
| 33 m/s | 400 m | 0 % | 82 % |
| 33 m/s | 350 m | 73 % | 92 % |
| 14 m/s | 1,000 m | 1 % | 0 % |

**In every row the count round the source was right.** So the P5 row alone can pass while the driver looks at an empty
road. The gate therefore also asks for cars ahead. And a view that reaches past where cars come alive keeps the road
ahead empty, whatever we build here; the guide must say so (D5).

## Decisions: your eight questions

**D1. Vehicles only (question 1).** Nothing stands in for people. The field still gives a target for them and the tools
still show it; nobody is made to meet it. Sidewalk slots, walkers and their count come with POP-06. The accounts below
are for the cars of the traffic flow and nothing else: not parked cars, not cars the game took, not vehicles outside
the traffic table.

**D2. One source for the target (question 2).** Always `DensityField` over the world's `PopulationTables`,
`DistrictMap` and `CapacityMap`. A game with streamed cells has the last two filled by its cells. A game without them
makes a `DistrictMap` with its one district as the fallback, and calls the new `CapacityMap::set_lanes(&lanes)` once
its streets are there. The tools and the manager then agree, and a layer that closes a street also stops its cars.
Hour, weekday and weather come from the world as `pop_density` reads them: the clock, and the weather at the first
source; else noon, weekday 0, clear.
The archetype is drawn by `pick(Vehicle, …)` from the profile of the district where the car is put. One that is not in
the traffic table gets no car, and one warning for each archetype.

**D3. A made record lives exactly as long as its car (question 3).** The manager does not put records in the store and
wait. It chooses a lane and a place, asks the flow for the car, and only when it has one inserts the record and
promotes it in the same tick. When that car goes, for whatever reason, the record is removed, not made virtual.
- *Ids*: from `MADE_IDS = 1 << 48` up, counted by the resource. One that is taken is passed over. A game keeps its own
  below that. 2^48 stays exact in JSON.
- *Seed*: `agent_seed(world_seed, id)`, as for every member. Place and archetype are drawn from
  `Rng::stream(world_seed mixed with a constant, try number)`. All of it is serial, so workers change nothing.
- *Whose it is*: a new flag, `VirtualFlags::MADE` (1 << 4). The manager removes a record only if it has `MADE` and none
  of `NOTABLE`, `ON_DUTY` and `IN_INCIDENT`. **A record the game inserted never has the flag, and is never removed or
  sent home by the manager**, however full the streets are. Its live car counts towards the target.
- `mark_notable` on a made member gives it to the game for good: from then on it is a record like any other.
- Drive off and come back, and the cars are others. That is POP-D5's "regenerate", without the promise of the same ids.
  Made records are not for saving; POP-08 leaves them out.

**D4. Made cars take what is left over (question 4).** In a tick, first the game's own members, as now: people, then
traffic with its 4 tries. Then the manager, if `COMES_PER_TICK` (4, shared) and `spawns_per_tick` have room. It has 4
tries of its own, because its tries are not the dear ones: it knows the lane, so there is no search of all lanes. A
failed try leaves no record, so there is nothing to `put_off`; an area that refuses 4 times is left alone until the
next count. Cars leave through `leaving()`, so `despawns_per_tick` holds them as it holds everybody.
*Cost*: the count runs twice a second, the tries on every tick that is short of cars. 150 cars on a drive at 120 km/h
need 4 to 8 new cars a second, and 4 a tick is 240. At 2,025 junctions the count is the dear part: it walks about 8,000
lanes, and I guess 0.2 to 0.5 ms for that one tick in 30. The bench measures it there, not in a small town.

**D5. What is new about fast sources (question 5).** Today a game can put a second source without a view ahead of the
player. That brings cars, but it also makes them Active there, and nothing keeps 80 m. New:
- `TierSource::velocity_mps`. Zero is exactly as today.
- The place ahead is `pos + velocity * 4 s`, at most `minimal_m` off. 4 s is in the spec's 3 to 5 and is
  `world.lookahead_s`'s default, so the streets there are loaded. No call to `lookahead_samples`: one place is enough,
  and its 17 samples and motion models are for cells.
- Distance to a source is `min(real, max(to the place ahead, reduced_m))`. So a member near the place ahead is Minimal
  and never more, and one leaves only when it is far from both. The game's own records and people gain by this too.
- From 15 m/s, a place in front (`dot(velocity, place - source) > 0`) must be `min_spawn_ahead_m` off, 80 m. Slower, or
  behind, it is `min_spawn_m` as now.
- The field is evaluated round both places.
- No bias towards "lanes the player is likely to take", and no spawns behind buildings: POP-18.

**D6. What the error is (question 6).** `euc.population.density_error`, a gauge in permille. (The registry refuses a
name that does not begin with `euc.`, so the spec's `pop.density_error` changes.) At each count, twice a second, each
district has its live cars and its target, over the tiles of the field. Over the last 60 counts:
`error = |sum of live - sum of target| / sum of target`. The densest district is the one with the greatest target per km
of lane among those that want 10 cars or more now. With none, or before 60 counts, there is no error and the gauge is
not written. Sums, not the mean of each count's error: one car of 12 is 8 % and says nothing.
The gate for a cloud container is a plain test with no GPU and no clock, on 2.4 km of streets, at 14 and at 33 m/s. The
error must stay at or under 15 % and half the wanted cars must be ahead. The P5 soak with 400 cars stays POP-06's.

**D7. Settings and approvals (question 7).** `pop.density_scale` and `pop.min_spawn_dist_m.vehicle` become live. No
other. `pop.budget_preset` stays not live: its default asks for 800 vehicles and P4 has measured 150, so the cap is a
field of the resource, 150 unless the game says otherwise. Approvals are at the end.

**D8. Example and guide change (question 8).** Yes, both. The example stops placing 60 records by hand. The guide's "The
engine does not make them for you yet" goes, and a section on density takes its place.

---

# Replacement text for the build spec

### POP-11 Density spawn manager

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-04, POP-10, POP-13 | todo |

**Goal.** A game says how dense traffic is in each district, and the streets round the player hold that many cars: by
day and night, in rain, standing or at 120 km/h. Cars come and go out of view. The game's own members are never touched.

**Read first.** `reviews/pop11-ruling.md`. In `euc_population`: `src/density.rs`, `src/capacity.rs`, `src/profile.rs`,
`src/traffic_vehicles.rs`, `src/tiers.rs`, `src/plugin.rs`, `density_inputs` in `src/agent_surface.rs`.
`VehicleLodStats::publish` in `euc_vehicles/src/lod.rs`, for the shape of the metrics.

**Change.**

| File | Change |
|---|---|
| `euc_population` `src/traffic_density.rs` (new) | `TrafficDensity`: the count, what to make and where, who goes, the error. |
| `euc_population` `src/traffic_vehicles.rs` | `come` in two parts; a car that is to leave; `leaving` lists it. |
| `euc_population` `src/tiers.rs` | `velocity_mps`; the place ahead; `min_spawn_ahead_m`. The comment on occlusion names POP-18. |
| `euc_population` `src/plugin.rs` | The manager's turn in the tick; made records go; `density_scale`; two settings. |
| `euc_population` `src/capacity.rs`, `src/density.rs`, `src/agent.rs` | `set_lanes`; `DensityInputs::of_world`; `MADE`, `MADE_IDS`. |
| `euc_population` `src/agent_surface.rs` | Uses `of_world`, with its pins on top. Its sources have velocity zero. |
| `euc_population` `src/lib.rs`, `Cargo.toml`, `AGENT.md` | Exports; `euc_diagnostics` (layer 0, no row). |
| `euc_nav` `src/lane.rs` | `Lane::bounds()`: the middle and reach it already keeps. |
| `euc_population` `tests/traffic_density.rs` (new), `tests/support/*`, `tests/bench.rs` | Below. |
| Everywhere a `TierSource` is written out (tests, the example, `euc_client/tests/population_tiers.rs`) | The new field. |
| `euc_client` `examples/traffic.rs`, `docs/guide/traffic.md` | Step 9. |
| `population.settings.ron` | `live: true` on two keys; the comment at the top. |
| `verify/baselines/reference/euc_population.json` (protected) | One entry, by `budgets-sync --write`. |

**API.**

```rust
// euc_nav
impl Lane {
    /// The middle of the box round the lane, and the furthest a point of it is from there.
    pub fn bounds(&self) -> (WorldPos, f32);
}

// euc_population
pub struct TierSource {
    pub pos: WorldPos,
    pub view: Option<ViewCone>,
    /// How it moves. Members come alive round where it will be in 4 s too. Zero for one that stands.
    pub velocity_mps: Vec3,
}

pub struct TierRules {
    /* as before */
    /// `pop.min_spawn_dist_m.vehicle`: as `min_spawn_m`, in front of a source at 15 m/s or more. 80.
    pub min_spawn_ahead_m: f64,
}

pub struct PopulationConfig { /* as before */ pub density_scale: f32 /* pop.density_scale, 1 */ }
pub struct PopulationTiers { pub rules: TierRules, pub density_scale: f32, /* planner */ }

impl VirtualFlags {
    /// Made by `TrafficDensity`; its record goes when its car does, unless it is notable.
    pub const MADE: u8 = 1 << 4;
}
/// Made members are numbered from here. A game's own ids stay below.
pub const MADE_IDS: u64 = 1 << 48;

impl CapacityMap {
    /// Sets the capacity of every cell these lanes touch, from their lengths: for a game whose cells do not
    /// bring it. Car and bus lanes, and sidewalks, as `LaneChunk::tile_capacity` counts them.
    pub fn set_lanes(&mut self, lanes: &LaneGraph) -> Result<(), PopulationError>;
}

impl DensityInputs {
    /// The world's hour, weekday and weather at `pos`; noon, 0 and clear for what it does not have.
    pub fn of_world(world: &World, pos: WorldPos, scale: f32) -> Self;
}

/// Makes traffic to meet the density of the districts. A resource. Needs `TrafficVehicles`, `PopulationTables`,
/// `DistrictMap` and `CapacityMap` in the world, and does nothing without them.
#[derive(Clone, Debug)]
pub struct TrafficDensity {
    /// The most cars it asks for round all sources together. Where the districts want more, all get the same share.
    pub max_cars: u32, // 150
    /* seed, next id, tries, field, areas, slots, 60 counts */
}
impl TrafficDensity {
    pub fn new(world_seed: u64) -> Self;
    /// The field of the last count.
    pub fn field(&self) -> &DensityField;
    pub fn stats(&self) -> TrafficDensityStats;
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TrafficDensityStats {
    /// Cars wanted and there at the last count.
    pub target: f32,
    pub live: u32,
    /// Cars missing at the last count in areas with no hidden place to put one.
    pub short_in_view: u32,
    /// Of the densest district, over 30 s; 0.1 is 10 %.
    pub density_error: Option<f32>,
}
impl TrafficDensityStats { pub fn publish(&self, metrics: &Metrics); }
/// `euc.population.density_error` (permille), `traffic_target`, `traffic_live`, `traffic_short_in_view`.
pub const POPULATION_METRICS: [MetricDesc; 4];

pub struct PopulationStats {
    /* as before */
    /// Traffic members made this tick, and made ones whose record went.
    pub made: u32,
    pub unmade: u32,
}
```

**Steps.**

1. **Sources that move.** The three rules of D5, in `nearest` and `unseen`, so that the planner, `come` and the manager
   all use them. The planner also takes candidates from the cells round the place ahead. A velocity that is not finite
   is zero. With every velocity zero, each plan is the one it was.
2. **`come` in two parts.** One finds the lane near a record. The other takes a lane and `s_m`, and does all the
   rest: length, a way on, both ends unseen, speed, room, path. The first calls the second.
3. **`set_lanes`.** Cut each lane in pieces of 1 m at most, each counted in the tile its middle is in. Sidewalk is
   capped at the tile's ground. Cells that no lane touches keep what they have.
4. **The count**, on the first tick and then each half second (`tick_hz / 2`), after the plan:
   1. Update the field. Sources: every `TierSource` and its place ahead, radius `minimal_m`. Scale:
      `PopulationTiers::density_scale`.
   2. A tile's district is the one at its middle, and its area is that district and its leaf cell. An area's target is
      the sum of its tiles, and at most 40 cars a km of its lanes: a street fuller than that stands still (POP-02).
      Then, if all targets together are over `max_cars`, multiply every one by `max_cars / sum`.
   3. Count the flow's cars by the tile their front is in. Outside the field, or in a district the tables do not
      know, a car counts nowhere.
   4. Write each district's two numbers to the ring of 60, and work out the error (D6).
   5. Take back every "is to leave" mark. A district with more cars than 1.1 times its target, rounded up, marks as many
      as bring it down to its target: made ones only (D3), nose unseen now, from the area with the most too many
      first, in it the farthest first, then by id.
   6. For the districts that are short, list the slots: every 16 m on each car lane that has a way on and is near
      enough by `bounds()`, where the tile is in the field, the tier there would not be Virtual, and `unseen` holds.
      Sort by area, lane and place.
5. **The turn**, each tick, after the game's own traffic (D4). Up to 4 tries, while `COMES_PER_TICK` and
   `spawns_per_tick` have room. For each:
   - take the districts with `live + 0.5 <= target`, and in them the areas with slots that are short
     of cars. First come areas a moving source heads for: more than 3/4 of `minimal_m` from it and within 45
     degrees of its way. Among equals, the one that is shortest of cars, then by district and cell;
   - draw a slot of the area, up to 8 m forward or back, an archetype, and take the next free id;
   - call the second part of `come`. If it gives a car: insert the record, promote it at the tier its distance gives,
     and count it in. If not, count a refusal; at 4 the area is out until the next count.

   A made record dwells where it is until `u64::MAX`, so the game's planner is never asked about it.
6. **The end.** Where the plan demotes a made member that is not notable (D3), remove the record after the hook is
   queued, and count it in `unmade`. A live member whose entity is gone is removed already; count it too if it was made.
7. **`population_tick`** without lanes makes nobody and counts nothing.
8. **The bench**, then the spec's row, then `budgets-sync --write`.
9. **Example and guide.** The example drops its records: one district, 30 cars a km all day, `set_lanes`,
   `TrafficDensity::new(7)` with `max_cars` 60. The view stays off for the first 5 s. The guide: the four resources in
   one block; a game with cells and one without; its own members beside the made ones; "keep a car: `mark_notable`";
   the velocity; and, in bold, that a view that reaches past `pop.tier_distances_m.minimal`, or past the loaded
   streets, leaves the road ahead empty: use 350 m, or read `traffic_short_in_view`.

The vectors of the count are kept from one to the next. Making a car allocates, as it did.

**Tests.** In `euc_population/tests/traffic_density.rs` unless said, ticked in full, in the world of
`tests/support/town.rs`. The long town has 25 by 11 junctions, 100 m apart, with 5 cars a km in a middle band of 500 m
and 2 beside it.

| Test | Shows | Control |
|---|---|---|
| `the_density_holds_on_a_drive` | **The gate.** 2.2 km along the band at 14 and at 33 m/s, a view of 400 m, 20 s to fill without a view. From the first full window on, `density_error` is 0.15 or less. The mean share of the wanted cars in the view within 300 m is 0.5 or more. No box comes or goes in view, or nearer than 25 m, or than 80 m in front at 33 m/s. | The same drive with velocity zero has under 0.2 ahead, and `short_in_view` is above 0. *By hand*: leave `unseen` out of the slots and of `come`, and cars come in view. |
| `a_dense_district_stays_dense` | A source stands 5 minutes where 8 cars a km meet 2. In the last 3 minutes the dense side is within 15 %. | *By hand*: one account for all districts. |
| `the_games_members_stay` | 40 of the game's records near by, then density 0 for 2 minutes: all 40 ids are in the store and their cars drive. Made cars beside them are gone. With 40 of 50 wanted, 10 are made. | The made ones going is the control. *By hand*: leave `MADE` out of step 4.5. |
| `a_made_record_goes_with_its_car` | At every tick the made records in the store are the made cars alive. Drive 2 km off: none is left but the one marked notable, which comes alive again on the way back with its id and seed. | The notable one. |
| `less_density_empties_out_of_view` | Scale 1 to 0.3: within a minute the count is right, and nobody went in view. A seen car drives on. | At scale 1 for that minute, few go. |
| `hour_and_mix` | Hourly multipliers of 1 and 0.2: the count follows the clock. Over 200 cars, a mix of 3 to 1 comes out within 0.65 to 0.85, and each district has its own. An archetype without a model gives no car. | Two districts with their profiles changed over. |
| `streets_are_never_packed` | The grid of 16 junctions, 1,000 a km wanted and `max_cars` 1,000: no more than 44 a km after 5 minutes, and at least a fifth of them move. With `max_cars` 30, no more than 33. | *By hand*: no limit of 40. |
| `the_same_seed_the_same_cars` | 0 and 3 workers, 2 minutes of the drive: the same store hash, flow hash and ids. | Another seed differs. |
| `an_id_that_is_taken` | The game holds `MADE_IDS` and the one after: both keep their records, and cars are made. | |
| `nobody_is_made_unasked` | Without `TrafficDensity`, or without one of the four other resources, nobody is made. A density of people makes nobody. | With all five, cars. |
| `lanes_give_their_length` (`tests/density.rs`) | `set_lanes`: the tiles' sum is the car lanes' length within 0.1 %, a lane across two tiles is split where it crosses, a bike lane adds nothing. | *By hand*: count each lane in the tile it starts in. |
| `a_moving_source_reaches_ahead` (`src/tiers.rs`) | A member 480 m ahead of 33 m/s comes alive as Minimal, stays, and 480 m behind does not come. At 300 m/s the place ahead is 400 m off. At 33 m/s, 60 m in front is refused and 60 m behind is not; at 14 m/s neither is. | Velocity zero gives the old plan. |
| `settings_reach_the_rules` (`src/plugin.rs`) | Both keys; out of range is refused. | The defaults. |

The tests of POP-04 and POP-13 pass with velocity zero and no other change.

**Bench.** `bench_traffic_density` in `tests/bench.rs`, in ms a tick: the 45 by 45 grid of `bench_signals` and the
vehicles, 40 registered types and `Paint` hook of `bench_traffic_vehicles`. The source goes to and fro along a middle
street at 33 m/s with a view of 350 m, and the density wants 150 cars. Fill it, then time 1,000 calls of
`population_tick_on_lanes` a sample. Print the worst tick and how many cars were made. The plain fixture check: over
120 live, and cars are made and go on the drive. Target 0.5 ms, hard limit 1 ms. If the worst tick is over 1 ms, tell me
before review: the count would then be spread over ticks.

New row in the spec's budgets:

```markdown
| Traffic made to the density on a drive at 120 km/h, 150 vehicles, 2k junctions | ≤ 0.5 ms | — | 1 ms | `bench_traffic_density` |
```

**Settings.** `pop.density_scale` and `pop.min_spawn_dist_m.vehicle` get `live: true`. The 4 s, 15 m/s, 16 m, 40 a km,
half second, 1.1 and 4 tries are constants beside the code.

**Goldens.** None.

**Done when.** The tests pass and every control by hand fails as told; the bench is under its target; the example fills
its streets by itself; the affected pre-merge check, `check-server`, `check-code-pins` and `check-feature-tests` pass.

**Review.** The Decision Maker, with the numbers of the gate at both speeds: worst error, mean and worst share ahead,
cars made and gone. Person check: the example as in POP-13; look for streets that fill, and nothing that
appears or vanishes in the picture.

**Not in it.** People (POP-06). Places hidden by buildings, and lanes the player is likely to take (POP-18). Parked cars
(POP-17). Wanted, event and override terms (POP-07, POP-08). `SpawnBudget`, its presets and a scale that follows the
frame time. Drivers by district: `DistrictRules::driver` stays unread by traffic. The same car again when the player
comes back. Virtual traffic away from the player. A heatmap on the screen, or a new `pop_*` tool.

**Limits to write down.**

- The count can be right while the road in view is short: cars reach a view only from outside it. `short_in_view` says
  so. A player who stands and looks one way sees about what drives in.
- A view that reaches past 400 m, or past the streets that are loaded (384 m and the look-ahead), keeps the road ahead
  empty. POP-18 helps in a city; on an open plain nothing does but a shorter view.
- Bus lanes count towards the target, and cars do not use them.
- A road through a district with no density loses its cars out of view.
- Districts are counted over all players together. Two far apart in one district share its account.
- `pop_set_clock` pins what the tools read, not what the manager reads.
- After a load the streets fill afresh, with other cars.

**Spec.** What to build items 4 and 5; "Density and spawning"; "Data flow per tick"; Performance budgets.

---

# Changes elsewhere, in the same package

| Where | Change |
|---|---|
| POP-06's outline | Add: "Makes people to the density field's target with POP-11's accounts: sidewalk nodes as slots, `MADE` records." |
| POP-08's outline | Add: "Leaves `MADE` records out of saves." |
| POP-17's outline | Add: "Parked cars are not in POP-11's count; a car that parks leaves the flow." |
| New outline, after POP-17 | POP-18, below. |
| Module spec | Implementation status; "Density and spawning": count by district, place by area; the error's row names `euc.population.density_error` and its definition; the new budget row. Leave its Open question alone. |
| `docs/guide/README.md`, the `make-a-game` skill | Only where they say that a game must make its own traffic records. |
| `progress.md`, the build spec's opening paragraphs | Population's row. The package goes to `review`, not `done`. |

```markdown
### POP-18 Spawns hidden by buildings

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-11 | todo |

**Scope.** Outline, filed by `reviews/pop11-ruling.md`; expand before starting. A place inside the view that a building
hides counts as unseen: visibility bits per tile in `.mpopcap` (POP-10 left them out), else one ray. Settle who casts
it, for population has no edge to physics outside tests. Then lanes the player is likely to take come first.
```

# Approvals

| Protected file | Answer |
|---|---|
| `verify/baselines/reference/euc_population.json` | **Approved**: one new entry, `euc_population::bench_traffic_density`, target 0.0005 s, hard limit 0.001 s, written by `budgets-sync --write` from the row above. The four that are there do not change. |
| `engine/layers.ron` | **Not needed, not approved.** `euc_diagnostics` is layer 0; `euc_world`, `euc_weather`, `euc_nav` and `euc_vehicles` have their rows. |
| `engine/ci/code-pins/allow.ron` | **Not needed, not approved.** The resource keeps data only: no closure, no trait object. |
| `verify/gates`, `goldens`, `engine/supply-chain`, `agents/*` | **Not needed, not approved.** If a check asks for a change there, stop and ask. |

`TierSource` and `PopulationTiers` get a public field, and so does `TierRules`. A game that writes a `TierSource` out in
full must add one line. That is accepted: a source without a speed would be a silent empty road. Say it in the pull
request.

# If it does not fit

Split off step 9 (example and guide) as its own package. Do not split the look-ahead from the rest: without it the
gate's drive has nobody ahead. If the share ahead is under 0.5 with everything built, do not lower it: send me the
numbers for both speeds and where the tries fail.

# What I did not check

- I built and ran nothing. 15 % and 0.5 rest on my model, whose cars are points that do not queue. The real town
  has signals, so cars are slower and stand in rows; I ran the 400 m rows with cars at 9 and at 5 m/s to allow for it.
- The costs are guesses. The flow's `insert` looks at every car, and the count at every lane.
- Whether 40 a km still moves on the test grid. POP-02 ran 150 cars on 16 junctions; the test measures it.
- A game's own hooks at 4 to 8 cars a second on a fast drive. `spawned` runs for each.
