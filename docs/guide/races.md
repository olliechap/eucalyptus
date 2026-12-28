# Races

How do I run a race with cars, bikes, riders or runners?

A race is a course (a `Challenge`) and who is in it. The course's file has the gates, the laps, the grid, the countdown and
the prizes. `euc_narrative::race` puts everybody on the grid, holds them until "go", follows them and puts them back at the
last gate. The run judges.

```toml
euc_narrative = { git = "…", rev = "…", features = ["race"] }
```

## Start one

```rust
use std::sync::Arc;
use euc_narrative::challenge::{ChallengeRun, ChallengeSource};
use euc_narrative::race::{add_race_systems, start_race, RaceRules};

// Once, beside GameplayPlugin, VehiclesPlugin and AnimationPlugin.
add_race_systems(&mut world);

let course = Arc::new(ChallengeSource::from_ron(&text)?.cook()?);
// Slot 0 is the player's: the race is won or lost for them.
let run = ChallengeRun::new(course, 3, 0, 60)?;
start_race(&mut world, run, &[player, rival, truck], &RaceRules::default())?;
```

- **Who races** is an entity for each grid slot, in order. A pawn that sits at a wheel or rides an animal races on that. A pawn on foot
  runs. A vehicle by itself is one that your game drives.
- **All or nobody.** An error says who cannot start and why, and nothing has moved. Call it between ticks, a tick or more after
  the ground and the vehicles were spawned.
- **The grid** gives each place and which way it faces. Its height may be up to 2 m off the ground or the water. Cars stand still on their
  springs at once, whatever they did before, and keep their damage. Passengers come along.
- **Yaw 0 faces -Z**, and grows towards -X.
- **Far away.** A vehicle far from every `VehicleFocus` may have no body; keep a focus on the racers.

What happens comes as `ChallengeEvent`s: `Countdown`, `Go`, `Gate`, `Lap`, `Finished`, `Out`, `Ended`. Draw and play your
countdown from those. `world.resource::<ActiveChallenge>()` has the run, with `standings`, `next_gate` and `time_left` for the HUD.

## Computer drivers

Write the vehicle's `VehicleInput` every tick, towards `run.next_gate(slot)`, or with `euc_vehicles`' pursuit. Do not wait
for "go": the race keeps the brakes on until then. One that writes its input only once is still braked after it.

A pawn of the game's own is held by its `PawnInput` in `race.hold`: write that before it, or through a `ControllerInput`.

## Rules

| `RaceRules` | Default | |
|---|---|---|
| `start` | `Held` | Nobody moves before "go"; a pawn may look round. A manual may have its gear in. `Free { false_start_m }` lets everybody move, and whoever is further than that from its slot is out |
| `off_for_s` | `Some(10.0)` | Out after so long off what one started on. Back on in time, it counts from nothing |
| `wreck_is_out` | `true` | Out when the car blew up, or the animal died |

`Out` names the rule: `FALSE_START`, `LEFT`, `WRECK`, or `GONE` for a racer that was despawned. The course's own time limit and leash go
on working. For a rule of your own, call `run.fail(slot, QuestKey::from_name("mygame.cut_a_corner"))`.

A held car has no throttle, so its engine does not rev on the line. Use `Free` with your own brakes for that. A current may carry a held boat.

## Back to the last gate

```rust
use euc_narrative::race::reset_racer;

if wants_reset { let _ = reset_racer(&mut world, slot); }
```

It stands past the last gate it took, facing on, on its wheels and with its driver in the seat. The clock runs on, no gate is taken on
the way and nothing is repaired (`euc_vehicles::repair_vehicle` does that). Without ground or room there it stands up to 6 m to the side, then at the gate before,
then on the grid; `NoRoom` if none will do. Over a wide jump, put a gate where one can stand. A car
that lost a wheel is refused until it is repaired. Call it between ticks, or from a system before `VehicleSet::PREPARE`.

For reset points of your own, move the racer (`euc_vehicles::place_vehicle` and `euc_gameplay::seat_at_once`, or
`euc_gameplay::place_pawn`) and then call `run.moved(slot, position)`, or the jump takes the gates it passes. A respawn needs neither.

## Ghosts

`run.record_ghost(slot)` before the start, and `run.ghost(slot)` at the end. To race it, give `run.race_ghost(slot, ghost)` one of the
last slots and leave it out of the racers. Drawing it is yours: `ghost.position(run.frame())`.

## Watch it again

Record the race and play it back: [Watching replays](replays.md#record-a-game-that-is-not-networked). A race against bots needs
no server for it.

## Save and load

Add `ActiveChallengeSaves` to your `Saves` and the run is saved. A load does not know who raced on what, so say it:

```rust
use euc_narrative::race::resume_race;

resume_race(&mut world, &[(player, Some(car)), (rival, Some(bike)), (truck, None)], &rules)?;
```

A loaded vehicle goes on from rest. For a slot that is out already any entity will do.

## End it

It ends by itself when everybody is through or out, and hands out the course's rewards. `leave_race` ends it with no result.

## Not built yet

Races over the network, ghosts that are drawn as cars, and revving on the line.
