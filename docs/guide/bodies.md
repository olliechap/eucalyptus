# Bodies and the physics step

Crates, doors, ragdolls and vehicles are bodies that the physics world moves. Two steps can move them,
behind the same calls, and a game chooses one in its settings.

## Choose the step

`physics.backend` in the game's settings, read as the world is made:

| Value | Choose it for |
|---|---|
| `engine` (the default) | Nearly every game: heaps, ragdolls, chains, fast bodies, and online games that predict them |
| `rapier` | A server with more worlds than cores, or a web game with many hundreds of bodies awake at once, if the frame check says that physics is what takes too long. Set it on the client and the server |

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

A client and its server must run the same one, and have gravity, the tick rate, the sleep settings, `physics.rolling_resistance` and
`physics.ccd_swept_speed_mps` the same: with netcode's plugins each refuses the other where one differs. The log names the setting with both
values, and so does `ReplicationClient::setting_mismatch`, for a message to the player. A game adds rules of its own with
`AgreedSettings::add_to`. The choice changes the bits of a replay or of a test's
golden hash.

`physics.substeps` is for `rapier` only. `PhysicsWorldDesc::substeps_in_tick` says how many there are on
either.

## Fast bodies

No dynamic body goes faster than 400 m/s: a faster one is slowed in its next step and goes on the same way.
On `engine` none turns faster than 1,000 rad/s either, and a motor asks for no more. So a ball or wheel
rolls no faster than 1,000 times its radius a second: 20 m/s for one of 2 cm, 5 for one of 5 mm. Thrown faster it slides
and brakes down to that. Bullets are not bodies: use projectiles, which
have no limit. A body that you move yourself (`BodyKind::Kinematic`) has none either.

## Things that roll and rock

On `engine` a ball, cylinder or capsule rolls to a stop by itself. `physics.rolling_resistance` says how soon: at its default, 0.01, a ball loses 0.07 m/s
in a second, and with the default `angular_damping` one at 5 m/s goes about 110 m. It is for the whole world. For grass, steel or a pool table give the
ground's or the ball's `PhysicsMaterial` a `rolling_resistance` of its own, as `Some(0.05)`: of the two that touch, the greater holds. One that says nothing
has no say, so a steel ball at 0.001 rolls on such ground as on steel: if your balls have a value, give soft ground one too. A mesh with
`triangle_materials` and terrain have the value of the part that the ball is on. At 0, for the world or a material, a ball in a hollow rolls to and fro for ever, and what it touches never sleeps. A client and its
server must have the same value. A ball at rest stays on a slope of up to half a degree, and asleep on somewhat steeper ones; one that rolls already goes on.

A tall stack that was pushed and did not fall rocks for a while, nearly always for less than 5 s. What ends that also makes things a little harder to
knock over: tall ones take up to about 13% more speed, and small ones, as a domino of 5 cm, about a quarter more steady push.

## Things that swing

What hangs on a joint swings on for minutes and then comes to rest by itself. For a door or lamp that should stop sooner,
raise its `angular_damping`.

A push that you give every tick to something on joints, as wheels, wind or a thruster do, works evenly through the tick once
it has gone on for about a second. One that comes suddenly, or changes from tick to tick, acts at once.

## Limits of a hinge or a slider

A joint's limits are measured from `frame_a` to `frame_b`. Turn the frames so that they lie alike in the pose you want to call 0:
for two links that meet at an angle, turn `frame_a` by that angle. A hinge's or slider's `axis` turns with them.

Joints in a ring must be able to be inside their limits all at once. If they can't, they pull against each other for ever, and a ring that
spins freely may gain up to ten times its energy in a few seconds.

## Lifts, crushers and closing doors

No step can hold a body in less room than it has. A lift that presses a crate against a ceiling pushes it out
through itself. Stop the lift when it is blocked, or take the crate away.

## Not built yet

- On `engine`, a table on jointed legs may tremble by millimetres for ever with over ten times its own weight on it, and so
  may a loaded arm or table that touches or hangs on something joined in a ring. Build such a thing as one body. On
  `rapier` loaded tables, and arms that lie on their joint limits, mostly never rest.
- On `engine`, a deck of planks pulled quite straight between two banks may tremble by one to three centimetres under a
  heavy stiff box. Give it a centimetre of slack in 12 m. A car on it lies still either way. On `rapier` the same deck
  sinks by a metre.
- On `rapier`, a loose thing that sleeps is pushed a tick late by a fast kinematic body: a car on its path at 14 m/s
  goes over a crate that it would throw on `engine` (PHYS-87).
- Refusing a client whose step differs from the server's.
