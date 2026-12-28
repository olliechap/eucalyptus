# The next two packages: WTHR-06, then GAME-79 (2026-12-28)

Decision Maker (delegated by the project owner). Read: `c008dd45` on `collider-field`. Nothing was built or run.

**Ruling: build WTHR-06 first and GAME-79 second. WTHR-06 becomes size M: the server's weather, clock, fronts,
overrides and wetness reach every client, late joiners included, by sending each region's chain and not its look.
GAME-79 stays size M: a game with no network records itself with a recorder that only reads the game, and never with
the server side of the networking plugins.** Neither needs an `engine/layers.ron` edit, a new crate, a third-party
crate or a new setting.

## The choice

Every candidate can start: what each depends on is built on this branch.

| Candidate | Depends on | Picked |
|---|---|---|
| WTHR-06 | WTHR-04, REPL-02: both `done` | First |
| GAME-79 | GAME-77: `review`; under it GAME-75 `review`, REPL-27 `done` | Second |
| GAME-64 | GAME-17: `review` | No |
| NARR-10 | NARR-09: `review` | No |
| TERR-38 | TERR-06: `done` | No |
| POP-02 | POP-01, NAV-06, VEH-09: all `done` | No |

- **WTHR-06 first** because without it a networked game with weather is wrong, not just poorer. Two machines that
  started their grids at different times have different weather for ever, and fog is gameplay state.
- **GAME-79 second** because the viewer, the photo camera and the race are built, and a race against bots cannot use
  them. After WTHR-06 a recording can hold the weather too.
- **Not GAME-64:** it helps agents that build games, not players, and `gameplay.run_scenario` covers part of it now.
- **Not NARR-10:** it serves only games with missions and phones, and needs UI choices to be settled first.
- **Not TERR-38:** marks already show for a while. Keeping them for ever is a finer look, and costs renderer work.
- **Not POP-02:** it is the biggest gain of the four, but as written it is several packages. It needs its own ruling to
  split it (car following and signals; lane changes; parking) and to settle how its budget rows are read. Do that
  before anybody starts it. It is my suggestion for the package after these two.

---

# WTHR-06

## Findings that shape it

- **A region is a chain with a memory.** `WeatherGrid::decide` draws from the seed, the region's id, its count of
  decisions, the time the decision was due and the weather it was in. It does not use the time of the update. So two
  grids with one chain state go on alike for ever, even when their clocks are a little apart.
- **`start` draws from the time the grid started.** A client that joins later draws another first weather and never
  meets the server's. Equal seeds do not help.
- **Four things break a chain from outside:** `start`, `set_region`, a holding override (the decision waits), and its
  pop (the decision is due at once).
- **The spec's wire form cannot do the job.** It sends a region's look, from which a client cannot go on. It has no
  front lifetime, only one override, by preset, and no pause. It calls wetness a function of replicated state, which
  WTHR-07 found to be untrue.
- **Replication has no replicated resource.** It replicates components. `euc_narrative`'s journal shows the way: an
  entity of a global class, kept by a system on the server and read by one on the client.
- **A component on the `event` stream is sent whole when it changes,** and a late joiner gets it with the spawn.
- **The registry's schema hash already refuses a client of another build,** so the wire needs no version of its own.
- `euc_weather` and `euc_replication` are both layer 3. `euc_gameplay_net` is layer 4, already links replication, and
  holds the other mirrors.

## Decisions

**D1. Send the chain.** A client gets a region's chain and evolves it itself. On a quiet second nothing about it has to
be sent.

**D2. Three components, on entities of one global class.** The clock, on the `snapshot` stream. Fronts and overrides
together, on `event`. Regions, eight to an entity, on `event`, each with its wetness.

**D3. A region is sent when something other than time changed it, and in turn.** `env.snapshot_hz` times a second the
server rewrites the clock and the next eight regions. That carries wetness, and it heals any drift: at 256 regions
each is renewed every 32 seconds. A change by hand goes at once.

**D4. A led grid never draws a first weather.** Until the server's chain arrives it is clear. A jump of the clock moves
its time only.

**D5. Both ends must have the same grid.** A fingerprint of the grid's layout, seed, climate and calendar goes along.
When it differs the client follows the clock only and says so once. It never shows wrong weather as if it were right.

**D6. Wetness is sent** as the five coarse numbers. A client takes them when it joins, and later only when they differ
visibly, because `set_region` starts the exposure classes again.

