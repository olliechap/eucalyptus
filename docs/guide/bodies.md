# Bodies and the physics step

Crates, doors, ragdolls and vehicles are bodies that the physics world moves. Two steps can move them,
behind the same calls, and a game chooses one in its settings.

## Choose the step

`physics.backend` in the game's settings, read as the world is made:

| Value | Choose it for |
|---|---|
| `rapier` (the default) | A game whose bodies have one core to run on: a server with several worlds, a small web game |
| `engine` | Heaps, ragdolls, chains and fast bodies, and online games that predict them |

`engine` lets hardly anything fast through a thin wall, lets hardly a joint gain speed by itself, and goes on bit for
bit after a rollback, in contact too, if the bodies left out of it do what they did. On four cores it is faster than `rapier`, on two about the same,
and on one up to twice as slow. A heap of thousands can take up to half as long again to come to rest, and cost two to three
times as much on one core over that time. It runs on the app's job pool
(`PhysicsPlugin::install_in`). `physics.sim_workers` gives the number of threads only in a world with no app
whose game supplies no pool.

```rust
let desc = PhysicsWorldDesc::from_settings(&settings);   // reads physics.backend
PhysicsPlugin::new(desc).install_in(&app, &mut world)?;
```

A client and its server should run the same one. Nothing refuses a client that differs. In a drive
that we tried it was put right by up to 2 cm now and then; heaps and ragdolls would differ by more. The choice changes the bits of a replay or of a test's
golden hash.

`physics.substeps` is for `rapier` only. `PhysicsWorldDesc::substeps_in_tick` says how many there are on
either.

## Fast bodies

No dynamic body goes faster than 400 m/s: a faster one is slowed in its next step and goes on the same way.
On `engine` none turns faster than 1,000 rad/s either, and a motor asks for no more. So a ball or wheel
rolls no faster than 1,000 times its radius a second: 20 m/s for one of 2 cm, 5 for one of 5 mm. Thrown faster it slides
and brakes down to that. Bullets are not bodies: use projectiles, which
have no limit. A body that you move yourself (`BodyKind::Kinematic`) has none either.

## Lifts, crushers and closing doors

No step can hold a body in less room than it has. A lift that presses a crate against a ceiling pushes it out
through itself. Stop the lift when it is blocked, or take the crate away.

## Not built yet

- On `engine`, an arm that lies on its joint limits under a load, or a loaded table on jointed legs, may
  tremble or sway for ever. It is worse on `rapier`. Build such a thing as one body.
- Refusing a client whose step differs from the server's.
