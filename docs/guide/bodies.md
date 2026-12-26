# Bodies and the physics step

Crates, doors, ragdolls and vehicles are bodies that the physics world moves. Two steps can move them,
behind the same calls, and a game chooses one in its settings.

## Choose the step

`physics.backend` in the game's settings, read as the world is made:

| Value | Choose it for |
|---|---|
| `rapier` (the default) | A game whose bodies have one core to run on: a server with several worlds, a small web game |
| `engine` | Heaps, ragdolls, chains and fast bodies, and online games that predict them |

`engine` lets nothing fast through a thin wall, lets hardly a joint gain speed by itself, and goes on bit for
bit after a rollback, in contact too. On four cores it is faster than `rapier`, on two about the same,
and on one up to twice as slow. Give it cores with `physics.sim_workers`.

```rust
let desc = PhysicsWorldDesc::from_settings(&settings);   // reads physics.backend
PhysicsPlugin::new(desc).install(&mut world)?;
```

A client and its server should run the same one. Nothing refuses a client that differs, and it is
then put right by a few centimetres now and then. The choice changes the bits of a replay or of a test's
golden hash.

`physics.substeps` is for `rapier` only. `PhysicsWorldDesc::substeps_in_tick` says how many there are on
either.

## Fast bodies

No dynamic body goes faster than 400 m/s: a faster one is slowed in its next step and goes on the same way.
On `engine` none turns faster than 1,000 rad/s either. Bullets are not bodies: use projectiles, which
have no limit. A body that you move yourself (`BodyKind::Kinematic`) has none either.

## Lifts, crushers and closing doors

No step can hold a body in less room than it has. A lift that presses a crate against a ceiling pushes it out
through itself. Stop the lift when it is blocked, or take the crate away.

## Not built yet

- On `engine`, an arm that lies on its joint limits under a load, or a loaded table on jointed legs, may
  tremble or sway for ever. It is worse on `rapier`. Build such a thing as one body.
- Refusing a client whose step differs from the server's.