**D7. It lives in `euc_gameplay_net`.** `euc_weather` gets the few functions that read and write a chain, and no
network code. The dependency goes down a layer, so `engine/layers.ron` stays as it is.

**D8. This ruling is the second review that the spec asks for** before its wire form may change. The text of the spec
is replaced as under Changes elsewhere.

## Replacement text for the build spec

### WTHR-06 The server's weather on every client

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WTHR-04, WTHR-07, REPL-02 | todo |

**Goal.** Everybody in a networked game is under the same sky: the same time, rain, fog, fronts and wet ground, for
those who join late too.

**Read first.** `reviews/next2-ruling.md`; `euc_weather`'s `src/grid.rs`, `src/front.rs`, `src/wetness.rs` and
`src/plugin.rs`; `euc_narrative`'s `src/net.rs`, the pattern; `euc_gameplay_net`'s `src/harness.rs`.

**Change.**

| File | Change |
|---|---|
| `euc_weather` `src/grid.rs`, `src/lib.rs` | The chain in public form, the led grid, what was touched. |
| `euc_gameplay_net` `src/weather.rs` (new), `src/lib.rs`, `Cargo.toml` | The components, `NetWeatherPlugin`, the status. |
| `euc_gameplay_net` `tests/weather.rs`, `tests/weather_alloc.rs` (new) | Below. |
| Docs | Below, under Changes elsewhere. |

**API.**

```rust
// euc_weather

/// A region's weather without what the climate adds. Today's private `Look`.
pub struct WeatherLook { /* the fields of `Look`, public */ }

/// All that another grid needs to go on with a region as this one will.
pub struct RegionChain {
    pub from: WeatherLook,
    pub to: WeatherLook,
    pub ramp_start_s: f64,
    pub ramp_len_s: f32,
    pub next_decision_s: f64,
    pub decisions: u64,
}

/// A front as another grid has to have it, at the grid's time.
pub struct FrontState { pub id: FrontId, pub front: WeatherFront, pub entered: bool }

impl WeatherGrid {
    /// Of what two grids must share to go on alike: layout, seed, transition times, climate, calendar.
    pub fn fingerprint(&self) -> u64;
    pub fn region_chain(&self, id: RegionId) -> Option<RegionChain>;
    /// Regions whose chain something other than time changed since the last call, ascending.
    pub fn take_touched(&mut self, out: &mut Vec<RegionId>);
    /// Changes whenever a front or an override comes or goes.
    pub fn authored_revision(&self) -> u64;
    pub fn front_states(&self) -> impl Iterator<Item = FrontState> + '_;

    /// Another grid leads this one: it draws no first weather and drops no front by itself.
    pub fn set_led(&mut self, led: bool);
    /// False for an id outside the grid, or a chain with a number that is not finite.
    pub fn set_region_chain(&mut self, id: RegionId, chain: RegionChain) -> bool;
    /// Replaces the fronts with these as they were at `at_s`, moved on to the grid's time.
    pub fn set_fronts(&mut self, at_s: f64, fronts: &[FrontState]);
    pub fn set_overrides(&mut self, overrides: &[(OverrideId, WeatherOverride)]);
}

// euc_gameplay_net

pub struct NetWeatherPlugin { pub side: NetSide }

impl NetWeatherPlugin {
    pub fn register_replication(builder: &mut ReplicationRegistryBuilder) -> Result<(), RegistryError>;
    /// `snapshot_hz` is the game's `env.snapshot_hz`. The server side makes its entities here.
    pub fn install(&self, world: &mut World, registry: &ReplicationRegistry, snapshot_hz: u32);
}

/// How a client stands to the server's weather. A resource.
pub enum WeatherSync { Waiting, Following, ClockOnly, OtherGrid }
```

**The wire.** Numbers that a chain depends on go as their raw 64 or 32 bits, never rounded.

| Component | Stream | Holds |
|---|---|---|
| `NetWeatherClock` | `snapshot` | `game_seconds`, `time_scale`, `paused` |
| `NetWeatherAuthored` | `event` | The fingerprint; `at_s`; up to 32 fronts; up to 16 overrides |
| `NetWeatherRegions` | `event` | The first region's id; up to 8 chains; a wetness for each, if the server has it |

- **A look** is its kind and intensity, with one bit that says it is exactly `of_kind` of them. Otherwise every field.
- **A chain at rest** (its ramp is over) is one look, the next decision and the count. The ramp is left out.
- **A front** has its centre as two `f32`, speed, radius, age, lifetime, `entered` and id. Its profile goes only when it
  is not its kind's own.
