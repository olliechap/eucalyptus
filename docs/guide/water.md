# Water and waves

A lake, a pool, a river or a sea in a game is one body in a `WaterWorld`. The engine draws it, and answers where
its surface is for boats, swimming and splashes. Both come from the same place, so a boat sits on the
water the player sees.

## A lake in ten lines

`WaterWorld` holds the water: lakes, pools, rivers and a sea. Make it once and insert it as a
resource of the game's world, so that vehicles float on it too. Only the last line below is called every frame. You need no terrain, atmosphere, material or mesh.

```rust
use euc_env_render::WaterLook;
use euc_env_water::{WaterBody, WaterBodyId, WaterWorld};

const LAKE: WaterBodyId = WaterBodyId(1); // any number, a different one for each body

// Once, when the place loads. The outline is [x, z] corners in world metres, in order round the lake.
let outline = vec![[-30.0, -20.0], [10.0, -30.0], [35.0, 0.0], [15.0, 25.0], [-25.0, 20.0]];
let mut water = WaterWorld::new(60)?;                                       // ticks a second
water.insert(LAKE, WaterBody::lake(outline, 1.5, 3.0))?;                    // level, depth in metres
env.set_water_look(LAKE, Some(WaterLook::tinted([0.10, 0.16, 0.12], 2.5))); // optional

// Once, when something makes the lake rise: to 3 m, over 20 s.
water.set_level(LAKE, 3.0, tick, 20 * 60)?;

// Every frame, with the same `water`.
env.draw_water(&water, tick, alpha);
```

`env` is the environment's `EnvironmentHandle`, which the client makes for you: it is
`WorldFeatures::environment` in `euc_client`, so `let env = client.features.world()?.environment.clone();`.
A client that draws only 2D has none, and `world()` says so.

`tick` is the tick being shown and `alpha` how far the frame is toward the next one, the same two you draw
the boats with. The surface is drawn exactly where a query says it is. `env.stop_drawing_water()` draws
none. `env.undrawn_water()` lists the bodies that could not be drawn and why, so look there first when a
lake is missing.

## A river in ten lines

A river is points down its middle, from its source to its mouth. Each has the height of the water, the
width, the depth and the speed of the current in metres a second. The engine puts a smooth curve through
them.

```rust
use euc_env_render::WaterLook;
use euc_env_water::{RiverPoint, WaterBody, WaterBodyId, WaterShape};
use euc_math::{DVec3, WorldPos};

const RIVER: WaterBodyId = WaterBodyId(1); // a number no other body has

// Once, when the place loads. `y` is the height of the water there.
let point = |x: f64, y: f64, z: f64| RiverPoint {
    pos: WorldPos(DVec3::new(x, y, z)),
    width_m: 8.0,
    depth_m: 1.2,
    speed_mps: 1.5,
};
let points = vec![
    point(0.0, 4.0, -60.0),
    point(12.0, 2.5, -30.0),
    point(0.0, 1.5, 4.0),
];
water.insert(RIVER, WaterBody::new(WaterShape::River { points }))?;
// Optional.
env.set_water_look(RIVER, Some(WaterLook::tinted([0.14, 0.17, 0.12], 2.0)));

// Every frame: the same call as for a lake.
env.draw_water(&water, tick, alpha);
```

The ripples move with the current a query gives (`flow_mps`), so a leaf or a boat you carry with it keeps
pace with them. The current is strongest in the middle and nothing at the banks.

- **Banks.** The surface is as wide as `width_m` says and level across. Cut its bed into the ground and let the
  ground cover its edges, as with a lake's outline. `WaterShape::river_from_spline` makes a river from
  the terrain's own river spline, whose bed is cut already.
- **Bends.** Keep a bend's radius over the river's width. In one tighter than half the width the inner bank
  stands still in a point.
- **Speed.** 0.5 m/s is a lazy river, 1.5 a brisk one, 3 a rapid. A steeper stretch is drawn rougher by
  itself.
- **White water** comes by itself where the water is quick for its depth: 2.2 m/s over 0.5 m is half white, 3 m/s
  over 0.3 m all of it, and a brisk brook a metre deep not at all. A steep stretch is white too. Make rapids with
  `width_m`, `depth_m` and `speed_mps` at the points; `WaterLook::foam` from 1 to 0 turns the white down.
