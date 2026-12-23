# Water and waves

A game with a sea, rivers or lakes asks the engine where the water is: the surface height, its
normal and the flow at a point, for boats, swimming and splashes. The sea can be drawn from the same
answer, so a boat sits on the waves the player sees.

## Asking about water

`euc_env_water::WaterWorld` holds the water bodies (an ocean, rivers, lakes) and answers queries
through the `WaterQuery` trait. Queries are deterministic, so a boat floats the same on the client
and the server.

```rust
let s = world.sample(pos, tick);                 // Option<WaterSample>: height, normal, flow
world.sample_batch(&hull_points, tick, &mut out); // many points at once, the same bits as one by one
```

Ask for a hull's points with `sample_batch`: it does them 16 at a time and costs less a point
than calling `sample` in a loop (about 120 ns against 200 ns here).

To let a river carry a walking 3D player, copy the sample's `flow_mps` into the pawn's
`MovementPush` ([Surfaces and pushes](surfaces.md#a-river-from-the-water-itself)).

## Drawing the sea

Each frame, hand the environment the sea of your `WaterWorld` at the tick being shown and how far
the frame is toward the next one:

```rust
env.set_ocean(world.ocean_surface(tick, alpha)); // env: EnvironmentHandle; None draws no sea
```

`ocean_surface` is `None` until the world has a `WaterShape::Ocean` body. Give the same tick and
`alpha` you draw the boats with. The sea is drawn over the opaque scene in every perspective view, and
the fog and the sky treat it as a surface.

- **The sky it mirrors.** With the physical sky, call `env.set_sky_capture(true)`, or the sea
  reflects the plain analytic sky instead.
- **The water.** `env.set_ocean_look(OceanLook { .. })` sets how much light a metre of water absorbs
  and scatters, for red, green and blue, and how rough the surface is below the smallest wave. The
  default is clear sea water; raise the absorption and the scattering for a murky one.
- **The bed.** Put ground under the shallows. Where nothing is behind the water it is bottomless.
- **What to avoid.** Glass and particles under the surface do not show through it. With
  `CullingFeature`, keep `geo.two_pass_occlusion` on, and do not put impostors or meshlets under the
  sea: they can vanish (GEOM-33). Add the environment before VFX, or particles fall through the
  surface.

There is no underwater fog, foam, or reflection of ships and shores yet.

## How many waves

The ocean is a sum of Gerstner waves (`OceanWaves::Spectrum { count, .. }`, at most 32), and a
query's cost grows with the wave count. The engine's budget is set at **12 waves**: one sample
within 150 ns and a 64-point hull within 4 µs on the reference machine (targets 80 ns and 2 µs).
Waves are summed four at a time, so a count that is not a multiple of four costs as much as the
next multiple. Measured on a shared 4-vCPU container (slower than the reference machine), a
64-point batch took about 6.3 µs at 6 waves, 7.9 µs at 12 and 12.6 µs at 24
(`bench_water_batch_by_waves`). Keep to 12 or fewer unless a profile says you can afford more;
many boats on a server multiply the cost.

## Not built yet

Rivers and lakes are answered but not drawn (ENV-08). An FFT cascade for the open sea (ENV-33) will
carry the small wind waves, so fewer Gerstner waves are summed directly, and ENV-32 adds finer detail
to the drawn sea. The 12-wave limits are not yet met on every machine (ENV-30).