- **An override** has its rank, region, state, `hold` and id. Over 16, the lowest ranks stay behind, warned about once.
- **Wetness** is four bytes for the shares and a `u16` for the snow's depth.

**Steps.**

1. **The grid.** Make `Look` public as `WeatherLook`. Mark a region touched in `start`, `set_region` and
   `pop_override`, and never in `decide`. Raise the revision when a front or an override comes or goes, also when
   `move_fronts` drops one. No draw, order or number of the simulation changes.
2. **The led grid.** `update` moves the time, takes the decisions that are due, and never calls `start`. Past
   `CATCH_UP_LIMIT_S`, or on a jump back past the tolerance, it only moves the time. `set_region_chain` puts the
   region in the schedule and takes it off the parked list. `set_overrides` frees no parked region: its chain comes
   from the server.
3. **The server's system,** after the weather's tick. It rewrites the regions that were touched, and the authored part
   when the revision moved. By `env.snapshot_hz` it writes the clock and the next eight regions. A changed scale,
   pause, or jump of the clock is written in the same tick. It writes nothing on other ticks.
4. **The client's system.** The authored part and the regions are applied when their component changed, or its entity
   is new. The clock takes scale and pause at once. A clock that is off by up to a quarter of a second of real time is
   left alone. Up to five seconds off, it is brought in over two seconds and never runs backwards. Beyond that, and at
   the first message, it is set.
5. **Wetness.** Taken at a region's first message. Later only when a share is off by more than 0.1 or the snow by more
   than 5 cm.
6. **A world without a grid** sends the clock alone, and its client is at `ClockOnly`. One that gets its grid later
   starts then.
7. **A replay** needs nothing more: the player gives the same components. A seek makes the entities anew, which step 4
   treats as a first message.
8. The bench and the docs.

**Tests** (each control must fail if the rule is taken out).

| Test | Shows | Control |
|---|---|---|
| `a_late_joiner_has_the_servers_weather` | Joined after 6 game days of 256 regions: every kind, count and next decision equal bit for bit then and 2 days on; looks within 1e-5 | A client that is not led has other weather |
| `regions_go_on_alike_without_messages` | With the turn stopped, a client stays equal for 100 decisions a region | Chains sent as looks |
| `what_is_set_by_hand_arrives` | `set_region`, a front, an override of each rank, a hold and its pop, under 5% loss | No touch at the pop |
| `a_joiner_under_a_hold_waits_with_it` | The region's decision comes at the pop, on both | The parked region freed by the client |
| `fronts_agree` | Centre within 0.1 m, age and end alike, for one that joined half way through its life | `entered` left out |
| `the_clock_follows` | Scale, pause, a jump on and back; drift brought in without a step back | Set at each message |
| `wet_ground_is_wet_for_a_joiner` | After an hour of rain, within 0.02; afterwards the classes are not started again | Nothing sent |
| `another_grid_is_not_followed` | Another seed, climate or size: `OtherGrid`, one warning, the clock still followed | No fingerprint |
| `a_quiet_second_is_small` | The three components' bytes for 256 regions: at most 200; with 32 fronts at most 2 KB a message | Ramps always sent |
| `no_bytes_can_break_it` | 100,000 damaged messages: an error or a finite grid, no panic | |
| `nothing_is_allocated_in_a_quiet_tick` | Both sides, once warm | |
| `a_replay_has_the_weather` | Played and after a seek: equal to the server at that tick | |

The WTHR tests that pin the simulation's numbers must pass unchanged.

**Bench.** `bench_snapshot`, the row that is waiting: writing and encoding 64 touched regions and 8 fronts. Target
0.05 ms, limit 0.10. Print as well the client's time to join with 256 and with 10,240 regions, without recording it.
If the join with 10,240 takes over 5 ms, spread the first messages over ticks. Do not skip decisions.

**Settings.** `env.snapshot_hz` is read now: `live: true`. **Goldens.** None changes, except replication's own if the
tests' registry gains the components; keep them out of it.

**Done when.** The tests pass, `bench_snapshot` is under its limit in release, and `cargo run -p xtask -- ci
--affected --test-jobs 4` passes.

**Review.** Look above all at step 2 and the pop of a hold; that no simulated number moved; that a tick with no news
writes no component.