- **Rocks and piers.** Tell the river where they are and its current goes round them, on server and client alike:
  a boat or a leaf slides past instead of through, slows in the slack behind, and there is white water before and
  after each. Set them where the river is loaded, the same on both sides; `radius_m` is at the waterline, 0.2 to 20.
  They stop nothing, so give each a collider and a mesh of its own. Give rocks that nearly touch as one circle.

  ```rust
  let pier = |x| RiverRock { x, z: -30.0, radius_m: 0.8 };
  water.set_rocks(RIVER, &[pier(8.0), pier(16.0)])?;
  ```
- **One river, one body.** Where two bodies are put end to end a thin gap can show between them.

### The mouth

End the river in the water it runs into: its last point a few metres past the lake's shore, at the lake's
level. Over its last two widths it takes on the lake's colour, ripples and current, so no line shows. The same
goes for a river that runs into another one. For the sea, put the last point a little under the lowest
trough, and let the river fall to it over no more than about two widths. A river that ends over half a
metre above the water is a fall, and keeps its own look to the edge.

- **Shape the ground so too.** Let the river's bed run out into the lake's within a few metres of the shore. A
  deep trench that goes on under the lake shows as a dark tongue in its shallows.
- **A lake that rises** covers the end of a river that slopes, and the river turns into it where the two are
  one height. Draw the lake's outline up the river's valley as far as the highest level reaches, or the
  lake ends in a line across the river.

Where a river leaves a lake nothing blends. Give the two the same look, or hide the place under a bridge or
among rocks.

### A waterfall

Two rivers with an effect between them. End the upper one at the edge, start the lower one at the
foot, and put a particle effect or a mesh with a moving material in the drop. The water at the foot turns
white by itself from a drop of 10 cm, whether that is a river or a lake; a pool needs `foam: 1.0` in its look. Do not take one river
over the edge: water is a height at each place on the ground, so a drop is a steep slope and never a
curtain.

## Colour, clarity and ripples

`WaterLook::lake()`, `WaterLook::pool()` and `WaterLook::river()` are what lakes, pools and rivers look
like until you give one a look.

- **Colour and clarity.** `WaterLook::tinted(color, clarity_m)` is water that has the colour `color` where
  it is deep, and lets a twentieth of the light through after `clarity_m` metres. A pond is about 2 m
  clear, a lake 4 m, a pool 25 m. Colours are linear and dark: 0.1 to 0.4 looks right.
- **Ripples.** `look.ripples.slope` is how steep they are: 0 is a mirror, 0.02 a sheltered pool, 0.05 a
  light breeze, 0.2 (the most) a stiff one. `length_m` is the longest, from crest to crest, and `toward`
  the way they run, which is down the wind.
- **Ripples are drawn only.** A query answers flat water, so they move no boat.
- **Hiding one.** `visible: false` leaves a body undrawn, and queries still answer for it.

