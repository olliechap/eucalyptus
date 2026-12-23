# Water and waves

A game with a sea, rivers or lakes asks the engine where the water is: the surface height, its
normal and the flow at a point, for boats, swimming and splashes.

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

FFT cascades for the open sea (ENV-07), which will carry the small wind waves so fewer Gerstner
waves are summed directly. The 12-wave limits are not yet met on every machine (ENV-30).