**Not in it.** `LightningStrike`; `env.competitive_lock`; presets as assets; the shelter map and the clipmap, which
each machine makes itself; wind, which follows from the clock and the grid; weather by interest:
everyone gets all of it.

**Spec.** Item 14; "Networking and determinism"; task slicing step 6.

## Changes elsewhere for WTHR-06

- `modules/world/time-weather.md`: replace the wire form, `EnvironmentSnapshot`, `RegionDelta` and `FrontNet` with the
  table above. "Wind and wetness are not sent" becomes wind only. The accepted layout is changed by this ruling:
  link it. `test_snapshot_size` becomes `a_quiet_second_is_small`. A region's correction is not blended over 10 s:
  chains agree, so there is nothing to blend. Update **Implementation status** and the **Missing** line in the build
  spec, and WTHR-07's note that left the question open.
- `env.snapshot`, the agent tool, stays unbuilt. Say so where it is listed.
- `docs/guide/time.md`: a short section, "Weather in a networked game". `docs/what-to-use.md`, `progress.md`,
  `AGENT.md`.

---

# GAME-79

## Findings that shape it

- **Making the game's world a server changes the game.** `GameplayNetPlugin::install` for the server strips root motion
  from networked pawns, takes away the animation LOD viewer and marks the world as networked. `make_networked` adds an
  `AimRig`. `make_networked_vehicle` adds `NetworkedSeats`, which `euc_gameplay`'s seats read.
  `NetVehiclePlugin` writes the driving rules and marks hulls. The outline's first idea therefore breaks its own rule.
- **The mirrors themselves are harmless.** Nothing in `euc_gameplay`, `euc_vehicles` or `euc_physics` reads `NetPawn`,
  `NetVehicle`, `NetReplicate` or `NetId`.
- **The viewer needs little:** each pawn's place, motion, aim and seat; each vehicle's place, model, damage and what it
  shows. Not the wheels' exact state or the rules, which are for prediction.
- **`ReplicationServer::send` records with no clients,** after its gather. It wants an `Endpoint`. A loopback one that
  nobody polls does; the viewer's playback already has one like it.
- **`ReplicationPlugin` sends once a frame.** A game at 30 frames a second with 60 ticks would lose every other tick,
  and a file plays one recorded tick for each of the world's. Recording belongs in `Tick`.
- **The writer has a thread.** The tick only encodes. A browser build cannot start that thread.
- **A jump** is marked for players by netcode's `NetTeleport`. A game without a network marks it by
  `PreviousTransform::snap`, and only when it draws between ticks.
- **The mirrors have a reach,** the same as in a networked game: a pawn on foot within 1,024 m of the origin, a vehicle
  within 8,192 m. Past it they stand at the edge. Whoever sits in a vehicle is placed by it.

## Decisions

**D1. A recorder, not a server.** One system copies the game's state into the mirrors after everything else in the tick.
It reads the game and writes only components that the game never reads. No system of the game is added, moved or
taken away.

**D2. In the game's own world,** not in a second one. A game's own replicated components, such as a car's number, are
recorded as they are, by the same registration as in a networked game.

**D3. The game says who is recorded,** with one call for each pawn or vehicle, as in a networked game. A crowd in the
distance then costs nothing.

**D4. Every tick is recorded,** at the end of `Tick`, and nothing runs while no recording does.

**D5. A jump is found, not asked for.** The recorder stamps one when the entity was snapped, or moved in a tick 2 m
further than twice its speed allows. So a respawn is cut in every game.

**D6. One recorder a world,** kept from the first recording on. A second replication server would fight it over `NetId`.

## Replacement text for the build spec

### GAME-79 Recording without a server

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-77, REPL-09 | todo |

**Goal.** A race against bots, or any match with no network, can be watched again with `ReplayViewer`. The game plays
exactly as it would without the recording.

**Read first.** `reviews/next2-ruling.md`, `reviews/game77-ruling.md`, `docs/guide/replays.md`; `euc_replication`'s
`src/server/record.rs` and `src/plugin.rs`; `euc_gameplay_net`'s `publish_rigs` and `publish_mirrors` in
`src/plugin.rs`, `publish` in `src/vehicle.rs`, `sync_pawn` in `src/ride.rs`; `euc_gameplay_replay`'s `tests/scene`.

**Change.**