To let a river carry a walking 3D player, copy the sample's `flow_mps` into the pawn's
`MovementPush` ([Surfaces and pushes](surfaces.md#a-river-from-the-water-itself)).

## Moving the level

A lake, pool or river can rise and fall while the game runs: a lock, a flood, a drained pool.

```rust
world.set_level(LAKE, 3.0, tick, 20 * 60)?;              // to 3 m over 20 s at 60 Hz
world.set_rise(RIVER, 1.5, tick, 10 * 60)?;              // 1.5 m above where it was authored
```

The level goes in a straight line from where it is at `tick`, and stays at the end. A new call takes
over from wherever the water is by then. `set_level` takes a world height, for lakes and pools.
`set_rise` takes metres above the authored surface, for rivers too. The ocean is refused: its level
is in `set_ocean`.

- **Steps.** With 0 ticks the water is there at once, and for that one tick its flow has the speed of
  the whole move. Spread a move that boats or swimmers feel over some ticks.
- **What a query says.** The surface and `depth_m` gain the rise, and `flow_mps.y` the speed it moves
  at. `world.rise_m(id, tick, alpha)` is the rise itself, between two ticks when you draw.
- **Streaming.** A body that is removed forgets its moves. Keep `rise_keys(id)` before you remove it,
  and give them to `set_rise_keys` after you insert it again.

### In multiplayer

The level is a function of the tick alone, so machines agree to the bit once they have made the same
calls. Send every player the call the server made, with its `at_tick`:

```rust
world.set_level(msg.id, msg.level_m, msg.at_tick, msg.over_ticks)?; // on the server and every client
```

- Make the calls for a body in the order of their ticks. A call drops the moves planned after its
  `at_tick`, so when one arrives late, make the later ones again after it.
- Choose an `at_tick` a little ahead of now, so that the message arrives before the water moves.
- To a player who joins late, send `world.rise_keys(id)` of each moved body and hand them to
  `set_rise_keys`. A key is one move, `{ from_tick, from_m, to_tick, to_m }`, and the list has the moves
  made and the ones still planned, so the player needs none of the calls made before. A save keeps the
  same list.
- A rollback needs nothing: a call never changes a tick before its `at_tick`. If a client predicted a
  call the server never made, put back the keys it had before.
- A body keeps its newest 128 moves, the planned ones too. Ticks before the oldest one kept hold the
  level that move starts from. Even with a call every tick, the last 126 ticks read as they did.

## The outline, the depth and the ground

- **Draw the outline past the shore.** It does not grow with the level. Take it to where the highest
  level reaches, and let the ground cut it. The picture finds the shore by itself, from the depth of
  the ground; a query finds it when you ask through `WaterOverBed`.
- **An outline must not cross itself.** Queries still answer for one that does, but it is not drawn.
  For an island, run a cut from the shore to it, go round it, and come back along the same cut.
- **Keep an outline to a few thousand points.** It is cut into triangles in the frame it first draws, and
  again when it changes. At a few thousand points that takes a few milliseconds; at 65,536, the most
  allowed, it can take a tenth of a second. A corner every metre or two of shore is plenty, as the ground
  cuts the shore you see.
- **`depth_m` is how deep a query says the water is**, and how far it can drain. Where the level falls by
  `depth_m` or more there is no water, and `sample` is `None`. Give a body the depth it can drain to,
  also when you ask through `WaterOverBed`. A falling river narrows, as it is shallower toward its banks.
- **Ground under it, or none.** With ground, the water is clear at the shore and takes its colour as it
  gets deeper, by the ground that is drawn and not by `depth_m`. With none it is bottomless: only its
  own colour shows.

## Lamps in the water

Lamps shine in water without any setup: a point or spot light in lighting makes a streak toward the eye.
A lamp only does so where its light reaches the water, so its `range_m` must be long enough. For a lamp
`h` metres above the water and an eye `e` metres above it, `D` metres apart, it is at least

```text
sqrt(h^2 + (D h / (h + e))^2)
```

A lamp 3 m up, seen from 1.7 m up across 60 m of water, needs 39 m.

## The shore in the water

At the default quality, lakes, pools and rivers mirror the far bank, trees, boats and lit windows without any
setup. Ripples break the image up, so use a slope of 0 to 0.02 for a clear one. The sea mirrors the sky and
lamps only.

The image is taken from the picture itself. What the picture does not hold, such as the top of a tower
above the screen or the underside of a jetty, is not in the water. The sky, or what stands behind, shows
there instead, and the image fades out toward the top of the screen, so no hard edge shows.

Rails, wires and thin decks far off can be missing from the image. A bulb or a far window only a few pixels
wide is dimmed in it, or it would sparkle in the ripples: give a lamp a light, whose streak is always drawn.
In rough water the image has a fine grain, which temporal anti-aliasing smooths out.

## Pools indoors, and the sky

Water mirrors the sky there is: the physical sky's cubemap with `env.set_sky_capture(true)`, else a
cubemap you gave lighting, else the environment's analytic sky while it is shown, else lighting's ambient
light. Indoors that would put daylight on a pool under a roof. Set `look.sky` to 0 there and it mirrors
only lighting's ambient light where it is, or between 0 and 1 beside a wide window.

## Swimming and boats

`WaterWorld` answers queries through the `WaterQuery` trait: the height of the surface, its normal and
the flow at a point. Queries are deterministic, so a boat floats the same on the client
and the server.

```rust
let s = world.sample(pos, tick);                 // Option<WaterSample>: height, normal, flow
world.sample_batch(&hull_points, tick, &mut out); // many points at once, the same bits as one by one
```

Ask for a hull's points with `sample_batch`: it does them 16 at a time and costs less a point
than calling `sample` in a loop (about 120 ns against 200 ns here).

### A boat in ten lines

A vehicle with a `hull` floats on the world's water. Give the world its `WaterWorld` as a resource, and
drive the boat like any vehicle:

```rust
let mut water = WaterWorld::new(60)?;                                   // physics' ticks a second
water.insert(WaterBodyId(1), WaterBody::new(WaterShape::Ocean))?;
world.insert_resource(water);                                           // vehicles read it here

let boat = VehicleModel::new(examples::boat()?)?;
let line = boat.waterline_m().unwrap_or(0.0);                           // still water over its origin
world.resource_mut::<VehicleModels>().unwrap().insert(BOAT, boat);
let at = WorldPos(DVec3::new(0.0, -f64::from(line), 0.0));
let boat = spawn_vehicle(&mut world, &VehicleSpawn::at(BOAT, at))?;
world.insert(boat, VehicleInput { throttle: 1.0, steer: 0.2, ..Default::default() })?;
```

- **Astern.** A held `brake` runs the propeller astern, where a car would only stop.
- **No `WaterWorld`.** Boats float on a flat sea at `VehicleWater::sea_level_m`, 0 until you change it; `None` is no
  water. With a `WaterWorld`, a place without a body is dry.
- **The sea is under the land too.** An `Ocean` body has water at its level everywhere, so a car with a hull in
  a dry valley below sea level floats.
- **A network game** needs the same water on the server and on every client. `NetVehiclePlugin` sees to the tick.
- **Your own hull.** `BuoyancyPoint::position` is the middle of an upright piece of the hull, `height_m` tall and
  `volume_m3` large. Eight will do for a small boat; 64 is the most. The drags are totals for the whole hull,
  so more points do not make it slower.
- **Boats on water never sleep.** Far ones cost little if they have a `VehicleLod` and a `KinematicPath`.

## Drawing the sea

`env.draw_water` draws the sea too, once the world has a `WaterShape::Ocean` body. For the sea alone,
hand it over by itself each frame instead:

```rust
env.set_ocean(world.ocean_surface(tick, alpha)); // None draws no sea
```

The sea is drawn over the opaque scene in every perspective view, and the fog and the sky treat it as a
surface. An orthographic view shows lakes and rivers but no sea.

- **The sky it mirrors.** The same as a lake's, above. With the physical sky, call
  `env.set_sky_capture(true)`, or the sea reflects the plain analytic sky instead.
- **The water.** `env.set_ocean_look(OceanLook { .. })` sets how much light a metre of water absorbs
  and scatters, for red, green and blue, and how rough the surface is below the smallest wave. The
  default is clear sea water; raise the absorption and the scattering for a murky one.
- **Small waves and foam.** A sea raised by a wind (`OceanWaves::Spectrum`) also gets waves too small for a
  boat to feel, down to 8 cm, and foam where they break: hardly any in 5 m/s of wind, about a hundredth of
  the sea in 10, about a sixth of it near you in 20. Foam lies in
  strands along the wind and thins into lace over 4 s. They are only drawn, so no query knows of them and nothing has to be sent.
  `r.env.ocean_cascades` (0 to 3, by preset) sets how many layers of them a player's machine draws. A sea made
  from your own list of waves has neither.
- **The bed.** Put ground under the shallows. Where nothing is behind the water it is bottomless.

## Phones and browsers

Lakes and rivers draw in the browser and on phones with the same call. `r.env.water_quality` sets how much they cost.
It follows the quality preset, and players can change it.

| Value | Preset | What it draws |
|---|---|---|
| `low` | Low | Colour, clarity, ripples, the sky and lamps. The bed is seen straight through, not bent, and shadows do not darken the water itself |
| `medium` | Medium | The bed is bent as real water bends it, and shadows fall into the water. The sea looks its best |
| `high` | High and Ultra | Lakes, pools and rivers also mirror the shore |

What costs is the part of the screen that water covers. A view draws at most 64 bodies,
the nearest first.

## How many waves

The ocean is a sum of Gerstner waves (`OceanWaves::Spectrum { count, .. }`, at most 32), and a
query's cost grows with the wave count. The engine's budget is set at **12 waves**: one sample
within 150 ns and a 64-point hull within 4 µs on the reference machine (targets 80 ns and 2 µs).
Waves are summed four at a time, so a count that is not a multiple of four costs as much as the
next multiple. Measured on a shared 4-vCPU container (slower than the reference machine), a
64-point batch took about 6.3 µs at 6 waves, 7.9 µs at 12 and 12.6 µs at 24
(`bench_water_batch_by_waves`). Keep to 12 or fewer unless a profile says you can afford more;
many boats on a server multiply the cost.

## A busier sea for less

Twelve waves look sparse from a boat. A grid of short wind waves gives the sea hundreds more, and boats
feel them, for less than twelve waves cost:

```rust
let settings = OceanSettings {
    waves: OceanWaves::Spectrum { count: 12, /* as before */ },
    cascade: Some(OceanCascade { res: 64 }),
    ..settings
};
// Once a tick, before anything asks about the water:
water.prepare(tick);
```

- **What it takes over.** The waves from four cells of the grid (15.6 m at 64) to 62.5 m. Those among your
  waves give way to it, with the same energy, so the sea is no rougher. Longer swell stays as it was.
- **Same number on every side.** The sea's height depends on `res`, so a server and its clients must use
  the same one: send it with the sea's other settings. Read `r.env.water.cpu_fft_res` once at the start if you
  want players' machines or your server to set it; the world never reads the setting itself.
- **`prepare`.** Without it the answers are the same, but each call for a new tick builds the grid again.
- **Sizes.** 32, 64, 128 or 256. Each doubling costs over four times as much a tick; 64 is the usual one.
- **It only moves water up and down.** The current a query gives is the long waves' alone, and a sea given as
  a list of waves (`OceanWaves::Waves`) cannot have a grid.
- **Far away** its waves are drawn as roughness, from about 200 m off at a boat's height.

## Water lower than the sea

A lock, a dry dock's last metre of water or a sunken pool by the shore stands lower than the sea around it.
Give it a lake's or pool's usual priority, which is above the sea's, and the sea is left out over it, within 255 m
of the eye. There is nothing to turn on.

- **Build a wall round it.** The sea ends at the basin's outline with a clean cut and nothing under it.
- **A lake or a mouth that the sea has flooded** is the opposite case. Give the body the ocean body's priority
  (`WaterBody::priority`, 0 unless you set it), and the higher of the two shows and answers.
- **A river that ends below the sea** counts as running into it and stays under it. Let it run out into a sunken
  pool or lake to have it seen.
- **A dry room below the sea** is still under water to a query and to a swimmer.

## The surface from below

From under the water, the surface shows the sky through a round window and mirrors the water outside it. It
glows a little in the water's own colour: `WaterLook::underside` and `OceanLook::underside`, 0 to 1 and 0.1 at
first. Raise it for bright shallow water; 0 leaves the mirror black.

## Limits

- **Only what is on the screen is mirrored** in lakes, pools and rivers, and nothing of the scene in the sea. Thick
  volumetric fog does not dim the image. There is no underwater fog or caustics.
- **Under the surface.** Glass and particles do not show through it. Meshes, impostors and meshlets do,
  and water never culls them. That also holds for murky water, so what lies deep under it still costs its
  drawing.
- **What lies beneath is taken from the picture.** The bed close to your feet is often below the
  picture's edge, and there its depth is a guess, so the water can be too dark or too clear. Near the
  edge what lies under the water is drawn stretched, up to about three times, so a rock or a shadow there
  looks bent, and it moves as the camera turns. A rock about to leave the picture can have a thin bright
  outline or faint short streaks. Beside a rock farther in, single pixels along its outline can be off.
- **Lakes and rivers that overlap.** At different heights the higher one shows, although a query may name the lower
  one by its priority. The sea is the exception: see "Water lower than the sea". Within 2 cm, the one a query names shows. A lake at the height of a calm
  sea can flicker against it: keep them a few centimetres apart.
- **The sea's waves.** The 12-wave limits are not yet met on every machine (ENV-30).
