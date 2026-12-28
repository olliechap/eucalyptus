# GAME-84, races, weapons and vehicles in one world: review (2026-12-28)

Decision Maker (delegated by the project owner). Read: `0a2b0974` on `race-order`. Nothing was built or run: what
follows about behaviour is read from the code.

**Ruling: the order is right, the home is right, and the scope is right with one correction. Not in yet: one more
kind of world is still refused, `GameplayNetPlugin` with `VehiclesPlugin` and no `NetVehiclePlugin`, and it is the very
world that the spec's last paragraph promises. Three changes, below. No second look if the tests are there.**

## Must change

### 1. A networked world with vehicles of its own is still refused

`race_order.rs` installs `NetVehiclePlugin` with every network side, as does every other test with both. Without it
nothing orders the vehicles' systems against `GameplayNetPlugin`'s, race or not:

| Pair | Both write | Side |
|---|---|---|
| `gameplay_net.publish_rigs` and `vehicles.lod`, `chassis`, `follow` | physics, transforms | server |
| `gameplay_net.publish_interest` and `vehicles.telemetry`, `damage` | physics, transforms | server |
| `gameplay_net.follow_pawns` and `vehicles.lod`, `chassis`, `follow` | physics, transforms | client |

Each pair has a common system before it and one after it, and no path between. `NetVehiclePlugin` is a plugin of its
own, so a game whose pawns are networked and whose vehicles are scenery meets this. The goal says "networked or not".

- In `GameplayNetPlugin`'s chain before the step, after `RACE_HOLD_VEHICLES`: `euc_vehicles::LOD`, `CHASSIS`, `FOLLOW`,
  then `SERVER_BEFORE`. In the one after it, after `SYNC_OUT`: `TELEMETRY`, `DAMAGE`, then `PUBLISH_INTEREST`. Both
  agree with `NetVehiclePlugin`'s chain, so the two together make no cycle. The crate has `euc_vehicles` already.
- `race_order.rs`: both sides without `NetVehiclePlugin`, with and without weapons and races.

### 2. The test can pass with a system missing

`filter_map` drops a name that the world does not have, and the check only asks for two that are left. A misspelt
`"race.before_respawn"` in the test, or one no longer added, is not noticed. The names are typed by hand, though the
package's own point is that they are now constants.

- Use the constants, `euc_gameplay::order::*` first of all.
- With a race, require all four of its systems to be there. With weapons, both of theirs.
- On a server check `HAND_OVER_VEHICLES` before `RACE_HOLD_VEHICLES` too. It empties the input of a vehicle that nobody
  drives any more, so the other way round it would undo the brake.
- No test world here has `netcode.server.before`: `NetcodeServerPlugin` adds it, and `plugin(side)` does not. Add a
  system of that name to the server's worlds, writing physics and transforms, and check that `race.hold_vehicles` and
  the vehicles' systems come before it.

### 3. The last paragraph of the spec says more than the code does

"`start_race` refuses them" is not true of all. `known` looks for `ExternalStep`, `ExternalVehicle` and
`NetworkedSeats`. A bot's pawn from `make_networked` with no owner has none of the three, so it may race on foot, or on
a mount that is not networked. The race works on the server. What clients see of it is not settled: nothing marks a
teleport when `start_race` or `reset_racer` places it, so a client probably draws a slide.

- Say so: refused are pawns that somebody owns and networked vehicles; a networked pawn without an owner is let in, and
  its cuts are P6's. Do not refuse it by `NetReplicate`: a recorded racer has that too (GAME-79).
- The paragraph's other claim, that a networked world can hold a race of what is not networked, gets a short test in the
  server's world: one car and its driver on the grid, still during the countdown, moving after "go", put back once by
  `reset_racer`.

## The questions

**Dropping the test of a networked race: agreed.** My line in the scope asked for "a race on a networked server: the
grid, a reset, and what the clients see". GAME-74 leaves races over the network to P6, and I did not look at that when I
wrote it. The test under 3 is what is left of it. Moving the package to P5 is right: these are worlds that games build
now.

**The places in the two networked chains: right.**

| System | Place | Why it holds |
|---|---|---|
| `race.hold` | Gameplay's chain only | What the network adds before it ends at `gameplay.root_motion`; the rest comes after the seats |
| `race.hold_vehicles` | After hand-over and follow, before `vehicles.lod` | It has the last word on `VehicleInput`, and the vehicles read it after that |
| `race.before_respawn` | Before `record_before_respawn` | It only notes places in `Race`, so either side of the record would do, and this keeps the two records tight around the respawns |
| `race.follow` | After `record_motion` | It moves nobody. It writes `Racer` and puts racers out, which no record reads |

`race.hold_vehicles` before `netcode.server.before` is right too. Prediction writes a driven vehicle's input there, over
the hold, but such a vehicle cannot race.

**`euc_gameplay` as the home of the names: yes.** Weapons and races do not know each other, vehicles know neither, and
gameplay owns the one order of the tick. They are strings: no crate is linked upwards and no layer is broken.
`gameplay.bot_controllers` and the network's use of `euc_gameplay_weapons`' names are the same habit. The re-exports
keep every old path. Two rules for the module, to write in its head:

- A name goes there only when two crates that do not depend on each other have to be ordered.
- It holds names and no other thing: no functions and no types from above.

**Can the new entries change a world that built before? No, with two exceptions.** Each new neighbour pair in gameplay's
chain writes or reads the same data. A Deterministic world that ran had a path between them already, or it would have
been refused, and an edge along an existing path does not change what the planner picks. The engine's own paths all run
the way the new entries do. The exceptions, for one line in Built:

- A game that got round the refusal with a chain of its own the other way, say weapons before `vehicles.telemetry`, now
  has a cycle. It panics and names both. The cure is to take its chain out. `allow_ambiguity` does no harm.
- A Parallel world was never refused, so there the order may really change: weapons now see the vehicles' damage of the
  same tick, always.

## Optional

- The head of `euc_gameplay_net`'s `lib.rs` lists where its systems stand; add the race's and the vehicles'.
- `tests/schedule_check.rs` says that it checks "every engine world a test can build here". Its worlds have no vehicles
  and no race. Move the list of worlds there, or point to `race_order.rs`.

## Before it goes in

Changes 1 to 3, the four suites that are running, clippy, the xtask checks, then
`cargo run -p xtask -- ci --affected --test-jobs 4`. Take the new edges of 1 out once and see that the test fails. No
protected file is touched, and none has to be. Status stays `review`.