| File | Change |
|---|---|
| `euc_replication` `src/recorder.rs` (new), `src/lib.rs` | `ReplicationRecorder` and `RecorderPlugin`. |
| `euc_gameplay_net` `src/session_record.rs` (new), `src/lib.rs` | `SessionRecordPlugin`, `record_pawn`, `record_vehicle`. |
| `euc_gameplay_net` `src/plugin.rs`, `src/vehicle.rs`, `src/ride.rs` | What both use is made shared; no behaviour changes. |
| `euc_gameplay_replay` `tests/session.rs` (new) | The tests that watch. |
| `euc_gameplay_net` `tests/session_record.rs`, `tests/bench_session_record.rs` (new) | The others, below. |
| Docs | Below, under Changes elsewhere. |

**API.**

```rust
// euc_replication

/// Records a world that has no network. Nothing is sent and nobody can connect.
pub struct ReplicationRecorder { /* a ReplicationServer, and an endpoint that nobody polls */ }

impl ReplicationRecorder {
    pub fn new(registry: Arc<ReplicationRegistry>, config: &ReplicationConfig) -> Result<Self, ReplicationError>;
    /// As [`ReplicationServer::start_replay`]. The file begins with the next tick.
    pub fn start(&mut self, desc: ReplayDesc, out: ReplayOut) -> Result<(), ReplicationError>;
    /// The world as it stands at the end of `tick`. Does nothing while no recording runs.
    pub fn record(&mut self, world: &mut World, tick: u64) -> Result<(), ReplicationError>;
    // is_recording, status and finish: as the server's.
}

/// Records at the end of every `Tick`, and finishes the file when the app exits.
pub struct RecorderPlugin { /* the world, the recorder */ }

impl RecorderPlugin {
    pub fn new(world: Arc<Mutex<World>>, recorder: ReplicationRecorder) -> Self;
    pub fn recorder(&self) -> Arc<Mutex<ReplicationRecorder>>;
}

// euc_gameplay_net

/// Lets a game without a network be recorded. It changes nothing that the game reads.
pub struct SessionRecordPlugin;

impl SessionRecordPlugin {
    /// The same registration as a networked game's, vehicles included, so the viewer's world needs no other.
    pub fn register_replication(builder: &mut ReplicationRegistryBuilder) -> Result<(), RegistryError>;
    /// Refused in a world that has `GameplayNetPlugin`: its server records by itself.
    pub fn install(&self, world: &mut World) -> Result<(), SessionRecordError>;
}

/// From now on `pawn` is in what is recorded. `None` for an entity that is no pawn.
pub fn record_pawn(world: &mut World, pawn: Entity, class: NetClass) -> Option<()>;
pub fn record_vehicle(world: &mut World, vehicle: Entity, class: NetClass) -> Option<()>;
/// Takes it out again. In the file it is gone from here on.
pub fn stop_recording(world: &mut World, entity: Entity);
```

**Steps.**

1. **The recorder.** `ReplicationRecorder` makes a loopback endpoint with `replication_channels` and passes it to
   `send`, which has no clients. `RecorderPlugin` runs in `FramePhase::Tick`, after the game's schedule and every other
   engine callback of that phase. It has no dependency on the transport plugin.
2. **Idle.** While nothing is recorded `record` returns at once, and the mirrors are not written: the system asks a
   resource that `start` and `finish` set through the plugin. The first tick of a recording writes every mirror before
   it is gathered.
3. **Pawns.** `record_pawn` puts on the mirrors, `NetTeleport`, `NetSeat` and `NetReplicate`. It adds no `AimRig` and no
   `ExternalStep`; a pawn without a rig is recorded with the default. Each tick the mirrors follow, as
   `publish_rigs` does for a pawn that nobody owns, each written only when it changed.
4. **Vehicles.** `record_vehicle` puts on `NetVehicle`, `NetVehicleShown`, `NetTeleport` and `NetReplicate`, and no
   `NetworkedSeats`. Each tick: place, model, damage, and at 15 Hz what others see. No wheels and no rules.
5. **Seats.** A seat's change is written as `sync_pawn` writes it, without `LeftSeat`, owners or marks on the vehicle.
   A pawn in a vehicle that has no name yet is recorded on foot until the next tick.
6. **Order.** One system after `RESPAWN`, the vehicles' damage and the second pass over seats. State its reads, and
   check that a world without `GameplayPlugin` or vehicles still builds its schedule.
7. **Ending.** Time `finish`. If it holds the tick for more than 2 ms in the container, let a thread wait for the
   writer and give the result by `status`.
8. The bench, the guide with a whole example, the docs.

**Tests** (each control must fail if the rule is taken out).

| Test | Shows | Control |
|---|---|---|
| `a_game_plays_the_same_while_it_is_recorded` | Two worlds, one input, 1,200 ticks with root motion, seats, a crash, a respawn, a car that comes and one that goes: physics' state hash and every gameplay component equal at each tick | The same world with `GameplayNetPlugin`'s server side differs |
| `a_race_without_a_network_can_be_watched` | Eight cars and their drivers: each within 1 cm of where the game had it, at every tick and after seeks both ways | |
| `every_tick_is_in_the_file` | At 30 frames a second with 60 ticks, and in a frame of four ticks | Recorded in `NetSend` |
| `jumps_are_cut` | A respawn, a placed car and a placed pawn, without tick interpolation: one cut each, and none in a fast drive | No distance rule |
| `getting_in_and_out_is_seen` | Both seats, a change of seat, a vehicle made the same tick | |
| `a_games_own_component_is_recorded` | A car's number, with nothing but its registration | |
| `a_second_recording_starts_clean` | Two files a minute apart, somebody gone and somebody new between them; both play | A new server each time |
| `a_save_does_not_see_the_recording` | The save's bytes are equal with and without | |
| `a_networked_world_is_refused` | `install` says to use the server | |
| `nothing_is_done_while_nothing_is_recorded` | No mirror is written, no allocation | |
| `a_recorded_tick_allocates_nothing` | Once warm, keyframes aside | |

If `a_save_does_not_see_the_recording` fails, the mirrors are kept out of saves where saves choose their components.
Do not change the save format.

**Bench.** `bench_session_record`: what recording adds to a tick with 16 driven cars, their drivers, 40 pawns on
foot and 40 registered component types. Mirrors, gather and encoding together. Target 0.15 ms, limit 0.4 ms. I chose
both from `bench_replay_append`, 0.06 ms for 150 pawns without the mirrors; nobody has measured this.
If the limit is missed, bring the breakdown. Print also the worst tick, a keyframe's, and the size of a minute's file.

**Settings.** `repl.replay.enabled` is the server's and is not read here: a game starts its recording itself.
`headroom_s` and the ring come by `ReplicationConfig`. **Goldens.** None.

**Done when.** The tests pass, the bench is under its limit in release, `docs/guide/replays.md` has the example, and
`cargo run -p xtask -- ci --affected --test-jobs 4` passes.

**Review.** Look above all at the first test, and whether its scene really has each thing that the server side changes;
at the list of components that `record_pawn` and `record_vehicle` insert; at what an idle recorder costs.

**Not in it.** Shots, tracers and effects, and weapons in hand: these need gameplay's weapons mirrored without
prediction, a package of its own when a game asks. Pawns on foot past 1,024 m and vehicles past 8,192 m from the
origin: they are recorded at that edge. Warn once for a pawn too, and put both numbers in the guide.
Browser builds, whose recording cannot start: `start` must say so and not only a log line. Kill-cams.
Watching while the same world plays on.

**Spec.** Item 25; evolution path v1 (P4m).

## Changes elsewhere for GAME-79

- `docs/guide/replays.md`: "Only a server records today" goes, and so does the line under Not built yet. A section
  "Record a game that is not networked": the plugins, one call for each car and driver, start, finish, then the viewer.
  With the limits above. If WTHR-06 is in: `NetWeatherPlugin`'s server side records the weather, installed in both
  cases before the game starts, so that its entities are there with and without a recording.
- `docs/guide/races.md`: one line that points there. `docs/what-to-use.md`, and the `make-a-game` skill if it names
  replays.
- `modules/gameplay/gameplay-framework.md`: **Implementation status**. `modules/networking/replication.md`: the
  recorder. `progress.md`, both crates' `AGENT.md`.

---

# For both

- **Protected files.** The two benches need the same entries that the benches beside them have, `bench_snapshot` beside
  WTHR-12's and `bench_session_record` beside `bench_replay_append`'s. Adding those entries is approved. Changing any
  existing entry, limit or baseline is not. If another protected file has to change, stop and ask.
- **Before each PR:** also `xtask check-code-pins` and `xtask check-feature-tests`.
- **One branch each,** WTHR-06 first. GAME-79 does not wait for WTHR-06's review.
- **Status:** `review` at the end, never `done`. GAME-79 cannot be `done` before GAME-75 and GAME-77 are.
- If something here does not fit the code, the code is right: build what the goal needs, and say in **Built** what is
  different and why.
