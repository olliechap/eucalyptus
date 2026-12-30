# Environment build spec (`euc_env_render`)

| | |
|---|---|
| Module spec | [rendering/environment.md](../../modules/rendering/environment.md) |
| Crates | `euc_env_render` (L3), `euc_env_water` (L3, shared; ENV-02), `euc_env_render_cook` (L3, tool; ENV-21) |
| Level now | P2 stub: analytic sky, height fog, wind volume; the v1 atmosphere in review (ENV-03) |
| Next level | settings (M1), v1 sky, clouds, fog and water queries (P4), v2 water and rain (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `EnvironmentFeature` draws the analytic sky and height fog in `env.sky_fog`, matched to lighting's
  sky light (`SkyBrightness`, `Hemispheres`); CPU references `sky_radiance`, `fog_amount_ray`,
  `composite`; `WindVolume` on the CPU from `euc_weather` and on the GPU as `WindTexture`; the
  feature reads `r.env.fog_far_m`, `r.env.competitive_max_extinction` and the fog views of
  `r.env.debug_view` (ENV-01).
- The Hillaire atmosphere, opt-in with `EnvironmentHandle::set_atmosphere`: the transmittance,
  multi-scattering and sky-view LUTs and the aerial-perspective volume from compute passes
  (`env.atmosphere`), the sky, discs and aerial perspective in `env.sky_fog`, stars in `env.stars`,
  fed by `SkyInputs::from_weather`; CPU references in `atmosphere.rs` and `stars.rs` (ENV-03).
- Sky light capture (ENV-04): `env.sky_capture` projects the main view's sky onto L2 SH
  (`SkySh`) and lighting's `SkyLight` takes its hemispheres; `capture_sky` is the reference.
- The sky cubemap (ENV-14): `env.sky_cubemap` draws the captured sky into a prefiltered 128²
  cube a face a frame; lighting takes the cube for reflections and the SH for ambient.
- Volumetric fog and dust (ENV-05): `env.fog_light`, `env.fog_integrate` and `env.fog_apply` over
  a per-view froxel volume, lit by the forward-lighting contract; `fog.rs` is the twin. With
  `r.env.fog_temporal` (ENV-17) each froxel is sampled at a jittered point and blended at 90%
  with last frame's volume, reprojected from a graph history pair.
- Clouds and cloud shadows (ENV-06): a cumulus or stratus layer and a cirrus layer over the
  atmosphere, covered by the weather and drifting on the wind; `env.cloud_shadow` (in prepare),
  `env.clouds` and `env.clouds_apply`; the shadow map reaches lighting's resolve as a
  `SunOcclusion` and the fog's sun directly; `clouds.rs` is the twin.
- Water surface queries (ENV-02): `euc_env_water`, a shared crate a server links, with lakes,
  pools, rivers (also from terrain's river splines) and a Gerstner ocean drawn from a wind-sea
  spectrum under the weather's wind, `WaterWorld` answering `WaterQuery`, the bed from terrain
  through `WaterOverBed`, and `Underwater`; a lake, pool or river moves up and down from the tick
  alone (`set_rise`, `set_level`, ENV-37); the ocean is summed in `f32` lanes after an `f64`
  phase anchor, a block of 16 points at a time in a batch (ENV-20), about 3.5 times ENV-02's
  speed, still over the hard limits on the 2.1 GHz container.
- Fog on translucent surfaces and particles (ENV-19): the integrated volume is published as the
  renderer's `forward.fog_volume`, and glass, translucent materials and particles call
  `fwd_fog_apply`, the lookup `env.fog_apply` shares.
- Temporal clouds (ENV-16): with `r.env.cloud_temporal` one texel of each 4 × 4 block of the
  cloud image is marched a frame and the rest reprojected from a graph history pair through
  the camera's motion and the wind.
- Smoke in the fog (ENV-18): with `r.env.fog_smoke` each view publishes the renderer's media
  target (`media.target`, `media.grid`) on its froxel grid, cleared at `PreDepth`; VFX's
  `FogMedium` emitters add their particles there at `MaterialResolve` and `env.fog_light` lights
  the sum with the fog.
- Clouds in the sky light (ENV-22): with clouds and sky capture on, `env.cloud_sky` marches a
  256 × 128 table of the cloudy sky from the main view's eye, a sixteenth a frame while anything
  moves, and the capture and the cube read it; the clouds keep the clear sky's capture for their
  ambient.
- The flat cloud layer (ENV-23): `r.env.cloud_mode = flat` draws no view's march; the cached
  layer beside ENV-22's table, marched a sixty-fourth a frame, is laid over sky pixels, and the
  shadow map is held and refreshed the same way.
- Cooked cloud noise (ENV-21): `euc_env_render_cook` cooks the noise as a `CloudNoiseSet`
  through the step cache; `set_cloud_noise` uploads it in place of the GPU bake.
- Cloud shadows on translucent surfaces (ENV-26): lighting publishes the cloud shadow map into
  the renderer's forward lighting (binding 16), and `fwd_direct` multiplies the sun by it.
- Cloud goldens and the density view (ENV-25): six goldens on the software driver and the
  `cloud_density` view of `r.env.debug_view`.
- Wetness, puddles and snow (ENV-09): `follow_wetness` keeps the World's `WetnessClipmap` about
  the camera, `env.wetness` holds it on the GPU, and `env.surface_copy` and `env.surface_weather`
  rewrite the G-buffer at the end of `MaterialResolve`; no pass in a dry world. The functions
  and their twins are `euc_renderer::surface_weather`.
- The ocean, drawn (ENV-07): `WaterWorld::ocean_surface` hands over the waves a query sums, and
  `env.ocean_copy` and `env.ocean` draw them on a projected grid before the sky and the fog
  (`ocean.rs`, `ocean_gpu.rs`); no pass without a sea.
- Rivers, drawn (ENV-08): `WaterWorld::river_surfaces` hands over the sections a query reads, and
  `env.water` draws them with the lakes (`river.rs`, `river_gpu.rs`).
- **Missing:** fly-through (ENV-24),
  light pollution, the height fog and aerial perspective on
  translucents, the water query's hard limits on the
  reference runner (ENV-20, a Person check), the water agent surface, `env_wind()` in shaders, the rest of the `r.env.*` surface.
  Settings: 22 keys, 15 live.

## Work packages

### ENV-01 Read the sky and fog settings

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** The `r.env.*` keys that the analytic sky and height fog can honour are read and live, and
the wind volume uploads as a GPU texture for VFX and foliage.

**Tests.** Settings tests; `wind_volume_texture_matches_cpu`.

**Done when.** `cargo test -p euc_env_render`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Keys for unbuilt features stay without `live`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-b.md` B11; record `reviews/done-sweep/ENV-01.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### ENV-02 Water surface queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | MATH-05 | done |

**Goal.** Gameplay, vehicles, AI, VFX and audio can ask where the water is and how it moves,
on a client and on a dedicated server, and get the same answer on every machine: the surface
height, normal, flow and depth at a point, for many points at once, and a fast "no water
here". The answer comes from one model of the world's water: an ocean whose swell the weather's
wind raises, lakes, pools and rivers (terrain's river splines among them), over the ground.

The outline's scope was "flat lakes, Gerstner swell, then a CPU FFT cascade". This WP is the
query model and its data: the first two and rivers. Drawing the water is ENV-07 (ocean) and
ENV-08 (rivers and lakes), which already depend on this WP; the CPU FFT cascade belongs with
ENV-07, where it must match the GPU's. Bringing a sample to its budget is ENV-20's (see Built).

**Read first.** Module spec: "Water", "Public API sketch" (the `euc_env_water` half), "Data
formats and schemas" (`WaterShape`), "Performance budgets" (the `WaterQuery` rows),
"Testing and acceptance criteria" (Determinism, Large world), the invariants (2 and 3),
ENV-D4 and ENV-D5, Interface requests. Vehicles spec: `VehicleStepContext::water` and its
Interface requests (`Option<&dyn WaterQuery>`). `euc_math`: `det.rs` (`soft`), `spline.rs`,
`DAabb`, `Rng`. `euc_weather`: `WindField::prevailing`, `WeatherState`,
`WeatherKind::wind_factor`. `euc_terrain`: `Terrain::sample`, `SplineRoad`, `SplineKind`.

**Change.** New crate `crates/rendering/euc_env_water` (`side = "shared"`): `src/lib.rs`
(`WaterQuery`, `WaterSample`, `WaterBed`, `WaterOverBed`, `Underwater`, `WaterError`),
`src/body.rs`, `src/waves.rs`, `src/trig.rs`, `src/world.rs`, `tests/water.rs`,
`tests/bench.rs`. `engine/Cargo.toml` (member and workspace dependency), `engine/layers.ron`
(the crate at L3, peers `euc_env_water` → `euc_weather` and → `euc_terrain`). The module spec,
the terrain spec's Used by row and `progress.md`.

**API.**

```rust
pub trait WaterQuery: Send + Sync {
    fn sample(&self, pos: WorldPos, tick: u64) -> Option<WaterSample>;
    fn sample_batch(&self, positions: &[WorldPos], tick: u64, out: &mut [Option<WaterSample>]);
    fn has_water(&self, bounds: &DAabb) -> bool;
}
pub struct WaterSample { pub surface_height_m: f64, pub normal: Vec3, pub flow_mps: Vec3,
    pub depth_m: f32, pub body: Option<WaterBodyId> }
pub struct WaterBodyId(pub u32);
pub enum WaterBodyKind { Ocean, River, Lake, Pool }
pub enum WaterShape { Ocean, Lake(StillWater), Pool(StillWater), River { points: Vec<RiverPoint> } }
pub struct StillWater { pub outline: Vec<[f64; 2]>, pub level_m: f64, pub depth_m: f32 }
pub struct RiverPoint { pub pos: WorldPos, pub width_m: f32, pub depth_m: f32, pub speed_mps: f32 }
impl WaterShape {
    pub fn kind(&self) -> WaterBodyKind;
    pub fn river_from_spline(spline: &SplineRoad, depth_m: f32, speed_mps: f32)
        -> Result<WaterShape, WaterError>;
    pub fn validate(&self) -> Result<(), WaterError>;
}
pub struct WaterBody { pub shape: WaterShape, pub priority: i16 }
impl WaterBody { pub fn new(shape: WaterShape) -> WaterBody; pub fn kind(&self) -> WaterBodyKind; }

pub struct GerstnerWave { pub direction: Vec2, pub wavelength_m: f32, pub amplitude_m: f32,
    pub chop_m: f32, pub phase_rad: f32 }
pub enum WaveSpectrum { PiersonMoskowitz, Jonswap { fetch_km: f32, peak_enhancement: f32 } }
pub struct OceanWind { pub direction: Vec2, pub speed_mps: f32 }
impl OceanWind {
    pub const CALM: OceanWind;
    pub fn from_weather(wind: &WindField, weather: &WeatherState, t_game_s: f64) -> OceanWind;
}
pub enum OceanWaves {
    Spectrum { spectrum: WaveSpectrum, wind: OceanWind, count: u8, spread: f32,
               choppiness: f32, amplitude_scale: f32 },
    Waves(Vec<GerstnerWave>),
}
pub struct OceanSettings { pub sea_level_m: f64, pub seed: u64, pub waves: OceanWaves, pub depth_m: f32 }
impl OceanSettings {
    pub fn calm(sea_level_m: f64) -> OceanSettings;
    pub fn wind_sea(sea_level_m: f64, seed: u64, wind: OceanWind) -> OceanSettings;
    pub fn waves(&self) -> Result<Vec<GerstnerWave>, WaterError>;   // what the GPU uploads
}

pub struct WaterWorld { /* bodies by id, a ground-cell index, the ocean and the one it replaced */ }
impl WaterWorld {
    pub fn new(tick_hz: u32) -> Result<WaterWorld, WaterError>;
    pub fn tick_hz(&self) -> u32;
    pub fn time_s(&self, tick: u64) -> f64;
    pub fn set_ocean(&mut self, settings: OceanSettings, at_tick: u64, blend_ticks: u32)
        -> Result<(), WaterError>;
    pub fn ocean(&self) -> &OceanSettings;
    pub fn insert(&mut self, id: WaterBodyId, body: WaterBody) -> Result<(), WaterError>;
    pub fn remove(&mut self, id: WaterBodyId) -> Option<WaterBody>;
    pub fn body(&self, id: WaterBodyId) -> Option<&WaterBody>;
    pub fn bodies(&self) -> impl ExactSizeIterator<Item = (WaterBodyId, &WaterBody)> + '_;
    pub fn bodies_in(&self, bounds: &DAabb, out: &mut Vec<WaterBodyId>);
}
impl WaterQuery for WaterWorld {}

pub trait WaterBed: Send + Sync { fn bed_height_m(&self, pos: WorldPos) -> Option<f64>; }
impl WaterBed for Terrain {}
pub struct WaterOverBed<'a, W: ?Sized, B: ?Sized> { pub water: &'a W, pub bed: &'a B }
impl<'a, W: WaterQuery + ?Sized, B: WaterBed + ?Sized> WaterOverBed<'a, W, B> {
    pub fn new(water: &'a W, bed: &'a B) -> Self;
}
impl<W: WaterQuery + ?Sized, B: WaterBed + ?Sized> WaterQuery for WaterOverBed<'_, W, B> {}

pub struct Underwater { pub depth_m: f32 }          // an ECS component
impl Underwater { pub fn at(water: &dyn WaterQuery, pos: WorldPos, tick: u64) -> Option<Underwater>; }

pub enum WaterError { BadOcean(&'static str), BadShape(&'static str),
    DuplicateBody(WaterBodyId), BadTickRate }
pub const GRAVITY: f64; pub const MAX_WAVES: usize = 32; pub const DEFAULT_WAVE_COUNT: u8 = 12;
pub const MAX_CHOPPINESS: f32 = 0.9; pub const NEWTON_STEPS: usize = 2;
pub const MAX_OUTLINE_POINTS: usize; pub const MAX_RIVER_POINTS: usize;
pub const MAX_RIVER_WIDTH_M: f32; pub const RIVER_STEP_M: f32 = 2.0;
```

**Steps.**
1. The crate, its layer and its two peer edges; `check-deps` and `check-server` pass.
2. Bodies: validation, the still-water even-odd test, rivers cut every 2 m along the same
   curve terrain splines use, indexed by 32 m cells; `river_from_spline`.
3. The ocean: the spectrum draw (seeded `Rng` stream, `det::soft` `exp`, `ln` and `atan2`),
   the Gerstner evaluation in `f64` with a fused deterministic `sin_cos`, the Newton inversion
   of the horizontal displacement, the normal from the surface tangents and the flow from the
   time derivative; `OceanWind::from_weather`.
4. `WaterWorld`: bodies by id with a 256 m ground-cell index, the overlap rule, the ocean's
   blend and its one remembered change, the batch reusing the tick's phases, `has_water`.
5. `WaterBed` for `Terrain`, `WaterOverBed`, `Underwater`.
6. Tests and the two benches.

**Tests.** Unit (`waves.rs`, `trig.rs`): one wave against its closed form (height, normal,
vertical velocity); Newton's residual at the steepest sea; the drawn sea's significant height
against 0.21 U²/g; a short fetch raises less; choppiness held and folding waves refused; the
draw a pure function of the seed; `sin_cos` against `det::soft` and std. `tests/water.rs`: an
L-shaped lake; a straight river's fall, current, parabola across, banks and ends; a curved
river follows its spline; a terrain river spline becomes a river; overlap by priority, then
surface, then id; insert, remove, list and refusals; `has_water`; the ocean against its closed
form over a million ticks; chop sharpens crests; the normal is the gradient and the flow the
surface's rate (finite differences); the same water gives the same bits over 10,000 points at
100 ticks, and the batch is the single sample; the answer does not depend on worker count or
`det` strict mode; 90 km from the origin within 1e-4 m; a change of sea blends; the weather
raises the sea; the bed sets the depth and the shore; terrain is a bed; `Underwater`.
`tests/bench.rs`: `bench_water_sample`, `bench_water_batch` (ignored; recorded under the
module's first crate, `euc_env_render::`, where `budgets-sync` files the rows).

**Settings.** None. The waves are world data a server and its clients must share
(`OceanSettings`), not a player's or a machine's choice; `r.env.water.cpu_fft_res` waits for
ENV-07's CPU grid.

**Done when.** `cargo test -p euc_env_water`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- check-server`; `cargo run -p xtask -- ci`.

**Review.** No renderer, `std::time` or default-hasher type in the crate; every
transcendental on a sampled path is IEEE-only. `WaterQuery` answers depend on nothing but the
world's bodies, its ocean settings and the tick.

**Built (review).** As above. Provisional on: none (MATH-05 is done). Choices made here:
- **A crate of its own, as the spec has it (ENV-D5).** `euc_env_water` is `shared` at L3 with
  peers `euc_weather` (the wind that raises the sea) and `euc_terrain` (the bed, river
  splines). The terrain edge is new to the spec's Interface requests ("depends only on core/*
  and `euc_weather`"), so the bed lives with water rather than every caller passing depths;
  terrain never depends on water.
- **Simulation time, not game time.** Tick `n` is `n / tick_hz` seconds. Game time runs at the
  clock's time scale (120 by default), which would make waves race; the spec's
  `EnvironmentSnapshot` world time does not exist yet, so the tick is the shared clock.
- **Gerstner swell first, the FFT later.** A sum of up to 32 Gerstner waves is exact to
  evaluate anywhere, needs no per-tick work and is the same list the GPU can draw (ENV-07
  adds its detail cascades over it, visual only). The CPU FFT cascade comes with ENV-07, where
  it must match the GPU's.
- **The point above `(x, z)` by Newton.** Gerstner waves move water sideways, so the surface
  over a point is where some other point's water went. Two Newton steps on the 2×2
  displacement Jacobian invert it to well under a millimetre at the steepest allowed sea
  (`MAX_CHOPPINESS` 0.9 keeps the surface from folding); a fixed count keeps it deterministic.
- **Own fused `sin_cos`.** `det::soft` reduces the argument twice for a sine and a cosine of the
  same phase. `trig.rs` reduces once with the same Cody-Waite split and polynomials, rounding
  with the 1.5·2^52 trick instead of a libm call; it matches `det::soft` within 1e-12. It is
  IEEE-only, so the answer is the same whatever `det::set_strict` says.
- **Bodies are named by the caller** (`insert(id, body)`), so server and clients name a body
  alike whatever order its cell streamed in. Overlaps go by priority, then the higher surface,
  then the greater id; the defaults put rivers over the ocean they run into.
- **Rivers from terrain splines stand on the spline.** The cook flattens a river spline's
  ground to the spline's height, so that is the bed on the centre line and the water stands
  `depth_m` above it.
- **`has_water` takes `&DAabb`**, world bounds in `f64`, where the spec sketch had a local
  `Aabb`; a query far from the origin has no local frame to be in.
- **A new sea blends** over `blend_ticks` and the one before is remembered, so a rollback of a
  few ticks reads what it read before.
- Not built: drawing (ENV-07, ENV-08), flow maps, lake wind waves, ripples (visual only),
  the CPU FFT cascade, the agent surface (`r.env.water_sample`, `r.env.list_water_bodies`),
  a plugin that keeps a `WaterWorld` in step with streamed `WaterBody` entities.

Still open:
- **Perf: the budget is not met.** On this container (Xeon at 2.1 GHz, where the platform's
  `sin` plus `cos` take 15 ns) a sample over the bench's 12-wave sea took 0.94 µs and a
  64-point batch 40 µs, against 80 ns (hard 150 ns) and 2 µs (hard 4 µs). A direct sum costs
  waves × three passes; the spec's budget assumes grid lookups. The way to it is ENV-07's per-
  tick CPU grid (the 64² cascade, sampled by lookup); until then a game can draw fewer waves.
  Taken by ENV-20 (P4), which makes the evaluator cheap instead of adding a grid.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch27-ruling-A.md (Protected paths). `engine/layers.ron` is protected: the new crate at L3 and the peers
  `euc_env_water` → `euc_weather` and `euc_env_water` → `euc_terrain`.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch27-ruling-A.md P14. The benches on the reference runner (none recorded here).
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-28): the ARM and Windows run of `the_same_water_gives_the_same_bits`, reviews/done-sweep/batch27-ruling-A.md.
- Cross-platform bits: IEEE-only by construction, run on x86-64 only; an ARM64 run of
  `the_same_water_gives_the_same_bits` against x86-64's bits is not done.
- Lake outlines are tested point by point (fine for hundreds of points, slow for tens of
  thousands); no holes (an island is dry bed or a body of its own).
- The board was not updated (the engine MCP server did not connect).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, with #632 retro-reviewed and clear (`reviews/done-sweep/retro-ENV-02.md`) and its `engine/layers.ron` change approved; carries: the benches to VER-20 (P14), the cross-platform bits to VER-23; record `reviews/done-sweep/ENV-02.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### ENV-20 Water queries within their budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ENV-02 | done |

**Goal.** A `WaterQuery` sample and a hull's 64-point batch cost what the module's budget table
allows (80 ns, hard limit 150 ns; 2 µs, hard limit 4 µs), so vehicles, swimming and AI can sample
the sea every tick on a server and its clients without the ocean dominating the frame. ENV-02's
answers measured 0.94 µs and 40 µs on a 12-wave sea because each sample sums every Gerstner wave
directly in `f64`, three times over for the Newton steps. Every determinism property ENV-02 has
stays: bit-identical across runs, worker counts and `det` strict mode; the batch gives the single
sample's bits; a rollback reads what it read before; 90 km from the origin within 1e-4 m. The
error against ENV-02's direct sum is stated as a bound and held by tests.

ENV-02 put the fix, a per-tick CPU wave grid sampled by lookup, into ENV-07's scope, which is P5;
this WP brings it to P4. It decides how (see Built): a grid cannot cover ENV-02's sea, so the
evaluator itself is made cheap, and the grid stays with ENV-07's CPU FFT cascade.

**Read first.** Module spec: "Water", "Performance budgets" (the `WaterQuery` rows and the
server update row), "Testing and acceptance criteria" (Determinism, Large world), "Risks and open
questions" (cross-platform float determinism). ENV-02 in full, its Built paragraph above all.
`euc_env_water`: `waves.rs` (`WaveSet::eval`, `Phases`), `trig.rs`, `world.rs` (`OceanAt`,
`sample_with`, the cell index), `tests/water.rs`, `tests/bench.rs`. `euc_math`: `soa.rs` (the
lane-loop style the engine vectorises with), `det.rs`. Workspace `clippy.toml` (the lookup-only map
rule).

**Change.** `crates/rendering/euc_env_water`: new `src/kernel.rs` (the evaluator); `src/waves.rs`
(`WaveSet` holds a `Kernel`; ENV-02's `f64` sum stays as the test reference); `src/world.rs` (a
batch answers its ocean points a block at a time; the ground-cell index becomes a fixed-hash
table); `src/trig.rs` (the `f64` `sin_cos` is the reference's, test only); `src/lib.rs`;
`tests/water.rs` (the closed-form test holds the stated bound). The module spec, this build spec
(ENV-02's perf note, ENV-07's scope) and `progress.md`. No new crate, dependency, layer edge or
setting.

**API.** No public change. `WaterQuery`, `WaterWorld` and `OceanSettings` keep their signatures;
what changes is the answer's precision, now stated (Tests). Inside the crate:

```rust
pub(crate) const BLOCK: usize = 16;
pub(crate) struct Kernel { /* the waves a lane each, f64 wavenumbers, f32 coefficients */ }
impl Kernel {
    pub fn new(waves: impl ExactSizeIterator<Item = KernelWave>) -> Kernel;
    pub fn eval(&self, base: &[f64; MAX_WAVES], x: f64, z: f64) -> SurfacePoint;
    pub fn eval_block(&self, base: &[f64; MAX_WAVES], x: &[f64; BLOCK], z: &[f64; BLOCK],
        out: &mut [SurfacePoint; BLOCK]);
}
impl WaveSet {
    pub fn eval(&self, phases: &Phases, x: f64, z: f64) -> SurfacePoint;       // the kernel
    pub fn eval_block(&self, phases: &Phases, x: &[f64; BLOCK], z: &[f64; BLOCK],
        out: &mut [SurfacePoint; BLOCK]);
    #[cfg(test)] pub fn reference(&self, phases: &Phases, x: f64, z: f64) -> SurfacePoint;
}
```

**Steps.**
1. Measure ENV-02's sample and batch in a release build; find where the time goes.
2. The kernel: each wave's phase at the asked point formed and reduced by whole turns in `f64`
   (the anchor, which keeps 90 km precise), then the two Newton steps and the surface in `f32`:
   the Newton offset is metres, so it adds tens of radians at most to an anchor. A branch-free
   `f32` `sin_cos` (Cody-Waite reduction, Taylor polynomials on a quarter turn, the quadrant by
   bit masks). Two kernels with the same per-point operations in the same order: one point
   across the waves (`eval`), and [`BLOCK`] points across the points (`eval_block`), whose
   innermost loops are plain loops over arrays the compiler vectorises.
3. `WaterWorld::sample_batch` queues the points the ocean may take and answers them a block at a
   time; `sample` takes the single kernel. The ground-cell index becomes an open-addressed table
   under a fixed hash, built from the sorted map, looked up only.
4. Tests: the kernel against the `f64` reference within the stated bound on five seas, the block
   against the single kernel bit for bit; ENV-02's tests unchanged but the closed form's
   tolerance, which now is the stated bound.
5. The benches, three runs each, serial; the docs.

**Tests.** Unit (`waves.rs`): `the_kernel_holds_the_f64_reference` (20,000 random points each on
four drawn seas from 4 to 30 m/s, the steepest allowed among them, and a hand-made sea of 32 waves
from 0.5 m to 2 km, within 100 km of the origin and 1e7 s of tick zero: the height within
1e-6 × (1 m + ΣA), the normal within 1e-6 × (1 + ΣAk² × (1 m + Σchop)), the flow within
1e-6 × (1 m/s + Σω(A + chop))); `a_block_is_the_single_kernel_bit_for_bit` (three seas, far
points); the closed form and Newton's residual on both the reference and the kernel. `kernel.rs`:
`sin_cos_matches_std_in_every_quadrant` (within 1e-6 over ±2000 rad). `tests/water.rs`: every
ENV-02 test, `the_ocean_matches_its_waves_closed_form` within the stated bound instead of 1e-9.
`tests/bench.rs`: unchanged.

**Settings.** None. `r.env.water.cpu_fft_res` stays ENV-07's.

**Done when.** `cargo test -p euc_env_water`; the benches by hand
(`cargo test --release -p euc_env_water --test bench -- --ignored --nocapture --test-threads=1`);
`cargo run -p xtask -- check-server`; `cargo run -p xtask -- ci`.

**Review.** No `unsafe`, intrinsic, target feature or new dependency: the vectorisation is the
compiler's, over plain loops. Every point's arithmetic is the same in both kernels (no sum
reordered between them). The bound is stated, measured well inside it, and not widened to pass.

**Built (review).** As above. Provisional on: none (ENV-02 is in review; this builds on its
crate). Choices made here:
- **No per-tick grid: the evaluator is made cheap instead.** A grid sampled by lookup must cover
  every place a query lands. ENV-02's sea is up to 32 Gerstner waves of any direction and
  wavelength, whose sum is not periodic, so no finite grid covers a world. A periodic tile needs
  every wave on its lattice, as an FFT ocean's bins are: that would change the waves the renderer
  draws and the ones games give by hand, and to hold the drawn sea (wavelengths over a factor of
  15, from 0.7 to 2.7 times the peak frequency) to a centimetre with bilinear lookups a tile needs
  about 0.5 m spacing over several hundred metres, 10^5 to 10^6 nodes summed every tick against a
  0.05 ms update budget. Tiles built only where queries land cost more than they save: a 12 m
  hull's 64 points need about 700 nodes at that spacing, each a full wave sum. So the grid stays
  with ENV-07's CPU FFT cascade, which lives on a lattice anyway and must match the GPU's, and
  ENV-20 makes the direct sum fast. The server's per-tick water update is now nothing at all.
- **`f32` after an `f64` anchor.** Phases far from the origin need `f64`; nothing after the
  reduction does. Measured against ENV-02's `f64` sum the kernel is within a sixth of the stated
  height bound on the drawn seas (3.8 µm on a 30 m/s storm whose amplitudes sum to 24 m) and a
  quarter of each bound on the hand-made 32-wave sea. ENV-02's 1e-9 closed-form tolerance was the
  `f64` sum's rounding, not a requirement; a micrometre is far below anything buoyancy feels.
- **Same bits from both kernels, and on every machine.** Each sum over the waves runs in wave
  order in both kernels, so the batch gives the single sample's bits (ENV-02's test holds, and a
  new one checks every lane). The code is IEEE operations only, Rust contracts no fused
  multiply-add, and vectorising elementwise operations changes no result, so the answer does not
  depend on how much the compiler vectorises, on worker count or on strict mode.
- **Blocks of 16 points.** 8 and 32 measured slower. A batch queues the points the ocean may take
  (after the bodies' priorities) and answers them a block at a time; the last block repeats its
  first point in the unused lanes and drops their answers.
- **The cell index as a fixed-hash table.** The `BTreeMap` lookup cost tens of nanoseconds a
  sample; an open-addressed table built from the sorted map costs a hash and a probe. It is only
  looked up, so its order changes nothing (the clippy rule's "lookup-only" case; no `HashMap`).
- Not built: a third Newton pass by rotation from the second (it would save about a fifth, at the
  cost of a bound that depends on the second step being small); AVX2 builds.

Measured on this container (Intel Xeon at 2.1 GHz, 4 vCPUs, the x86-64 baseline target: SSE2
only), release, benches serial, medians of three runs:

| Bench | ENV-02 | ENV-20 | Target (hard limit) |
|---|---|---|---|
| `bench_water_sample` | 956 ns | 276 to 300 ns | 80 ns (150 ns) |
| `bench_water_batch` (64 points) | 41 µs | 11.2 to 13.3 µs | 2 µs (4 µs) |

The kernel alone takes about 190 ns for one point and 120 ns a point in a block; ENV-02's sum
takes 650 ns. **The hard limits are not met on this container.** A block runs at about 55 `f32`
operations per wave per Newton pass, three passes over 12 waves, four lanes wide on SSE2, which is
the throughput this core gives; a single sample is bound by the latency of three dependent passes.

Still open:
- Filed as ENV-30 (delegated review, Decision Maker, 2026-12-08): **Perf: the hard limits are not met here** (above). The reference runner is faster per core
  (clock), so the single sample may fall under 150 ns there; the batch needs about three times
  this container's speed to reach 4 µs at 12 waves. The ways on, smallest first: a game draws
  fewer waves (cost is linear in them); an x86-64-v3 (AVX2) build doubles the lanes with no code
  change; the rotation pass above; ENV-07's cascade carrying the wind sea, with fewer Gerstner
  swell waves summed directly.
- Carried: VER-20 already holds ENV-02's `bench_water_sample` and `bench_water_batch` line, which runs this kernel (2026-12-08: 333.07 ns and 10.30 µs on the 4-vCPU container, `ci-logs/sweep2/extra-b36.log` L557 and L560).
- Carried: VER-23 already holds ENV-02's `the_same_water_gives_the_same_bits` run on ARM and Windows, which runs this kernel.
- The board was not updated (the engine MCP server did not connect).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch36-ruling-b.md` B5, #637 (`2d9829ca`) read on main; the hard limits filed as ENV-30; benches by hand in `ci-logs/sweep2/extra-b36.log` L535 to L565; record `reviews/done-sweep/ENV-20.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Every dependency is `done`.

### ENV-03 Atmosphere LUTs, sky and aerial perspective

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WTHR-02 | done |

**Goal.** A game can draw a physically based sky from the time of day and the weather: the
Hillaire 2020 atmosphere with its transmittance, multi-scattering and sky-view LUTs, an
aerial-perspective volume over geometry, the sun and moon discs and a star field. Every GPU pass
has a CPU reference, and the sky at twelve sun elevations is held by goldens.

**Read first.** Module spec: "Atmosphere and sky", What to build items 1, 2 and 15, "Testing and
acceptance criteria" (the unit and golden rows), the invariants. Hillaire, "A Scalable and
Production Ready Sky and Atmosphere Rendering Technique" (EGSR 2020), sections 4 and 5.
`euc_env_render/src/feature.rs` and `sky.rs` (the pass this WP extends), `euc_weather`'s
`celestial.rs` (`CelestialState`, the direction convention) and `state.rs` (`WeatherState`),
`euc_post/src/feature.rs` (`post.lut_bake`, the pattern for a compute pass that writes a LUT).

**Change.** `euc_env_render`: `src/atmosphere.rs` (the model on the CPU), `src/stars.rs`,
`src/atmosphere_gpu.rs` (shaders, LUT textures, bakes), all new; `src/feature.rs` (the atmosphere
sky model on the `env.sky_fog` pass, the `env.atmosphere` and `env.stars` passes), `src/settings.rs`,
`src/lib.rs`; `tests/atmosphere.rs` and `tests/goldens/sky_*.png` (new); `Cargo.toml`
(`euc_verify` as a dev-dependency, for PNG and FLIP). `environment.settings.ron`: three keys.

**API.**

```rust
// atmosphere.rs
pub struct AtmosphereParams {                 // Earth by default; per kilometre
    pub rayleigh_scattering: [f32; 3], pub rayleigh_scale_height_km: f32,
    pub mie_scattering: f32, pub mie_absorption: f32, pub mie_anisotropy: f32,
    pub mie_scale_height_km: f32,
    pub ozone_absorption: [f32; 3],
    pub planet_radius_km: f32, pub atmosphere_height_km: f32,
    pub ground_albedo: [f32; 3],
}
pub const TRANSMITTANCE_LUT_SIZE: [u32; 2] = [256, 64];
pub const MULTI_SCATTER_LUT_SIZE: [u32; 2] = [32, 32];
pub const SKY_VIEW_LUT_SIZE: [u32; 2] = [192, 108];
pub const AERIAL_VOLUME_SIZE: [u32; 3] = [32, 32, 32];
pub fn transmittance_uv(p: &AtmosphereParams, r_km: f32, mu: f32) -> [f32; 2];
pub fn transmittance_r_mu(p: &AtmosphereParams, uv: [f32; 2]) -> (f32, f32);
pub fn sky_view_uv(p: &AtmosphereParams, r_km: f32, frame: &SkyViewFrame, dir: Vec3) -> [f32; 2];
pub fn sky_view_dir(p: &AtmosphereParams, r_km: f32, frame: &SkyViewFrame, uv: [f32; 2]) -> Vec3;
pub fn transmittance_to_top(p: &AtmosphereParams, r_km: f32, mu: f32) -> [f32; 3];
pub struct AtmosphereLuts { /* transmittance and multi-scattering tables */ }
impl AtmosphereLuts {
    pub fn build(p: &AtmosphereParams) -> Self;
    pub fn transmittance(&self, r_km: f32, mu: f32) -> [f32; 3];
    pub fn multi_scatter(&self, r_km: f32, mu_light: f32) -> [f32; 3];
}
pub struct AtmosphereLight { pub to_light: Vec3, pub illuminance: [f32; 3] }
pub fn sky_luminance(luts: &AtmosphereLuts, lights: &[AtmosphereLight], altitude_km: f32,
    dir: Vec3, steps: u32) -> [f32; 3];
pub fn aerial_perspective(luts: &AtmosphereLuts, lights: &[AtmosphereLight], altitude_km: f32,
    dir: Vec3, distance_km: f32, steps: u32) -> ([f32; 3], f32);
pub struct AtmosphereSky { pub params: AtmosphereParams, pub sun_illuminance_lux: f32, /* discs, sea level */ }
pub struct SkyInputs { pub to_sun: Vec3, pub to_moon: Vec3, pub moon_phase: f32, /* pole, sidereal angle, haze, cloud and snow cover */ }
impl SkyInputs {
    pub fn from_weather(celestial: &CelestialState, weather: &WeatherState, snow_cover: f32) -> Self;
}
pub struct GroundLight { pub to_light: Vec3, pub color: [f32; 3], pub illuminance_lux: f32, pub body: SkyBody }
pub fn ground_light(sky: &AtmosphereSky, inputs: &SkyInputs, altitude_m: f32) -> GroundLight;
pub fn moon_illuminance_lux(moon_phase: f32) -> f32;
pub fn refracted_elevation_deg(elevation_deg: f32) -> f32;

// stars.rs
pub struct Star { pub ra_rad: f32, pub dec_rad: f32, pub magnitude: f32, pub bv: f32 }
pub struct StarCatalogue { /* stars */ }
impl StarCatalogue {
    pub fn procedural(seed: u64, count: u32) -> Self;
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, StarError>;
    pub fn to_bytes(&self) -> Vec<u8>;
}
pub fn star_basis(celestial_pole: Vec3, sidereal_angle_rad: f32) -> [Vec3; 3];
pub fn star_direction(basis: &[Vec3; 3], ra_rad: f32, dec_rad: f32) -> Vec3;
pub fn star_illuminance_lux(magnitude: f32) -> f32;

// feature.rs
impl EnvironmentHandle {
    pub fn set_atmosphere(&self, sky: Option<AtmosphereSky>);   // None: the analytic sky
    pub fn set_sky_inputs(&self, inputs: SkyInputs);
    pub fn set_star_catalogue(&self, stars: StarCatalogue);
    pub fn atmosphere_outputs(&self, view: ViewId) -> Option<AtmosphereOutputs>;
}
pub struct AtmosphereOutputs { pub transmittance_lut: Texture, pub multi_scatter_lut: Texture,
    pub sky_view_lut: Texture, pub aerial_perspective: Texture }
pub const ATMOSPHERE_PASS: &str = "env.atmosphere";
pub const STARS_PASS: &str = "env.stars";
```

**Steps.**
1. The model on the CPU, in `f64` inside: medium densities, the two phase functions, ray and
   sphere, the Bruneton transmittance mapping and Hillaire's sky-view mapping (non-linear about
   the horizon; azimuth about the sun, both ways, denser near it), 40-step transmittance, the
   multi-scattering integral (64 directions, 20 steps), the sky raymarch over up to two lights
   and the aerial-perspective march. These are the references.
2. The same model in WGSL, shared by four compute shaders that write `Rgba16Float` storage
   textures. Transmittance and multi-scattering are baked in `prepare` when the parameters
   change by more than 0.5%; the sky-view LUT per view when a light moved 0.1 degrees, the
   parameters were baked or the eye's altitude changed; the aerial-perspective volume per view
   every frame. Slices are spaced on the square of the distance.
3. `env.sky_fog` in the atmosphere model: sky pixels read the sky-view LUT, add the sun disc (limb
   darkened, through the transmittance LUT, its hue kept under the half-float limit), the moon disc
   lit from the sun's side, and the lit ground below the horizon; geometry gets aerial perspective,
   then the height fog, in one premultiplied blend. The fog's colour is the LUT's horizon.
4. `env.stars`: one instanced quad per star from a storage buffer, turned by the pole and the
   sidereal angle, dimmed by the transmittance LUT, the cloud cover and the fog, on sky pixels only.
5. `SkyInputs::from_weather`: directions with refraction, haze from humidity, fog and dust, and
   `ground_light` so a game can set lighting's directional light from the same sky.
6. Settings and the `atmosphere_luts` debug view.

**Tests.** `atmosphere.rs` unit tests: mapping round trips (1e-4); the vertical optical depth
against its closed form; transmittance against `exp(-tau / sin(elevation))` at high sun; both
phase functions integrate to one; energy is conserved in a non-absorbing atmosphere over a black
ground (direct plus diffuse down plus diffuse up equals what came in, within 5%); the sun's
colour reddens as it sets; the moon's illuminance against the magnitude formula; refraction.
`stars.rs`: the pole star sits on the pole, a star on the meridian at the sidereal angle, the
catalogue's bytes round trip, the procedural catalogue's counts on a fixed seed.
`tests/atmosphere.rs` (GPU): each LUT against the CPU model at sample texels; sky pixels against
`sky_luminance`; aerial perspective over a far box against `aerial_perspective`; the sun disc's
colour at noon and at sunset; stars land where `star_direction` says and vanish by day under
exposure; the LUTs are not rebaked when nothing changed; `sky_goldens`: twelve sun elevations
against the CPU reference image (FLIP mean at most 0.05, luminance within 5%) and, on a software
driver, against `tests/goldens/sky_*.png`.

**Settings.** `r.env.sky_view_steps` (Int 8 to 64, default 32, tiers 16/24/32/48, live),
`r.env.aerial_perspective` (Toggle, default on, live), `r.env.aerial_far_km` (Float 8 to 256,
default 64, live).

**Done when.** `cargo test -p euc_env_render`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** No exposure is baked into any sky value (invariant 4). `euc_weather` gains nothing.
The analytic sky's tests pass unchanged. Every GPU pass has its CPU reference (module rule 3).

**Built (review).** As above. Provisional on: WTHR-02 (review). Choices made here, for a person
to confirm:
- **Opt-in, not the default.** `set_atmosphere(None)` is the default and keeps the analytic sky,
  so games on the engine today look the same. Making the atmosphere the default is a later call.
- **The atmosphere owns its lights.** In this model the sun and moon come from `SkyInputs`, not
  from lighting's `lighting.sun`: the sky needs the sun's illuminance outside the atmosphere
  (128,000 lux by default) and its direction after sunset, which lighting's ground-level light
  does not carry. `ground_light` gives the game the matching light for lighting.
- **Azimuth both ways about the sun** in the sky-view table, at half Hillaire's resolution on each
  side, because the moon lights the same table and breaks his symmetry.
- **Transmittance by exact layer integrals.** A midpoint sample missed the 1.2 km aerosol layer
  by 3% at 40 steps; each step now integrates the exponential layers exactly along a straight
  climb. Same cost, and the vertical optical depth matches its closed form within 1%.
- **Aerial slices on the square of the distance** to `r.env.aerial_far_km` (64 km), so the first
  slice is 16 m deep and the last 4 km. The spec gives the volume's size and not its reach.
- **A procedural star field** with the naked-eye counts by magnitude, since no game data may sit
  in this repository and no catalogue is licensed in. `StarCatalogue::from_bytes` reads a real one.
- **The moon** is a sphere lit by the sun's direction (Lambert), with Allen's magnitude against
  the phase angle for its light on the sky; the spec says "Hapke-lite", which this is not.
- **Weather to haze:** `1 + 2 × (humidity above 60%) + 30 × fog_density` on the Mie density, and
  stars dimmed by `1 − cloud_cover`. Both are placeholders until fog (ENV-05) and clouds (ENV-06).
- **The golden reference** is the CPU model raymarched per pixel at 64 steps, not the spec's
  spectral path tracer, which does not exist. The spec's thresholds (FLIP mean 0.05, luminance
  5%) hold at all twelve elevations, with the luminance measured against a floor of 0.2 mnit:
  at −18° the sky is 0.05 mnit and the 32-step table is 5.5% under the reference.
- **Goldens are PNGs in the crate** (`tests/goldens`, `EUC_ENV_BLESS=1`, software driver only), as
  `euc_ui` keeps its own; the project's `GoldenStore` has no approved entries or task board here.
- The eye's altitude rides beside its radius in the view uniform, and `1 − exp(−x)` uses its
  series for small `x`: in single precision the radius holds the altitude to half a metre.

Still open:
- Views from space, anti-aliased or sub-pixel discs, airglow, shadowed aerial perspective, light
  pollution (`r.env.light_pollution` waits for lighting's per-cell scalar), a star catalogue
  cook, sky light capture (ENV-04), and `env_aerial_perspective()` for translucent materials.
- No GPU timing budget was measured: lavapipe only.
- Person check (delegated, Decision Maker, 2026-11-20): goldens met, each anchored by FLIP ≤ 0.05 to the CPU reference at every elevation.
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): cargo test -p euc_env_render on a real GPU, and the GPU timing budget.
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-20): the sky across a day in a game, by eye.
- Person check (delegated, Decision Maker, 2026-11-20): the opt-in default: met; the weather-to-haze mapping is a placeholder that ENV-05 and ENV-06 replace (reviews/done-sweep/batch9-ruling-b.md B4).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-b.md` B4 (doubled sample, passed), with the goldens approved (delegated), the real-GPU run and timing carried to VER-20, the look across a day carried to VER-23, and the haze and star-dimming placeholders added to ENV-05's and ENV-06's scopes; record `reviews/done-sweep/ENV-03.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### ENV-04 Sky light capture

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ENV-03 | done |

**Goal.** With the atmosphere on, the sky lights the scene: the feature projects the sky it
draws (the atmosphere's scattering and the lit ground below the horizon, without the sun and
moon discs, which lighting's directional light already carries) onto L2 spherical harmonics on
the GPU, reads them back without stalling, and hands lighting the matching `SkyLight`. Today the
atmosphere draws a sky that lights nothing: lighting keeps whatever sky light a game set.

This WP was "Sky SH and cubemap capture". It is split: the SH capture and its hand-off to
lighting's two-hemisphere `SkyLight` are here; the 128² cubemap (amortised over six frames) and
lighting reading the SH or the cubemap itself (a change to lighting's `SkyLight` and resolve,
another module) are ENV-14.

**Read first.** Module spec: What to build 3, "Integration contracts" (lighting-gi), task
slicing step 3, the Implementation status of ENV-03. `euc_env_render/src/atmosphere.rs`
(`atmosphere_radiance`, `sky_view_*`, `ground_radiance`), `atmosphere_gpu.rs` (the sky-view
pass, `atmo_sky_pixel`), `feature.rs` (`build_atmosphere`, `ViewLuts`, `SkyViewBake`).
`euc_lighting`: `SkyLight`, `LightingHandle::set_sky` and `sky_radiance`. `euc_rhi`:
`Device::read_buffer_async`, `Readback`.

**Change.** `euc_env_render`: `src/capture.rs` (new: `SkySh`, the direction set, the CPU
reference), `src/atmosphere.rs` (the radiance without discs), `src/atmosphere_gpu.rs` (the
capture shader and pipeline; `atmo_sky_pixel` split so the capture and the sky share the sky
and ground part), `src/feature.rs` (the pass, the readback, the hand-off), `src/lib.rs`,
`tests/gpu.rs`. No new crate edge; no setting.

**API.**

```rust
/// Radiance as L2 spherical harmonics: nine RGB coefficients, real basis, in nits.
pub struct SkySh { pub coefficients: [[f32; 3]; 9] }
impl SkySh {
    pub const ZERO: SkySh;
    pub fn basis(dir: Vec3) -> [f32; 9];
    /// Monte Carlo projection of radiance samples over directions that cover the sphere
    /// evenly (each sample weighs 4π / n).
    pub fn project(samples: impl IntoIterator<Item = (Vec3, [f32; 3])>) -> SkySh;
    pub fn radiance(&self, dir: Vec3) -> [f32; 3];
    /// Irradiance on a surface facing `normal` (the cosine lobe convolved), in lux.
    pub fn irradiance(&self, normal: Vec3) -> [f32; 3];
    /// The cosine-weighted mean radiance over the upper and the lower hemisphere:
    /// what lighting's `SkyLight` holds.
    pub fn hemispheres(&self) -> ([f32; 3], [f32; 3]);
}
pub const SKY_CAPTURE_DIRECTIONS: u32 = 1_024;
pub fn sky_capture_direction(index: u32) -> Vec3;      // a spherical Fibonacci set
/// CPU reference: the sky the capture sees, marched with `steps` samples.
pub fn capture_sky(sky: &AtmosphereSky, inputs: &SkyInputs, luts: &AtmosphereLuts,
                   altitude_km: f32, steps: u32) -> SkySh;
pub const SKY_CAPTURE_PASS: &str = "env.sky_capture";

impl EnvironmentHandle {
    /// Capture the atmosphere's sky for lighting (off by default).
    pub fn set_sky_capture(&self, on: bool);
    pub fn sky_capture(&self) -> bool;
    /// The last capture read back.
    pub fn sky_sh(&self) -> Option<SkySh>;
}
```

**Steps.**
1. `SkySh` and the direction set on the CPU, with the cosine convolution (π, 2π/3, π/4) for
   `irradiance`; `hemispheres` is `irradiance(±Y) / π`.
2. The CPU reference: `atmosphere_radiance` without the discs, over the direction set.
3. The GPU pass at the Lighting insertion point, for the main view only, after
   `env.atmosphere` baked its sky-view table: one invocation a direction, `atmo_sky_light`
   (the scattering from the sky-view table plus the lit ground), projected and summed per
   workgroup in shared memory into a small storage buffer of partial sums. It runs when the
   view's sky-view table was baked this frame or no capture was read back yet, and never while
   a readback is in flight.
4. In the next prepare the feature starts an async readback of the partial sums; when it
   lands, it sums them into a `SkySh`, keeps it on the handle and, with a lighting handle,
   calls `LightingHandle::set_sky` with the hemispheres (intensity scale 1). The analytic sky
   keeps its own hand-off; capture only acts with the atmosphere on.

**Tests.** Unit: a constant sky projects to one coefficient and gives back its radiance, `πL`
irradiance and equal hemispheres; a cosine lobe's irradiance matches the analytic value; the
direction set is unit and balanced (its mean is near zero). CPU reference: a day sky's upper
hemisphere is brighter and bluer than a night sky's, and the lower hemisphere is the lit
ground's. GPU (lavapipe): the captured SH matches `capture_sky` within the tolerance ENV-03's
sky-view tests use; the gate, with lighting: after frames with capture on, lighting's
`sky_radiance` is the capture's hemispheres; with capture off, lighting's sky is left alone;
no capture runs while the sun stands still.

**Settings.** None. `r.env.sky_capture` is not added: the handle turns it on, as it turns the
atmosphere on.

**Done when.** `cargo test -p euc_env_render`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** The capture never stalls the CPU on the GPU (one readback in flight at most);
it costs nothing while the sun and the eye hold still; the sky the capture sees is the sky
the pass draws, minus the discs.

**Spec.** Task slicing step 3.

**Built (review).** As above: `src/capture.rs` (`SkySh`, `sky_capture_direction`,
`capture_sky`), `atmosphere_sky_light` in `atmosphere.rs`, the `env.sky_capture` pass and
`capture_from_sums` in `atmosphere_gpu.rs`, and the readback and hand-off in `feature.rs`
(`EnvironmentHandle::set_sky_capture`, `sky_capture`, `sky_sh`, `sky_captures`; the
`env.sky_captures` counter). Provisional on: nothing (ENV-03 is done). Choices made here:
- **The sky without the discs.** The sun and the moon reach surfaces as lighting's directional
  light (`ground_light`); a disc in the capture would light them twice. The lit ground below
  the horizon is in, as the sky pass draws it, so the lower hemisphere is the ground's bounce.
- **A spherical Fibonacci set of 1,024 directions, sampled from the sky-view table**, not a
  cubemap: every direction weighs the same `4π / n`, so the projection needs no texel solid
  angles, and the table is the one the sky pass reads, so the capture and the drawn sky agree.
  `atmo_sky_pixel` was split so both call one `atmo_sky_light`; the sky goldens are unchanged.
- **Per-workgroup sums in shared memory, the last sixteen added on the CPU** (in `f64`): no
  second dispatch and no float atomics, which WGSL lacks.
- **The readback starts in the next prepare and is taken when it lands** (`read_buffer_async`),
  so the sky light trails the sky by two or three frames and the CPU never waits. One capture
  is in flight at most; a sky-view bake while one is in flight is captured after it lands.
- **Captured when the main view's sky-view table is baked** (the sun or the moon moved 0.1°,
  their light changed, the eye's altitude moved, the medium changed) and once after capture is
  turned on, so a still sky costs nothing.
- **Off by default, with no setting.** It changes what lights a scene, so a game turns it on
  with the atmosphere; existing scenes keep their sky light. A setting (`r.env.sky_capture`)
  can follow once the module spec names one.
- **Lighting gets two hemispheres**, `SkySh::hemispheres` (the cosine-weighted mean radiance
  above and below the horizon, `irradiance(±Y) / π`), because that is the `SkyLight` lighting
  has. Lighting reading the SH itself is ENV-14, with the 128² cubemap.

Tests: in `capture.rs`, the direction set is unit and balanced, a constant sky is its first
coefficient with `πL` irradiance and equal hemispheres, a clamped cosine's irradiance is
2π/3 within L2's error and a linear sky's is exact, and the reference tells day from night and
sees the lit ground. In `tests/atmosphere.rs` (lavapipe): `the_sky_capture_matches_the_cpu_reference`
(off by default; on, every coefficient within 5% of the sky's mean of `capture_sky`'s 32-step
march, and the hemispheres within 5%) and `lighting_takes_the_captured_sky` (the gate: the atmosphere
alone leaves lighting's sky unset; with capture on, `LightingHandle::sky_radiance` is the
capture's hemispheres; a still sun is not captured again; a setting sun is, and lighting
follows; off, lighting keeps the last capture).

Still open:
- ENV-14: the cubemap, and lighting reading the SH instead of two hemispheres.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch27-ruling-A.md P15. A run on real GPU hardware (the tests ran on lavapipe); no golden was added.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, with #600 retro-reviewed and clear (`reviews/done-sweep/retro-ENV-04.md`); carry: a real GPU run to VER-20 (P15); record `reviews/done-sweep/ENV-04.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### ENV-14 Sky cubemap capture and lighting reading the sky's SH

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ENV-04 | done |

**Goal.** With sky capture on, lighting is lit by the sky the atmosphere draws, not by two flat
hemispheres: diffuse ambient from the captured L2 SH (so a low sun lights the side of a wall
that faces it more than the far side), and the sky's specular from a 128² cubemap prefiltered
for roughness (so a glossy floor reflects the horizon's gradient and a rough one its blur). The
cubemap is drawn a face a frame while the sky changes and not at all while it holds still.

Split from ENV-04, which captured the SH and handed lighting its two hemispheres.

**Read first.** Module spec: What to build 3, "Integration contracts" (lighting-gi: "Sky SH/cubemap
… for `SkyLight`"), the invariants. The ENV-04 Built paragraph above. `euc_env_render`:
`capture.rs`, `atmosphere_gpu.rs` (`SKY_LIGHT_WGSL`'s `atmo_sky_light`, the capture pass),
`feature.rs` (the capture's gate, readback and hand-off). `euc_lighting`: `SkyLight`,
`LightingHandle::set_sky` and `set_sun_occlusion` (the pattern for a texture another feature
fills), `AMBIENT_WGSL` (`sky_radiance`, `sky_irradiance`, `ambient_radiance`), the resolve's
indirect specular and `SSR_WGSL`'s miss, `probes.rs` (`ShL2`, the same basis as `SkySh`). Lighting's
module spec, "Reflections" and "Ambient".

**Change.** `euc_env_render`: `src/capture.rs` (the cube's face directions, mips and roughness,
the GGX prefilter and its CPU twin), `src/atmosphere_gpu.rs` (the `env.sky_cubemap` shader and
pipeline), `src/feature.rs` (the cube texture, the face schedule, the pass, the hand-off),
`src/lib.rs`, `tests/atmosphere.rs`. `euc_lighting` (a minimal hook, with the lighting owner):
`src/feature.rs` (`set_sky_sh`, `SkyCubemap`, `set_sky_cubemap`; 144 bytes more uniform and two
flags; the cube and its sampler in the resolve's group 3 and the SSR group), `src/shaders.rs`
(the sky from the SH and the specular sky from the cube), `src/lib.rs`. No new crate edge; no
setting.

**API.**

```rust
// euc_env_render, capture.rs
pub const SKY_CUBEMAP_SIZE: u32 = 128;
pub const SKY_CUBEMAP_MIPS: u32 = 8;                  // 128² down to 1²
pub const SKY_PREFILTER_SAMPLES: u32 = 64;
/// The direction through (u, v) of a cube face (0..6 is +X, −X, +Y, −Y, +Z, −Z; v down), as
/// the GPU samples a cube texture.
pub fn cube_face_direction(face: u32, u: f32, v: f32) -> Vec3;
pub fn cube_texel_direction(face: u32, mip: u32, x: u32, y: u32) -> Vec3;
/// GGX roughness a mip is filtered for (mip / (mips − 1)), and back.
pub fn cube_mip_roughness(mip: u32) -> f32;
/// The CPU twin of a prefiltered texel: GGX importance samples about `n` (n = v = r),
/// weighted by n·l, of `radiance`; roughness 0 is `radiance(n)`.
pub fn prefilter_sky(radiance: impl Fn(Vec3) -> [f32; 3], n: Vec3, roughness: f32) -> [f32; 3];
pub const SKY_CUBEMAP_PASS: &str = "env.sky_cubemap";

impl EnvironmentHandle {
    /// The sky cubemap once all six faces are drawn (with sky capture on).
    pub fn sky_cubemap(&self) -> Option<SkyCubemap>;
    pub fn sky_cube_faces(&self) -> u64;
}

// euc_lighting
pub struct SkyCubemap { pub texture: Texture, pub mips: u32 }
impl LightingHandle {
    /// The sky's radiance as L2 SH (`ShL2`): replaces the two hemispheres for diffuse ambient
    /// and the sky where nothing better covers a reflection; None (the default) keeps them.
    pub fn set_sky_sh(&self, sh: Option<ShL2>);
    pub fn sky_sh(&self) -> Option<ShL2>;
    /// A cube texture of the sky's radiance, mip m prefiltered for GGX roughness
    /// m / (mips − 1): the sky in reflections where no probe covers the point.
    pub fn set_sky_cubemap(&self, cube: Option<SkyCubemap>);
    pub fn sky_cubemap(&self) -> Option<SkyCubemap>;
}
```

**Steps.**
1. On the CPU: the cube's face mapping (the Vulkan and D3D convention wgpu samples by), the texel
   directions per mip, roughness per mip, a Hammersley set of 64 GGX half-vectors and
   `prefilter_sky` over them.
2. `env.sky_cubemap` (compute, the main view, after `env.atmosphere`): for one face, every mip,
   one invocation a texel: mip 0 is `atmo_sky_light` at the texel's direction; mip m is the
   prefilter of `atmo_sky_light` at roughness m / 7 (the sky is read from the sky-view table,
   not from mip 0, so a face never waits on the others). One dispatch a mip into a storage view
   of that face and mip; a 256-byte uniform slot a mip holds the face and mip.
3. The schedule: a sky-view bake marks all six faces due (as it marks the SH capture due); each
   frame the next due face is drawn, so a moving sun redraws each face every six frames and a
   still sky draws nothing. Once all six have been drawn the handle offers the cube and, with a
   lighting handle, hands it over (`set_sky_cubemap`); turning capture off takes it back.
4. The SH capture's hand-off adds `set_sky_sh` with the captured SH (the hemispheres are still
   set, for the forward-lighting contract that translucent surfaces read).
5. Lighting: with an SH set, `sky_radiance` and `sky_irradiance` read it (the probes' own
   `sh_radiance`, `sh_irradiance`); with a cube set, the resolve's indirect specular, where no
   probe covers the point, samples it at mip `roughness × (mips − 1)`, and an SSR miss at mip 0
   (its ray already follows the lobe). Neither set: the resolve is the same, bit for bit.

**Tests.** Unit (`capture.rs`): the face mapping covers the sphere once (each axis lands on the
centre of its face, neighbouring faces meet at their edges); the prefilter of a constant sky is
that constant at every roughness, of a linear sky at roughness 0 the sky itself, and it blurs a
step more at higher roughness. GPU (lavapipe, `tests/atmosphere.rs`):
`the_sky_cubemap_matches_the_cpu_reference` (texels of every mip of every face against
`sky_cube_texel`, the CPU march prefiltered by `prefilter_sky`, within 6% with a floor of a tenth
of the texel's luminance, the bound the sky-pixel test uses);
`the_cubemap_is_drawn_a_face_a_frame_and_not_while_still`; `lighting_takes_the_sky_sh_and_cubemap`
(with capture on, lighting holds the capture's SH and the whole cube). In `euc_lighting`'s
`tests/gpu.rs`: `the_sky_sh_lights_surfaces_by_direction` (a box's front under a sky brighter
toward +Z is lit 1.4 times its top, as the SH irradiance says, where the hemispheres light both
alike; unset, the image is the hemispheres' bit for bit) and `the_sky_cubemap_is_the_specular_sky`
(a mirror floor under a cube whose colour encodes its direction, laid out by the face table, shows
the reflected direction's colour, so the table is the GPU sampler's; unset, bit for bit).
Lighting's own tests pass unchanged.

**Settings.** None: the cubemap follows `EnvironmentHandle::set_sky_capture`.

**Done when.** `cargo test -p euc_env_render -p euc_lighting`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** Without an SH or a cube set, lighting's output is unchanged bit for bit. No pass runs
while the sky holds still. The sky the cube and the SH see is the sky the pass draws, minus the
discs. Lighting knows nothing of the atmosphere: it takes an SH and a cube texture.

**Spec.** What to build 3; Integration contracts (lighting-gi).

**Built (review).** As above: in `euc_env_render`, `capture.rs` (`cube_face_direction`,
`cube_texel_direction`, `cube_mip_size`, `cube_mip_roughness`, `prefilter_sky`,
`sky_cube_texel`), the `env.sky_cubemap` shader, pipeline and texture in `atmosphere_gpu.rs`, and
the schedule, pass and hand-off in `feature.rs` (`EnvironmentHandle::sky_cubemap`,
`sky_cube_faces`; the `env.sky_cube_faces` counter); in `euc_lighting`, `SkyCubemap`,
`LightingHandle::set_sky_sh`, `sky_sh`, `set_sky_cubemap`, `sky_cubemap`,
`SPECULAR_AMBIENT_WGSL` (`sky_specular`, `ambient_specular`), 144 bytes more uniform (the SH, with
the cube's last mip in the first coefficient's `w`) and two flags. Provisional on: ENV-04
(review). Choices made here, for a person to confirm:
- **Lighting takes an SH and a cube, not the atmosphere.** `set_sky_sh` takes lighting's own
  `ShL2` (the same real basis and order as `SkySh`), and `SkyCubemap` is a texture and a mip
  count, set on the handle like `SunOcclusion`: lighting knows nothing of the environment, and a
  game can hand it a baked sky the same way. `SkyLight` (a reflected component) is unchanged.
- **The SH replaces the hemispheres everywhere lighting reads the sky** (`sky_radiance`,
  `sky_irradiance` in `AMBIENT_WGSL`: the resolve's diffuse ambient, SSGI's misses, the specular
  sky without a cube), through the probes' own `sh_radiance` and `sh_irradiance`. The
  hemispheres are still set, because the forward-lighting contract (translucent surfaces, the
  fog's ambient, the clouds' ambient) carries only them; moving that contract to SH is the
  renderer owner's call.
- **The cube is for reflections only**, where no probe covers the point: the resolve's indirect
  specular reads mip `roughness × (mips − 1)`, an SSR ray that leaves the screen mip 0 (the ray
  already follows the lobe). Diffuse light stays on the SH, which is what an L2 projection is
  good for and costs one uniform read.
- **Prefiltered from the sky-view table, not from mip 0.** Every texel of every mip evaluates
  `atmo_sky_light` at its 64 GGX samples (Hammersley, the split-sum n = v = r), so a face never
  reads the other faces and there is no ordering between faces drawn on different frames. The
  sky without discs is smooth, so 64 fixed samples suffice; the cost is about 1.4 M sky-table
  reads for a whole cube, an eighth of it a frame.
- **Mip m is roughness m / 7**, linear, 128² to 1², `Rgba16Float`, the hardware face convention
  (Vulkan and D3D, as wgpu samples). About 0.8 MB, made with the atmosphere's GPU state.
- **A face a frame after each sky-view bake** (the sun or the moon moved 0.1°, the eye's altitude
  or the medium changed), round robin, so a moving sun redraws each face every six frames and a
  still sky draws nothing; turning capture on marks all six due. Lighting gets the cube once all
  six faces have been drawn, so it never reads an empty face; before that it reads the SH.
- **Off keeps the last sky**, as ENV-04 does: turning capture off stops the passes and leaves
  lighting's SH, hemispheres and cube as they were.
- **`MODEL_RESOURCE_BINDING` moves from 7 to 8** (the cube sits in the resolve's group 3 after
  the sun occlusion map; it shares the LTC table's linear sampler), and lighting's SSGI and SSR
  group gains the cube and a sampler at bindings 3 and 4. Without a cube a 1² black cube is bound
  and the flag skips it. No material module's hash changes: shading models take the constant.

Tests: as above; `the_cube_faces_cover_the_sphere_once` and
`the_prefilter_keeps_a_constant_and_blurs_a_step_more_when_rougher` in `capture.rs`. The GPU cube
matched the CPU twin within 1.9% at worst over 1,748 texels on lavapipe.

Still open:
- ENV-16: clouds in the sky capture (an overcast sky still lights and reflects the clear sky).
- The forward-lighting contract (translucent surfaces, the fog's and clouds' ambient) still
  reads the two hemispheres; it could take the SH with the renderer owner.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P8. The lighting hook (`set_sky_sh`, `SkyCubemap`, `set_sky_cubemap`; 144 bytes of
  uniform, two flags, the cube in the resolve's group 3 moving `MODEL_RESOURCE_BINDING` from 7 to
  8, and the cube and a sampler in the SSGI and SSR group) with the lighting owner.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch28-ruling.md P9. A run on real GPU hardware and the pass's cost (not measured: lavapipe only). No
  golden was added.
- The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-ENV-14.md`); the lighting hook approved (P8); carry: a real GPU run and the pass's cost to VER-20 (P9); record `reviews/done-sweep/ENV-14.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### ENV-05 Volumetric fog and dust

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | ENV-03 | done |

**Goal.** Fog and dust are participating media lit like the scene: a froxel volume per view
holds the medium (a height-fog layer, the weather's fog or dust drifting on the wind, and
local `FogVolume`s), lights it by the sun through lighting's shadow cascades, the local lights
in lighting's froxel lists and the probes or the sky, integrates it front to back and lays it
over everything drawn and the sky. God rays fall out of the shadowed sun; a sealed room stays
dark. The weather's fog no longer thickens the whole atmosphere (ENV-03's haze placeholder).

This WP was "Volumetric fog and dust" at size L. It is split: the volume, its media, its
lighting, the integration and the composite are here; Volume materials in fog volumes (the
MAT-16 stage), temporal reprojection with jittered samples, VFX's smoke density target and
the fog for translucent surfaces and particles (`env_fog_apply()`) are ENV-15.

**Read first.** Module spec: "Volumetric fog", What to build 5, 14 and 15, the invariants (5
and 6), the leaking row of "Testing and acceptance criteria", "Performance budgets" (fog row),
ENV-D3. The ENV-03 and ENV-04 Built paragraphs above. The renderer's forward-lighting contract:
`euc_renderer/src/forward_light.rs` and `FORWARD_LIGHT_WGSL` in `shaders.rs` (`fwd_sun_shadow`,
`fwd_froxel`, `fwd_probe_sh`, `fwd_sky_radiance`). Materials' MAT-16 Built paragraph
(`volume::twin::Integration`, the stage contract). Lighting's LGT-16 outline. `euc_weather`:
`WeatherState::fog_density`, `WeatherKind::Sandstorm`, `WindField::sample`.

**Change.** `euc_env_render`: `src/fog.rs` (new: the media, the froxel grid, the CPU twin),
`src/fog_gpu.rs` (new: the three passes' WGSL and pipelines), `src/feature.rs` (per-view
volumes, the passes, the handle), `src/atmosphere.rs` (`SkyInputs::from_weather` without fog
haze), `src/settings.rs`, `src/lib.rs`; `tests/fog.rs` (new). `environment.settings.ron`:
`r.env.fog_slices` becomes live. No new crate edge; `euc_weather` gains nothing.

**API.**

```rust
// fog.rs
/// The medium everywhere: a height layer, with detail noise that drifts on the wind.
pub struct FogMedia {
    /// Extinction per metre at and below `base_y_m`; above it falls off as
    /// exp(-(y - base) / scale_height).
    pub density: f32, pub base_y_m: f64, pub scale_height_m: f32,
    pub albedo: [f32; 3],
    /// Henyey-Greenstein anisotropy of directional and local light, -0.9 to 0.9.
    pub anisotropy: f32,
    /// Share of the density modulated by value noise (0 smooth), its cell size, and where the
    /// noise has drifted to (wind times game time).
    pub noise: f32, pub noise_cell_m: f32, pub noise_offset_m: DVec3,
}
impl FogMedia {
    pub const NONE: FogMedia;
    /// Weather fog or dust at the place: `fog_density` 1 is 50 m visibility (Koschmieder,
    /// 3.912 / 50 per metre); a sandstorm's is dust (tan, a deeper layer, more noise); the
    /// noise drifts with `wind_m_s` over `t_game_s`.
    pub fn from_weather(weather: &WeatherState, ground_y_m: f64, wind_m_s: Vec3, t_game_s: f64) -> Self;
    pub fn extinction_at(&self, p: WorldPos) -> f32;
}
pub enum FogShape { Box { half_extents: Vec3 }, Sphere { radius: f32 } }
/// Local media: tunnels, swamps, smoke-filled rooms. Added to the global medium.
pub struct FogVolume {
    pub centre: WorldPos, pub shape: FogShape,
    pub extinction_per_m: f32, pub albedo: [f32; 3], pub emission: [f32; 3],
    /// The density ramps from 0 at the surface to full this far inside.
    pub falloff_m: f32,
}
pub const MAX_FOG_VOLUMES: usize = 64;
pub const FOG_TILE_PX: u32 = 16;
/// The froxel grid of one view: 16-pixel tiles, `slices` slices to `far_m` on the square of
/// the view depth.
pub struct FroxelGrid { pub size: [u32; 3], pub far_m: f32 }
impl FroxelGrid {
    pub fn for_view(width: u32, height: u32, slices: u32, far_m: f32) -> Self;
    pub fn slice_depth(&self, s: f32) -> f32;     // view depth at slice coordinate s
    pub fn slice_of(&self, view_depth: f32) -> f32;
}
pub struct FogPoint { pub scattering: [f32; 3], pub extinction: f32 }
pub fn medium_at(media: &FogMedia, volumes: &[FogVolume], p: WorldPos) -> Medium;
pub fn henyey_greenstein(cos_theta: f32, g: f32) -> f32;
/// The CPU twin of a froxel's light without shadows, probes or local lights.
pub fn lit_point(medium: &Medium, sun: Option<(Vec3, [f32; 3])>, ambient: [f32; 3],
    g: f32, to_eye: Vec3) -> FogPoint;
/// The CPU twin of `env.fog_integrate` along one column: (in-scatter, transmittance) at the
/// far side of every slice.
pub fn integrate_column(points: &[FogPoint], steps_m: &[f32]) -> Vec<([f32; 3], f32)>;

// feature.rs
impl EnvironmentHandle {
    /// Volumetric fog with this medium; `None` (the default) is the analytic height fog.
    pub fn set_fog_media(&self, media: Option<FogMedia>);
    pub fn fog_media(&self) -> Option<FogMedia>;
    pub fn set_fog_volumes(&self, volumes: Vec<FogVolume>);
    pub fn fog_outputs(&self, view: ViewId) -> Option<FogOutputs>;
}
pub struct FogOutputs { pub grid: FroxelGrid, pub lit_media: Texture, pub integrated: Texture }
pub const FOG_LIGHT_PASS: &str = "env.fog_light";
pub const FOG_INTEGRATE_PASS: &str = "env.fog_integrate";
pub const FOG_APPLY_PASS: &str = "env.fog_apply";
```

**Steps.**
1. The media on the CPU, with the froxel grid's maths and the twin of each pass. A medium
   sample is MAT-16's (`density`, `albedo`, `emission`), so ENV-15 can add Volume materials
   without changing the sums; the integration step is MAT-16's exact step
   (`(S − S·T) / σ`), copied here until ENV-15 brings the materials edge.
2. `env.fog_light` (compute, one invocation a froxel): the medium at the froxel's centre
   (camera-relative, so origin shifts change nothing), lit by the forward contract it reads
   like a translucent surface: directional light 0 through `fwd_sun_shadow`, the others
   unshadowed, each by Henyey-Greenstein; the local lights in lighting's froxel at that point
   (`fwd_froxel`), by the record's windowed attenuation; the probes' mean radiance where they
   cover the point, else the sky's. Writes scattered radiance per metre and extinction to the
   view's lit-media volume (`Rgba16Float`, 3D). The competitive cap clamps extinction.
3. `env.fog_integrate` (compute, one invocation a column): front to back over the slices,
   each step the slice's length along the column's ray; writes in-scatter and transmittance at
   the far side of each slice to the integrated volume.
4. `env.fog_apply` (raster, after the sky, aerial perspective and the stars): each pixel takes
   the integrated volume at its view depth (the sky at `r.env.fog_far_m`), blended
   premultiplied, so the media sit in front of the atmosphere's. The analytic height fog is off
   while the volume is on. `fog_media` and `fog_inscatter` debug views show it.
5. `SkyInputs::from_weather`: humidity still thickens the aerosols; fog and dust go to
   `FogMedia::from_weather`.
6. Settings and the outputs.

**Tests.** `fog.rs` unit tests: the slice mapping round trips; `medium_at` of a layer and of a
box and a sphere with falloff; noise stays within its share and drifts with the offset; HG
integrates to one; a uniform medium integrated in any number of slices is the closed form
(`albedo·L·(1 − e^{−σd})`, `e^{−σd}`); `from_weather` maps clear to nothing, fog density 1 to
50 m visibility, a sandstorm to dust; `from_weather`'s haze no longer reads fog.
`tests/fog.rs` (lavapipe): `the_lit_volume_matches_the_cpu_twin` (sun and ambient from
lighting, no shadows: froxels read back against `lit_point`); `integration_matches_the_twin`;
`a_uniform_fog_over_a_wall_is_the_closed_form` (the composited pixel against the closed form);
`no_fog_leaves_the_atmosphere_untouched` (media of zero density: the image equals the
atmosphere's, so fog agrees with aerial perspective); `god_rays_follow_the_sun_shadow` (a
shadowed half of the view has less in-scatter); `a_sealed_room_does_not_leak` (the gate: sun
overhead with cascades, a zero probe grid in the room: in-scatter inside at most 1% of
outside); `fog_volumes_add_their_medium`; `fog_slices_setting_resizes_the_grid`; pass timings
printed.

**Settings.** `r.env.fog_slices` (Int 16 to 128, default 64, live). `r.env.fog_far_m` (live)
is also the volume's reach. The 16-pixel tile is a constant.

**Done when.** `cargo test -p euc_env_render`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** The fog culls no light itself (ENV-D3): it walks lighting's froxel lists. It casts
no shadow of its own (invariant 6): the sun's shadow is lighting's cascades. Off by default:
scenes without `set_fog_media` look as before. Every pass has its CPU twin (module rule 3).

**Spec.** Task slicing step 4.

**Built (review).** As above: `src/fog.rs` (`FogMedia`, `FogVolume`, `FogShape`, `FroxelGrid`,
`medium_at`, `henyey_greenstein`, `lit_point`, `integrate_column`), `src/fog_gpu.rs` (the three
passes), the handle and per-view volumes in `feature.rs` (`set_fog_media`, `set_fog_volumes`,
`fog_outputs`, `fog_frames`; the `env.fog_frames` counter), `r.env.fog_slices` live, and
`SkyInputs::from_weather` without fog haze. Provisional on: nothing (ENV-03 is done). Choices
made here, for a person to confirm:
- **Its own froxel grid, lighting's light lists.** The fog's grid is 16-pixel tiles by
  `r.env.fog_slices` (the spec's 160 × 90 × 64 at 1440p), finer than lighting's 64-pixel,
  32-slice light grid, because god rays need it. ENV-D3's point, one light list and no second
  cull, holds: each froxel looks up lighting's froxel at its centre (`fwd_froxel`) and walks that
  list. It does not wait for LGT-16, which is a coarse irradiance volume for particles (ambient
  plus a dominant direction, no shadows) and cannot carry shafts; the two can share data later.
  LGT-16 (review) keeps the two grids apart and says what each is for: this grid holds the
  medium and must be fine for shafts; lighting's volume holds light on lighting's coarse light
  grid for particles and cards. The fog's light pass may later read that volume for its local
  lights and ambient and keep its own sun shadow per froxel; that is this module's call,
  measured on a real GPU (LGT-16, "The fog's grid and this one").
- **Lit through the renderer's forward-lighting contract**, not lighting's internals: the light
  pass binds `forward.*` at group 2 bindings 2..=9 like a translucent surface (the sun through
  lighting's cascades, no shadow pass of its own; probes or sky for ambient). It works with no
  lighting feature too, lit by the renderer's stand-in light. Its WGSL owns only groups 1 and 2
  and has the shape of a materials `VolumeStage`.
- **MAT-16's stage contract fits, unchanged.** A stage owns groups 1 and 2 and may read
  `u_view`; the light pass needs exactly that, with the forward bindings in group 2's slots
  2..=9 and its own data in group 1. Group 2's layout is the stage's `inputs_layout`. ENV-15
  registers it as a stage; nothing in `euc_materials` changed here, and no new crate edge.
- **Slices on the square of the view depth**, as the aerial-perspective volume's are: the first
  slice is under half a metre deep at 64 slices over 2 km, the last 62 m. A froxel nearer than
  the near plane is sampled on it (before, the eye's own froxel saw the sun through the roof).
- **Weather to medium:** `fog_density` 1 is 50 m visibility (Koschmieder: 3.912 / 50 per
  metre), linear below; fog is white droplets (albedo 0.97, anisotropy 0.6) in a 60 m layer,
  a sandstorm tan dust (0.8, 0.62, 0.45; 0.5) in a 400 m one with more noise. Value noise
  (64-cell period, integer hash shared by the CPU and the GPU) drifts by the wind times game
  time. ENV-03's haze now reads humidity only; its sky goldens are unchanged.
- **Applied after the atmosphere**, premultiplied, over the sky (at `r.env.fog_far_m`), the
  aerial perspective and the stars: the media sit in front of the air. The analytic height fog
  is off while the volume is on, and stays the default.
- **Ambient is isotropic**: the probes' mean radiance (`c0 · Y0`) where they cover the point,
  else the mean of the sky's hemispheres; directional and local lights by Henyey-Greenstein.
- **No temporal pass yet**, so the volume is stable but as coarse as its froxels (ENV-15).

Tests: in `fog.rs`, `the_slice_mapping_round_trips`,
`a_layer_thins_with_height_and_volumes_add_their_medium`,
`noise_stays_within_its_share_and_drifts_with_the_offset`, `henyey_greenstein_integrates_to_one`,
`a_uniform_medium_is_the_closed_form_in_any_number_of_slices`, `weather_maps_to_fog_or_dust`; in
`settings.rs`, `fog_slices_are_read_and_clamped`; `atmosphere.rs`'s haze test now checks fog is
not haze. `tests/fog.rs` (lavapipe): `the_lit_volume_matches_the_cpu_twin` (a noisy height
layer and a fog volume lit by a sun and a sky: every froxel's extinction and scattering within
1% of `lit_point`, and every integrated froxel within 1% of `integrate_column` of the GPU's lit
froxels), `a_uniform_fog_over_a_wall_is_the_closed_form` (the composited pixel within 2% of
`albedo·L·(1 − e^{−σd})`), `no_fog_leaves_the_atmosphere_untouched` (an empty medium leaves
the atmosphere's image bit for bit), `competitive_play_caps_the_fog` (and the slices setting
resizes the grid), `a_sealed_room_does_not_leak` (the gate: lighting's sun overhead with
cascades and a zero probe grid in a closed room: in-scatter within 2.5 m is at most 1% of the
open air's; it measured 0). On lavapipe at 64 × 64 the light, integrate and apply passes took
about 0.2, 0.23 and 0.33 ms; not a budget.

Still open:
- ENV-15: Volume materials in fog volumes; ENV-17: temporal reprojection with jitter; ENV-18:
  VFX's smoke density target; ENV-19: `env_fog_apply()` for translucent surfaces, water and
  particles. Cloud shadows on the fog were built by ENV-06.
- The sky's ambient leaks where no probes cover the fog (the spec's "sheltered map" trap); the
  sealed-room gate holds because its room has probes.
- Carried to ENV-29 (delegated review, Decision Maker, 2026-11-28): `reviews/done-sweep/retro-ENV-05.md` S1, turning fog off leaks every view's fog resources.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch27-ruling-A.md P16. A run on real GPU hardware and the spec's budget (0.6 ms inject, light and
  integrate at 1440p); the tests ran on lavapipe only. No golden was added.
- Person check (delegated, Decision Maker, 2026-11-28): the numbers met and the look carried to VER-23, reviews/done-sweep/batch27-ruling-A.md P17. The weather-to-medium numbers and the look of fog and dust in a game.
- The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, with #615 retro-reviewed (`reviews/done-sweep/retro-ENV-05.md`, no B; S1 filed as ENV-29); the weather-to-medium numbers met (P17); carries: ENV-29, a real GPU run and the budget to VER-20 (P16), the look to VER-23 (P17); record `reviews/done-sweep/ENV-05.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### ENV-15 Volume materials in fog volumes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ENV-05, MAT-16 | done |

**Goal.** A fog volume can be a material: a smoke-filled hall whose smoke thins toward the
ceiling, a swamp whose mist curls with a noise texture, a glowing spore cloud. A `FogVolume` that
names a Volume-domain material instance takes its medium (density, scattering colour, emission)
from that material at every froxel inside its shape, lit like the rest of the fog. Until now a
fog volume was a uniform medium with a ramp at its edge.

This WP was "Fog materials, temporal fog and fog on translucents" at size L, split from ENV-05.
It is split again: Volume materials are here; temporal reprojection with jitter is ENV-17, VFX's
smoke density target ENV-18, and `env_fog_apply()` for translucent surfaces, water and particles
ENV-19. Cloud shadows on the fog, also in the old scope, were built by ENV-06 (`env.fog_light`
reads the cloud shadow map).

**Read first.** Module spec: "Volumetric fog" (inject, light, integrate), What to build 5,
Integration points (materials: "`MaterialDomain::Volume` density functions"). The ENV-05 Built
paragraph above. Materials' MAT-16 Built paragraph and `euc_materials/src/volume.rs`
(`VolumeStage`, `VolumeDispatch`, `twin`), `runtime.rs` (`add_volume_stage`, `volume_dispatch`),
`tests/volume.rs` (a stage of a test's own); the terrain feature's use of its stage, the pattern.
`euc_env_render/src/fog.rs` and `fog_gpu.rs`.

**Change.** `euc_env_render`: `src/fog.rs` (`FogVolume::material`, `medium_at_with`,
`FroxelGrid::volume_range`), `src/fog_gpu.rs` (the inject stage's WGSL, the accumulator in the
light pass), `src/feature.rs` (`with_materials`, the stage's registration, the dispatches, the
counters), `src/lib.rs`, `Cargo.toml` (`euc_materials`), `tests/fog.rs`. `engine/layers.ron`: the
peer edge `("euc_env_render", "euc_materials")` (protected: a person check). No setting.

**API.**

```rust
// fog.rs
pub struct FogVolume {
    // ... as before, and:
    /// A Volume-domain material instance whose medium fills the shape (weighted by the
    /// falloff) in place of `extinction_per_m`, `albedo` and `emission`. Needs the feature's
    /// material runtime (`EnvironmentFeature::with_materials`); without it the volume keeps
    /// its own medium.
    pub material: Option<MaterialId>,
}
impl FogVolume { pub fn uniform(centre, shape, extinction_per_m, albedo) -> Self; }
/// `medium_at` with the medium of each material volume from `material(index, p)` (None: the
/// volume's own), as the GPU sums them.
pub fn medium_at_with(media: &FogMedia, volumes: &[FogVolume], p: WorldPos,
    material: impl Fn(usize, WorldPos) -> Option<Medium>) -> Medium;
impl FroxelGrid {
    /// The froxels (min inclusive, max exclusive) whose centres can lie inside `volume`, seen
    /// by `view`; None when none can.
    pub fn volume_range(&self, view: &View, volume: &FogVolume, near_m: f32)
        -> Option<([u32; 3], [u32; 3])>;
}

// feature.rs
impl EnvironmentFeature {
    /// Fog volumes may name Volume materials, evaluated by this runtime.
    pub fn with_materials(self, runtime: SharedRuntime) -> Self;
}
pub const FOG_INJECT_STAGE: &str = "env_fog_inject";
impl EnvironmentHandle { pub fn fog_material_dispatches(&self) -> u64; pub fn fog_material_fallbacks(&self) -> u64; }
```

**Steps.**
1. On the CPU: `material` on `FogVolume` (and a constructor, so callers need not name it), the
   twin's `medium_at_with`, and each volume's froxel range from its bounding box's corners
   (the whole grid's tiles when a corner is behind the near plane).
2. The inject stage, a MAT-16 `VolumeStage` named `env_fog_inject`: group 1 is the fog's uniform,
   the volume records and the view's accumulator (two `vec4`s of packed halves a froxel: the
   scattering colour times density and the density; the emission); group 2 the dispatch's
   target (the volume's index and froxel range). One invocation a froxel of the range: the
   froxel's centre (as the light pass places it), the volume's falloff weight there, and, inside,
   `mat_volume_medium(centre, game time)` times the weight added to the accumulator.
3. The light pass: with any material volume this frame, the accumulator is cleared and each
   material volume dispatched with its `VolumeDispatch` (its own pipeline, or `standard.volume`
   while it compiles), each in its own compute pass, then the light dispatch adds the
   accumulator's medium to the froxel's (the fog's own layer and plain volumes) before lighting
   the sum once. Material volumes are left out of the plain volumes' records. Lighting is
   linear in the medium, so this is the same as lighting each medium apart, at one light
   evaluation a froxel.
4. Registration: the stage is registered with the runtime the first frame a material volume
   appears (MAT-16 compiles `standard.volume` for it then, blocking, once); a runtime that
   refuses it is logged once and material volumes keep their own media.
5. Counters (`env.fog_material_dispatches`, `env.fog_material_fallbacks`) and the docs.

**Tests.** Unit (`fog.rs`): `medium_at_with` of no material is `medium_at`; a material volume's
medium replaces its own and takes the falloff; `volume_range` holds every froxel whose centre lies
inside a box or a sphere (checked against every froxel of a small grid, in front, astride and
behind the eye) and nothing for a volume behind it. GPU (lavapipe, `tests/fog.rs`, with a material
runtime): `a_volume_material_matches_the_height_layer_it_replaces` (a box over the whole view whose
material is the height layer's exponential, under a fog of zero density: every lit froxel within
1% of the same fog's height layer); `material_volumes_match_the_cpu_twin` (a sphere with a falloff
and a constant material over a height layer: every lit froxel within 1% of `lit_point` of
`medium_at_with`); `volumes_without_materials_are_unchanged` (with the runtime and the stage, a
plain volume's lit volume is bit for bit what it was without them);
and, in `volumes_without_materials_are_unchanged`, a volume naming a material with no runtime keeps its own medium, bit for bit (reviews/done-sweep/batch33-ruling.md Q2).

**Settings.** None.

**Done when.** `cargo test -p euc_env_render`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- ci`.

**Review.** No material volume, no change: the inject passes run only for volumes that name a
material. The stage declares groups 1 and 2 only. Materials gain nothing from the environment
(the edge is one way). The medium is lit once a froxel.

**Spec.** What to build 5; "Volumetric fog"; Integration points (materials).

**Built (review).** As above: `FogVolume::material`, `FogVolume::uniform`, `with_material`,
`half_extents`, `medium_at_with`, `FroxelGrid::volume_range` and `froxel_centre` in `fog.rs`;
`fog_inject_stage` (`FOG_INJECT_STAGE`, `env_fog_inject`), the shared volume WGSL and the
accumulator in `fog_gpu.rs`; `EnvironmentFeature::with_materials`, the stage's registration,
the dispatches inside `env.fog_light` (`FOG_INJECT_PASS`) and
`EnvironmentHandle::fog_material_dispatches`, `fog_material_fallbacks` and
`fog_material_error` (with the `env.fog_material_*` counters) in `feature.rs`; the peer edge in
`layers.ron`. Provisional on: ENV-05 and MAT-16 (review). Choices made here, for a person to
confirm (confirmed as built, delegated, Decision Maker, 2026-11-29, reviews/done-sweep/batch33-ruling.md P3):
- **The material is evaluated by an inject stage, not by the light pass.** The outline had
  `env.fog_light` registered as the stage and run once a material volume. Lighting is linear in
  the medium, so the stage only says what the medium is: each material volume's dispatch adds
  its medium to a per-view accumulator, and the light pass (still the environment's own
  pipeline) adds that to the froxel's layer and plain volumes and lights the sum once. Material
  pipelines stay small (no forward-lighting code compiled into each), the light is evaluated
  once a froxel whatever the number of volumes, and overlapping volumes mix their albedo by
  extinction exactly as plain ones do. It is the module spec's "inject, then light".
- **The stage owns groups 1 and 2 only**: group 1 the fog's uniform, the volume records and the
  accumulator (read-write); group 2 the dispatch's target, the volume's index and froxel range at
  a 256-byte stride. It reads `u_view` for the froxel's ray and the frame's time
  (`u_view.params.z`, the time surface materials see). The froxel's centre is the light pass's,
  one shared WGSL function.
- **The accumulator is two `vec4`s of halves packed into a `vec4<u32>` a froxel** (16 bytes;
  15 MB at 1440p with 64 slices), made the first frame a view draws a material volume. Half
  precision is the lit volume's own. Each dispatch runs in its own compute pass, so the next sees
  what it added; WGSL has no float atomics and needs none here.
- **Each volume is dispatched over the froxels it can cover**, from its bounding box's corners
  projected into tiles and slices (`volume_range`), the whole tile grid from the first slice when
  a corner is behind the near plane, and not at all when it is behind the eye or past the far
  slice. A unit test checks every froxel centre inside a box or sphere against the range.
- **A material volume's own medium is the fallback**: without a runtime, while the runtime
  refused the stage (`fog_material_error`), or for an id that names no Volume-domain instance,
  the volume uses `extinction_per_m`, `albedo` and `emission`. While its pipeline compiles,
  MAT-16's rule applies: `standard.volume` (grey, 0.02 per metre) draws in its shape, counted by
  `fog_material_fallbacks`.
- **Registered on first use**, so a game with no material volume pays nothing, not even the
  blocking compile of `standard.volume` for the stage.
- **A constructor for `FogVolume`** (`uniform`, `with_material`), because the struct gained a
  field; callers that built it field by field add `material: None`.

Tests: in `fog.rs`, `a_material_volume_takes_its_medium_from_the_material` and
`a_volume_range_holds_every_froxel_inside_the_volume`; in `tests/fog.rs` (lavapipe, with a
material runtime), `a_volume_material_matches_the_height_layer_it_replaces` (every lit froxel of
a box whose material is the layer's exponential within 1% of the fog's own layer, with the
material's own pipeline, not the fallback), `material_volumes_match_the_cpu_twin` (a sphere with
a falloff beside a plain box over a noisy layer, within 1% of `medium_at_with`), and
`volumes_without_materials_are_unchanged` (bit for bit with the stage registered and without a
runtime; a volume naming a material without a runtime keeps its own medium, bit for bit). ENV-05's
tests pass unchanged.

Still open:
- ENV-17 (temporal fog), ENV-18 (VFX smoke), ENV-19 (fog on translucents).
- Materials' MAT-16 Built paragraph still says nothing in the engine consumes the stage; the
  materials owner may update it.
- Architect approval of the `layers.ron` edge `("euc_env_render", "euc_materials")` (:399) for `451d40c6`: given (delegated, Decision Maker, 2026-11-29), reviews/done-sweep/batch33-ruling.md Q3
- Person check (delegated, Decision Maker, 2026-11-29): met, the architect approval above. The new peer edge `("euc_env_render", "euc_materials")` in the protected
  `layers.ron` (both module specs name it: environment's Depends on and Integration points,
  materials' Used by).
- Person check (delegated, Decision Maker, 2026-11-29): Carried to VER-23 (reviews/done-sweep/batch33-ruling.md P1). A run on real GPU hardware; the tests ran on lavapipe only. No golden was added.
- (Delegated, Decision Maker, 2026-11-29: moot: the marking records the status.) The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 1; the `layers.ron` edge approved (Q3); D1 (Q2); choices confirmed (P3); carry: the real-GPU run to VER-23 (P1); record `reviews/done-sweep/ENV-15.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### ENV-17 Temporal volumetric fog

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ENV-05 | done |

**Goal.** The spec's step 3 of the volumetric fog: each frame the light pass samples every
froxel at a jittered point inside it and blends the result with last frame's lit volume,
reprojected, at 90% history. Light shafts and the edges of fog volumes then resolve finer than
the froxels at the same cost a frame. Split from ENV-15.

**Read first.** Module spec: "Volumetric fog" (step 3), the test table's "Temporal" row, What to
build 5. Build spec: ENV-05 (the passes, the CPU twin), ENV-15 (the inject stage shares the
froxel point). Code: `euc_env_render` `src/fog.rs` (`FroxelGrid`, `lit_point`), `src/fog_gpu.rs`
(`fog_froxel_point`, `cs_fog_light`, `FogUniform`), `src/feature.rs` (`build_fog`); the render
graph's history pairs (`RenderGraph::history_texture`, `ResolvedResources::history_valid`).

**Change.** `euc_env_render` only: `src/fog.rs` (the jitter sequence, the jittered froxel point,
the reprojection and the blend as CPU twins), `src/fog_gpu.rs` (the uniform's temporal block, the
jittered point, the history read and write in `cs_fog_light`), `src/feature.rs` (a per-view
history pair, the flag that says whether last frame's history is usable), `src/settings.rs` and
`environment.settings.ron` (`r.env.fog_temporal`), the GPU tests. No renderer change: the
history is a graph history pair, a 2D array with a layer a slice, so a camera cut
(`Renderer::reset_history`), a resize or a skipped frame drops it as it drops TAA's.

**API.**
```rust
// fog.rs
/// Frames in the jitter sequence before it repeats.
pub const FOG_JITTER_FRAMES: u64 = 16;
/// Of each froxel's light, the share last frame's (reprojected) keeps.
pub const FOG_HISTORY_WEIGHT: f32 = 0.9;
/// History is rejected where the froxel's extinction or brightness changed by more than this
/// factor either way since last frame.
pub const FOG_REJECT_RATIO: f32 = 8.0;
/// Frame `frame`'s offset of the sample point inside a froxel, in froxels, each axis in
/// [-0.5, 0.5): Halton bases 2 and 3 across the tile, 5 along the slice.
pub fn fog_jitter(frame: u64) -> [f32; 3];
impl FroxelGrid {
    /// froxel_centre at `jitter` froxels off the centre ([0; 3] is froxel_centre).
    pub fn froxel_point(&self, view: &View, near_m: f32, froxel: [u32; 3], jitter: [f32; 3]) -> Vec3;
    /// Where `p` (relative to the eye of `view`) falls in the grid as continuous froxel
    /// coordinates (centres at whole numbers); None behind the eye or outside the grid.
    pub fn froxel_coord(&self, view: &View, p: Vec3) -> Option<[f32; 3]>;
}
/// The light pass's blend of this frame's lit froxel with the history: `current` alone
/// without history or where it is rejected.
pub fn temporal_blend(current: [f32; 4], history: Option<[f32; 4]>) -> [f32; 4];
// feature.rs
pub struct FogOutputs { /* ... */ pub jitter: [f32; 3], pub history: bool }
```

**Steps.**
1. The CPU twin: `fog_jitter`, `froxel_point`, `froxel_coord`, `temporal_blend`.
2. The uniform grows a temporal block: the jitter, the flags (temporal on, history usable).
   `fog_froxel_point` adds the jitter to the tile's pixel and the slice coordinate; with
   temporal off the jitter is 0 and the arithmetic is ENV-05's to the bit. The inject stage
   uses the same point, so material volumes jitter with the rest.
3. `cs_fog_light`, with history usable: reproject the froxel's centre (not its jittered point,
   so a still camera reads its own froxel) through last frame's clip-from-world
   (`u_view.prev_view_proj`, which the renderer makes relative to this frame's scene origin, so
   an origin shift moves nothing). Reject it outside the grid or behind the eye; else read the
   history with a trilinear filter of eight `textureLoad`s (no sampler, so the twin matches)
   and blend. Write the result to the lit volume and to the history's current layer.
4. `build_fog`: a history pair per view (`env.fog_history`, the grid's tiles × slices layers,
   `Rgba16Float`) while temporal is on; usable when the graph says its previous half is valid
   and the grid's far distance has not changed since last frame. `fog_outputs` records the
   jitter and whether history was blended.
5. `r.env.fog_temporal`, live. Docs: the module spec's Implementation status, `progress.md`.

**Tests.** Unit (`fog.rs`): the jitter sequence lies in [-0.5, 0.5), repeats after 16 frames
and averages near 0; `froxel_point` at 0 is `froxel_centre`; `froxel_coord` of every froxel's
centre is its index (within 1e-3) and None behind the eye or past the far plane;
`temporal_blend` keeps 90% of history, takes `current` alone without history, and rejects a
change of extinction or brightness past the ratio. GPU (lavapipe, `tests/fog.rs`):
`temporal_off_reads_no_history` (with the setting off the jitter is 0, nothing is blended, two
frames give the same lit volume bit for bit, and it is the twin's at the froxels' centres);
`a_still_scene_converges_to_the_twins_average` (40 frames of a still camera: every lit froxel
within 1% of the twin's exponential average of `lit_point` at each frame's jittered point, with
the history rounded to halves as the GPU keeps it);
`a_turning_camera_rejects_what_left_the_grid` (a camera turned between frames: froxels whose
centre was outside last frame's grid are this frame's sample alone, bit for bit, and the rest
are blended); `a_camera_cut_drops_the_history` (`Renderer::reset_history` between frames: no
froxel is blended); `a_fog_volume_switched_on_is_rejected` (a dense volume added between frames:
the froxels inside it take this frame's sample alone).

**Settings.** `r.env.fog_temporal` (Toggle, default on; Low off), live.

**Done when.** `cargo test -p euc_env_render`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** Off is ENV-05 to the bit. The history costs two `Rgba16Float` volumes a view and
eight loads a froxel. Rejection is by grid, cut and a ratio of the froxel's own values; no
neighbourhood clamp. Nothing in the simulation reads the fog.

**Spec.** What to build 5; "Volumetric fog" (step 3); the test table's "Temporal" row.

**Built (review).** As above. `fog.rs`: `fog_jitter`, `FroxelGrid::froxel_point` and
`froxel_coord`, `temporal_blend` and the constants (`FOG_JITTER_FRAMES` 16,
`FOG_HISTORY_WEIGHT` 0.9, `FOG_REJECT_RATIO` 8, `FOG_REJECT_FLOOR` 1e-4). `fog_gpu.rs`: the
uniform's temporal block (176 bytes now), `fog_froxel_point_at`, `fog_reproject`,
`fog_history_at`, `fog_temporal_blend` and the history bindings (5 and 6, with 2-layer stand-ins
while off). `feature.rs`: the history pair `env.fog_history`, `FogOutputs::jitter` and
`history`. `r.env.fog_temporal` is live. ENV-05's, ENV-06's and ENV-15's GPU tests now turn it
off, since they compare against the froxels' centres; they pass unchanged otherwise. With it off
the lit and integrated volumes were compared with the previous code's over three frames of the
twin test's scene on lavapipe: identical bytes.

Provisional on: the module owner's review of the choices below.

Choices:
- The history is a render-graph history pair, not textures the fog owns, so a camera cut, a
  resize or a skipped frame drops it with TAA's, and no renderer change was needed. Pairs are
  2D, so the history is a 2D array with a layer a slice; the light pass filters it itself with
  eight loads, which also lets the twin match it. The far distance is not in the pair's
  description, so the fog drops the history itself the frame a new grid is made.
- The froxel's centre, not its jittered point, is reprojected, so a still camera reads its own
  froxel and the history is not smeared across neighbours each frame.
- Last frame's camera is the renderer's `prev_view_proj`, which it makes relative to this
  frame's scene origin; an origin shift needs no rejection of its own.
- Rejection by a ratio of the froxel's own extinction and summed light (8 times either way),
  without a neighbourhood clamp: the jitter itself moves a sample across a shaft's edge, so a
  tight clamp would reject exactly where the history earns its keep. At 8, a shaft's edge blends
  where the sun's in-scatter is under about 7 times the ambient's, and a dense volume switched on
  over thin fog is rejected.
- Halton bases 2, 3 and 5 over 16 frames, starting at index 1; the base-5 axis averages -0.06
  froxels over the cycle.
- On by default and from Medium up; Low keeps ENV-05's volume and saves the history's two
  volumes a view.

Still open:
- No neighbourhood clamp, so a light that dims by less than 8 times in a frame fades over about
  ten frames.
- Where the sun's in-scatter is more than about 7 times the ambient's (a bright shaft in a dark
  room), a sample that crosses the shaft's edge rejects the history, and that edge stays as
  coarse as ENV-05's. A ratio on the extinction alone, or a per-light test, would keep it.
  Decided (Decision Maker, 2026-11-28, reviews/done-sweep/batch28-ruling.md Q2): keep the ratio on both terms; the VER-23 look decides whether a
  per-light test WP is filed.
- The material volumes' inject stage samples the jittered point too; a material that varies
  faster than a froxel is supersampled the same way.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch28-ruling.md Q2. The spec's "Temporal" test row (no visible ghost trails under a 300 km/h camera, at most 2% of
  pixels flagged) needs a real scene and GPU; not measured here.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch28-ruling.md row 2. The fog budget (0.6 ms, hard 0.9 ms) on the reference GPU with the history's read and write.
- Not a person check: the agent board was not updated; the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-ENV-17.md`); its choices accepted (Q2), which clears its Provisional; carries: the Temporal row and the shaft-edge look to VER-23, the fog budget to VER-20; record `reviews/done-sweep/ENV-17.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### ENV-18 VFX smoke in the fog

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ENV-15, ENV-17 | done |

**Goal.** Particles' smoke becomes part of the fog: a smoke plume drifting through a sunlit
courtyard catches light shafts, casts the sun's shadow onto the fog behind it, and dims the
scene and translucent surfaces behind it exactly as fog does, because it is lit, shadowed and
integrated by the fog's own passes. Until now a smoke sprite was a flat card blended over the
fog. The module spec's "smoke from VFX (VFX writes density into a shared 3D texture via a
render-graph resource we expose)": the `media_density_target`. Split from ENV-15.

**Read first.** Module spec: "Volumetric fog" (step 1, inject), What to build 5, Integration
points (vfx); VFX module spec: Integration points (environment, `media_density_target`). Build
specs: ENV-05 (the passes, the twin), ENV-15 (the material accumulator, which this does not
share: it is packed halves and not atomic), ENV-17 (the jittered froxel point), ENV-19 (the
forward fog contract, the pattern for this one); VFX-12 (weather particles, which must not
write smoke), VFX-20 (the sim at `Lighting`), VFX-26 (the queue; the smoke paint). Code:
`euc_renderer/src/forward_light.rs` (`ForwardFog`, `ForwardFogReads`), `graph.rs` (declaration
order within an insertion point decides which version a read sees); `euc_env_render`
`src/fog.rs`, `fog_gpu.rs` (`fog_froxel_point_at`, `cs_fog_light`), `feature.rs`
(`build_fog`); `euc_vfx` `src/feature.rs` (`build`, the sim pass, `emitter_draws`),
`src/world.rs` (`draw_candidates`), `src/sprite.rs` (`vfx_point`, `vfx_color_at`);
`euc_vfx_graph` `src/v1.rs`, `graph.rs`, `modules.rs`, `compile.rs` (a render-stage module).

**Change.**
- `euc_renderer`: a new contract module `media.rs` (the names, `MediaGrid`, the layout
  entries, `MediaWrites`, the fixed-point scale and its twin, the froxel point's twin),
  `shaders.rs` (`MEDIA_WGSL`), `lib.rs`; unit tests. No new crate edge: VFX and the environment
  both already depend on the renderer, and neither names the other.
- `euc_env_render`: the per-view target and grid, published under the contract's names; a
  clear pass at `PreDepth`; `cs_fog_light` adds the target's medium; the twin
  (`fog::smoke_medium`, `add_smoke`); `r.env.fog_smoke`; tests with a stand-in writer.
- `euc_vfx_graph`: a render-stage module `FogMedium { density_per_m, albedo }` (v1 and graph
  lowering both ways, the registry, `CompiledEmitter::medium`).
- `euc_vfx`: the writer, `vfx.fog_media` at `MaterialResolve`, which splats each live particle
  of a `FogMedium` emitter into the published target; tests with a stand-in publisher.
- `environment.settings.ron` (`r.env.fog_smoke`). No VFX setting.

**API.**

```rust
// euc_renderer::media
/// Uniform [`MediaGrid::BYTES`]: the grid the target is laid on (one publisher a view).
pub const MEDIA_GRID: &str = "media.grid";
/// Storage, 4 `u32` a froxel in `(z·dims.y + y)·dims.x + x` order, added with atomics in
/// fixed point ([`MEDIA_FIXED_PER_M`]): extinction, then scattering r, g, b, per metre.
pub const MEDIA_TARGET: &str = "media.target";
pub const MEDIA_FIXED_PER_M: f32 = 65536.0;
pub const MEDIA_FROXEL_BYTES: u64 = 16;
pub struct MediaGrid { pub dims: [u32; 3], pub tile_px: u32, pub far_m: f32, pub near_m: f32, pub jitter: [f32; 3] }
impl MediaGrid {
    pub const BYTES: u64 = 48;
    pub fn to_bytes(&self) -> [u8; 48];
    pub fn froxels(&self) -> u64;
    /// The point the fog samples froxel `id` at this frame, relative to the scene origin.
    pub fn froxel_point(&self, view: &View, id: [u32; 3]) -> Vec3;
}
pub fn media_fixed(per_m: f32) -> u32;
pub fn media_layout_entries(visibility: ShaderStages) -> Vec<BindGroupLayoutEntry>; // 0 grid, 1 target
pub struct MediaWrites { .. }
impl MediaWrites {
    pub fn declare(pass: &mut PassBuilder<'_>) -> Self; // writes the target, reads the grid
    pub fn published(&self) -> bool;
    pub fn resolve(&self, ctx: &PassContext<'_>) -> Option<(Buffer, Buffer)>;
}
// shaders.rs: MEDIA_WGSL (media_frame, media_froxel_point, media_slice_of, media_index,
// media_add)

// euc_env_render::fog
pub fn smoke_medium(words: [u32; 4]) -> (f32, [f32; 3]);
pub fn add_smoke(m: Medium, words: [u32; 4]) -> Medium;

// euc_vfx_graph::EmitterModule
FogMedium { density_per_m: f32, albedo: [f32; 3] },
```

**Steps.**
1. The contract in the renderer: names, `MediaGrid`, the fixed point, the layout, `MediaWrites`
   and `MEDIA_WGSL`, whose `media_froxel_point` is the fog's `fog_froxel_point_at` with the
   grid's jitter, term for term, so the writer samples where the light pass lights.
2. The environment: with `r.env.fog_smoke` on and the view's fog drawn, a target (made on first
   use, 16 bytes a froxel) and a 48-byte grid uniform per view, imported under the names; a
   compute pass `env.fog_smoke_clear` at `PreDepth` clears it; `env.fog_light` reads it and,
   with the fog uniform's smoke flag, adds its medium to the froxel's after the material
   volumes'. Off, nothing is made or read and the light pass is ENV-17's to the bit.
3. The order: the clear at `PreDepth`, the writer at `MaterialResolve`, the light pass at
   `Lighting`, so the graph orders them by insertion point whatever order the features build
   in.
4. VFX: the `FogMedium` module, and `vfx.fog_media`: when the view publishes a target and any
   running emitter has a medium, a workgroup a particle slot of those emitters' runs; a live
   particle adds `density_per_m × alpha × falloff` (alpha from `ColorOverLife`, falloff
   `(1 − (d/r)²)²` with `r` half the particle's size) and that times the albedo at every
   froxel point inside its sphere, from a box of froxels found from the sphere's bounding box.
5. Docs, settings, progress.

**Tests.** Renderer unit: the grid's bytes; `media_fixed` rounds and clamps; `froxel_point`
matches the fog's `FroxelGrid::froxel_point` (in `euc_env_render`'s tests). Env unit:
`add_smoke` of nothing is the medium; smoke mixes albedo by extinction. Env GPU (lavapipe):
`fog_smoke_off_is_unchanged` (bit for bit with the setting off and with it on and an empty
target); `smoke_in_the_target_is_lit_like_fog` (a stand-in writer fills a box of froxels:
every lit froxel within 1% of the twin's `lit_point` of `add_smoke`); `the_target_is_cleared_each_frame`.
VFX unit: the module parses, lowers to a graph and back, rejects bad values. VFX GPU:
`smoke_particles_fill_the_media_target` (a stand-in publisher, a burst of smoke particles held
still: every froxel within 1% (or 2 fixed-point units) of the CPU splat over the particles
read back); `emitters_without_a_medium_write_nothing`; `no_target_no_pass`.

**Settings.** `r.env.fog_smoke` (Toggle, default on, Low off), live.

**Done when.** `cargo test -p euc_renderer -p euc_env_render -p euc_vfx -p euc_vfx_graph`;
`cargo run -p xtask -- check-settings`; `check-deps`; `cargo run -p xtask -- ci`.

**Review.** Off is ENV-17 to the bit. The target is 16 bytes a froxel (15 MB at 1440p, 64
slices) and a clear a frame. The writer's cost is a workgroup a particle slot of smoke
emitters. No crate edge, no change to the material accumulator. The competitive cap still
bounds the summed extinction. Nothing in the simulation reads the fog.

**Spec.** "Volumetric fog" (inject); Integration points (vfx).

**Built.** As above. `euc_renderer`: `media.rs` (`MEDIA_GRID`, `MEDIA_TARGET`,
`MEDIA_FIXED_PER_M`, `MEDIA_FROXEL_BYTES`, `MediaGrid` with `froxel_point`, `media_fixed`,
`media_from_fixed`, `media_layout_entries`, `MediaWrites`) and `shaders::MEDIA_WGSL`.
`euc_env_render`: `fog::smoke_medium` and `add_smoke`; the per-view target and grid, the clear
pass `env.fog_smoke_clear` (`FOG_SMOKE_CLEAR_PASS`) and the light pass's binding 7 in
`feature.rs` and `fog_gpu.rs`; `FogOutputs::smoke`; `r.env.fog_smoke` (live). `euc_vfx_graph`:
`EmitterModule::FogMedium`, `EmitterMedium`, `CompiledEmitter::medium`,
`MAX_FOG_MEDIUM_DENSITY`, the registry entry and the graph lowering both ways. `euc_vfx`:
`fog_media.rs` (`FOG_MEDIA_PASS`, `FOG_MEDIA_MAX_FROXELS`, the kernel, `twin::ball`,
`twin::splat`), `VfxWorld::particle_runs`, and the pass and its per-view buffers in
`feature.rs`. With the setting off, nothing is made, imported or read and the fog uniform's
smoke flag is 0, so `cs_fog_light` takes ENV-17's path; on with an empty target, the lit volume
is the same bit for bit (`fog_smoke_off_is_unchanged`). ENV-05's, ENV-15's and ENV-17's GPU tests
run with it on (the default) and pass unchanged.

Provisional on: ENV-15 and ENV-17 (done); the VFX owner's review of the module and the writer.

Choices:
- **A contract in the renderer, not an edge between the two features.** The module spec's
  `EnvironmentOutputs::media_density_target` would make VFX name the environment; the forward
  fog (ENV-19) set the pattern instead: the renderer owns the names, the layout, the grid's
  uniform and the WGSL, the environment publishes per view, VFX writes. Any feature can write
  (a game's own volumetric effect, a future fluid sim), and neither crate gains an edge.
- **Order by insertion point.** The graph orders passes at one insertion point by declaration,
  so a writer at `Lighting` would run before or after `env.fog_light` depending on which feature
  built first. The clear is at `PreDepth`, writers at `MaterialResolve` and the light pass at
  `Lighting`, so the order holds whatever the registration order (the environment's test
  registers its writer after the environment; VFX's registers its publisher before VFX).
- **Writers read the target too** (`MediaWrites::declare` declares a read before its write).
  They add with atomics, and the graph keeps a producer only for a pass that reads its
  output: without the read, the publisher's clear was culled and the smoke built up frame on
  frame.
- **Its own target, not ENV-15's accumulator.** Many particles meet in a froxel, and WGSL has
  only integer atomics, so the target is four `u32` a froxel in fixed point (1/65,536 per
  metre); the accumulator stays packed halves written one volume a pass. 16 bytes a froxel,
  as the accumulator: 15 MB at 1440p with 64 slices, made the first frame the setting is on.
  Low turns it off.
- **No emission.** Four words carry the extinction and the scattering colour; fire's glow in
  the fog needs four more and waits for fire (VFX v2, P5).
- **The writer samples where the fog samples**: `media_froxel_point` is the fog's
  `fog_froxel_point_at` with the frame's jitter (published in the grid), so with temporal fog
  (ENV-17) the smoke is supersampled as the fog is. A particle smaller than a froxel is caught
  only when a sample point falls inside it; over the 16-frame jitter cycle the history
  averages it to its share of the froxel. With temporal fog off, small particles flicker in
  and out: the module owner may want a minimum footprint that keeps mass.
- **The splat reads last frame's particles.** VFX steps at `Lighting` (it collides with this
  frame's depth), after `MaterialResolve`, so the smoke in the fog trails the sprites by up to
  a frame; the origin shift the coming step applies is added, so an origin shift moves nothing.
- **One workgroup a particle slot**, its 64 invocations sharing the froxels of the ball's
  box (from the box's corners, as `FroxelGrid::volume_range`). A particle reaching more than
  65,536 froxels (a large puff within a metre or two of the camera) adds to the first 65,536 of
  its box, its nearest slices. Dead slots return at once; the whole workgroup takes every
  branch before the loop together.
- **Density from the particle's alpha**, so `ColorOverLife` fades the smoke in the fog with
  the sprite; the albedo is the module's, not the sprite's colour.
- **Uniforms loaded once** (`media_frame()`) before any branch, so no uniform is read in a
  branch a whole SIMD group may skip (GEOM-27's lavapipe bug).

Tests: renderer unit (`the_grid_packs_its_words_or_nothing`, `fixed_point_rounds_and_saturates`);
`euc_env_render` unit `smoke_adds_extinction_and_mixes_albedo` and GPU
`smoke_in_the_target_is_lit_like_fog` (a stand-in writer's ball of smoke, every froxel within 1%
of `lit_point` of `add_smoke` over three frames, and `MediaGrid::froxel_point` equal to
`FroxelGrid::froxel_point`) and `fog_smoke_off_is_unchanged`; `euc_vfx_graph`
`fog_medium_lowers_both_ways`; `euc_vfx` unit `jobs_follow_one_another_in_the_dispatch` and GPU
`smoke_particles_fill_the_media_target` (24 still particles with alpha and size curves against
`twin::splat` within 1% or 8 units, frames 2 and 3; empty before the first step) and
`only_fog_medium_emitters_write_and_only_where_published`.

Still open:
- No test runs the environment and VFX together (no crate below the game links both); each is
  held to the renderer's contract by a stand-in for the other.
- Emission in the target, a minimum footprint for small particles, and splitting very near
  particles over more than one workgroup.
- The module spec's `EnvironmentOutputs::media_density_target` names a resource the
  environment exposes; the renderer's contract replaces it. The module owner may update the
  spec's API sketch (an Open section is not changed here).
- Occluding smoke (VFX-11) can carry `FogMedium` too; its fairness floor is the composite's,
  and the fog's competitive extinction cap still bounds what the medium adds.
- The media target adds with plain `u32` atomics in fixed point (1/65,536 per metre), so a
  froxel whose summed extinction passes 65,536 m⁻¹ wraps (about 656 overlapping particles at
  `MAX_FOG_MEDIUM_DENSITY` and full alpha). A saturating add, or a lower cap on the summed
  density, would close it (batch37-ruling.md N2).

Person checks:
- (Carried to VER-23, batch37-ruling.md P1, and VER-20, batch37-ruling.md P2.) A real-GPU run: the writer's cost with a few thousand smoke particles near the camera, and the
  fog budget (0.6 ms, hard 0.9 ms) with the clear and the extra load a froxel. Tests ran on
  lavapipe only; no golden was added.
- (Delegated, Decision Maker, 2026-12-08: given, reviews/done-sweep/batch37-ruling.md P5.) The VFX owner: the `FogMedium` module (its name, its fields, density from alpha) and the
  writer in `euc_vfx`.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 5; record `reviews/done-sweep/ENV-18.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`. Carried to VER-23 and VER-20: see its Person-check lines.

### ENV-19 Fog on translucent surfaces, water and particles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ENV-05, REND-14, ENV-17, VFX-26 | done |

**Goal.** Translucent surfaces take the fog in front of them the way opaque surfaces do. Today
`env.fog_apply` lays the integrated volume over the opaque scene at `Lighting`, and everything
in the translucency queue (glass, translucent materials, particles) draws afterwards unfogged: a
pane 150 m away in thick fog is as crisp as one at arm's length, and a spark in the fog glows
through it. After this WP every source of the queue shades its colour, then applies the fog
between the eye and its own depth from the same integrated froxel volume the opaque composite
reads, with one shared shader function (`fwd_fog_at`) and no second cull or march. Split from
ENV-15; water and hair call the same function when they exist.

**Read first.** Module spec: "Volumetric fog" (step 4: the volume is "sampled by opaque composite,
translucents, water and particles"), What to build 5, Integration points (materials:
`env_fog_apply()`). Build specs: ENV-05 (the passes), ENV-17 (the volume is temporal now),
renderer REND-14 (the queue, its one pass and attachments) and VFX-26 (particles in the queue).
Code: `euc_renderer/src/forward_light.rs` (the contract: names, layouts, `ForwardLightReads`,
`ForwardBindings`, the twin), `shaders.rs` (`FORWARD_LIGHT_WGSL`, `TRANSLUCENT_WGSL`,
`TRANSLUCENT_DEFAULT_WGSL`), `translucency.rs` (`translucent_layout_desc`, glass's setup);
`euc_materials/src/compile.rs` (which domains include the forward WGSL), `shader.rs`
(`mat_forward`, `fs_material_particle`), `particle.rs` (group 2 layouts and groups); `euc_vfx`
`feature.rs` (the queue setup, the smoke paint pass); `euc_env_render/src/fog_gpu.rs`
(`FOG_APPLY_WGSL`), `feature.rs` (`build_fog`).

**Change.**
- `euc_renderer`: the forward contract gains a fog part at group 2 bindings 10..=12, beside the
  lighting part's 2..=9 and separate from it, so the fog's own light pass (which reads the
  lighting part) never reads the volume it writes. `forward_light.rs` (`ForwardFog`,
  `FORWARD_FOG`, `FORWARD_FOG_VOLUME`, `forward_fog_layout_entries`, `ForwardFogReads`, the
  fallbacks in `ForwardBindings`, `twin::fog_apply`), `shaders.rs` (`FORWARD_FOG_WGSL`; the
  default translucent material calls it), `translucency.rs` (the translucent layout and glass's
  group 2 gain the fog part), `lib.rs`; tests.
- `euc_materials`: translucent surface and particle modules include `FORWARD_FOG_WGSL` and call
  it (`mat_forward`, `fs_material_particle`); both particle group 2 layouts gain the fog part, and
  `particle_inputs_group` and `particle_lit_inputs_group` take its entries; tests.
- `euc_vfx`: the queue's setup and the smoke paint pass declare `ForwardFogReads` and bind them.
- `euc_env_render`: the integrated volume is published as `forward.fog_volume` with a
  `forward.fog` uniform per view; `env.fog_apply` reads the volume through the same
  `fwd_fog_at` (group 2, the fog part); tests.
- No setting, no new crate edge, no new dependency.

**API.**

```rust
// euc_renderer::forward_light
/// Uniform, [`ForwardFog::BYTES`]: the integrated fog volume's grid. Published per view by
/// the environment with [`FORWARD_FOG_VOLUME`].
pub const FORWARD_FOG: &str = "forward.fog";
/// 3D `Rgba16Float`, one texel a froxel (16-pixel tiles by slices on the square of the view
/// depth to `far_m`): in-scattered light (rgb) and transmittance (a) from the eye to the far
/// side of the froxel's slice.
pub const FORWARD_FOG_VOLUME: &str = "forward.fog_volume";
pub struct ForwardFog { pub dims: [u32; 3], pub tile_px: u32, pub far_m: f32 }
impl ForwardFog { pub const BYTES: u64 = 32; pub fn to_bytes(&self) -> [u8; 32]; }
/// Group 2 bindings 10 (ForwardFog, uniform), 11 (the volume, 3D float), 12 (a linear clamp
/// sampler, the renderer's).
pub fn forward_fog_layout_entries(visibility: ShaderStages) -> Vec<BindGroupLayoutEntry>;
pub struct ForwardFogReads { /* declared in setup, resolved in the executor */ }
impl ForwardFogReads {
    pub fn declare(pass: &mut PassBuilder<'_>) -> Self;
    pub fn published(&self) -> bool;
    /// Bindings 10..=12: the view's fog, else a zero ForwardFog (no fog) and a 1³ volume.
    pub fn entries(&self, ctx: &PassContext<'_>, bindings: &ForwardBindings) -> Vec<BindGroupEntry>;
}
pub struct ForwardBindings { /* ... */ pub fog: Buffer, pub fog_volume: Texture, pub fog_sampler: Sampler }
pub mod twin { /// `fwd_fog_apply` given `fwd_fog_at`'s (in-scatter, transmittance).
    pub fn fog_apply(color: [f32; 4], fog: [f32; 4]) -> [f32; 4]; }
// euc_renderer::shaders
/// `fwd_fog_at(pixel, view_depth) -> vec4` (in-scatter, transmittance), and
/// `fwd_fog_apply(premultiplied, position, pixel) -> vec4`, which returns its input unchanged
/// when the view has no fog. After VIEW_WGSL.
pub const FORWARD_FOG_WGSL: &str;

// euc_materials::particle
pub fn particle_inputs_group(layout: BindGroupLayout, scene_depth: Texture,
    fog: Vec<BindGroupEntry>) -> BindGroupDesc;
```

**Steps.**
1. The colour a premultiplied source writes is `(c, a)` with the blend `c + (1 − a)·dst`, and
   `dst` behind it already holds the fog up to its own depth, which includes the fog up to the
   surface: `dst = S(d) + T(d)·dst_beyond`. The right result is
   `S(d) + T(d)·(c + (1 − a)·dst_beyond)`, which is `T(d)·c + a·S(d) + (1 − a)·dst`. So a
   source writes `(T·c + a·S, a)` and the blend stays as it is: one formula for alpha,
   premultiplied, preserve-specular (whose alpha already counts the reflected share) and
   additive (`a = 0`: only `T·c`) blends.
2. The renderer's contract: `ForwardFog`, the names, the layout entries, `ForwardFogReads`, the
   fallbacks (a zero 32-byte uniform, a 1³ volume of (0, 0, 0, 1), a linear clamp sampler) and
   `FORWARD_FOG_WGSL`. `fwd_fog_at` is `env.fog_apply`'s lookup: the slice of the clamped view
   depth on the square law, the volume sampled at the tile coordinate of the render pixel and
   half a slice back, fading to nothing inside the first slice. `fwd_fog_apply` returns its
   input unchanged (a uniform branch, before any load from the volume) while `dims.z` is 0, so
   no fog is the old image to the bit.
3. Glass and translucent materials: the translucent layout and glass's group 2 gain the fog
   part; `fs_translucent_default` and `mat_forward` return `fwd_fog_apply` of
   `translucent_shade` at the surface's position and pixel.
4. Particles: both particle group 2 layouts gain the fog part; `fs_material_particle` returns
   `fwd_fog_apply` of each blend's colour at the sprite's world position and pixel. VFX declares
   the fog reads in the queue's setup and the smoke paint pass and binds them in both groups.
5. The environment: the integrated volume's graph name becomes `forward.fog_volume`, and a view
   with volumetric fog imports a `forward.fog` uniform (written when the grid is made).
   `env.fog_apply` binds the volume, that uniform and the renderer's sampler at group 2 and
   calls `fwd_fog_at`, so opaque and translucent surfaces read the fog through one function.
6. Docs: this WP, the module specs' Implementation status (environment, renderer, materials,
   VFX), `progress.md`.

**Tests.**
- Unit (`euc_renderer`): `ForwardFog::to_bytes` packs the grid; `twin::fog_apply` is
  `(T·c + a·S, a)` and the identity for (0, 0, 0, 1); the fallbacks are zero and (0, 0, 0, 1).
- `euc_renderer` (lavapipe, `tests/translucency.rs`): `glass_takes_the_fog_in_front_of_it` (a
  test feature publishes a constant fog volume; a glass pane equals the twin's
  `fog_apply(translucent_shade)`, within the half-float error) and
  `glass_without_fog_draws_as_before` (no fog published: bit for bit the same image as with the
  fog part bound to a fog of transmittance 1 and no light, and as the existing glass tests).
- `euc_materials` (lavapipe, `tests/particles.rs`): `particles_take_the_fog_in_front_of_them`
  (alpha and additive sprites under a constant fog volume are `fog_apply` of the twin's shade).
- `euc_env_render` (lavapipe, `tests/fog.rs`, a test translucent source in the queue):
  `a_translucent_surface_takes_the_fog_an_opaque_one_does` (a uniform fog; a black opaque pane
  at 20 m equals an opaque wall at 20 m pixel for pixel; a coloured pane's transmittance is the
  closed form `e^{−σd}`; a half-transparent pane is the `over` of the two); and
  `no_fog_leaves_translucent_surfaces_untouched` (fog off: the pane is its own colour, bit for
  bit). ENV-05's, ENV-15's and ENV-17's tests pass unchanged (the opaque composite now calls the
  shared function).

**Settings.** None. The fog follows `r.env.fog_temporal`, `r.env.fog_slices` and
`r.env.fog_far_m` as the opaque composite does.

**Done when.** `cargo test -p euc_env_render -p euc_renderer -p euc_materials -p euc_vfx`;
`cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** No feature names another: the environment publishes under the renderer's names and
sources read them through the renderer's contract. No fog, no change: every pass binds the
fallback and the shader returns its input. One lookup for opaque and translucent surfaces.
Every translucent surface and particle module's WGSL changes, so their hashes change and cooked
translucent and particle PSOs are cooked again; no opaque material module changes.

**Spec.** What to build 5; "Volumetric fog" (step 4); Integration points (materials:
`env_fog_apply()`).

**Built (review).** As the Steps above. `euc_renderer`: `ForwardFog`, `FORWARD_FOG`,
`FORWARD_FOG_VOLUME`, `forward_fog_layout_entries`, `ForwardFogReads`, the three fallbacks in
`ForwardBindings` (`fog`, `fog_volume`, `fog_sampler`), `FORWARD_FOG_WGSL` (`fwd_fog_at`,
`fwd_fog_apply`), `twin::fog_apply`; the translucent layout and glass's group 2 carry the fog part
and `fs_translucent_default` applies it. `euc_materials`: Translucent and Particle modules include
the fog WGSL; `mat_forward` and `fs_material_particle` apply it; both particle layouts and groups
carry it. `euc_vfx`: the queue's setup declares and binds it. `euc_env_render`: the integrated
volume is `forward.fog_volume`, a `forward.fog` uniform per view (written when the grid is made),
and `env.fog_apply` calls `fwd_fog_at` through group 2.

Measured on lavapipe: a black opaque pane at 20 m in a uniform fog matched a wall at 20 m at all
4,096 pixels (within 1e-3 + 0.3%); a coloured pane let through the closed form's `e^{−σd}` within
1.1% at the tile centres; a half-transparent pane was the `over` of the coloured pane on the fogged
far wall at every pixel. Glass under a constant fog matched the twin's `fog_apply(shade)` at every
covered pixel; particles of the alpha, lit and additive blends matched theirs (both tests fail if
the twin leaves the fog out). With no fog, a glass scene's `scene.hdr` hashed to the same bytes as
with the previous code, and a clear fog (S 0, T 1) draws the same image as none. ENV-05's, ENV-15's
and ENV-17's GPU tests pass unchanged with the opaque composite on the shared lookup.

Provisional on: ENV-05, ENV-17, REND-14 and VFX-26 (review).

Choices:
- **The fog is a part of the renderer's forward contract, not an environment function in
  materials.** The outline had `env_fog_apply()` registered with materials. Materials and the
  renderer cannot depend on the environment, and every translucent source (glass in the renderer,
  materials' modules, VFX's sprites, later water and hair) already binds the forward contract, so
  the renderer names the resources and the function and the environment publishes into them, as
  lighting publishes `forward.*`. No feature names another; no crate edge is added.
- **A separate part at bindings 10..=12, not inside `forward_light_layout_entries`.** The fog's
  own light pass binds the lighting part; had the fog joined it, that pass would declare a read of
  the volume it is about to write. Sources add the fog part explicitly; the reserved range
  (10 and up) was already noted in the contract.
- **One formula for every blend: `(T·c + a·S, a)`.** The scene behind a translucent surface
  already holds the fog up to its own depth, which includes the fog in front of the surface, so
  `T·c + a·S + (1 − a)·dst` is exact for alpha, premultiplied and preserve-specular (whose alpha
  already counts the reflected share), and additive (`a` 0) only dims. Nothing else in the queue
  changes.
- **One lookup for opaque and translucent surfaces.** `env.fog_apply` now calls the renderer's
  `fwd_fog_at` with the renderer's sampler (the same linear clamp it had), so the two cannot
  drift apart; the arithmetic is the previous `fog_at`'s, and ENV-05's tests pass unchanged.
- **Per pixel, at the surface's own position.** The view depth comes from the fragment's
  position, so a pane's fog varies across it as the opaque scene's does. Particles are fogged per
  pixel too (a texture sample a fragment); per-vertex fog for large particle counts can come later
  if the budget needs it.
- **No fog, no change.** Nothing is published without volumetric fog; the uniform's zero slice
  count makes `fwd_fog_apply` return its input in a uniform branch, before any load from the
  volume (no load under a divergent mask, the lavapipe pattern GEOM-27 found).
- **ENV-14's forward-lighting note is left as written.** Moving the forward contract's ambient
  from the sky hemispheres to the full SH changes `ForwardLight`, lighting's publisher and the
  renderer's, materials' and VFX's twins: not small, and not this WP's.

Still open:
- Translucent surfaces get neither the analytic height fog (the default without
  `set_fog_media`) nor aerial perspective (`env_aerial_perspective()`); only the volumetric fog is
  published. Folding the aerial perspective into the published volume would give both at one
  lookup.
- VFX's occluding-smoke composite (VFX-11) takes no fog: its paint is a tint under the smoke's own
  alpha, so fogging the paint would fog half of it. It wants the fog at the smoke's depth in the
  composite, with the VFX owner.
- Water (ENV-07, ENV-08) and hair call `fwd_fog_apply` when they are built.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P3 (ship the re-cook note with the release). **Every Translucent-domain and Particle-domain material module's WGSL changes, so their hashes
  change, and the translucent and particle PSO records change with their layouts: a game's cooked
  translucent and particle PSOs must be cooked again.** No opaque, masked, decal, terrain, foliage,
  volume, post or UI module changes.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P4. The renderer hook (bindings 10..=12, `ForwardFogReads`, three fallbacks) and the materials and
  VFX changes are outside the environment crates; their owners should confirm them.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch28-ruling.md P5. A run on real GPU hardware (all tests ran on lavapipe), and the cost of the extra texture sample
  a translucent or particle fragment on the reference GPU. No golden was added.
- Carried to ENV-29 (delegated review, Decision Maker, 2026-11-28, reviews/done-sweep/batch28-ruling.md row 4): the `forward` buffer this adds is part of the fog-off leak `retro-ENV-05.md` S1 found; ENV-29 frees it too.
- Not a person check: the agent board was not updated; the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-ENV-19.md`); P3 and P4 approved; carries: a real GPU run and the sample's cost to VER-20 (P5), its `forward` buffer to ENV-29; record `reviews/done-sweep/ENV-19.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### ENV-06 Clouds v1 and cloud shadows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | ENV-03, WTHR-04 | done |

**Goal.** With the atmosphere on, a game can draw one volumetric cloud layer (cumulus or
stratus) and one cirrus layer whose cover follows the weather: each region's `cloud_cover`
and rain from `euc_weather`'s grid (fronts included), drifting on the world's `WindField` at
the layer's altitude, lit by the atmosphere's sun or moon through its transmittance table and
by the sky light, behind the air's aerial perspective. The clouds cast shadows: a top-down
transmittance map along the light that lighting's resolve and the volumetric fog both read,
so cloud shadows sweep over the ground and through god rays. The stars are dimmed by the
clouds drawn, not by `1 − cloud_cover`. Every GPU pass has a CPU twin.

This WP was "Clouds v1 and cloud shadows" at size L. It is split: the layers, coverage, drift,
the raymarch, the composite, the shadow map and its two readers are here; temporal
reprojection (the spec's 1/16 checkerboard with history and rejection, and its temporal
test), a cooked `CloudNoiseSet`, fly-through, the flat competitive layer, clouds in the sky
capture and cloud shadows on translucent surfaces are ENV-16.

**Read first.** Module spec: "Volumetric clouds", What to build 4 and 5, the invariants (4, 5
and 6), ENV-D2, "Definition of done (v1)". Schneider, "The Real-Time Volumetric Cloudscapes of
Horizon Zero Dawn" (SIGGRAPH 2015) and "Nubis" (2017); Hillaire, "Physically Based Sky,
Atmosphere and Cloud Rendering in Frostbite" (2016), the energy-conserving step; Wrenninge,
"Oz: The Great and Volumetric" (2013), the multiple-scattering octaves. The ENV-03, ENV-04,
ENV-05 and ENV-13 Built paragraphs above. `euc_env_render`: `feature.rs` (`build_atmosphere`,
`extract`), `atmosphere_gpu.rs` (the transmittance and sky-view lookups, `atmo_aerial`),
`fog.rs` and `fog_gpu.rs` (the noise hash, the light pass), `wind_gpu.rs` (a pass submitted in
prepare). `euc_weather`: `WeatherGrid::sample`, `WeatherState`, `WindField::sample`,
`WorldClock`. `euc_lighting`: the resolve (`RESOLVE_WGSL`, `sun_shadow`), its uniform and
group 3 (`resolve_pipeline`, `MODEL_RESOURCE_BINDING`).

**Change.** `euc_env_render`: `src/clouds.rs` (new: layers, the coverage map, the noise, the
density, the march and the shadow march on the CPU), `src/clouds_gpu.rs` (new: the noise bake,
the shadow pass, the view pass and the composite), `src/feature.rs` (the handle, the weather
and wind copies in extract, the passes, the hand-off to lighting), `src/fog_gpu.rs` (the sun's
in-scatter through the cloud shadow), `src/atmosphere_gpu.rs` (stars without the cover
placeholder while clouds draw), `src/settings.rs`, `src/lib.rs`; `tests/clouds.rs` (new).
`euc_lighting`: `SunOcclusion` and `LightingHandle::set_sun_occlusion`, one texture in the
resolve's group 3, two `vec4`s in its uniform, `sun_occlusion()` on the shadowed directional
light; `src/shaders.rs`, `src/feature.rs`, `src/lib.rs`. `environment.settings.ron`:
`r.env.cloud_steps`, `r.env.cloud_light_steps` and `r.env.cloud_res_div` become live;
`r.env.cloud_shadow_res` is new. No new crate edge (`euc_env_render` already depends on
`euc_lighting` and `euc_weather`); `euc_weather` gains nothing and stays free of render types.

**API.**

```rust
// clouds.rs
pub enum CloudKind { Cumulus, Stratus, Cirrus }
pub enum CloudCover { Weather { scale: f32 }, Fixed(f32) }
pub struct CloudLayer {
    pub kind: CloudKind,
    /// Altitude of the base above the atmosphere's sea level, and the layer's depth (m).
    pub base_m: f32, pub thickness_m: f32,
    /// Extinction per metre at full density.
    pub extinction_per_m: f32,
    pub cover: CloudCover,
    /// Size of one cloud cell (m): the coverage noise's period over its cells.
    pub cell_m: f32,
}
impl CloudLayer { pub fn cumulus() -> Self; pub fn stratus() -> Self; pub fn cirrus() -> Self; }
pub const MAX_CLOUD_LAYERS: usize = 2;
pub struct Clouds {
    pub layers: Vec<CloudLayer>,
    /// `None`: drift on the world's `WindField` at each layer's altitude.
    pub wind_m_s: Option<Vec3>,
}
/// The weather's cloud cover and rain about the eye, on a camera-centred grid.
pub struct CloudCoverage { /* size, texel_m, corner, (cover, rain) texels */ }
impl CloudCoverage {
    pub const SIZE: u32 = 64;
    pub const TEXEL_M: f32 = 1_000.0;
    pub fn uniform(cover: f32, rain_mm_per_h: f32) -> Self;
    pub fn from_weather(state: &WeatherState) -> Self;
    pub fn from_grid(grid: &WeatherGrid, centre: WorldPos) -> Self;
    pub fn sample(&self, x_m: f64, z_m: f64) -> (f32, f32);
}
/// The light the clouds take: the atmosphere's dominant body outside the air, and the sky.
pub struct CloudLighting { pub to_light: Vec3, pub illuminance: [f32; 3],
    pub ambient_up: [f32; 3], pub ambient_down: [f32; 3] }
impl CloudLighting {
    pub fn new(sky: &AtmosphereSky, inputs: &SkyInputs, sky_light: Option<([f32; 3], [f32; 3])>) -> Self;
}
/// The CPU twin of every cloud pass.
pub struct CloudTwin { /* layers, coverage, drift, the noise's texels as the GPU holds them */ }
impl CloudTwin {
    pub fn new(clouds: &Clouds, coverage: CloudCoverage, drift_m: [f64; 2], planet_radius_m: f32) -> Self;
    pub fn column_cover(&self, layer: usize, x_m: f64, z_m: f64) -> f32;
    pub fn density(&mut self, layer: usize, x_m: f64, z_m: f64, altitude_m: f32) -> f32;
    pub fn march(&mut self, luts: &AtmosphereLuts, light: &CloudLighting, eye: WorldPos,
        eye_altitude_m: f32, dir: Vec3, max_m: f32, steps: u32, light_steps: u32, jitter: f32) -> CloudSample;
    pub fn shadow(&mut self, x_m: f64, z_m: f64, to_light: Vec3, steps: u32) -> f32;
}
pub struct CloudSample { pub scattered: [f32; 3], pub transmittance: f32, pub distance_m: f32 }
pub fn cloud_jitter(x: u32, y: u32) -> f32;
/// Where the shadow map lies: a square on the plane at the lowest base, centred where the
/// light's ray through the eye crosses it, snapped to its texels.
pub struct CloudShadowFrame { pub centre: WorldPos, pub extent_m: f32, pub size: u32, pub to_light: Vec3 }

// feature.rs
impl EnvironmentHandle {
    /// Clouds over the atmosphere; `None` (the default) draws none.
    pub fn set_clouds(&self, clouds: Option<Clouds>);
    pub fn clouds(&self) -> Option<Clouds>;
    /// A game's own cover; `None` (the default) follows the world's `WeatherGrid`, or the
    /// sky inputs' `cloud_cover` everywhere without one.
    pub fn set_cloud_coverage(&self, coverage: Option<CloudCoverage>);
    /// How far the wind has carried the clouds (x, z in metres).
    pub fn cloud_drift(&self) -> [f64; 2];
    pub fn cloud_outputs(&self, view: ViewId) -> Option<CloudOutputs>;
    pub fn cloud_shadow(&self) -> Option<(CloudShadowFrame, Texture)>;
}
pub struct CloudOutputs { pub size: [u32; 2], pub clouds: Texture, pub distance: Texture }
pub const CLOUD_SHADOW_PASS: &str = "env.cloud_shadow";
pub const CLOUDS_PASS: &str = "env.clouds";
pub const CLOUDS_APPLY_PASS: &str = "env.clouds_apply";

// euc_lighting
pub struct SunOcclusion {
    /// A square `R32Float` map of the share of the light that gets through, `size` texels a
    /// side over `extent_m`, lying on the plane `y = centre.y`.
    pub texture: Texture, pub size: u32, pub centre: WorldPos, pub extent_m: f32,
    /// The direction the map was made along (to the light), and how far above the plane the
    /// map fades out (a receiver above it is above the occluders).
    pub to_light: Vec3, pub fade_m: f32,
}
impl LightingHandle {
    pub fn set_sun_occlusion(&self, occlusion: Option<SunOcclusion>);
    pub fn sun_occlusion(&self) -> Option<SunOcclusion>;
}
```

**Steps.**
1. The CPU model, in `clouds.rs`. Noise as `fog.rs` does it, an integer hash shared with the
   GPU: a periodic Perlin-Worley shape noise (128³, Perlin and Worley octaves combined per
   Schneider) and a Worley detail noise (32³), quantised to 8 bits as the GPU stores them,
   sampled trilinearly; and a 128² coverage noise, equalised so its values are uniform, so a
   column is cloudy where the noise exceeds `1 − cover` and the cloudy share of the ground is
   the cover. The density of a column: the coverage edge, a height profile per kind (cumulus
   rise with the column's strength, stratus a flat slab, cirrus a thin band), the shape noise
   and the detail erosion at the edges, rain thickening it. Altitude along a ray is the
   parabolic approximation of the planet (`h0 + t·μ + t²(1 − μ²)/2R`), so the layers bend
   below the horizon. The march: up to `cloud_steps` over each layer's span, front to back,
   each step lit by `cloud_light_steps` toward the light (the atmosphere's transmittance at
   that altitude, three Wrenninge octaves of a two-lobe Henyey-Greenstein phase) and by the
   sky's two hemispheres, integrated with Hillaire's energy-conserving step; the shadow march
   along the light from the map's plane.
2. `CloudCoverage`: `from_grid` samples `WeatherGrid::sample` on a 64 × 64 grid of 1 km texels
   centred on the eye and snapped to whole texels; `uniform` and `from_weather` fill one value.
   The feature builds it in extract from the world's `WeatherGrid` about the last main view,
   and falls back to `SkyInputs::cloud_cover`.
3. Drift: in extract, the world's `WindField` at the eye and each layer's altitude, times the
   step in `WorldClock` game time, adds to the drift (a step back, or one over an hour, is a
   clock set and adds nothing). The offset is kept in `f64` and passed to the shaders modulo
   the noise periods, so it never loses precision.
4. The GPU, in `clouds_gpu.rs`: the shape and detail noise baked once by compute into
   `Rgba8Unorm` 3D textures, the coverage noise and the coverage map uploaded (`Rgba32Float`,
   read with `textureLoad` and blended in the shader as on the CPU). `env.cloud_shadow` (in
   prepare, its own submission, as ENV-13's wind) marches the shadow map, `R32Float`,
   `r.env.cloud_shadow_res` a side over 32 km. `env.clouds` (compute, per perspective view)
   marches at `1/r.env.cloud_res_div` of the view, each ray stopped at the farthest geometry
   under its texel, with a fixed interleaved-gradient jitter, writing scattered light and
   transmittance (`Rgba16Float`) and the transmittance-weighted distance (`R32Float`).
   `env.clouds_apply` (raster, after the stars, before the volumetric fog) upsamples with
   depth-aware weights (a low-resolution texel whose clouds lie beyond a pixel's surface does
   not cover it), puts the air between the eye and the cloud over it (transmittance from the
   transmittance table, the air's light from the sky-view table), and blends premultiplied.
5. The hand-off. The feature gives lighting a `SunOcclusion` of the shadow map each frame
   while clouds draw (and `None` when they stop); lighting's resolve multiplies its shadowed
   directional light by the map at the point where the light's ray through the surface
   crosses the map's plane, fading out above it. `env.fog_light` does the same for the
   froxels' sun. The stars lose the cover placeholder while clouds draw (the clouds, drawn
   over them, dim them).
6. Settings and the outputs.

**Tests.** `clouds.rs` unit tests: the noise is periodic and in range, its 8-bit texels and
the GPU's formula agree; the coverage noise is uniform (a column is cloudy on the share of the
ground the cover gives, within 2% at five covers); clear weather has no cloud and overcast
covers everything; `from_grid` follows a grid with a clear and an overcast region and a front;
a layer's span on the curved planet (above, inside, below, looking down and at the horizon);
the march through no cloud is transmittance 1; a uniform slab is the closed form
(`exp(−σd)`, in-scatter `L·(1 − e^{−σd})` with no self-shadow and one octave); the shadow of a
thick overcast is near zero and of a clear sky one. `tests/clouds.rs` (lavapipe):
`no_clouds_leave_the_image_untouched` (bit for bit with clouds never set and with `None`);
`the_cloud_march_matches_the_cpu_twin` (texels of `env.clouds` against `CloudTwin::march`
with the same jitter and lighting); `the_shadow_map_matches_the_cpu_twin`;
`cloud_cover_follows_the_weather` (the shadow map's cloudy share against the cover, a grid
with a clear and an overcast half); `cloud_shadows_reach_lit_surfaces` (a ground plane lit by
the sun alone: the lit pixels' ratio to clouds-off is the shadow map at that point, and no
clouds leave it unchanged); `cloud_shadows_reach_the_fog` (the lit froxels' sun in-scatter
falls by the same share); `clouds_drift_with_the_world_wind`; `clouds_are_stable_frame_to_frame`
(the same frame twice is the same image; a tenth of a second of drift moves it by little);
pass timings printed.

**Settings.** `r.env.cloud_steps` (live), `r.env.cloud_light_steps` (live),
`r.env.cloud_res_div` (live), `r.env.cloud_shadow_res` (new: Int 256 to 4096, default 2048,
tiers 512/1024/2048/2048, live). `r.env.cloud_mode` stays unread until ENV-16 builds the flat
layer.

**Done when.** `cargo test -p euc_env_render -p euc_lighting`;
`cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Off by default: a scene without `set_clouds` renders as before, bit for bit
(lighting included: without a `SunOcclusion` its resolve is unchanged in value). `euc_weather`
gains nothing. The clouds cast no shadow of their own into lighting's cascades (invariant 6):
the map is one texture lighting reads, made by the environment. Every pass has its CPU twin
(module rule 3). Every world-space value reaches the GPU relative to the scene origin
(invariant 5).

**Spec.** Task slicing step 5.

**Built (review).** As above: `src/clouds.rs` (`CloudLayer`, `CloudKind`, `CloudCover`,
`Clouds`, `CloudCoverage`, `CloudLighting`, `CloudTwin`, `CloudShadowFrame`, `layer_span`,
`cloud_light_energy`, `cloud_jitter`), `src/clouds_gpu.rs` (the noise bake, `env.cloud_shadow`,
`env.clouds`, `env.clouds_apply`), the handle in `feature.rs` (`set_clouds`,
`set_cloud_coverage`, `cloud_drift`, `set_cloud_drift`, `cloud_outputs`, `cloud_shadow`,
`cloud_frames`; the `env.cloud_frames` counter), the fog's sun through the cloud shadow
(`fog_gpu.rs`), the stars without the cover placeholder while clouds draw
(`atmosphere_gpu.rs`), four live settings; in `euc_lighting`, `SunOcclusion`,
`LightingHandle::set_sun_occlusion` and `sun_occlusion`. Provisional on: nothing (ENV-03 and
WTHR-04 are done). Choices made here, for a person to confirm:
- **How the shadow reaches lit surfaces: one texture lighting reads, a generic
  `SunOcclusion`.** Lighting owns the sun's shadows, and the environment already depends on
  lighting (not the reverse), so the smallest change that keeps that is for lighting to take a
  map it does not make: a square `R32Float` texture of the light's share on a horizontal plane,
  made along a stated direction, set on its handle. The resolve multiplies its first
  directional light by the map where the light's ray through the surface crosses the plane
  (bilinear, held at the edge, faded out above the plane, where a surface is among or over the
  occluders). That is one binding in the resolve's group 3 (the model resources move up one,
  `MODEL_RESOURCE_BINDING` 6 → 7), two `vec4`s in its uniform and one flag; without a map the
  multiply is skipped, so lighting's output is unchanged bit for bit. Lighting knows nothing of
  clouds: a game could hand it a canopy or a smoke plume the same way. No cloud shadow is
  rendered into the cascades (invariant 6). Rejected: environment drawing into lighting's
  cascades or its resolve (another module's internals), and a second shadow pass of lighting's
  own for clouds (lighting would need the cloud model).
- **The fog reads the same map itself.** `env.fog_light` belongs to the environment, so it
  binds the map and applies lighting's formula to the froxels' sun: god rays and cloud
  shadows agree with the ground. Translucent surfaces and particles, lit through the
  renderer's forward contract, do not get cloud shadows yet (ENV-16, with the renderer owner).
- **The map is marched in prepare, on its own submission**, as ENV-13's wind: no graph
  ordering is needed between the environment and lighting, whichever feature is added first.
  It spans 32 km about where the light's ray through the eye crosses the lowest base, snapped
  to whole texels so it does not crawl; the light is held at least 3° up.
- **Clouds need the atmosphere.** They are lit by the atmosphere's sun or moon outside the air,
  dimmed at each sample by its transmittance table, and sit behind the air's light from its
  tables; with the analytic sky `set_clouds` draws nothing.
- **Coverage: an equalised coverage noise against the weather's cover.** A 256² Perlin-Worley
  field is ranked so its values are uniform; a column is cloudy where it exceeds `1 − cover`,
  so the cloudy share of the ground is the cover (within 2% at five covers on the CPU, 6% in
  the shadow map). The weather's cover and rain come from `WeatherGrid::sample` on a 64 × 64
  map of 1 km texels about the main view (fronts included), rebuilt when the eye crosses a
  texel or the grid's time moves a second; without a grid, `SkyInputs::cloud_cover` everywhere;
  a game may hand its own map. Rain thickens the clouds up to three times. `euc_weather`
  gained nothing.
- **The model is Nubis simplified, all procedural.** A periodic Perlin-Worley shape noise
  (128³) and a Worley detail noise (32³), baked once on the GPU into `Rgba8Unorm` 3D textures
  from an integer hash the CPU twin shares (no cooked `CloudNoiseSet` yet: ENV-16). Height
  profiles: cumulus rises with its column's strength and heaps with the shape noise, stratus
  is a flat sheet, cirrus a thin band. Light: `r.env.cloud_light_steps` toward the light over
  3 km, three Wrenninge octaves of a two-lobe Henyey-Greenstein phase (0.8 forward, −0.3 back
  at 30%), the sky's two hemispheres for ambient, Hillaire's energy-conserving step, albedo
  0.99. The ambient is the sky capture's hemispheres when it runs, else lighting's sky light,
  else the analytic sky's rule (0.08 nits per lux of the ground light).
- **The planet bends the layers** by the parabolic approximation of its curvature, so the
  cloud deck meets the horizon; rays stop at the ground and at 250 km.
- **No temporal pass.** The march runs every frame at `1/r.env.cloud_res_div` (4 by default),
  with a fixed interleaved-gradient jitter that does not change between frames, so the image
  is stable but as coarse as the march; the depth-aware upsample keeps clouds off nearer
  surfaces. The spec's 1/16 checkerboard with history is ENV-16; more steps are not the fix
  (the module's known trap).
- **The air in front of the clouds** is the transmittance from the eye to the cloud from the
  transmittance table, and the sky-view table's light in the share of the path that distance
  takes; not the aerial-perspective volume, which reaches 64 km while clouds reach 250.
- **Stars:** while clouds draw, the stars are no longer dimmed by `1 − cloud_cover`: the
  clouds are composited over them and dim them by what they let through.
- **Drift:** in extract, the wind at the eye at the lowest layer's middle (the world's
  `WindField`, or `Clouds::wind_m_s`) times the `WorldClock` step; a step back or over an hour
  is a clock set and adds nothing. One drift for all layers.

Tests: in `clouds.rs`, `the_noise_repeats_and_stays_in_range`,
`the_cloudy_share_of_the_ground_is_the_cover`,
`clear_weather_has_no_cloud_and_overcast_covers_everything`, `coverage_follows_a_weather_grid`,
`a_layer_span_bends_over_the_planet`, `no_cloud_lets_everything_through`,
`a_thick_overcast_casts_a_deep_shadow_and_dims_the_sky`,
`the_light_energy_is_the_phase_with_no_cloud_in_the_way`,
`the_shadow_frame_follows_the_eye_along_the_light`; in `settings.rs`,
`cloud_settings_are_read_and_clamped`. `tests/clouds.rs` (lavapipe):
`no_clouds_leave_the_image_untouched` (bit for bit with clouds never set, `None`, no layers and
a clear sky), `the_cloud_march_matches_the_cpu_twin` (two layers, drift and jitter: worst
transmittance 0.001, worst light 1% of the texel's brightest channel; bounds 0.03 and 6%),
`the_shadow_map_matches_the_cpu_twin` (within 0.02), `cloud_cover_follows_the_weather` (a
game's map of 20% and 80%, and the world's `WeatherGrid` clear and overcast halves),
`cloud_shadows_reach_lit_surfaces` (lighting's resolve: lit over unlit ground is the map at
each point within 0.05; lighting's occlusion goes when clouds stop),
`cloud_shadows_reach_the_fog` (every froxel's sun within 0.02 of the map),
`clouds_drift_with_the_world_wind`, `clouds_are_stable_frame_to_frame`. Lighting's own tests
pass unchanged. On lavapipe at 64 × 64 (16 × 16 marched) `env.clouds` took about 1.5 ms and
`env.clouds_apply` 2.2 ms; not a budget.

Still open:
- ENV-16 (split again into ENV-16 and ENV-21 to ENV-25): temporal reprojection and the
  temporal test, cloud goldens, the cooked noise set, fly-through, the flat competitive layer (`r.env.cloud_mode`), clouds in the sky capture (an
  overcast sky still lights the scene with the clear sky's light), cloud shadows on
  translucents and particles, the cloud density debug view.
- A receiver among or above the clouds (a mountain or an aircraft) gets the whole column's
  shadow faded out over the shell's depth, not the clouds above it alone.
- Person check (delegated, Decision Maker, 2026-11-28): approved for the lighting owner, reviews/done-sweep/batch27-ruling-A.md P18. The lighting hook (`SunOcclusion`: one binding in the resolve's group 3, which
  moves `MODEL_RESOURCE_BINDING` from 6 to 7, and two `vec4`s in its uniform) with the
  lighting owner.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch27-ruling-A.md P19. A run on real GPU hardware and the spec's budget (0.8 ms at quarter
  resolution with temporal reprojection, which is ENV-16); the tests ran on lavapipe only. No
  golden was added.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch27-ruling-A.md P20. The look of clouds across a day and the cover and rain mapping in a game.
- The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, with #620 retro-reviewed and clear (`reviews/done-sweep/retro-ENV-06.md`); the lighting hook approved (P18); carries: a real GPU run and the budget to VER-20 (P19), the look to VER-23 (P20); record `reviews/done-sweep/ENV-06.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### ENV-16 Temporal clouds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ENV-06 | done |

**Goal.** The spec's temporal clouds ("Volumetric clouds": "a checkerboard of 1/16 pixels per
frame, reprojected using cloud motion (wind)"): `env.clouds` marches one texel of every 4 × 4
block of its image a frame and reprojects the other fifteen from last frame's image through the
camera's motion and the wind, so the march costs a sixteenth of ENV-06's and the image stays as
sharp. Split from ENV-06's follow-up: the cooked noise set, the sky capture, forward cloud
shadows, the flat layer, fly-through and the goldens are ENV-21 to ENV-25.

**Read first.** Module spec: "Volumetric clouds", the test table's "Temporal" row, "Risks and
open questions" (cloud cost), ENV-D2, the known trap (more steps are not the fix). Build specs:
ENV-06 (the passes, the twin), ENV-17 (the same pattern for the fog: a graph history pair per
view, bit for bit when off). Code: `euc_env_render` `src/clouds.rs` (`CloudTwin`,
`cloud_jitter`, `CloudTwin::periods`), `src/clouds_gpu.rs` (`cs_clouds`, `cloud_ray`,
`cloud_uniform`), `src/feature.rs` (`prepare_clouds`, `build_clouds`, `build_fog`'s history);
the render graph's history pairs (`RenderGraph::history_texture`,
`ResolvedResources::history_valid`) and `ViewUniforms::prev_view_proj`.

**Change.** `euc_env_render` only: `src/clouds.rs` (the update order, the reprojection, the
history read and the reach test as twins; the drift's direction), `src/clouds_gpu.rs` (a
per-view temporal uniform, the history bindings, the reprojection in `cs_clouds`, the ray),
`src/feature.rs` (a history pair per view, the clouds' motion since last frame, the outputs),
`src/settings.rs`, `src/lib.rs`, `tests/clouds.rs`; `environment.settings.ron`
(`r.env.cloud_temporal`). No renderer change, no new crate edge: the history is a graph history
pair, so a camera cut, a resize or a skipped frame drops it as it drops TAA's and the fog's.

**API.**
```rust
// clouds.rs
/// Texels a side of the block in which one texel is marched a frame (1/16 of the image).
pub const CLOUD_UPDATE_BLOCK: u32 = 4;
pub const CLOUD_UPDATE_FRAMES: u64 = 16;
/// History holds where last frame's march reached within this factor of this frame's.
pub const CLOUD_REACH_RATIO: f32 = 1.02;
/// A reprojected point this close to a texel centre (texels, each axis) reads that texel alone.
pub const CLOUD_SNAP_TEXELS: f32 = 0.01;
/// Frame `frame`'s texel of each block: a 4 × 4 Bayer order.
pub fn cloud_update_texel(frame: u64) -> [u32; 2];
/// `p` (relative to `view`'s eye) in `view`'s cloud image at `1/div`, `size` texels: continuous
/// texel coordinates, None behind the eye or outside.
pub fn cloud_texel_coord(view: &View, p: Vec3, div: u32, size: [u32; 2]) -> Option<[f32; 2]>;
pub fn cloud_snap(g: [f32; 2]) -> [f32; 2];
pub fn cloud_nearest(g: [f32; 2], size: [u32; 2]) -> [u32; 2];
/// Last frame's image at `g`: bilinear, held at the edge, after `cloud_snap`.
pub fn cloud_history_at(history: &[[f32; 4]], size: [u32; 2], g: [f32; 2]) -> [f32; 4];
pub fn cloud_reach_matches(now_m: f32, then_m: f32) -> bool;
// feature.rs
pub struct CloudOutputs { /* ... */ pub update: Option<[u32; 2]>, pub history: bool }
```

**Steps.**
1. The twins in `clouds.rs`: the update order, `cloud_texel_coord`, the snap, the bilinear
   history read, the reach test.
2. `cs_clouds`: a texel off the frame's texel of its block, with history usable, takes the
   distance last frame's image held at the same texel, puts the point that far along this
   frame's ray, moves it back by the clouds' motion since last frame, and projects it through
   `u_view.prev_view_proj` (made relative to this frame's scene origin, so an origin shift
   costs nothing). Outside last frame's image or behind its eye, or where the history's reach
   (how far its march went before geometry) differs from this frame's by more than 2%, the
   texel is marched. Kept texels read the history bilinearly with four loads (snapped to a
   centre within 0.01 texel, so a still camera keeps its values exactly) and the distance and
   reach at the nearest texel. Every texel writes the view's output and the history's current
   half. Every uniform the pass reads is loaded before any invocation leaves or branches
   (GEOM-27's lavapipe fault), and the march is skipped by giving it no spans, not by a branch.
3. A per-view uniform (two `vec4`s: temporal on, history usable, the frame's texel, the
   clouds' motion) written in the pass once the graph says whether the history is valid;
   `CloudUniform`, shared with the shadow and the composite, is unchanged. With temporal off
   the arithmetic is ENV-06's to the bit.
4. `build_clouds`: a history pair per view (`env.cloud_history`, `Rgba16Float`, and
   `env.cloud_history_aux`, `Rg32Float`: distance and reach) at the image's size while temporal
   is on; `prepare_clouds` measures the drift's step since the last prepare.
5. `r.env.cloud_temporal`, live. Docs: the module spec's Implementation status, `progress.md`.

**Tests.** Unit (`clouds.rs`): the update order visits every texel of a block once in 16
frames, never two neighbours running; a texel centre's ray reprojects to that texel at 50 m,
3 km and 250 km and to None behind the eye or past the edge; the history read snaps, blends
and holds the edge; the reach test; the clouds move downwind. GPU (lavapipe, `tests/clouds.rs`):
`a_still_sky_keeps_the_full_march` (off marches every texel and repeats; on, the first frame
marches everything and the next twenty hold that image and its distances bit for bit);
`one_texel_in_sixteen_is_marched_a_frame` (the cover thickens: after each frame exactly the
texels of the blocks' visited positions hold the new march, bit for bit, the rest the old);
`a_turning_camera_reprojects_the_history` (a turn and a step: the frame's texels and the
rejected ones are the full march bit for bit, the rest the twin's reprojection of last frame's
image); `the_wind_carries_the_history` (a still camera, the clouds moved 670 m between frames);
`a_camera_cut_or_new_geometry_drops_the_cloud_history`; `fast_cameras_keep_almost_all_of_the_history`
(300 km/h at 10 m and 500 km/h at 1 km, turning 20° a second at 60 fps: every kept texel is the
twin's, at most 2% rejected).

**Settings.** `r.env.cloud_temporal` (Toggle, default on, on at every tier: it is the cheaper
path), live.

**Done when.** `cargo test -p euc_env_render`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** Off is ENV-06 to the bit (except the two fixes below, which change ENV-06's image
too). The history costs an `Rgba16Float` and an `Rg32Float` image a view at the clouds'
resolution, twice. No neighbourhood clamp. Nothing in the simulation reads the clouds.

**Spec.** "Volumetric clouds"; the test table's "Temporal" row; "Risks and open questions"
(cloud cost).

**Built (review).** As above. `clouds.rs`: `CLOUD_UPDATE_BLOCK`, `CLOUD_UPDATE_FRAMES`,
`CLOUD_REACH_RATIO`, `CLOUD_SNAP_TEXELS`, `cloud_update_texel`, `cloud_texel_coord`,
`cloud_snap`, `cloud_nearest`, `cloud_history_at`, `cloud_reach_matches`. `clouds_gpu.rs`: the
temporal uniform (`CLOUD_TEMPORAL_BYTES`, bindings 12 to 16 of `env.clouds`, 1 × 1 stand-ins
while off), the reprojection in `cs_clouds`. `feature.rs`: the history pair
(`env.cloud_history`, `env.cloud_history_aux`), `CloudOutputs::update` and `history`.
`r.env.cloud_temporal` is live. ENV-06's tests pass with it on. With it off, the march's
outputs and the shadow map over three frames of the twin test's scene (drift 0) were compared
with the previous code's on lavapipe before the ray fix below: identical bytes.

Provisional on: ENV-06 (review), and the module owner's review of the choices below.

Choices:
- **1/16 of the cloud image, not of the screen.** The history is the image `env.clouds` already
  makes, at `1/r.env.cloud_res_div` of the view, and one texel of each 4 × 4 block of it is
  marched a frame. At the default divisor of 4 that is the spec's reading: a quarter-resolution
  image of which 1/16 is marched each frame. A game that wants Horizon's reading (a quarter of
  the screen's pixels marched into a full-resolution history) sets the divisor to 1; nothing
  else changes.
- **A marched texel replaces its history; it is not blended.** The march's jitter is ENV-06's
  fixed per-texel jitter, so a still scene holds the full march exactly (a test can say so bit
  for bit) and nothing shimmers. Averaging the march's step noise over frames needs a jitter
  that changes per frame and a blend; left open (below).
- **Reprojection by the history's own distance.** The point is placed at the distance last
  frame's image held at the same texel, along this frame's ray: one guess, no iteration.
  Clouds are kilometres away and a camera moves metres a frame, so the guess is close; the
  fast-camera test holds the result to the twin within 0.5%.
- **Rejection by image, cut and reach only**, no colour clamp: a texel's history is dropped
  where its point was outside last frame's image or behind its eye, after a camera cut, a
  resize or a skipped frame (the graph's history), or where the farthest surface under it moved
  by more than 2% (so clouds a wall used to hide come back at once). A weather change, a sun
  that moves or a new cover reaches every texel within 16 frames, a quarter second at 60 fps.
- **The wind moves the history.** The clouds' motion since last frame is the drift's step,
  measured in prepare; a point is moved back by it before it is projected.
- **The clouds now drift downwind.** ENV-06 sampled the noise at `x + drift` while the drift
  grows with the wind, so the pattern moved upwind; it is `x − drift` now in the twin and the
  shaders (`the_clouds_move_downwind`). The twin test changed with it and still passes.
- **A precise ray.** `cloud_ray` took the direction between two points 0.1 m apart by the near
  plane, which loses about 6e-4 radians to rounding a kilometre from the scene origin and
  6e-3 at ten: a hundredth of a texel at quarter resolution, enough to drift a reprojected
  history. It now takes the eye to the pixel's point 10,000 near distances out. This changes
  ENV-06's image by rounding; its twin test passes within its bounds.
- **On at every tier.** Temporal is the cheaper path; off is kept for comparison and for a
  game that changes its clouds faster than 16 frames.

Tests: in `clouds.rs`, `the_clouds_move_downwind`,
`the_update_order_visits_every_texel_of_a_block_once`, `a_texel_centre_reprojects_to_itself`,
`the_history_read_snaps_blends_and_holds_the_edge`, `history_holds_only_for_the_same_reach`;
in `settings.rs`, `cloud_settings_are_read_and_clamped` (extended). `tests/clouds.rs`
(lavapipe): `a_still_sky_keeps_the_full_march`, `one_texel_in_sixteen_is_marched_a_frame`,
`a_turning_camera_reprojects_the_history` (every kept texel within 0.5% of the twin, mean
under 0.1%), `the_wind_carries_the_history`, `a_camera_cut_or_new_geometry_drops_the_cloud_history`,
`fast_cameras_keep_almost_all_of_the_history` (0 of 1,200 texels rejected over five frames at
each speed). ENV-06's eight GPU tests pass unchanged.

Still open:
- The march's jitter is fixed, so the history does not average the step noise; a per-frame
  jitter with a blend would let fewer steps converge (the spec's 64 steps at High would then
  have room to drop). The module owner should pick.
- Cloud features that change on their own (the weather's cover, the sun) reach a texel when
  its turn comes, within 16 frames; a colour clamp of the history against the marched texels
  of its block would catch a fast change sooner.
- `env.clouds_apply` still takes its ray between two points by the near plane; it only picks
  the air's colour in front of the clouds, so the rounding is not visible there.
- The rest of ENV-06's follow-up: ENV-21 to ENV-25.

Person checks:
- (Delegated, Decision Maker, 2026-11-29: carried to VER-23, reviews/done-sweep/batch31-ruling.md P1.) The spec's "Temporal" row (no visible ghost trails under a 300 km/h camera and a 500 km/h
  flight, at most 2% of pixels flagged) on a real scene and GPU. The numbers test above holds
  the 2% on a 16 × 16 image over five frames; ghosting needs a person's eye.
- (Delegated, Decision Maker, 2026-11-29: carried to VER-20, reviews/done-sweep/batch31-ruling.md P2.) The cloud budget (0.8 ms at quarter resolution, hard 1.2 ms) on the reference GPU, now that
  one texel in 16 is marched; the tests ran on lavapipe only. No golden was added.
- (Delegated, Decision Maker, 2026-11-29: moot: the marking records the status.) The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 1; its choices decided as built (P3); carries: the Temporal row to VER-23 (P1), the cloud budget to VER-20 (P2); record `reviews/done-sweep/ENV-16.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### ENV-21 Cooked cloud noise

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ENV-06 | done |

**Goal.** Split from ENV-16. The clouds' three noises (the shape noise, 128³; the detail noise,
32³; the equalised coverage noise, 256²) become a cooked asset, `CloudNoiseSet`, made once by a
cook step of the module's cook crate, `euc_env_render_cook`, through the asset pipeline's step
harness and derived-data cache, instead of being baked on the GPU every time the clouds start.
A game hands the decoded set to the feature; the GPU then samples exactly the texels the CPU twin
reads, and a game may ship a set of its own in the same format. Without a set, the runtime bake
stays as the fallback and the image is ENV-25's bit for bit.

The cooked set must give the clouds today's procedural noise gives. It is the CPU noise
(`shape_noise`, `detail_noise`, `cover_noise`, which the twin already reads) stored as the GPU
stores it; where the GPU bake rounds a texel to the other 8-bit step from the CPU, the cooked set
holds the CPU's value. The tests measure that difference and hold it to one step.

**Read first.** Module spec: "Volumetric clouds", "Data formats and schemas" (cloud noise sets),
"Public API sketch" (`CloudLayer::noise`, `EnvError::InvalidCloudNoise`), Crate(s) (the cook
crate, `tools`), What to build 4, "Open-source starting points" (the `noise` crate row: prefer
our own noise). Build specs: ENV-06 (the bake, `CloudTwin`), ENV-16, ENV-22, ENV-23 and ENV-25's
Built paragraphs (every reader of the noise: the view march, the shadow map, the cloudy sky
table and layer, the density view); WPART-19 and TERR-23 (cached cook steps in a cook crate).
Asset-pipeline spec: the step harness (`euc_ddc::CookStep`, `StepRunner`, `CookCtx::par_map`,
the double-cook), "Processor" (the reflected registry is not built; steps run on
`Cooker::step_runner`). Code: `euc_env_render` `src/clouds.rs` (the noise, `CloudTwin`),
`src/clouds_gpu.rs` (`CloudGpu::new`'s bake, `CLOUD_NOISE_WGSL`), `src/feature.rs`
(`prepare_clouds`); `euc_ddc` `src/step.rs`; `euc_world_cook` `src/hlod_cache.rs`.

**Change.**
- `euc_env_render`: `src/noise_set.rs` (new: the format, its checks, the CPU generator a slice at
  a time), `src/clouds.rs` (the noise reads lattice tables built once instead of hashing every
  neighbour, with the same arithmetic; `CloudTwin::with_noise`), `src/clouds_gpu.rs` (upload a
  set; re-bake when it goes), `src/feature.rs` (`set_cloud_noise`, `cloud_noise`), `src/lib.rs`,
  `tests/clouds.rs`.
- New crate `crates/rendering/euc_env_render_cook` (`side = "tool"`, `ships = false`, L3, peer
  `euc_env_render_cook` → `euc_env_render`): `src/lib.rs` (the recipe, the step, the cooker),
  `tests/cook.rs`, `tests/bench.rs`. `engine/Cargo.toml` (member, workspace dependency),
  `engine/layers.ron` (protected: the layer and the peer edge), `Cargo.lock`.
- Docs: the module spec (Implementation status, Crate(s) row unchanged, the budget table's cook
  row), `progress.md`, this WP; `verify/baselines/reference/euc_env_render.json` from
  `budgets-sync --write` (the module's baselines are filed under its first crate).

**API.**

```rust
// euc_env_render::noise_set
/// The first four bytes of an encoded set.
pub const CLOUD_NOISE_MAGIC: [u8; 4] = *b"MCNS";
pub const CLOUD_NOISE_VERSION: u16 = 1;
/// Bumped whenever the procedural noise's texels change; the cook step keys on it.
pub const CLOUD_NOISE_GENERATOR_VERSION: u32 = 1;
/// The three noises as the GPU stores them: shape (r Perlin-Worley, g Worley fbm) as 8-bit
/// unorm pairs, 128³; detail (Worley fbm) as 8-bit unorm, 32³; coverage as `u16` ranks whose
/// value is `(v + ½) / 65536`, 256². x fastest, then y, then z (coverage: x, then z).
pub struct CloudNoiseSet { /* ... */ }
pub enum CloudNoiseVolume { Shape, Detail, Cover }
#[derive(thiserror::Error)]
pub enum CloudNoiseError {
    Truncated, NotASet, Version(u16),
    Size { volume: CloudNoiseVolume, size: u32, need: u32 },
    /// The spec's `InvalidCloudNoise`: a volume holds fewer channels than the clouds read.
    MissingChannels { volume: CloudNoiseVolume, have: u8, need: u8 },
    Length { volume: CloudNoiseVolume, len: usize, need: usize },
    TrailingBytes,
}
impl CloudNoiseSet {
    pub fn new(shape: Vec<[u8; 2]>, detail: Vec<u8>, cover: Vec<u16>) -> Result<Self, CloudNoiseError>;
    /// The procedural set on one thread: the texels the GPU bake approximates and the twin reads.
    pub fn procedural() -> Self;
    pub fn procedural_shape_slice(z: u32) -> Vec<[u8; 2]>;
    pub fn procedural_detail_slice(z: u32) -> Vec<u8>;
    pub fn procedural_cover() -> Vec<u16>;
    pub fn encode(&self) -> Vec<u8>;
    /// Refuses anything `encode` cannot have written, extra channels aside (dropped); never
    /// panics or allocates more than the bytes hold.
    pub fn decode(bytes: &[u8]) -> Result<Self, CloudNoiseError>;
    pub fn shape(&self) -> &[[u8; 2]]; pub fn detail(&self) -> &[u8]; pub fn cover(&self) -> &[u16];
}
// euc_env_render::clouds
impl CloudTwin { pub fn with_noise(self, set: Arc<CloudNoiseSet>) -> Self; }
// euc_env_render::feature
impl EnvironmentHandle {
    /// The clouds' noise: `None` (the default) bakes it on the GPU; a set is uploaded instead.
    pub fn set_cloud_noise(&self, set: Option<Arc<CloudNoiseSet>>);
    pub fn cloud_noise(&self) -> Option<Arc<CloudNoiseSet>>;
    /// Which noise the clouds sample now: none yet, the bake or a set.
    pub fn cloud_noise_source(&self) -> CloudNoiseSource;
}

// euc_env_render_cook
pub const CLOUD_NOISE_STEP: &str = "euc.env.cloud_noise";
pub const CLOUD_NOISE_STEP_VERSION: u32 = 1;
/// What the step makes: the generator's version and the sizes; its encoding is the step's one
/// input, `recipe`.
pub struct CloudNoiseRecipe { pub generator: u32, pub shape: u32, pub detail: u32, pub cover: u32 }
impl CloudNoiseRecipe { pub fn engine() -> Self; pub fn encode(&self) -> Vec<u8>; pub fn decode(..) -> Result<Self, String>; }
pub struct CloudNoiseStep;            // impl euc_ddc::CookStep
pub struct CloudNoiseCooker<'a> { pub runner: &'a StepRunner }
pub struct CloudNoiseCook { pub set: CloudNoiseSet, pub bytes: Vec<u8>, pub cache_hit: bool, pub verified: Option<bool> }
impl CloudNoiseCooker<'_> { pub fn cook(&self, recipe: &CloudNoiseRecipe) -> Result<CloudNoiseCook, CloudNoiseCookError>; }
```

**Steps.**
1. Lattice tables in `clouds.rs`: each Worley octave's feature points and each Perlin octave's
   gradient hashes, built once per (salt, period); `worley` and `perlin` read them. The
   arithmetic on the values is unchanged, so every texel keeps its bits (checked against the
   hashing code on sampled texels).
2. `noise_set.rs`: the format (`MCNS`, version 1: per volume a size `u16`, a channel count `u8`, a
   sample width `u8`, then the samples), `encode`, `decode` with its checks, the generator a z
   slice at a time and the texel reads the twin uses.
3. `CloudTwin::with_noise`: the twin reads a set's texels; without one it keeps generating them
   (the same values).
4. The runtime: `set_cloud_noise` stores the set; `prepare_clouds` uploads it into the shape and
   detail textures (pairs expanded to the bake's `(r, g, 0, 1)`, detail to `(d, 0, 0, 1)`) and the
   coverage texture (the same `f32` values the bake path uploads), and bakes again when it goes.
   A change re-marches the cloudy sky table and the held flat shadow map.
5. The cook crate: the recipe, `CloudNoiseStep` (one input, `recipe`; z slices through
   `CookCtx::par_map`, so the bytes never depend on the worker count; `Determinism::Strict`: only
   `f32` add, multiply, divide, floor, square root and integer hashing), `CloudNoiseCooker` on a
   `StepRunner` (`Cooker::step_runner` in a project cook), `bench_cloud_noise_cook`.
6. `layers.ron`, `Cargo.toml`, the budget row and `budgets-sync --write`, the docs.

**Tests.** Unit (`clouds.rs`, `noise_set.rs`): the tables give the hashing code's texels; the
format round-trips; `decode` refuses a short, foreign, newer, wrong-sized or channel-short set and
trailing bytes, and drops extra channels; a set's texels are the procedural functions' after the
8-bit and rank rounding; the twin with the procedural set is the twin without one bit for bit.
Cook (`tests/cook.rs`): the step's bytes are `CloudNoiseSet::procedural().encode()`; one, two and
four workers give the same bytes; a second cook is a cache hit with the same bytes and a
double-cook sample of 100% verifies; a recipe of other sizes or another generator is refused.
GPU (lavapipe, `tests/clouds.rs`): `the_cooked_noise_is_the_bake` (every texel of the baked shape
and detail textures read back within one 8-bit step of the set, the share that differs printed
and held under 1%; the coverage texture equal bit for bit); `cooked_noise_gives_the_twins_clouds`
(with the set, the march and the shadow map against the twin with the same set, at ENV-06's
bounds, and the image against the bake's within the effect of the one-step texels);
`dropping_the_set_bakes_again` (the textures are the bake's bit for bit again, and the cloud
sky table is re-marched). ENV-06's to ENV-25's tests pass unchanged without a set.

**Settings.** None. A set is content, not a setting.

**Done when.** `cargo test -p euc_env_render -p euc_env_render_cook`; `cargo run -p xtask --
check-deps`, `check-server`, `check-settings`, `budgets-sync --check`; `cargo run -p xtask -- ci`.

**Review.** Without a set nothing changes, bit for bit. The cook crate is tool-side: nothing a
client or server links depends on it. The step's bytes repeat across worker counts and machines
(Strict). The GPU reads the twin's texels when a set is given. `layers.ron` changed (protected).

**Spec.** "Volumetric clouds"; "Data formats and schemas"; What to build 4; asset-pipeline's
`Processor` (here a `CookStep`).

**Built (review).** As above. `euc_env_render`: `noise_set.rs` (`CloudNoiseSet`,
`CloudNoiseVolume`, `CloudNoiseError`, `CLOUD_NOISE_MAGIC`, `CLOUD_NOISE_VERSION`,
`CLOUD_NOISE_GENERATOR_VERSION`); in `clouds.rs` the lattice tables (`Lattice`, `worley` and
`perlin` read them; `worley_hashed` and `perlin_hashed` keep the definition), `cover_ranks`,
`CloudTwin::with_noise`; in `clouds_gpu.rs` `CloudGpu::set_noise` (upload a set or bake);
in `feature.rs` `EnvironmentHandle::set_cloud_noise`, `cloud_noise`, `cloud_noise_source`
(`CloudNoiseSource`: none yet, baked, cooked) and `cloud_noise_textures`. The new crate
`euc_env_render_cook`: `CLOUD_NOISE_STEP`, `CLOUD_NOISE_STEP_VERSION`, `CloudNoiseRecipe`
(`engine`, `encode`, `decode`, `check`), `CloudNoiseStep`, `CloudNoiseCooker` (`cook`, `key`),
`CloudNoiseCook`, `CloudNoiseCookError`; `bench_cloud_noise_cook`. `layers.ron`: the crate at
L3 and the peer edge to `euc_env_render`. The module's budget table gains the cook's row
(≤ 2 s, hard 4 s, four workers, a cache miss); `budgets-sync --write` added its baseline to
`verify/baselines/reference/euc_env_render.json`, where the module's baselines are filed (the
sync files a module's rows under its first crate, so the new crate has no file of its own).

Provisional on: ENV-06 (done), and the module owner's review of the choices below (given as built, delegated review, Decision Maker, 2026-12-08, batch36-ruling-b B6).

Choices:
- **What the cooked noise is.** The CPU noise the twin always read, stored as the GPU stores
  it, not a new noise. So with the set the GPU samples exactly the twin's texels, and against
  the bake it differs only where the GPU's float rounding put a texel on the other 8-bit step:
  on lavapipe 25 of the shape noise's 4,194,304 channel samples and 1 of the detail noise's
  32,768; the coverage noise was always made on the CPU and is the same bits. The view march's
  image in the twin test's scene (two layers, drift) was the bake's bit for bit; the shadow map
  moved by at most 0.0008. Against the twin reading the same set the march is within 0.0037 in
  transmittance and 0.55% in light, the shadow map within 0.0104 (ENV-06's bounds are 0.03, 6%
  and 0.02).
- **The bake stays the default.** A game opts in with `set_cloud_noise`; without a set nothing
  changes, bit for bit (every ENV-06 to ENV-25 test, the six goldens included, passes unchanged).
  The bake is also the fallback when a set is dropped. Making the set at run time on the CPU
  would cost about a second on four cores (14 s on one in a debug build), so the runtime does
  not do it; the cook does it once.
- **A compact format of what the clouds read.** Shape as `RG8` (two channels: the Perlin-Worley
  mix and the Worley fbm), detail as `R8`, coverage as `u16` ranks (`(v + ½) / 65536` is exact
  for the equalised 256² noise): 4.3 MB, against the spec's "128³ RGBA8 base + 32³ RGB8 detail"
  (8.4 MB). A set with more channels (a game's RGBA Nubis noise) is accepted and the extra
  channels dropped; fewer is the spec's `InvalidCloudNoise` (`CloudNoiseError::MissingChannels`).
  Sizes are recorded but must be the engine's (128, 32, 256), since the shaders and the twin
  assume them; another version or trailing bytes are refused. The GPU textures stay as the bake
  makes them (`Rgba8Unorm` with `b = 0, a = 1`, coverage in `Rgba32Float`), so the shaders did
  not change.
- **A cook step, not a `Processor`.** The asset pipeline's reflected `Processor` registry is not
  built; other modules' bakes (WPART-19, TERR-23, GEOM-14) are `euc_ddc::CookStep`s on
  `Cooker::step_runner`, and so is this one. Its one input is the recipe (the noise's version and
  the sizes), so a change to the noise (`CLOUD_NOISE_GENERATOR_VERSION`) or to the step's output
  (`CLOUD_NOISE_STEP_VERSION`) makes the set again and nothing else does. It is `Strict`: only
  `f32` add, subtract, multiply, divide, floor and square root (each correctly rounded, no fused
  multiply-add) and integer hashing; z slices go through `par_map` and are joined in order.
- **Lattice tables.** Hashing 27 neighbours of every texel at every octave made the 128³ set
  take minutes in a debug build; the noise now reads each octave's feature points and gradient
  hashes from tables built once, with the same arithmetic on the same values, so every texel
  keeps its bits (`the_lattice_tables_give_the_hashed_noise`; the twin and the goldens are
  unchanged). The GPU bake still hashes, as before.
- **The runtime takes a decoded set.** There is no runtime `AssetRef` to resolve yet, so a game
  reads the cooked bytes (from its package or the cache), decodes them and hands the `Arc` to the
  handle. One set serves every layer; the spec's per-layer `CloudLayer::noise` is not built.
- **A change of noise re-marches what holds it.** The cloudy sky table is marched whole and the
  flat mode's held shadow map anew; a view's temporal history reaches the new noise within its
  16 frames, as a weather change does.
- **Tool side.** `euc_env_render_cook` is `side = "tool"`, `ships = false`; nothing a client or
  server links depends on it (`check-deps`, `check-server`). It denies the determinism lints.

Tests: `noise_set.rs` `a_set_round_trips`, `decode_refuses_what_encode_cannot_write`,
`extra_channels_are_dropped`, `the_procedural_texels_are_the_noise_as_the_gpu_stores_it`;
`clouds.rs` `the_lattice_tables_give_the_hashed_noise`; `euc_env_render_cook`
`a_recipe_round_trips_and_only_the_engines_is_made`, `tests/cook.rs`
`the_cooked_set_is_the_procedural_set_on_any_worker_count` (four workers with a 100%
double-cook, two workers into another cache, one worker as a cache hit: the same bytes, and those
of `CloudNoiseSet::procedural().encode()`), `a_recipe_this_build_cannot_make_is_refused`.
`tests/clouds.rs` (lavapipe): `the_cooked_noise_is_the_bake` (also: the textures hold the set's
texels exactly once given, the cloudy sky table is marched whole again, the same set again
uploads and marches nothing, and the set dropped bakes the first bake's bytes again),
`cooked_noise_gives_the_twins_clouds`, and, with no GPU, `the_twin_with_the_procedural_set_is_the_twin`
(8,000 densities and column covers bit for bit). `bench_cloud_noise_cook`: a median of 1.00 s
over 15 cooks on four workers of the 4-core container, optimised.

Still open:
- Per-layer noise sets (`CloudLayer::noise` in the spec's sketch) and other sizes; both need the
  shaders to take more textures or sizes as uniforms.
- A runtime asset reference (`AssetRef<CloudNoiseSet>`) and the set in a game's package: the
  packaging and asset modules have no runtime asset handle for a renderer feature yet. A
  `eucalyptus-cook` subcommand for the set is not built either; a project calls the cooker.
- The bake could be dropped once games ship the cooked set; it is kept as the fallback.
- (Delegated, Decision Maker, 2026-12-08: met, architect sign-off, batch36-ruling-b B6.) Person check: `layers.ron` (protected): the new crate at L3 and the edge
  `euc_env_render_cook` → `euc_env_render`.
- (Delegated, Decision Maker, 2026-12-08: the row met, qa-lead sign-off; the reference run Carried to VER-20.) Person check: the new baseline row in `verify/baselines/reference/euc_env_render.json`
  (`bench_cloud_noise_cook`, ≤ 2 s, hard 4 s) and its run on the reference runner; the 1.0 s
  above is this container's.
- (Delegated, Decision Maker, 2026-12-08: Carried to VER-23.) Person check: a run on real GPU hardware: the one-step texels counted above are lavapipe's;
  another driver's bake may round other texels, while the cooked set is the same everywhere.
- The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch36-ruling-b.md` B6, #669 (`688c1a4e`) read on main, with the architect's `layers.ron` and the qa-lead's `euc_env_render` baseline sign-offs (delegated); carries: the cook bench to VER-20, the real-GPU run to VER-23; record `reviews/done-sweep/ENV-21.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Every dependency is `done`.

### ENV-22 Clouds in the sky light

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ENV-16, ENV-14 | done |

**Goal.** Split from ENV-16. With clouds drawing and sky capture on, the light the scene takes
from the sky is the sky the player sees: `env.sky_capture` and `env.sky_cubemap` see the
clouds, so an overcast day lights and reflects grey instead of the clear sky's blue, a broken
deck shows in a mirror floor, and the ground below the horizon in the capture is shadowed by
the clouds over it. Today both passes read the clear sky-view table alone (ENV-14's Still open:
"an overcast sky still lights and reflects the clear sky").

The outline also had translucent surfaces and particles take the cloud shadow. Particles that
read lighting's volume already do (LGT-16: the volume's sun visibility is the cascades times
the sun occlusion map). Glass and Translucent-domain materials light the sun through the
renderer's `fwd_direct`, which reads no occlusion map; that change is the renderer's contract
and every translucent material module's hash, so it is split off as ENV-26.

**Read first.** Module spec: "Volumetric clouds", What to build 3 and 4, Integration contracts
(lighting-gi: "Sky SH/cubemap … for `SkyLight`"), invariants 4 to 6. Build specs: ENV-04 and
ENV-14 (the capture and the cube, their schedule and hand-off), ENV-06 and ENV-16 (the march,
the composite, the shadow map), POST-18 (render-size targets; this pass marches no view-sized
target). Code: `euc_env_render` `src/atmosphere_gpu.rs` (`SKY_LIGHT_WGSL`, `CAPTURE_*_WGSL`,
`CUBEMAP_*_WGSL`, `capture_from_sums`), `src/clouds_gpu.rs` (`cs_clouds`, `fs_clouds_apply`,
`cloud_uniform`), `src/feature.rs` (`build_atmosphere`'s capture and cube schedule,
`poll_capture`, `prepare_clouds`), `src/atmosphere.rs` (`atmosphere_sky_light`,
`ground_radiance`), `src/clouds.rs` (`CloudTwin::march`, `CloudLighting`).

**Change.** `euc_env_render` only: `src/clouds.rs` (the cloud sky table's mapping and its CPU
twin), `src/clouds_gpu.rs` (the march and the air in front as functions the view pass, the
composite and the new pass share; `env.cloud_sky`), `src/atmosphere.rs` (the ground's direct
light under a shadow; the air between the eye and a point), `src/atmosphere_gpu.rs` (the
capture and cube read the table; the capture sums the clear and the cloudy sky),
`src/feature.rs` (the table, its schedule, the hand-off, `clear_sky_sh`), `src/lib.rs`,
`tests/clouds.rs`. No setting, no new crate edge; lighting gains nothing (it takes an SH and a
cube as before).

**API.**

```rust
// clouds.rs
/// The cloudy sky table (ENV-22): the sky with its clouds as the main view's eye sees it, in
/// every direction, on a latitude-longitude grid in world axes.
pub const CLOUD_SKY_SIZE: [u32; 2] = [256, 128];
/// Texel (x, y)'s centre direction: x the azimuth from +X toward +Z, y from the zenith (0)
/// through the horizon (between rows 63 and 64) to the nadir, on a square root of the
/// elevation so the rows crowd the horizon.
pub fn cloud_sky_direction(x: u32, y: u32) -> Vec3;
/// Continuous texel coordinates of `dir` (centres at whole numbers).
pub fn cloud_sky_coord(dir: Vec3) -> [f32; 2];
/// The table at `dir`: bilinear, wrapping in azimuth, held at the poles.
pub fn cloud_sky_at(table: &[[f32; 4]], dir: Vec3) -> [f32; 4];
/// CPU twin of a texel: the clear sky without discs, its ground's direct light times
/// `ground_shadow`, behind the clouds `sample` and the air in front of them.
pub fn cloud_sky_radiance(luts: &AtmosphereLuts, lights: &[AtmosphereLight],
    altitude_km: f32, dir: Vec3, steps: u32, sample: &CloudSample, ground_shadow: f32) -> [f32; 3];
// atmosphere.rs
pub fn atmosphere_sky_light_shadowed(luts: &AtmosphereLuts, lights: &[AtmosphereLight],
    altitude_km: f32, dir: Vec3, steps: u32, ground_shadow: f32) -> [f32; 3];
/// Where `dir` meets the ground from an eye `altitude_km` up: kilometres, None above it.
pub fn ground_distance_km(params: &AtmosphereParams, altitude_km: f32, dir: Vec3) -> Option<f32>;
// feature.rs
pub const CLOUD_SKY_PASS: &str = "env.cloud_sky";
impl EnvironmentHandle {
    /// The cloudy sky table once marched whole (rgb radiance, a the clouds' transmittance).
    pub fn cloud_sky(&self) -> Option<Texture>;
    /// Texels of the table marched so far (ENV-23 made it texels; it was sixteenths).
    pub fn cloud_sky_marches(&self) -> u64;
    /// The clear sky's capture, which lights the clouds themselves.
    pub fn clear_sky_sh(&self) -> Option<SkySh>;
}
```

**Steps.**
1. The table on the CPU: the mapping both ways, the bilinear read, the twin
   (`atmosphere_sky_light_shadowed`, the air in front as `env.clouds_apply` takes it, the
   clouds' scattered light and transmittance from `CloudTwin::march`).
2. The shaders: the view march (`cs_clouds`'s loop) and the air in front (`fs_clouds_apply`'s)
   become `cloud_march` and `cloud_air`, which `env.clouds`, `env.clouds_apply` and the new pass
   call. `env.cloud_sky` (compute, the main view, after `env.atmosphere`) marches texels of the
   table from the main view's eye to the ground or 250 km with `r.env.cloud_steps` and
   `r.env.cloud_light_steps` and the fixed jitter: `L = T·sky + t_air·S + (1 − T)·s_air`, where
   `sky` is `atmo_sky_light` with the ground's direct light times the cloud shadow map where
   the light's ray from the ground point crosses the map's plane. Every uniform is loaded
   before any branch; there is no early return (GEOM-27).
3. The schedule: while clouds draw and capture is on, the first frame marches the whole table;
   then one texel of each 4 × 4 block a frame (`cloud_update_texel`), so the table is refreshed
   every 16 frames, after which the SH capture and all six cube faces are due. A cycle starts
   only when something moved (the clouds' uniform, the main view's eye or a sky-view bake):
   a still sky with still clouds marches nothing. The table goes when clouds or capture stop.
4. The capture and the cube: with the table whole, `env.sky_capture` and `env.sky_cubemap` read
   it in place of `atmo_sky_light` (bilinear by four loads, as the twin); otherwise they are
   as before. The capture sums the clear sky and the cloudy sky (one shared-memory reduction
   after the other); lighting gets the cloudy one, and the clouds' own ambient (ENV-06) the
   clear one, which is the sky above them, so the clouds do not light themselves.
5. Docs: this WP, the module spec's Implementation status, `progress.md`.

**Tests.** Unit (`clouds.rs`): the mapping round-trips, its rows crowd the horizon and never
straddle it, the read wraps in azimuth and holds at the poles; with no cloud the twin is the
clear sky with its ground shadowed. GPU (lavapipe, `tests/clouds.rs`):
`the_cloud_sky_table_matches_the_cpu_twin` (texels against `cloud_sky_radiance` with
`CloudTwin::march` and the read-back shadow map: transmittance within 0.03, light within 8% of
the texel's brightest channel); `the_sky_capture_and_cube_see_the_clouds` (the capture's SH is
`SkySh::project` of `cloud_sky_at` over the read-back table, the cube's mirror mip the table at
each texel's direction; lighting holds the cloudy SH and the cube, the clouds' ambient the clear
SH); `an_overcast_sky_lights_grey` (full cover: the upper hemisphere's blue over red falls
toward 1 and its brightness from the clear sky's, the ground below dims by the shadow);
`the_cloud_sky_is_marched_a_sixteenth_a_frame_and_not_while_still`; and without clouds the
capture's SH and every cube texel are the previous code's to the bit (checked by hash against
`main` on lavapipe) and the same with clouds never set and `None`.

**Settings.** None: the table follows `set_sky_capture` and `set_clouds`, and marches with
`r.env.cloud_steps` and `r.env.cloud_light_steps`.

**Done when.** `cargo test -p euc_env_render`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** Off (no clouds, or no capture) the capture and the cube are unchanged bit for bit.
The capture still never stalls the CPU, and a still sky costs nothing. Lighting knows nothing
of clouds: it takes an SH and a cube as before. No material module's hash changes.

**Spec.** "Volumetric clouds"; Integration contracts (lighting-gi); What to build 3 and 4.

**Built (review).** As above. `clouds.rs`: `CLOUD_SKY_SIZE`, `cloud_sky_direction`,
`cloud_sky_coord`, `cloud_sky_at`, `cloud_sky_radiance`; `atmosphere.rs`:
`atmosphere_sky_light_shadowed`, `ground_distance_km`, `atmosphere_scattering`, `air_in_front`;
`clouds_gpu.rs`: `cloud_march` and `cloud_air` (the view march's loop and the composite's air,
now functions), `env.cloud_sky` (`cs_cloud_sky`, its layout and pick uniform), the table's WGSL
mapping and read; `atmosphere_gpu.rs`: the capture's second set of sums, the capture's and the
cube's table bindings (`CubeTarget` grows to 32 bytes); `feature.rs`: `CLOUD_SKY_PASS`, the table
and its schedule, `EnvironmentHandle::cloud_sky`, `cloud_sky_marches`, `clear_sky_sh`.

Provisional on: ENV-14 and ENV-16 (done), and the module owner's review of the choices below (given as built, delegated, Decision Maker, 2026-11-29, reviews/done-sweep/batch33-ruling.md P4).

Choices:
- **A table of the cloudy sky, not a march per capture direction.** The capture reads 1,024
  directions and the cube's prefilter 64 per texel; marching clouds for each would cost far more
  than the view's march. `env.cloud_sky` marches a 256 × 128 latitude-longitude table (in world
  axes, rows on the square root of the elevation, so the rows crowd the horizon and none
  straddles it) and both readers sample it bilinearly by four loads, as the twin does. The
  sky-view table is 192 × 108, so the clear sky loses nothing in the capture.
- **The table holds the whole sky, not a layer over it.** A texel is
  `T·sky + t_air·S + (1 − T)·s_air`: the clear sky without discs behind the clouds, the clouds'
  light through the air in front, and the air's light, exactly as `env.clouds_apply` lays
  clouds over the sky pass. Below the horizon the ground's direct light is multiplied by the
  cloud shadow map where the light's ray from the ground point crosses the map's plane (lighting's
  `SunOcclusion` formula), so the lower hemisphere, the ground's bounce, darkens under an
  overcast. The ground's multiply scattered light is not shadowed.
- **A sixteenth a frame, and nothing while still.** The first frame marches the whole table
  (32,768 texels); after that one texel of each 4 × 4 block a frame (ENV-16's Bayer order, 2,048
  marches), and when a cycle of 16 ends the capture and all six cube faces are due. A cycle
  starts only when the clouds' uniform (drift, light, cover, settings), the main view's eye or the
  sky-view table changed; a still sky with still clouds marches nothing and draws no face. So
  the sky light follows the clouds within 16 frames plus the capture's readback, and the cube
  within 22.
- **Two captures in one pass.** The capture sums the clear sky (`atmo_sky_light`) and the sky
  lighting takes (the table, or the clear sky again without clouds), one shared-memory reduction
  after the other, into twice the partial sums. Lighting gets the cloudy one; the clouds' own
  ambient takes the clear one (`clear_sky_sh`), the sky above them, so the clouds never light
  themselves through the capture and the loop cannot drift.
- **Off is unchanged.** Without clouds or capture the capture's lighting set is the clear set
  summed the same way, and the cube reads the sky as before: the capture's SH and every texel of
  every mip of every face hashed to the same bits as the previous code's on lavapipe. The march
  and the composite moved into functions with the same arithmetic; ENV-06's and ENV-16's tests
  pass unchanged.
- **Main view only, behind the capture.** The table follows `set_sky_capture` and `set_clouds`;
  it goes, and the clear sky is captured again, when either stops. No setting.
- **Particles already take cloud shadows** through lighting's volume (LGT-16); glass and
  translucent materials, which light the sun through the renderer's `fwd_direct`, are ENV-26.

Tests: in `clouds.rs`, `the_cloud_sky_mapping_round_trips_and_crowds_the_horizon`,
`the_cloud_sky_read_wraps_in_azimuth_and_holds_at_the_poles`,
`a_clear_cloud_sky_texel_is_the_clear_sky`. `tests/clouds.rs` (lavapipe):
`the_cloud_sky_table_matches_the_cpu_twin` (208 texels, 111 cloudy and 96 on shaded ground:
worst transmittance 0.0095, worst light 1.7% of the texel's brightest channel; bounds 0.03 and
8%), `the_sky_capture_and_cube_see_the_clouds` (every SH coefficient within 1% of the projection
of the read-back table, lighting holds it and the cube; 150 texels of the cube's mirror mip within
1% of the table), `an_overcast_sky_lights_grey` (full stratus: the upper hemisphere's blue over red
goes from 3.77 to 0.94, the lower hemisphere's green from 8,968 to 1,756 nits; clouds gone, the
capture is the clear sky again), `the_cloud_sky_is_marched_a_sixteenth_a_frame_and_not_while_still`.
The capture and cube tests of ENV-04 and ENV-14 pass unchanged.

Still open:
- The table is marched from the main view's eye; a second main view, or a split screen, captures
  the first's sky.
- The ground's multiply scattered light and the sky-view table itself (the air's in-scatter) do
  not see the cloud shadow; under a full overcast the air below the deck is still lit as if clear.
- The cube's sharpest mip is 128² a face, sharper than the table near the zenith (about 1.4° a
  texel in azimuth at the horizon); a mirror shows the clouds softened.
- ENV-26: cloud shadows on glass and translucent materials.

Person checks:
- (Delegated, Decision Maker, 2026-11-29: the look Carried to VER-23 (reviews/done-sweep/batch33-ruling.md P1); the cost Carried to VER-20 (reviews/done-sweep/batch33-ruling.md P2).) The look of an overcast and a broken sky lighting a scene and in a mirror floor, on a real
  GPU; the cost of `env.cloud_sky` (2,048 marches a frame while clouds move) on the reference
  GPU. The tests ran on lavapipe only; no golden was added.
- (Delegated, Decision Maker, 2026-11-29: moot: the marking records the status.) The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 2, with `reviews/done-sweep/retro-b33-prs.md` (N1, D3); the owner's review of the choices given (P4); carries: the look to VER-23 (P1), the cost to VER-20 (P2); record `reviews/done-sweep/ENV-22.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### ENV-23 The flat cloud layer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ENV-16, ENV-22 | done |

**Goal.** Split from ENV-16. `r.env.cloud_mode = flat`, the competitive tier the spec names for
120 fps ("Risks and open questions": "competitive tier uses 2D cloud layer + cached 3D clouds
updated at 1/64 per frame"): no view marches its clouds. The 3D clouds are cached as a 2D layer
on the sky (ENV-22's latitude-longitude table, marched from the main view's eye) refreshed one
texel of each 8 × 8 block a frame, and each view lays that layer over its sky pixels at full
resolution with four loads a pixel. The cloud shadow map is held still and refreshed the same
way. `r.env.cloud_mode` becomes live; the settings' competitive rule already sets it.

**Read first.** Module spec: "Volumetric clouds", "Risks and open questions" (cloud cost),
"Performance budgets" (competitive: clouds 2D + fog Low ≤ 0.8 ms), What to build 14. Build
specs: ENV-06 (the passes and the shadow map), ENV-16 (the Bayer order), ENV-22 (the cloudy sky
table and its schedule), POST-18 (render-size targets: the composite reads the view's own
pixels only). Code: `euc_env_render` `src/feature.rs` (`prepare_clouds`, `build_clouds`,
`build_atmosphere`'s table schedule), `src/clouds_gpu.rs` (`cs_cloud_sky`, `cs_cloud_shadow`,
`fs_clouds_apply`, `run_shadow`), `src/clouds.rs` (`cloud_update_texel`, `CloudShadowFrame`),
`src/settings.rs`; `environment.settings.ron` (`r.env.cloud_mode`, its competitive rule).

**Change.** `euc_env_render` only: `src/clouds.rs` (the Bayer order for any power-of-two block;
the held shadow frame), `src/clouds_gpu.rs` (the table pass's second output, the layer; a pick
uniform for the shadow pass; `env.clouds_flat`), `src/feature.rs` (the mode, the table's block,
the held shadow map, the flat composite in place of the march), `src/settings.rs`, `src/lib.rs`,
`tests/clouds.rs`; `environment.settings.ron` (`r.env.cloud_mode` live). No new crate edge.

**API.**

```rust
// clouds.rs
/// The texel of each `block` × `block` block that frame `frame` updates: a Bayer order over
/// `block²` frames (`block` a power of two; 4 is `cloud_update_texel`).
pub fn cloud_update_texel_in(frame: u64, block: u32) -> [u32; 2];
/// Texels a side of the block of which the flat mode refreshes one texel a frame (1/64).
pub const CLOUD_FLAT_BLOCK: u32 = 8;
impl CloudShadowFrame {
    /// Whether a map made for `self` still serves `now`: the same size and plane, the light
    /// within `CLOUD_FLAT_LIGHT_COS`, and `now`'s centre within an eighth of the extent.
    pub fn holds(&self, now: &CloudShadowFrame) -> bool;
}
// settings.rs
pub enum CloudMode { Volumetric, Flat }
pub struct EnvSettings { /* ... */ pub cloud_mode: CloudMode }
// feature.rs
pub const CLOUDS_FLAT_PASS: &str = "env.clouds_flat";
impl EnvironmentHandle {
    /// The cached cloud layer (ENV-23): the clouds' light with the air in front (rgb,
    /// premultiplied) and their transmittance (a), on the cloudy sky table's grid.
    pub fn cloud_layer(&self) -> Option<Texture>;
}
```

**Steps.**
1. `cloud_update_texel_in` (block 4 is ENV-16's order; block 8 nests it) and
   `CloudShadowFrame::holds`.
2. `env.cloud_sky` writes a second `Rgba16Float` table beside ENV-22's, the layer:
   `(t_air·S + (1 − T)·s_air, T)`, the part of the cloudy sky the clouds add over the clear sky.
3. The schedule: the table runs while capture is on or the mode is flat, with one texel of
   each 8 × 8 block a frame in flat mode (4 × 4 otherwise); a cycle starts only when something
   moved, as in ENV-22.
4. Flat mode per view: no `env.clouds` march and no history; `env.clouds_flat` (raster, where
   `env.clouds_apply` runs) reads the layer at each sky pixel's direction (the precise ray of
   ENV-16) and blends it premultiplied. Pixels with geometry are left alone: in flat mode clouds
   do not cover distant terrain.
5. The shadow map in flat mode: the frame is held while it `holds` the frame the eye and light
   now give; while held, one texel of each 8 × 8 block is marched a frame (the shadow pass takes
   a pick uniform; volumetric mode marches every texel as before); a new frame marches the whole
   map once.
6. `r.env.cloud_mode` live. Docs: the module spec, `progress.md`.

**Tests.** Unit: the 8 × 8 order visits every texel once in 64 frames, nests the 4 × 4 one and
never visits two neighbours in a row; `holds` (a step inside the eighth holds, past it or with
the light turned a degree it does not); the setting reads both values and refuses others. GPU
(lavapipe, `tests/clouds.rs`): `flat_clouds_lay_the_cached_layer_over_the_sky` (sky pixels are the
clouds-off image under the layer read at their direction, within the half float's error;
pixels with geometry are the clouds-off image bit for bit; no view marches); 
`the_cloud_layer_matches_the_cpu_twin` (the layer's light against `CloudTwin::march` and
`air_in_front`); `flat_mode_refreshes_a_sixty_fourth_a_frame` (the table's marched texels per frame;
nothing while still); `the_flat_shadow_map_is_held_and_refreshed_in_place` (the first frame is
the volumetric map bit for bit; with the drift moving, each frame changes only the frame's texels;
a 5 km step marches it whole). Volumetric mode: the shadow map and the march are unchanged bit
for bit (hash against the previous code on lavapipe); ENV-06's, ENV-16's and ENV-22's tests pass.
Pass timings printed for both modes (lavapipe, not a budget).

**Settings.** `r.env.cloud_mode` (Choice, default `volumetric`; the competitive rule sets
`flat`), live.

**Done when.** `cargo test -p euc_env_render`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** Volumetric is unchanged. Flat mode costs, a frame, 512 table marches (and 1/64 of
the shadow map) plus a full-resolution composite of four loads a sky pixel; the
`bench_150_pocket` budget on the reference GPU is a Person check. Nothing in the simulation
reads the clouds, so the modes differ in the image only.

**Spec.** "Risks and open questions" (cloud cost); "Performance budgets"; What to build 14.

**Built.** As above. `clouds.rs`: `CLOUD_FLAT_BLOCK`, `cloud_update_texel_in`,
`CLOUD_FLAT_LIGHT_COS`, `CloudShadowFrame::holds`; `settings.rs`: `CloudMode`, `CLOUD_MODE`;
`clouds_gpu.rs`: the layer output of `cs_cloud_sky`, the shadow pass's pick uniform
(`run_shadow`'s `pick`), `env.clouds_flat` (`fs_clouds_flat`); `feature.rs`: `CLOUDS_FLAT_PASS`,
`EnvironmentHandle::cloud_layer`, the held shadow frame, the table's 8 × 8 schedule in flat mode,
`build_flat_clouds`. `r.env.cloud_mode` is live. `cloud_sky_marches` now counts texels.

Provisional on: ENV-22 (done), ENV-16 (done).

Choices:
- **The cached 3D clouds are ENV-22's table.** The spec's "2D cloud layer + cached 3D clouds" is
  read as one thing: the volumetric clouds marched into a layer on the sky (the
  latitude-longitude table ENV-22 marches for the sky light, from the main view's eye) and drawn
  as a 2D layer. The pass writes a second texture beside the table, the clouds' part alone:
  `(t_air·S + (1 − T)·s_air, T)`, which is what `env.clouds_apply` lays over the sky. So the
  flat layer is the volumetric model's clouds, not a second, cheaper model, and a player switching
  modes sees the same sky.
- **A sixty-fourth a frame.** One texel of each 8 × 8 block (an 8 × 8 Bayer order that visits
  the 4 × 4 order's texels in turn) is marched a frame while anything moves, 512 marches; the
  whole table the first frame; nothing while still. At 120 fps a change reaches every texel in
  about half a second.
- **Sky pixels only.** The composite draws where the depth is the sky; geometry keeps its
  colour bit for bit. A competitive map's geometry is near, and its clouds are kilometres up,
  so clouds in front of distant terrain are what is lost; that and parallax (the layer is
  marched from the main view's eye and holds for every view) are the flat mode's limits.
- **The shadow map is held and refreshed in place.** Marching 2048² texels a frame is the
  biggest cloud cost the flat mode would keep, so its frame is held while the eye stays within
  an eighth of its extent (4 km) of the held centre and the light within half a degree; while
  held, one texel of each 8 × 8 block is marched a frame along the held frame (the drift moves a
  few metres in the 64 frames, under a texel), and lighting and the fog read it as before. A new
  frame is marched whole. In volumetric mode the shadow pass marches every texel exactly as
  before (its pick is stride 1).
- **No per-view work.** In flat mode a view has no march, no history and no cloud targets
  (`cloud_outputs` is None); `env.clouds_flat` is one full-screen pass of four loads a sky
  pixel.

Tests: in `clouds.rs`, `the_eight_by_eight_order_visits_every_texel_once_and_nests_the_four_by_four`,
`a_held_shadow_frame_serves_until_the_eye_or_the_light_moves_on`; in `settings.rs`,
`cloud_settings_are_read_and_clamped` (extended). `tests/clouds.rs` (lavapipe):
`flat_clouds_lay_the_cached_layer_over_the_sky` (2,694 sky pixels, 2,560 cloudy: each the
clouds-off pixel under the layer read at its direction, worst 0.08% outside the reads a
twentieth of a texel about the twin's point, which covers the GPU's `atan2` and `asin`; 1,152
ground pixels the clouds-off image bit for bit; no view marched),
`flat_mode_refreshes_a_sixty_fourth_a_frame`, `the_flat_shadow_map_is_held_and_refreshed_in_place`
(the first flat frame is the volumetric map bit for bit; for 64 frames of a new drift each frame
changes only its texels; then the whole map is the volumetric map at that drift bit for bit; a
5 km step makes a new frame); `the_cloud_sky_table_matches_the_cpu_twin` now checks the layer too.
Volumetric mode's shadow map, march and image hashed to the previous code's bits on lavapipe.
Timings on lavapipe at 64 × 64 (not budgets): `env.clouds_flat` about 1.9 ms.

Still open:
- Parallax: every view reads the main view's layer, and the layer follows the eye only as it is
  re-marched; a view far from the main one (a second player) sees the main view's sky.
- Clouds do not cover distant terrain in flat mode.
- The held shadow map is re-marched whole when the eye leaves its eighth: a spike of one full
  march every 4 km travelled.

Person checks:
- (Carried to VER-20, batch37-ruling.md P2.) The competitive budget (`bench_150_pocket`: clouds 2D + fog Low ≤ 0.8 ms, hard 1.0 ms) on the
  reference GPU; the timings above are lavapipe's.
- (Delegated, Decision Maker, 2026-12-08: losing clouds in front of distant terrain decided acceptable, reviews/done-sweep/batch37-ruling.md P9; the look and the real-GPU run carried to VER-23, batch37-ruling.md P1.) The look of the flat layer beside the volumetric clouds, and whether losing clouds in front of
  distant terrain is acceptable for competitive maps; a run on real GPU hardware. No golden.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 6; record `reviews/done-sweep/ENV-23.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`. Carried to VER-23 and VER-20: see its Person-check lines.

### ENV-24 Flying through clouds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-16 | todo |

**Scope.** Split from ENV-16 (the spec puts fly-through in v2). With the camera inside the
cloud shell, a full-resolution near-field march over the first 500 m before the reduced
march; the temporal history rejects across the transition; a receiver among the clouds gets
the shadow of the clouds above it alone, not the whole column's.

**Spec.** "Volumetric clouds" (fly-through); the version table (v2).

### ENV-25 Cloud goldens and the density debug view

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ENV-16 | done |

**Goal.** Split from ENV-16. The clouds get what the sky got in ENV-03: goldens that hold their
look on one GPU class (cumulus and cirrus over a day, an overcast, a front, a night under a
moon), and the `cloud_density` view of `r.env.debug_view`, which shows density slices through
the layers so a person can see what the march walks through.

**Read first.** Module spec: "Volumetric clouds", What to build 15 (debug views: "cloud density
slices"), the test table, "Definition of done (v1)". Build specs: ENV-03 (the sky goldens:
`against_golden`, `EUC_ENV_BLESS`, FLIP ≤ 0.01 on the software driver), ENV-01 (the debug view
setting), ENV-06 (the density). Code: `euc_env_render` `src/settings.rs` (`EnvDebugView`),
`src/feature.rs` (`prepare`'s debug view, `frame.debug`), `src/atmosphere_gpu.rs`
(`fs_env_atmo`'s debug branch), `src/clouds_gpu.rs` (`cloud_density`), `src/clouds.rs`
(`CloudTwin::density`); `tests/atmosphere.rs` (the goldens' helpers).

**Change.** `euc_env_render` only: `src/settings.rs` (`EnvDebugView::CloudDensity`),
`src/clouds.rs` (where a pixel of the view lands: `cloud_density_point`), `src/clouds_gpu.rs`
(`env.cloud_density`), `src/feature.rs` (the pass in place of the frame),
`src/atmosphere_gpu.rs` (the sky pass draws black under it), `src/lib.rs`; `tests/clouds.rs`,
`tests/goldens/clouds_*.png` (new). No setting is added: `r.env.debug_view` already lists
`cloud_density`.

**API.**

```rust
// settings.rs
pub enum EnvDebugView { /* ... */ CloudDensity }
// clouds.rs
/// The slices the `cloud_density` view shows: the frame split into a column a layer; in each,
/// the top two thirds a horizontal slice at the layer's middle over 32 km about the eye (x
/// across, z down), the bottom third a vertical slice through the eye along x, the layer's top
/// at its top. The world point and altitude of render pixel (px, py) of a `size` view.
pub fn cloud_density_point(layers: &[CloudLayer], eye: WorldPos, size: [u32; 2],
    px: f32, py: f32) -> Option<(usize, f64, f64, f32)>;
pub const CLOUD_DENSITY_SPAN_M: f32 = 32_000.0;
// feature.rs
pub const CLOUD_DENSITY_PASS: &str = "env.cloud_density";
```

**Steps.**
1. `EnvDebugView::CloudDensity` (code 4), on only while clouds draw over the atmosphere (else
   Off, as the table view is without the atmosphere).
2. `cloud_density_point` and `env.cloud_density`: a full-screen pass after the sky pass that
   writes the density (grey, clamped to 1) at each pixel's slice point, from the same
   `cloud_density` the march calls. The sky pass draws black under it.
3. Goldens in `tests/clouds.rs` on the software driver, with ENV-03's tone map and blessing:
   `clouds_morning`, `clouds_noon`, `clouds_evening` (cumulus and cirrus at a sun of 8°, 60° and
   3°), `clouds_overcast` (a raining stratus at full cover), `clouds_front` (a game's map of
   10% cover giving way to 90% across the view), `clouds_night` (cumulus under a three-quarter
   moon). Each frame is the first after the clouds are set, which marches every texel, so it
   does not depend on history.

**Tests.** Unit: the slice points (the columns, the horizontal slice's corners and centre at the
eye, the vertical slice's top and bottom at the layer's top and base); the setting reads
`cloud_density`. GPU (lavapipe): `the_density_view_shows_the_twins_density` (every pixel of a
two-layer view against `CloudTwin::density` at its slice point within 0.02; off, or without
clouds, the view is Off); `cloud_goldens` (the six frames against their goldens, FLIP mean ≤ 0.01,
and numbers that hold on any GPU: the overcast's sky is grey, the front's cloudy share rises across
the frame, the night is dark but its clouds are moonlit above the sky between them).

**Settings.** None new; `r.env.debug_view`'s `cloud_density` value now draws (the key stays a
Session setting without `live`, as ENV-01 left it).

**Done when.** `cargo test -p euc_env_render`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** The goldens hold one GPU class (lavapipe); a person approves each image and a run
on real hardware. The debug view replaces the frame, as the other environment views do.

**Spec.** "Volumetric clouds"; the test table; "Definition of done (v1)"; What to build 15.

**Built.** As above. `settings.rs`: `EnvDebugView::CloudDensity` (code 4);
`clouds.rs`: `CLOUD_DENSITY_SPAN_M`, `cloud_density_point`; `clouds_gpu.rs`: `env.cloud_density`
(`fs_cloud_density`, from the march's own `cloud_density`); `feature.rs`: `CLOUD_DENSITY_PASS`,
the view's gate and pass; `atmosphere_gpu.rs`: the sky pass draws black under it;
`tests/goldens/clouds_{morning,noon,evening,overcast,front,night}.png` (64 × 64, lavapipe).

Provisional on: ENV-16 (done).

Choices:
- **Two slices a layer, side by side.** A horizontal slice at the layer's middle over 32 km
  about the eye (the shadow map's extent) shows the coverage and the cells; a vertical slice
  through the eye along x shows the height profile (cumulus heaped, stratus a slab, cirrus a
  band). Each layer gets a column, so a two-layer sky shows both at once. Grey is the density
  clamped to 1 (rain can triple it). The view replaces the frame, as ENV-01's and ENV-03's views
  do; it is Off unless clouds draw.
- **The march's own density.** The pass calls the same `cloud_density` the march and the shadow
  map call, at points `cloud_density_point` gives, so what the view shows is what is marched,
  drift included.
- **Goldens at the view's 64 × 64, on the first frame after the clouds are set.** That frame
  marches every texel (temporal or not), so the image needs no history; ENV-03's tone map
  (exposure from the median, a soft shoulder, sRGB) and FLIP mean ≤ 0.01 on the software
  driver, blessed with `EUC_ENV_BLESS=1`. Each golden also has a check that holds on any GPU:
  the overcast's upper third is grey (blue over red within 0.8 to 1.25), the front's sky is
  cloudy low over the horizon (beyond the front) and clear overhead (1.0 against 0.05 of the
  texels), and the night is dark (0.018 nits mean) with its thick clouds moonlit above the
  clear sky between them (0.027 against 0.0008 nits).

Tests: in `clouds.rs`, `the_density_view_slices_each_layer`; in `settings.rs`,
`settings_read_known_keys_and_clamp` (extended). `tests/clouds.rs` (lavapipe):
`the_density_view_shows_the_twins_density` (all 4,096 pixels within 0.02 of
`CloudTwin::density` at their slice point, worst 0.009; without clouds the frame is the usual
one), `cloud_goldens` (six frames).

Still open:
- The goldens are small (the clouds test rig's 64 × 64, a 16 × 16 march); a larger frame would
  show the cells' shape better and cost the test more.
- No golden for the flat mode (ENV-23) or for clouds in the sky light (ENV-22): both are held by
  numbers tests.

Person checks:
- Person check (delegated, Decision Maker, 2026-12-08): the six `tests/goldens/clouds_*.png`: approved on inspection, reviews/done-sweep/batch37-ruling.md Q2; the real-GPU run is carried to VER-23 (P1). Approve each of the six goldens (`tests/goldens/clouds_*.png`): they hold lavapipe's image
  only. A run on real GPU hardware.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 7; record `reviews/done-sweep/ENV-25.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`. Carried to VER-23: see its Person-check lines.

### ENV-26 Cloud shadows on translucent surfaces

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ENV-06, ENV-19 | done |

**Scope.** Split from ENV-22. Glass and Translucent-domain materials take the sun through the
renderer's `fwd_direct`, which multiplies it by the cascades but not by lighting's sun
occlusion map, so a pane in a cloud's shadow is lit as in full sun while the ground around it
darkens. Particles that read lighting's volume already take it (LGT-16). The renderer's
forward contract gains the occlusion map (a part like ENV-19's fog, or within the lighting
part), published by lighting from its `SunOcclusion`, and `fwd_direct` applies it to light 0.
Every Translucent-domain material module's hash changes: cooked translucent PSOs are cooked
again. With the renderer, lighting and materials owners.

**Goal.** A translucent surface (glass, Translucent-domain materials, VFX sprites lit by
`fwd_direct`) under a cloud's shadow takes the same sun the opaque surface beside it takes:
light 0 times the cascades times lighting's sun occlusion at the point, the resolve's
`sun_occlusion`.

**Read first.** Module spec "Volumetric clouds" (shadows on translucents) and Integration points
(lighting-gi: `cloud_shadow`). Build specs: ENV-06 (the shadow map and `SunOcclusion`), ENV-19
(the fog part at 10..=12; its light pass reads `fwd_sun_shadow` and applies the cloud shadow
itself), LGT-16 (the volume part at 13..=15), REND-14. Code: `euc_renderer`
`src/forward_light.rs` (`ForwardViewLight`, `forward_light_layout_entries`, `ForwardBindings`,
`ForwardLightReads`, `twin`), `src/shaders.rs` (`FORWARD_LIGHT_WGSL`, `fwd_direct`); `euc_lighting`
`src/feature.rs` (`SunOcclusion`, the `forward.view_light` it publishes), `src/shaders.rs`
(`SHADOW_LOOKUP_WGSL`'s `sun_occlusion`); `euc_env_render` `src/feature.rs` (`prepare_clouds`, which
hands lighting the map).

**Change.** Within the lighting part, not a part of its own: the occlusion map is lighting's
output and a forward pass that takes the lighting part needs it to light light 0 as the resolve
does, so a separate part would only be a second way to get the sun wrong. `euc_renderer`:
`src/forward_light.rs` and `src/shaders.rs` (the contract), `src/lib.rs` (exports).
`euc_lighting`: `src/feature.rs` (publishes the map and its frame). Test-only edits where a test
spells `ForwardViewLight` out field by field or counts the layout's bindings (`euc_materials`,
`euc_vfx`), and lighting's `tests/forward.rs` (the GPU test). No material, VFX or environment
source changes: they take the lighting part through
`forward_light_layout_entries` and `ForwardLightReads::entries`, which grow by the binding.

**API.**

```rust
// euc_renderer::forward_light
/// Graph name lighting imports per view: an `R32Float` 2D texture of how much of directional
/// light 0 gets through occluders the cascades do not hold (clouds), read at binding 16.
pub const FORWARD_SUN_OCCLUSION: &str = "forward.sun_occlusion";
/// `ForwardViewLight.counts.y`: the sun occlusion frame is live.
pub const FORWARD_FLAG_SUN_OCCLUSION: u32 = 8;
/// Where the occlusion map lies (lighting's `SunOcclusion`, relative to the scene origin).
pub struct ForwardSunOcclusion { pub centre: Vec3, pub extent_m: f32, pub to_light: Vec3, pub fade_m: f32 }
pub struct ForwardViewLight { /* as before */ pub sun_occlusion: Option<ForwardSunOcclusion> }
impl ForwardViewLight { pub const BYTES: u64 = 464; }
pub struct ForwardBindings { /* as before */ pub sun_occlusion: Texture }
// twin
pub fn sun_occlusion(view: &ForwardViewLight, size: u32, texels: &[f32], p: Vec3) -> f32;
```

**Steps.**
1. The contract: binding 16 (a non-filterable float 2D texture, read with `textureLoad` so it
   needs no sampler of its own) in `forward_light_layout_entries`; the frame as two `vec4`s
   after the cascades in `ForwardViewLight` (432 to 464 bytes) and its flag; a 1 × 1 fallback of
   1.0 in `ForwardBindings`; `ForwardLightReads` declares and binds `forward.sun_occlusion`.
2. `FORWARD_LIGHT_WGSL`: `fwd_sun_occlusion(p)`, the resolve's `sun_occlusion` over the
   forward binding, gated by the flag; `fwd_direct` multiplies light 0's cascade visibility by
   it. `fwd_sun_shadow` is unchanged, so the fog's light pass, which applies the cloud shadow
   itself, is unchanged.
3. Lighting: while it has a `SunOcclusion`, each view imports its texture under
   `forward.sun_occlusion` and writes its frame into `forward.view_light`.
4. The twin's `sun_occlusion`, `SunOcclusion::at` over the forward frame.

**Tests.** `euc_renderer`: the packing (the frame's words and flag; a view with no occlusion
packs as before), the layout (binding 16), the fallback, and the twin's `sun_occlusion`.
`euc_lighting` `tests/forward.rs` (lavapipe): a glass pane under a sun occlusion map (lighting's
`SunOcclusion`, the hand-off the clouds use, filled by the test so the map is known) matches the
same pane drawn opaque, which the resolve lights, within test 12's bound, and the occluded pane
over the clear one is the twin's map at the pane; lighting publishes the frame. With no map
every existing forward and translucency test passes unchanged.

**Settings.** None.

**Done when.** `cargo test -p euc_renderer -p euc_lighting -p euc_materials -p euc_vfx -p euc_env_render`; `cargo run -p xtask -- ci`.

**Review.** Every pipeline that includes `FORWARD_LIGHT_WGSL` changes its shader hash: cooked
translucent and lit-particle PSOs are cooked again. The fog stays shadowed once, not twice.

**Spec.** "Volumetric clouds" (shadows on translucents); Integration points (lighting-gi:
`cloud_shadow`).

**Built (review).** As above: `FORWARD_SUN_OCCLUSION`, `FORWARD_FLAG_SUN_OCCLUSION`,
`ForwardSunOcclusion`, `ForwardViewLight::sun_occlusion` (464 bytes), `ForwardBindings::sun_occlusion`
and `twin::sun_occlusion` in `euc_renderer`; `fwd_sun_occlusion` in `FORWARD_LIGHT_WGSL`, which
`fwd_direct` multiplies light 0 by; lighting imports its `SunOcclusion` texture under
`forward.sun_occlusion` for each view and writes the frame into `forward.view_light`. The
environment needed no change: it already hands lighting the cloud shadow map (ENV-06), so glass,
Translucent-domain materials and particles lit through `fwd_direct` (VFX `Lit`) now take the
cloud shadow wherever the opaque scene does. Provisional on: ENV-06 and ENV-19 (review). Choices
made here:
- **Within the lighting part, at binding 16**, not a part of its own: a forward pass that takes
  the lighting part gets the sun as the resolve gives it, with no second opt-in to forget, and
  every existing user (`translucency.rs`, materials' particle layouts, VFX, the fog's light
  pass) picks it up through `forward_light_layout_entries` and `ForwardLightReads::entries`
  without a source change. 10..=15 were taken (fog, volume), so it is the first free binding;
  17 and up stay reserved.
- **Read with `textureLoad`**, as the resolve reads it: the map is `R32Float` (not filterable on
  every adapter), the bilinear is the resolve's own, and no sampler binding is added.
- **The frame in `forward.view_light`** (two `vec4`s after the cascades), gated by a flag; with
  no map the function returns exactly 1, so every forward pixel is as before, bit for bit.
- **The fog's light pass is unchanged**: it calls `fwd_sun_shadow`, not `fwd_direct`, and applies
  the cloud shadow itself (ENV-06), so the fog is not shadowed twice.

Tests: `euc_renderer` `forward_view_light_packs_like_the_wgsl`, `forward_constants_match_the_wgsl`,
`forward_layout_is_bindings_2_to_9_and_16_and_the_fog_10_to_12`,
`twin_sun_occlusion_reads_the_map_along_the_light`, `forward_bindings_are_the_fallbacks`;
`euc_lighting` `a_cloud_shadow_dims_translucent_surfaces_as_it_dims_opaque_ones` (lavapipe: 2,358
pane pixels under a map that runs from 0.37 to 0.82 over the pane, every one within test 12's
bound of the opaque resolve, and the occluded pane over the clear one within 5.6e-4 of the
twin's map at the pane). The existing translucency, forward lighting, particle and VFX tests pass
unchanged.

Still open:
- **Every pipeline that includes `FORWARD_LIGHT_WGSL` changes its hash**: translucent materials,
  lit and volume-lit particles, and the fog's light pass. Cooked translucent PSOs must be cooked
  again.
- Particles lit through lighting's volume already took the cloud shadow (LGT-16); unlit
  particles take none, as before.
- Person check (delegated, Decision Maker, 2026-11-28): the contract change approved, reviews/done-sweep/batch28-ruling.md P6; the real GPU run carried to VER-20, P7. A run on real GPU hardware (lavapipe only), and the renderer, lighting and
  materials owners' read of the contract change.
- The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-ENV-26.md`); the contract change approved (P6); carry: a real GPU run to VER-20 (P7); record `reviews/done-sweep/ENV-26.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### ENV-07 Ocean: the queried sea, drawn

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | ENV-02 | review |

**Goal.** A client draws the sea its `WaterWorld` answers: the same height at the same tick, on a
projected grid to the horizon, lit by the scene's lights and sky, with fog over it.

**Read first.** `reviews/p5/env07-ruling.md`; module spec "Water", "Threading", Invariants, Budgets,
Human review required; `euc_env_water/src/{waves,kernel,world}.rs`;
`euc_env_render/src/{feature,clouds_gpu,atmosphere_gpu}.rs`; `ForwardLightReads` in `euc_renderer`.

**Change.** `euc_env_water`: `world.rs`, `waves.rs`, `lib.rs` (the accessor). `euc_env_render`:
`ocean.rs` (new: look, uniform data, CPU twin), `ocean_gpu.rs` (new: WGSL, pipelines, targets),
`feature.rs` (hooks), `lib.rs`, `Cargo.toml`, `tests/ocean.rs` (new), `tests/goldens/` (new files
only). `engine/layers.ron` (one edge). `engine/ci/web-storage-targets.ron` through
`xtask web-storage --update` if it asks. No change in `euc_renderer`, `euc_lighting`,
`euc_materials` or `euc_post`.

**API** (binding names).
```rust
// euc_env_water
/// The sea at one tick, for a renderer: what `sample` evaluates, before it is evaluated.
pub struct OceanSurface { pub now: OceanWaveState, pub from: Option<(OceanWaveState, f64)> } // share of `from`
pub struct OceanWaveState { pub sea_level_m: f64, pub waves: Vec<GerstnerWave>, pub time_s: f64 }
impl WaterWorld { pub fn ocean_surface(&self, tick: u64, alpha: f64) -> Option<OceanSurface> }
// `waves` is the list the set was built from. None without an Ocean body.
// alpha 0 is `tick`; up to 1 is the way to the next tick, clamped.
// euc_env_render
pub struct OceanLook { pub absorption_per_m: [f32; 3], pub scattering_per_m: [f32; 3], pub roughness: f32 }
impl EnvironmentHandle { pub fn set_ocean(&self, surface: Option<OceanSurface>);
    pub fn set_ocean_look(&self, look: OceanLook); }
```
`OceanLook::default()` is clear sea water: absorption 0.34, 0.0565, 0.0092 per metre (pure water
near 650, 550 and 450 nm), scattering 0.002, 0.003, 0.004, roughness 0.05. Non-finite or negative
values are clamped to 0; roughness to 0.02..=1. A sea with non-finite numbers is not drawn.

**Steps.**
1. The accessor, with tests, and the layer edge.
2. `ocean.rs`: phases anchored in `f64`, the uniform block, and a CPU twin of the shader.
3. The WGSL surface function, proved by a compute test before anything is drawn.
4. The copy pass, the grid, depth, normal and motion.
5. Shading, then the goldens. Free per-view state in `forget_view` and all of it in `destroy`.

**Tests.** `euc_env_water`: `the_ocean_surface_is_what_a_sample_reads` (evaluating the returned waves
gives `sample`'s height to the bit at `alpha` 0, during a blend too); `no_ocean_body_no_surface`;
every existing test unedited.
`euc_env_render/tests/ocean.rs`:
- `the_shader_sea_is_the_queried_sea`: a fully developed 10 m/s sea, 10,000 seeded points within
  1 km of the anchor, waves not faded: `|GPU - WaterQuery| <= 1e-3 m x
  (1 + sum of amplitudes)`. Basis: its shortest wave is about 12 m, so phases stay under 1,000 rad, where `f32` rounds to 6e-5 rad; a few roundings and
  the Newton steps' gain of at most `1 / (1 - 0.9)` stay under 1e-3 rad.
- `the_drawn_sea_is_the_queried_sea`: read back depth from an eye 20 m up, pixels within 60 m:
  height error 0.15 m at p99 and 0.25 m at most (the spec's row). Basis: rows are about 1 m apart
  there, so the chord error of a wave is under `A k^2 / 8`.
- `a_blending_sea_agrees_too`: the first test, half way through a change.
- `the_sea_at_90_km_is_the_sea_at_the_origin`: the same view, waves given phases that match: FLIP mean at
  most 0.01, heights within 1e-3 m.
- `no_ocean_draws_the_same_bits`: image bit for bit, and no `env.ocean*` pass, with none set.
- `flat_water_follows_beer_lambert`: a calm sea over an emissive bed at 1, 5 and 20 m seen straight
  down: transmitted light within 2% of `(1 - F) x exp(-(a + s) x path)`.
- `grazing_water_reflects_and_steep_water_does_not`: Fresnel at 0 and 85 degrees within 0.02 of the exact
  dielectric value for the flat sea under a uniform sky (allowing `fwd_env_brdf`'s fit: assert
  against that function's CPU twin, and record its gap from the exact value in `Built`).
- `the_sea_hides_and_is_hidden`: a box above the surface shows; one below shows only through it; depth
  and motion hold the sea's; a crest hides the trough behind it.
- `fog_covers_the_sea`: with height fog, a sea pixel at 2 km differs from the no-fog one by the CPU
  fog twin's amount within 2%.
- `an_eye_under_water_draws_without_a_hole_or_a_nan`; `an_orthographic_view_draws_no_sea`;
  `forgotten_views_free_the_sea` (counts return to the start).

**Goldens.** Three new files only, in `euc_env_render/tests/goldens/`: `ocean_noon.png`,
`ocean_sunset.png`, `ocean_shore.png` (a sloping bed), written with `EUC_ENV_BLESS=1` and compared at
FLIP mean 0.01 on the software driver, like the sky's. Each has a check that holds on any GPU: noon,
the sun's glitter is the brightest part of the sea; sunset, the sea under the sun is redder than the
sea away from it; shore, blue over red rises with depth. **No existing golden may be re-blessed.** If
one moves, the no-ocean path is wrong: fix the code.

**Settings.** None. `r.env.ocean_cascades` is ENV-32's and `r.env.water.cpu_fft_res` is ENV-33's;
both stay without `live: true`.

**Docs.** Spec: Implementation status, "Still to do", the "Everything needed" order line;
`progress.md` row 21; `docs/guide/water.md` (how to draw the sea; its FFT note now names ENV-33);
ENV-30's route that names "ENV-07's cascade" now names ENV-33.

**Done when.** `cargo test -p euc_env_water -p euc_env_render`; `cargo run -p xtask -- ci`.

**Review.** `git diff` on `kernel.rs` and `sample*` is empty. The shader's sine is the kernel's
polynomial. No storage buffer in the new stages. No golden changed but the three added.
**Built (review).** As above, with the binding names. `euc_env_water::WaveSet::from_waves` builds a set
from a list of waves, so the accessor's test evaluates what it returned. Choices the text leaves open:
- The sea's own uniform is the `OceanView` block; the two passes add no storage buffer. `env.ocean` binds
  the renderer's forward-lighting group, which `fwd_direct` needs and which holds four read-only ones.
- Pipelines and the index buffer are made the first time a sea is set.
- Rays off a rough sea ask the sky at the root mean square height the lost slopes give them. Without it
  the far sea mirrored the ground half of the cubemap, a brown band under the horizon.
- The refracted look is one read of the scene. Where to look comes from up to three tries at the bed's
  plane in the depth copy: from the straight depth alone, a shelving bed showed a hard line where the
  look was rejected. A fainter line stayed where a shelving bed is seen low, until ENV-36.
- `the_shader_sea_is_the_queried_sea` and `a_blending_sea_agrees_too` are unit tests in `ocean_gpu.rs`,
  not `tests/ocean.rs`: the WGSL and its uniform are private. `the_bed_is_not_culled_by_the_sea_over_it`
  is an extra test.
- The analytic sky's WGSL is its own constant in `feature.rs`, so both passes include it; the source of
  `env.sky_fog` is unchanged.

Measured on lavapipe (bounds in brackets): the shader's height is within 1.5e-5 m of `WaterQuery`
(3.4e-3 m), 90 km out too, and within 9.7e-6 m half way through a change; the drawn height is off by
0.0014 m at p99 and 0.0036 m at most over three views (0.15, 0.25). At 90 km the image is the origin's at
FLIP mean 8.1e-6 (0.01) and the heights within 7.6e-6 m (1e-3). Transmitted light is within 0.07% of
Beer-Lambert at 1, 5 and 20 m (2%). Reflectance is 0.0252 at 0 degrees and 0.5610 at 85, on
`fwd_env_brdf`'s twin (0.0252, 0.5612); the exact dielectric values are 0.0204 and 0.5687, so the fit is
0.005 over and 0.008 under (0.02). Fog on a sea pixel at 1,993 m matches the CPU's amount within 0.5% (2%).
Each golden's FLIP mean is 0 on a second run (0.01).

Ran: every test of `euc_env_water`, `euc_env_render`, `euc_env_render_cook`, `euc_client` and
`euc_terrain_render`, no existing golden moving; clippy with `-D warnings` on the two changed crates;
`cargo fmt --all`; `check-plan`, `check-settings`, `check-deps`, `check-server`, `check-code-pins` and
`budgets-sync --check`. The full `xtask ci` and `web-storage --update` have not run, nor has anything on
a real GPU.

Still open:
- Person check: (Delegated, Decision Maker, 2026-12-23: met,
  reviews/p5/rendering-batch-signoffs.md 1.) Approve `ocean_noon.png`, `ocean_sunset.png` and `ocean_shore.png`.
- Person check: (Delegated, Decision Maker, 2026-12-23: met,
  reviews/p5/rendering-batch-signoffs.md 2 and 3.) The new edge in `engine/layers.ron`, `("euc_env_render", "euc_env_water")`, and the web
  storage targets once `web-storage --update` adds `env.ocean_copy` and `env.ocean`.
- Person check: (Delegated, Decision Maker, 2026-12-23: carried to VER-23.) The sea on a real GPU. Water shading time is VER-20's.
- Particles collided with the sea only when the environment was built before VFX, until VFX-29 (review).

### ENV-08 Rivers, drawn

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | ENV-37, ENV-38, ENV-39 | review |

**Goal.** Every river in the `WaterWorld` is drawn at its
queried height, its ripples moving with the queried current, rising and falling as the game says, and joining the water it runs into.

**Read first.** `reviews/p5/env08-ruling.md` D3, D11 to D13; `CompiledRiver` in `body.rs`; `water_gpu.rs`. **Change.** `euc_env_water`: `body.rs`, `world.rs`,
`lib.rs` (accessor). `euc_env_render`: `water.rs`, `water_gpu.rs`, `tests/water.rs`, two goldens. No cook crate, no terrain change.

**API.**
```rust
pub struct RiverSection { pub x: f64, pub y: f64, pub z: f64, pub half_width_m: f64, pub depth_m: f32, pub speed_mps: f32 }
pub struct RiverSurface { pub id: WaterBodyId, pub priority: i16, pub sections: Arc<[RiverSection]>, pub rise_m: f64 }
impl WaterWorld { pub fn river_surfaces(&self, tick: u64, alpha: f64) -> impl Iterator<Item = RiverSurface> + '_ }
impl WaterLook { pub fn river() -> Self }   // tinted([0.14, 0.17, 0.12], 2.0), ripples 0.07 and 1 m
```

**Steps.** 1. Accessor; the drift test. 2. The strip: three vertices a section (banks and centre), joints mitred to at most twice the
half width. 3. Flowing ripples and twin (D13); reset offsets from a table of eight, so neighbours differ. Ripple slope times `1 + 4 *
surface slope`, at most 3. 4. Dry edges of a fallen river cut per pixel. 5. The mouth: over its last two widths a river takes the look
of the body its end stands in, and its ripples slow to that body's. 6. Goldens, docs.

**Tests.**
- `a_float_drifts_down_the_river`: a float moved by `flow_mps` at 60 Hz, 2 m/s, 200 m of a 20 m bend: off its line by at most 0.25 m
  (forward Euler gives `length * v * dt / 2R` = 0.17 m), as far as the summed speed within 0.1%, never ashore, the same bits twice.
- `the_drawn_river_is_the_queried_river`: height 0.15 m at p99 and 0.25 m at most (the spec's row), falling 1 in 10 through a bend twice
  as wide in radius as the river; also risen 1 m, at 90 km, and fallen (cut within a pixel).
- `ripples_move_with_the_current`: between resets a pattern moves by `flow * dt` within 1e-3 m; the drawn current is the query's within
  half the turn at the river's sharpest joint plus 1%, wherever it is over a tenth of the river's speed, in bends at least twice as wide in
  radius as the river (reviews/p5/env08-signoffs.md 16; it was 5%, which no current without a seam can keep in a tight bend).
- `the_flow_does_not_pulse`: mean square slope over a level river within 5% of nominal at 64 moments of four periods; stretch at most
  0.6 where `T` is over its floor; neither pattern jumps while its weight is over 0.01.
- `a_river_meets_a_lake`: across the mouth, neighbouring pixel columns differ by at most twice what they do in the lake alone.

**Goldens.** Two new: `river_bend.png`, `river_mouth.png`. **Settings.** None.

**Done when.** Both crates' tests, `xtask ci`; status `review`. **Review.** Person checks: the goldens; the accessor; VER-23, VER-20.

**Built (review).** `euc_env_water` hands over its sections as they are (`river_surfaces`; the compiled river holds the same
`RiverSection`s). In `euc_env_render`, `river.rs` has the strip, the ripples' timing, the mouth and the twin, and `river_gpu.rs` the
shader and the meshes; they are new files because `water.rs` and `water_gpu.rs` were long already. A river draws in `env.water`
beside the lakes, with `water_shade` and its tiers unchanged: `low`, `medium` and `high` all draw rivers, and `high` mirrors the scene in
them. The 64 nearest bodies are counted over lakes and rivers together. A river is 928 bytes of the uniform and 64 are 59,408, under
the 65,536 a browser promises. No binding, storage buffer or pass is new. The tests are in `tests/rivers.rs`.

Where it goes past the text, or differs from it:
- **The ripples of a river have no way of their own.** Half of them run the opposite way, chosen so that they balance (0.05 and
  0.07 m/s left over), and in a river of 0.4 m/s or more all run at a twentieth of their pace. A lake's ripples, up to a metre long, run at over 1 m/s and hid the current: the pattern on a river
  of 1.5 m/s was seen to move a third too fast even once they were balanced.
- **They are spread as a lake's are not:** over three octaves and not five, more of them long, and to 90 degrees either side of the
  wind. With a lake's, only about seven showed on a river 20 m off, and glitter there read as a woven grid. By a model, a view's pattern
  looks like itself within 20 pixels by 0.66 on average and 0.88 at the 95th percentile with a lake's, 0.60 and 0.86 with four
  octaves and nothing else, which still showed a grid from above and up the river, and 0.48 and 0.77 as built.
- **The second copy has sixteen ripples of its own.** With two like copies, D13's sum of squared weights is 1, yet the
  mean square slope over a level river went from 0.850 to 1.079 of nominal, outside the 5% allowed, as two like patterns add up and
  cancel.
- **The current turns evenly through a joint.** The query's current turns at once at a section, so a drawn one with no seam differs by up
  to half the joint's turn. See the gate below.
- **The mouth.** The current turns into the other water's too, not the ripples' speed alone. Inside the lake the look has turned at the
  banks first, so the river's edges do not show as lines. Into the sea it has turned from where the highest crest reaches, at most
  two widths above where the sea's level does; into a lake or a river it has turned from where that water, risen, comes over it. The turn fades out where the river ends 0.1 to 0.5 m over the water, so that a fall keeps its look.
- **The 2 cm rule** takes rivers in: the two are compared at the corners of one inside the other and where their
  sides cross, once for each pair near each other. A frame in which nothing moved looks at none.

Measured on lavapipe:

| Gate | Allowed | Measured |
|---|---|---|
| The float: off its line; as far as the summed speed; ashore; twice | 0.25 m; 0.1%; never; the same bits | 0.135 m; 200.525 m of 200.525; never; the same bits |
| The strip's height against the query, 12 m river, 24 m bend, 1 in 10: p99, most | 0.15 m; 0.25 m | 0.022 m; 0.026 m |
| The drawn depth, 8 m river, 16 m bend, 1 in 10: still, risen 1 m and 90 km out; fallen | 0.15 m; 0.25 m | 0.022, 0.024; 0.015, 0.015 |
| A fallen river's edge | a pixel | a pixel |
| The pattern moves by `flow * dt`, at 1.5 and 0.4 m/s | 1e-3 m | 1.0e-5 m; 0.9e-5 m |
| The ripples seen, against a float, at 1.5, -1 and 0.4 m/s, mid river and half way out | 10% | at most 1%; 4%; 5% |
| The drawn current against the query's, a 40 m bend; a 24 m bend | half a joint's turn and 1%: 4.36%; 5.64% | 3.47%; 5.62% |
| Mean square slope, a brook and a slow river | 0.95 to 1.05 | 0.989 to 1.009; 0.992 to 1.009 |
| Stretch, the same two | 0.6 | 0.60; 0.13 |
| A pixel column to the next, in light: the lake alone, the mouth | twice the lake's | 7.6 nits; 13.6 nits |
| **A line across the river**, half a metre against the mean of the two beside it, mid river and by the banks: the lake level with the river's end, a level river; one of 1 in 25 | 1.5% of the light | 0.80%, 0.84%; 1.14%, 1.17% |
| The same where the lake has risen over the second river, by 10 cm; by 1 m | 1.5% | 0.57%, 0.55%; 0.50%, 0.80% |
| 1,000 ponds and 100 rivers, pairs looked at and shapes compared: at rest; one moves; one changes | 0, 0; 70,400, 0; 2 compared | 0, 0; 5,500, 0; 2 compared |
| Goldens, second run | FLIP 0.01 | 0 |

The mouth's first gate is read as a difference in light;
it measures how steeply the river's light turns into the lake's, which is twice as bright, and not a line. The second measures a line.
With the turn done by the river's end alone, as it was first built, it reads 3.8% for a lake risen 10 cm and 49% for 1 m. The 1.1% is at
the river's end, where the lake it wins over is drawn 2 cm lower.

Also held: shader against twin within
7e-6; a box on the far bank in the river at `high` within 0.1% of its light; at `low` the copy's part changes no river pixel; a river at
a lake's or a river's height does not flicker; without a river the frame is the same bits; a removed river's buffers are freed, and a
hidden or dry one keeps them; an id that was a lake and is a river stands as a new one does. The guide's example is the test's own text.

Ran: every test of `euc_env_water` and `euc_env_render`, and `cargo check` of `euc_client`; the river tests again with `EUC_RHI_WEB_PROFILE=1`; clippy with `-D warnings` on
both crates; `cargo check` of `euc_env_render` for wasm32; `cargo fmt --all --check`; `check-plan`, `check-settings`, `check-deps` and
`check-code-pins`. The goldens are drawn at `high`, the default, as that is what a player sees; no other golden changed. The full
`xtask ci` and `web-storage --update` have not run, nor has anything on a real GPU or a phone.

Still open:
- Person check: (Delegated, Decision Maker, 2026-12-23: met, reviews/p5/env08-signoffs.md 13.) Approve `river_bend.png`.
- Person check: (Delegated, Decision Maker, 2026-12-23: met, reviews/p5/env08-signoffs.md 14: refused at first for a line the
  test's ground drew, then redrawn on its terms, pixel for pixel the picture approved there.) Approve `river_mouth.png`.
- Person check: (Delegated, Decision Maker, 2026-12-23: met, reviews/p5/env08-signoffs.md 15.) `WaterWorld::river_surfaces`, `RiverSurface` and
  `RiverSection`.
- Person check: (Delegated, Decision Maker, 2026-12-23: met, reviews/p5/env08-signoffs.md 16 to 18.) The current in the 24 m bend, whose gate's
  wording changed, the mouth's two gates, and the ripples' directions and pace.
- Person check: (Delegated, Decision Maker, 2026-12-23: carried to VER-23 and VER-20.) Rivers on a real GPU, and their shading time, with two sets
  of ripples a pixel and three in a mouth.
- Where a river starts in a lake, nothing blends.
- Looking down a river over the crest of its bank, at `medium` and `high`, lighter patches with upright edges can show in the water
  over the crest. They come from what `water_through` takes the bed to be behind a thing in front, and lakes have them too.

### ENV-09 Wetness, puddles and snow

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WTHR-09, MAT-10 | review |

**Goal.** Rain wets every opaque surface, fills puddles where `SurfaceWetness` says they lie, and
snow covers what faces up, with no work per material; a dry world draws the same bits as before.

**Read first.** `reviews/p5/env09-ruling.md`; `reviews/wthr09-ruling.md`; module spec "Weather on
surfaces", What to build 12, ENV-D6 and ENV-D8; `euc_weather/src/{clipmap,wetness,grid}.rs`;
`euc_renderer/src/{deferred,media}.rs`; the decal passes in `euc_materials/src/feature.rs`.

**Change.** `euc_renderer`: `surface_weather.rs` (new), `lib.rs`. `euc_env_render`: `wetness.rs` (new:
params, follow, row diff), `wetness_gpu.rs` (new: texture, copy and surface passes), `feature.rs`
(hooks, `uses`), `settings.rs` (debug view), `lib.rs`, `tests/wetness.rs` (new), `tests/goldens/`
(new files only). `engine/ci/web-storage-targets.ron` through `xtask web-storage --update` if it
asks. No new crate edge, and no change in `euc_materials`, `euc_terrain_render` or `euc_weather`.

**API** (binding names).
```rust
// euc_renderer
pub const SURFACE_WEATHER_WGSL: &str; // env_wetness(), env_snow(), env_puddle_cover(); no bindings
pub struct SurfacePixel { pub albedo: [f32; 3], pub normal: [f32; 3], pub roughness: f32, pub metallic: f32 }
pub struct SurfaceWeather { pub wetness: f32, pub puddle: f32, pub snow: f32 }
pub fn env_wetness(p: SurfacePixel, w: SurfaceWeather, puddle_threshold: f32, xz: [f64; 2]) -> SurfacePixel;
pub fn env_snow(p: SurfacePixel, w: SurfaceWeather) -> SurfacePixel; // the CPU twins
// euc_env_render
pub struct WetnessParams { pub global: f32, pub puddle_threshold: f32, pub rain_rate_mmph: f32,
    pub snow_rate_mmph: f32, pub snow_cover: f32 }
/// Call each frame before the simulation ticks, on a client. Inserts the clipmap when the World
/// has `SurfaceWetness`, and centres it. Never call it on a server.
pub fn follow_wetness(world: &mut World, eye: WorldPos);
impl EnvironmentHandle { pub fn wetness(&self) -> WetnessParams;
    pub fn set_surface_weather(&self, on: bool); // default on; needs a clipmap to draw
    pub fn set_puddle_threshold(&self, t: f32); } // 0..=1, default 0.4; NaN is ignored
```

**Steps.**
1. `surface_weather.rs`: WGSL, twin and their agreement test.
2. `follow_wetness`; `extract` copies the changed rows and the open-sky sample at the eye.
3. The texture and the upload rule of D5.
4. `env.surface_copy` (albedo and normal to transients) and `env.surface_weather` (raster, both
   targets, `discard` on dry, sky and non-standard pixels), last in `MaterialResolve`.
5. The `wetness` debug view: red wetness, green puddle, blue snow, for opaque pixels.
6. Goldens, docs. Free everything in `destroy` and per-view state in `forget_view`.

**Tests.** `euc_renderer`: `the_wgsl_matches_the_twin` (10,000 seeded inputs in a compute pass, within
1e-4; the noise is formed from an integer anchor and a fraction, so world position costs no bits);
`dry_is_the_identity` (exact bits); `a_soaked_rough_dielectric_keeps_a_fifth_of_its_albedo` (r 0.9, up 1:
0.2 within 1e-6) and `metal_does_not_darken`; `a_puddle_is_flat_and_smooth`; `no_puddle_on_a_slope`
(none at or below `up` 0.90, about 26 degrees); `snow_lies_on_what_faces_up` (none at `up` 0.5, full
at 0.8); `outputs_stay_in_range_for_any_input`.
`euc_env_render/tests/wetness.rs`:
- `a_dry_world_draws_the_same_bits`: image and G-buffer equal bit for bit, and no pass added, in each case:
  no clipmap, an all-zero clipmap, the handle off.
- `every_kind_of_surface_gets_wet`: a graph material, a terrain tile and a decal darken in one frame, to
  the twin within 1.5/255 in stored albedo and 1/1024 in roughness.
- `the_gpu_reads_the_texel_the_cpu_wrote`: 1,000 points on all three levels, across the toroidal seam, at
  negative coordinates and 90 km out, within 1/255 of the level's texel.
- `a_moved_clipmap_never_shows_another_place`: centre moved with no refresh: the old picture stays; after
  the refresh, the new texels, at every point.
- `only_changed_rows_upload`: 26 changed rows upload 26 rows; a still clipmap uploads none.
- `the_puddle_byte_is_final`: a shelter map of capacity 128 with full coarse puddles gives the cover of
  puddle 128/255, not of its square.
- `skin_and_sky_are_left_alone`; `captures_and_shadows_are_left_alone`;
  `occlusion_emissive_and_depth_keep_their_bits`.
- `the_surface_pass_runs_after_every_gbuffer_writer`: over the client's feature set in any add order.
- `wetness_params_follow_the_weather`: rain above `snow_below_c`, snow at it, zeros in clear air.
- `forgotten_views_free_the_wetness_targets`.

**Goldens.** Three new files only, in `euc_env_render/tests/goldens/`: `city_rain.png` (the gate: a
street, kerbs and boxes made in the test, soaked, with puddles), `city_snow.png` and
`wetness_debug.png`. Written with `EUC_ENV_BLESS=1`, compared at FLIP mean 0.01 on the software driver.
Each has a check that holds on any GPU: rain, the street's mean luma is lower than in the dry frame and
the puddle pixels mirror the sky; snow, roofs are brighter than walls; debug, the channels are the
twin's. **No existing golden in any crate may be re-blessed**; one that moves means D4 is broken.

**Settings.** No new key. `r.env.debug_view`'s `wetness` value starts to draw, so its `phase: 5`
mark goes, as the values that already draw have none. `puddle_threshold` is the game's.

**Docs.** Spec: Implementation status (with D2's departure), "Still to do"; `progress.md` row 21; the
known limits in the Findings' last bullet. No guide page covers weather.

**Done when.** `cargo test -p euc_renderer -p euc_env_render`; `cargo run -p xtask -- ci`.

**Review.** No shelter or exposure input in the shader. Module hashes in `compile.rs` unchanged. The dry
test compares bits. No storage buffer in the new render stages.

**Built (review).** Provisional on: WTHR-09 (review). As expanded above, with the binding names and
formulas. `euc_renderer::surface_weather` holds the WGSL and its twins; `euc_env_render` has
`wetness.rs` (params, `follow_wetness`, the row copy), `wetness_gpu.rs` (`env.wetness`,
`env.surface_copy`, `env.surface_weather`, `env.wetness_debug`) and small blocks in `feature.rs`.
Choices the text above leaves open:
- Texels are read with `textureLoad`, unfiltered, so a puddle's 1 m texel edge can show. A level
  not refreshed yet is skipped for the next, and past the last for the open-sky sample.
- The debug view draws at `PostOpaque`, after the sky and fog, which would cover it earlier. The
  counter `env.wetness_rows` reports the rows uploaded.
- A clipmap put in place of another at the same revision is seen only at its next refresh, within
  half a second, because D5 compares a level only when its revision moves.
- `euc_env_render`'s tests take new dev-dependencies: `euc_char_render`, `euc_geometry`, `euc_post`,
  `euc_terrain`, `euc_terrain_render`, `euc_vfx` and `euc_world`. No normal dependency changed.
- `ci/web-storage-targets.ron` gained three tests, written by `web-storage --update`.

Measured on lavapipe (bounds in brackets): the WGSL is within 1.2e-7 of its twin over 10,000 inputs
(1e-4); a graph material, terrain and a decal are within 0.72/255 in stored albedo (1.5/255) and
0.00046 in roughness (1/1024); clipmap reads are within 0.0005 (1/255), 90 km out and across the seam
too; the goldens' FLIP mean is 0 on a second run (0.01). In the rain golden the road's mean luma falls
from 596 to 343 nits, and when the sky doubles a puddle gains 354 nits against the wet road's 189.

Ran: every test of `euc_renderer` and `euc_env_render`, no existing golden moving; the tests of
`euc_client`, `euc_terrain_render` and `euc_env_render_cook`; clippy with `-D warnings` on the two
changed crates; `cargo fmt --all`; `check-plan`, `check-settings`, `check-deps`, `check-server`,
`check-code-pins`, `budgets-sync --check` and `web-storage --update`. The full `xtask ci` has not run,
nor has anything on a real GPU.

Still open:
- Person check: (Approved by Ollie, 2026-12-23: met.) Approve `city_rain.png`, `city_snow.png` and `wetness_debug.png`.
  `city_rain.png` and `city_snow.png` were re-blessed after LGT-56 and LGT-57 (Delegated, Decision Maker,
  2026-12-23: met, `reviews/p5/rendering-batch-signoffs.md` 10).
- Person check: (Delegated, Decision Maker, 2026-12-23: carried to VER-23.) A wet city at night on a
  real GPU. Pass time is VER-20's.
- Until ENV-35, translucent and forward surfaces and shading models other than standard stay dry.
- Until TERR-39 cooks `SHLT`, covered floors are as wet as the open; with a mask, a roof's top is as
  dry as the ground under it until ENV-34.

### ENV-10 Ripples, underwater and caustics

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | ENV-08, ENV-33 | todo |

**Scope.** Wakes, underwater, caustics, a third cloud layer. The deterministic CPU FFT is ENV-33's
(`reviews/p5/env07-ruling.md`).

**Spec.** Task slicing step 9; Evolution path v2.

### ENV-11 v3: spectral sky and storm systems

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | ENV-10 | todo |

**Scope.** Spectral sky, storm-scale clouds, shoreline waves, rivers at gameplay level.

**Spec.** Evolution path v3.

### ENV-12 GPU wind from a following `WindField`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WTHR-05, ENV-01 | done |

**Goal.** Off the P3b → P4 gate. Filed by the WTHR-05 done ruling (`reviews/done-sweep/batch8-ruling-a.md` A8). The GPU `WindTexture`
takes a following field's prevailing wind and per-region speed and gust factors, so VFX and foliage
see the weather's wind; today it uploads the P2 parameters.

**Tests.** The texture matches `WindField::sample` of a following field within the bound
`wind_volume_texture_matches_cpu` uses.

**Spec.** [environment.md](../../modules/rendering/environment.md) (wind).

**Built (review).** What the ruling saw is that nothing fed the texture from the world: a
`WindVolume` already samples through `WindField::sample_batch`, which brings a following field's
weather, but only a caller's own volume reached the GPU (`EnvironmentHandle::set_wind`). Now
`EnvironmentHandle::follow_world_wind(Some(WorldWind { size, extent_m, ground_y_m }))` makes the
feature build it: `extract` copies the world's `WindField` resource (`clone_from`, so a
following field's region factors are a copy, not a borrow of the ECS) and the `WorldClock`'s game
seconds; `prepare` rebuilds the kept volume around the main view (the first view when there is
no main one) and uploads it into the same texture while its size holds.
`EnvironmentHandle::wind_bounds` returns the uploaded volume's minimum corner and extent, which
VFX's `WindVolumeRef` needs and a caller of the followed volume cannot otherwise know.
`WindVolume::extent_m` is new for it. `euc_env_render` gains a normal dependency on `euc_ecs`
(lower layer) to name the `World` in `extract`. Provisional on: nothing (WTHR-05 and ENV-01 are
done). Choices made here:
- **Opt-in, off by default.** A game that builds its own volume keeps `set_wind`; while
  following, the followed volume replaces it in the same prepare.
- **Time is the `WorldClock`'s game seconds, 0 without a clock**, as `WindField::sample` takes
  game time and the weather plugin advances the clock.
- **The ground is a plane at `ground_y_m`** (0 by default): `WindField` has no terrain either.
  Following terrain under the camera is for when foliage reads `env_wind()`.
- **A frame whose world has no `WindField` keeps the last volume**, and turning following off
  keeps it too, so readers never see a texture vanish.
- **The old texture is destroyed** when a volume of another size replaces it; before, it leaked
  until the device went.

Test: `the_wind_texture_follows_the_worlds_weather_wind` (lavapipe): a 4 × 4 grid with a storm
front over the volume, a `WindField` following it and a `WorldClock` in a `World`; after
`Renderer::extract` and a frame, every texel read back equals `WindVolume::rebuild` of the same
field at the clock's time around the camera (bit for bit, the bound
`wind_volume_texture_matches_cpu` uses), differs from the profile's steady wind, follows the
camera and the clock on the next frame into the same texture, and `wind_bounds` matches.

Still open:
- The default `WorldWind` is the spec's 128 × 16 × 128 volume: 262,144 samples a frame on the
  CPU, about 27 ms at `bench_wind_one`'s 108 ns for a following field. A game that follows the
  world's wind now uses a smaller volume; evaluating the wind on the GPU is ENV-13.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch27-ruling-A.md P21. A run on real GPU hardware (the test ran on lavapipe).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, with #525 and #597 retro-reviewed and clear (`reviews/done-sweep/retro-ENV-12.md`); carry: a real GPU run to VER-20 (P21); record `reviews/done-sweep/ENV-12.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### ENV-13 Wind volume evaluated on the GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ENV-12 | done |

**Goal.** A game that follows the world's wind gets the specified 128 × 16 × 128 volume every
frame without the CPU paying for it: a compute pass evaluates `WindField::sample` (the
prevailing wind and its turn between epochs, the regions' speed and gust factors, gusts and
turbulence) at every texel into the wind texture, and the CPU `WindVolume` stays its reference.
ENV-12 measured about 40 ms a frame on the CPU for that volume.

**Read first.** The ENV-12 Built paragraph above; `euc_env_render/src/lib.rs` (`WindVolume`,
`WorldWind`), `wind.rs`, `feature.rs` (`follow_wind`, `upload_wind`). `euc_weather/src/lib.rs`
(`WindField::sample`, `flow`, `value_noise`, `hash`, `WindWeather::draw` and `factors_at`).
Time-weather's module rules (wind sampling stays pure) and WTHR-13 (which keeps `sample`'s bits).

**Change.** `euc_weather`: `WindField::frame` and the plain-data `WindFrame`, `WindFlow`,
`WindRegions` (no render types; `sample` is unchanged). `euc_env_render`: `src/wind_gpu.rs`
(new: the shader, its pipeline and buffers), `src/wind.rs` (the texture gains storage use),
`src/feature.rs` (the followed volume on the GPU), `src/lib.rs`; `tests/gpu.rs`. No setting.

**API.**

```rust
// euc_weather
/// What `WindField::sample` reads at one game time, as plain data, for evaluators elsewhere
/// (environment's GPU wind pass).
pub struct WindFrame {
    pub t_game_s: f64,
    /// This epoch's flow and the next one's; `turn` is the next one's weight (0 outside the
    /// turn). A field that follows no weather has one steady flow.
    pub flows: [WindFlow; 2], pub turn: f32,
    pub gust_key: u64, pub turbulence_key: u64, pub gust_boost: f32,
    pub regions: Option<WindRegions>,
}
pub struct WindFlow { pub direction: Vec3, pub speed_m_s: f32, pub salt: u64, pub travel_s: f64 }
pub struct WindRegions { pub origin_x_m: f64, pub origin_z_m: f64, pub cell_m: f64,
    pub width: u32, pub height: u32, pub factors: Vec<(f32, f32)> }
impl WindField { pub fn frame(&self, t_game_s: f64) -> WindFrame; }

// euc_env_render
pub const WIND_PASS: &str = "env.wind";
impl EnvironmentHandle {
    /// The followed volume is evaluated on the GPU (the default) or on the CPU.
    pub fn set_wind_on_gpu(&self, on: bool);
    pub fn wind_on_gpu(&self) -> bool;
}
```

**Steps.**
1. `WindField::frame`: the epoch draws, the turn's smoothstep weight, the keys, the boost and
   the region factors `sample` uses, read once a frame.
2. The shader, one invocation a texel: the region factors by the same bilinear blend, the
   height profile from a storage buffer, and both flows' gusts and turbulence by the same
   SplitMix64 lattice hash with 64-bit arithmetic on pairs of `u32`. Lattice coordinates are
   split on the CPU in `f64` into an integer base (for the volume's corner) and a fraction, so
   a world far from the origin and a wind that has travelled hundreds of kilometres keep their
   precision.
3. The feature: while following the world's wind on the GPU, prepare writes the frame's
   uniform and buffers and `env.wind` writes the texture before anything reads it; the CPU
   rebuild no longer runs. `wind_bounds` is unchanged.

**Tests.** `euc_weather`: the frame's flows and keys reproduce `sample` (a CPU evaluation of a
frame equals `sample` bit for bit for a steady and a following field, in and out of a turn).
`tests/gpu.rs` (lavapipe): `the_gpu_wind_matches_the_cpu_volume` (a following field with a front,
far from the origin, at a time in a turn: every texel within 1e-3 m/s plus 1e-3 relative of
`WindVolume::rebuild`, and the gust within 1e-3); the ENV-12 test still passes on the CPU path.

**Settings.** None.

**Done when.** `cargo test -p euc_env_render -p euc_weather`; `cargo run -p xtask -- ci`.

**Review.** `sample` keeps its bits; `euc_weather` gains no render type. The GPU volume is the
CPU volume within the stated bound (module rule 3).

**Spec.** [environment.md](../../modules/rendering/environment.md) (What to build 16).

**Built.** As above: `WindField::frame`, `sample_in`, `WindFrame`, `WindFlow` and
`WindRegions` in `euc_weather`; `src/wind_gpu.rs` (`env.wind`, `WIND_PASS`),
`WindTexture::storage`, and `EnvironmentHandle::set_wind_on_gpu`, `wind_on_gpu` and
`gpu_wind_frames` in `euc_env_render`. Provisional on: ENV-12 (review). Choices made here:
- **On the GPU by default** while following the world's wind; `set_wind_on_gpu(false)` keeps
  ENV-12's CPU rebuild, bit for bit. A volume given to `set_wind` is still uploaded as before.
- **`euc_weather` hands over plain data**, not shader code: `frame` reads the epoch draws, the
  turn, the keys, the boost and the region factors once; `sample` is unchanged, and
  `sample_in` (which evaluates a frame on the CPU with the same `flow`) is held equal to it bit
  for bit. That also gives WTHR-13 a way to share the draws across a batch. No render type
  entered `euc_weather`.
- **64-bit hashing on pairs of `u32`**, the same SplitMix64 finaliser and constants.
- **Exact integer parts for the lattice**: the volume corner's gust lattice coordinate is split
  in `f64` on the CPU; the travelled part (`direction · speed · travel_s / scale`, up to about
  10⁵ cells after an epoch) by an exact two-product (`fma`) and a split on the GPU; turbulence
  scales that again the same way. Only small fractions are ever rounded to `f32`.
- **Dispatched in prepare** on its own submission, before the frame's graph, since the wind
  texture is not per view and its readers (VFX, foliage) read it like an uploaded texture.

Tests: `euc_weather` `a_frame_evaluates_to_the_same_bits_as_sample` (steady and following,
inside and outside the turn, near and 90 km from the origin); `euc_env_render`
`the_gpu_wind_matches_the_cpu_volume` (lavapipe: a field following a storm front 90 km from the
origin in the turn between epochs, worst texel 4.6e-4 relative to `1 + |v|`, and a steady
field three game years in, 1e-6; the bound is 1e-3); ENV-12's test runs on the CPU path, still
bit for bit.

Still open:
- `env_wind()` for shaders (foliage reads the texture) waits for its readers.
- (Carried to VER-23, batch37-ruling.md P1; the pass time carried to VER-20, batch37-ruling.md P2.) Person check: a run on real GPU hardware, and the pass's GPU time at 128 × 16 × 128 (not
  measured: lavapipe only). The CPU frame cost is now `frame` plus three small buffer writes.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 4; record `reviews/done-sweep/ENV-13.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`. Carried to VER-23 and VER-20: see its Person-check lines.

### ENV-27 A gradient for the analytic sky

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** Filed from a game's engine request (a golden-hour look). The analytic sky's shape was
fixed: the `sky_rgb` ramp, whiter toward the horizon, a tight glow (`((cos + 1) / 2)^32`). A
game could tint it by `SkyBrightness::Hemispheres` but not draw a sunset band. Add an optional
art-directed gradient: zenith, horizon away from the sun, horizon toward the sun blended by
azimuth, a falloff for the band's height, and a glow of chosen width, on the CPU reference and
in the WGSL alike, with `None` unchanged.

**Tests.** `euc_env_render` unit tests `without_a_gradient_the_sky_is_unchanged` (bit-equal with
the old shape written out), `a_gradient_draws_a_sunset_band_toward_the_sun` (sun 5° up: the
band toward the sun has `r/b` over 3 times the zenith's, the horizon away from it has the
`horizon` hue, hemisphere brightness still matches its targets, fog in-scatter is warmer toward
the sun, broken values stay finite, and the band and glow exponents are kept at 1e-3 or more); GPU `a_gradient_sky_matches_the_cpu_model` (worst 1%) and
the golden `sky_sunset_gradient` in `sunset_and_haze_goldens`.

**Spec.** [environment.md](../../modules/rendering/environment.md) (Implementation status).

**Built.** `SkyGradient { zenith, horizon, horizon_sun, sun_side_power, falloff, glow,
glow_power }` (`Default` is a plain clear-day ramp; the tests and golden use their own dusk
colours, and a game sets its own) and `AnalyticSky::gradient: Option<SkyGradient>`,
default `None`. With it the shape is `mix(zenith, mix(horizon, horizon_sun, side), weight)`,
`side = ((dot(flat_dir, flat_sun) + 1) / 2)^sun_side_power`, `weight = (1 - max(d.y, 0))^falloff`;
the ground below the horizon is that horizon colour times `ground_albedo`. One change from the
request: the glow takes the `horizon_sun` colour (times the sun's) rather than the zenith's
luma, so a strong glow reads as warm haze, not a white blob. `EnvParams` grows from 96 to 160
bytes (the gradient and ENV-28's fog terms); the atmosphere sky ignores the gradient.

Still open:
- Person check (delegated, Decision Maker, 2026-12-08): the sunset golden: approved on inspection, reviews/done-sweep/batch37-ruling.md Q2; the real-GPU run is carried to VER-23 (P1). Was: the sunset golden's look, and a run on real GPU hardware (lavapipe only).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 8; record `reviews/done-sweep/ENV-27.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`. Carried to VER-23: see its Person-check lines.

### ENV-28 Camera-relative height fog and distance haze

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** Filed from a game's engine request. `HeightFog`'s height is a world altitude, so haze
tuned for a plain thins over ranges and thickens in basins. Add a reference (`World` as today,
or `Camera`: the layer's height measured from the eye) and a distance-only haze term that
starts at a distance, both in the analytic fog on the CPU and the GPU (the analytic and the
atmosphere sky passes share `fog_depth`).

**Tests.** Unit `camera_fog_is_the_same_at_every_eye_height` (and `World` unchanged against
`fog_amount_ray`), `distance_fog_starts_at_its_distance`, `distance_haze_fades_out_up_the_sky`
(the zenith under default haze equals the clear sky); GPU
`camera_fog_and_distance_haze_match_the_cpu_model` (within 0.01 of `FogSettings::amount`, the far
wall alike from 5 m and 120 m), `distance_haze_over_the_sky_spares_the_zenith` (the sky within 2%
of `composite`, the zenith within 3% of the clear sky) and the goldens `fog_haze_eye2` and
`fog_haze_eye60`.

**Spec.** [environment.md](../../modules/rendering/environment.md) (Implementation status).

**Built.** `FogSettings::reference: FogReference` (`World`, default, or `Camera`: the
layer is at `eye_y + height_fog.height`) and `FogSettings::distance: Option<DistanceFog
{ start_m, density, sky_fade_deg }>` (`Default`: from 200 m at 0.0005 per metre, fading over the
sky by 15°), whose optical depth `density * max(d - start_m, 0)` adds to the height fog's and
takes the same in-scatter colour, so it follows the sky's horizon (and ENV-27's gradient). The
haze is not limited by `r.env.fog_far_m`. Over the sky it is the haze at `sky_distance_m` faded
by elevation with a smoothstep to none at `sky_fade_deg`, so it pales the horizon and leaves the
zenith alone (`DistanceFog::sky_optical_depth`, `FogSettings::sky_optical_depth`). `FogSettings::height_fog_at`, `optical_depth` and `amount` are the CPU references;
`composite` uses them. The competitive cap applies to the haze's density too. A change from the
request: no `color_from_sky` flag, since all analytic fog already takes the horizon sky's colour,
and the camera offset is the layer's `height` (negative puts it below the eye) rather than a
second field. The froxel fog (`FogMedia`) is unchanged and does not draw the distance haze.

Still open:
- The analytic fog and the haze run before translucent surfaces are drawn, so they do not fog a
  translucent surface or what is seen through one (as before this WP).
- The froxel fog drops the distance haze; a game using volumetric fog gets none.
- Person check (delegated, Decision Maker, 2026-12-08): the haze goldens: approved on inspection, reviews/done-sweep/batch37-ruling.md Q2; the real-GPU run is carried to VER-23 (P1). Was: the haze goldens' look, and a run on real GPU hardware.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 9; record `reviews/done-sweep/ENV-28.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`. Carried to VER-23: see its Person-check lines.

### ENV-29 Turning fog off frees every view's fog resources

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | ENV-05 | done |

**Goal.** Filed by the ENV-05 done ruling (`reviews/done-sweep/batch27-ruling-A.md`; `reviews/done-sweep/retro-ENV-05.md` S1). When `fog_media` is `None`,
`EnvironmentFeature::prepare` calls `self.fog_views.clear()`, which drops each `FogView`'s `lit` and
`integrated` 3D textures and its `uniform`, `forward`, `media_acc` and `smoke` buffers without
destroying them (RHI handles need an explicit destroy). At 1440p that is about 15 MB a view on every
switch. A view id that stops being drawn also keeps its `FogView` forever. Add one
`destroy_fog_view` helper, used by the grid-resize path and the off path, and called for view ids
absent from a frame.

**Tests.** Toggle the media off and on N times on lavapipe; the device's live texture and buffer
counts return to their starting values.

**Spec.** [environment.md](../../modules/rendering/environment.md) (fog), ENV-05.

**Built (review).** `FogView::destroy(device)` destroys the view's `lit` and `integrated` volumes and its `uniform`, `forward`, `media_acc` and smoke buffers. The grid-resize path uses it. After the fog is prepared each frame, it runs for every view when the media is off, and for each view id absent from `PrepareContext::views`; that view's `FogOutputs` entry goes too. The list of ids is collected only when there is one to free. Test: `fog_off_and_an_undrawn_view_free_their_fog` (`tests/fog.rs`, lavapipe). After the first on and off, four more toggles return the device's live textures and buffers to the same on and off counts. Off frees 2 textures and 4 buffers a view. Two views then one frees the second view's fog, and repeating that three times does not grow the device. With the fix reverted, the off assertion fails. Without the absent-view part, the two-view assertion fails. Seen while testing, not in scope: the second view also leaves 5 textures and 2 buffers of the renderer's and other features' own per-view state once it stops being drawn. That is filed as REND-46.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch34-ruling.md` row 10, reviewed in `reviews/p4m-b19-pr896-review.md` (the per-view leak filed as REND-46); record `reviews/done-sweep/ENV-29.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b34.log` (the standing rule, condition 2). Every dependency is `done`.

### ENV-30 Water queries under their hard limits

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | ENV-20, VER-20 | todo |

**Goal.** Filed by the ENV-20 done ruling (`reviews/done-sweep/batch36-ruling-b.md`, B5, F1), which moved ENV-20's unmet budget here. `bench_water_sample` ≤ 150 ns and `bench_water_batch` ≤ 4 µs at 12 waves on the reference runner, with targets of 80 ns and 2 µs. ENV-20's bound and bit-identity tests stay unchanged. At 356e91b5 on the 4-vCPU container they measured 333.07 ns and 10.30 µs (`ci-logs/sweep2/extra-b36.log` L560, L557). Routes, from ENV-20's Still open:
- a per-target x86-64-v3 build of the kernel, if the build module allows it;
- the rotation pass for the third Newton step, with its bound restated;
- a documented wave-count budget for games;
- ENV-33's cascade carrying the wind sea.

**Done when.** VER-20's run of ENV-02's water line, recorded, under the hard limits, or a person's ruling on the budget rows.

**Ruling (delegated, Decision Maker, 2026-12-17).** Keep the budget rows; do not restate them
from a shared-container number. ENV-30 stays open, moves to P4m and depends on VER-20's reference-runner run,
which picks the next step: if the sample is over, the rotation pass for the third Newton step
with its bound restated (measured, not widened to pass); if the batch is over on an x86-64-v3
build (BUILD-47), the wind sea moves to ENV-33's cascade; only if both still miss does a person
restate the rows. Runtime dispatch is out (it needs `unsafe`). Done now: the 12-wave budget in
the module spec and in `docs/guide/water.md`, and `bench_water_batch_by_waves` (printed, not
recorded) at 6, 12 and 24 waves: 6.29, 7.87 and 12.59 µs a 64-point batch here (4-vCPU container
under load; the 12-wave batch 7.86 µs and the sample 200 ns in the same run).

**Spec.** [environment.md](../../modules/rendering/environment.md), ENV-20.

### ENV-32 Ocean detail cascades and foam

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | ENV-07, ENV-33, ENV-40 | review |

**Scope.** In-house Stockham compute FFT, 256², tiles of 250 m, 37 m and 5 m, for waves shorter than the
Gerstner and ENV-33 sea carries, so none is drawn twice. Clamped to 0.15 m in total. Drawn only: a test
holds `WaterQuery`'s bits with it on and off. Foam where the Jacobian folds. Within 8 storage buffers
a stage. Makes `r.env.ocean_cascades` live and
draws the `ocean_cascades` debug view. Gates: the GPU transform against a direct DFT on the CPU,
relative error at most 1e-5 RMS; Parseval; height never past the clamp. Re-blesses only ENV-07's
three goldens, each a Person check. Timing: VER-20.
**Spec.** What to build 6; Budgets "Ocean FFT". Decisions: `reviews/p5/env07-ruling.md` D9, D11. Binding additions: `reviews/p5/env35-42-ruling.md`, item 7.
**Built (review).** Whole: it was not split, so no new id.
- `ocean_detail.rs`: three layers of 256 by 256 from the wind the queried waves were drawn from (`OceanWaveState::wind_sea`, new; a game's own list of waves has none and gets no detail). Each wave's turns are a whole number in 1,024 s, so phases are exact in 32-bit arithmetic however long a world has run. `env.ocean_detail` runs once a frame whatever the views: a dispatch of rows and one of columns, each a radix-4 transform of 4 steps in workgroup memory in place of the ruling's eight passes over a storage buffer (one storage buffer, half of it unused rows left out), then 7 mips. It does not run while the time stands still.
- What a pixel cannot show of the slope goes to its roughness from a table by mip that the spectrum gives. The sampler takes 8 samples along a stretched pixel. Where a sea turns into another, amplitudes are mixed wave by wave.
- `ocean_foam.rs`: foam where the layers fold, white by the Jacobian from 0.6 to 0.2 as ruled. **The folds are scaled first.** Measured, the layers alone whiten 0.0015%, 0.016% and 0.06% of a sea in 5, 10 and 20 m/s of wind; ships see 0.09%, 1% and 10% (Monahan and O'Muircheartaigh 1980). So the gain is set, a sea at a time, for that share, up to 25%. What of the folds is finer than a texel or pixel adds its expected share, so the fresh folds of a far sea are as white as a near one's. A map of 512 squared, 0.4 m a texel, about each view's eye keeps the foam while it dries (4 s); past it, fading out from about 80 to 100 m off, foam is only where the folds are now. The scaling is a departure the Decision Maker confirmed (addendum of 2026-12-29).
- Rivers that fall into the sea whiten it as they do a lake.
- An eye over the sea never sees the water's underside at a crest's edge, which was a dark pixel here and there.
- `r.env.ocean_cascades` takes 0 too, which draws ENV-33's and ENV-07's sea; the `ocean_cascades` debug view shows each layer's slope in a colour.

**Tests as built.** `no_wave_is_drawn_twice`; `the_transform_is_the_sum_of_its_waves` (against a direct sum in `f64`, relative rms at most 9.1e-7 for height, 2.9e-7 for the rest; energy within 1.1e-6; the mips against the table); `white_is_the_mean_of_the_ramp`, `a_stronger_wind_is_whiter` (0.084%, 1.0% and 16% in 5, 10 and 20 m/s, the last with foam that is still drying; with ENV-33's grid the same in 5 and 10 m/s and 15% in 20), `foam_stays_and_dries`; drawn, `the_finest_waves_are_drawn_only` (0.042 m rms, 0.103 m at most; no query changes a bit; 0 layers draws the bits of a sea without any), `a_gale_whitens_the_sea_and_its_layers_can_be_seen` and `the_sea_is_white_under_a_fall_too`. ENV-07's and ENV-33's tests of the drawn height that bound it to millimetres, and the one 90 km out, draw no layers, as ruled.
- With ENV-33's grid the layers end at the shorter of the grid's 4 cells and the shortest wave the sum keeps: under 12 m/s the sum has waves shorter than the grid holds, and a first build drew those twice. What lies between the two ends is no gap: the sum's own waves carry its energy (second addendum).

**Goldens.** `ocean_noon.png`, `ocean_sunset.png` and `ocean_shore.png`, re-blessed and approved by the Decision Maker (2026-12-29).
**Still open.** Foam in a gale reads as ice floes near the eye: ENV-49. No storm at sea is signed off for its look until then.
**Person checks.** The look in motion goes to VER-23, the timings to VER-20.

### ENV-33 The wind sea's CPU cascade

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-07 | review |

**Scope.** `reviews/p5/env07-ruling.md` D10 in full: the opt-in 64² cascade on the queried surface,
identical bits on every target, the per-tick ring, and the renderer reading the same table. Makes
`r.env.water.cpu_fft_res` live (16, 32, 64, 128 or 256; other values are refused). Corrects the
spec's `rustfft` rows. Gates: forced bit hashes of the table and samples, the same on x86-64 and
wasm32; a cold tick equals a prepared one bit for bit; the drawn-sea test of ENV-07 with the cascade
on; D10's cost rule. Person check: the change to what `WaterQuery` answers when it is on, and
ocean determinism (module "Human review required"), before a game turns it on.
**Spec.** "Water"; Budgets "Server water update"; Evolution path v2. Binding additions: `reviews/p5/env35-42-ruling.md`, item 7; 16 is refused too.
**Built (review).**
- `euc_env_water/src/cascade.rs`: `OceanSettings::cascade: Option<OceanCascade { res }>`, `None` by default and then the bits are the old ones. 32, 64, 128 or 256 cells over a 250 m tile carry the waves from 4 cells to 62.5 m; the Gerstner waves in that band are left out and the grid has exactly their energy. `WaterWorld::prepare(tick)` fills a ring of 32 ticks; a sample at a tick it does not hold makes the table for that call.
- `OceanWaveState::cascade` is an `Option<CascadeTable { heights, res, reach_m, slope_sq }>`, not the ruling's bare `Option<Arc<[f32]>>`: the renderer needs the size, how high it may go for the drawn extent, and its slope for the far sea's roughness.
- The flow a query gives is the Gerstner waves' alone: the grid is heights, and nothing moves sideways.
- The renderer uploads the table as an `R32Float` texture (one a sea, two while a sea changes) and reads it with the query's 16 weights. Its waves fade together, as the shortest of them would, where the drawn grid is too coarse for them; from there on, about 200 m from an eye at a boat's height, they are roughness.
- `r.env.water.cpu_fft_res` is live: the game reads it once and passes it (`settings::water_fft_res`). 16 is refused.

**Tests as built.** Library: `the_seas_bits_are_the_same_everywhere` (a pinned hash of tables and samples, on the host and in `xtask wasm-test`'s required list) and the transform's own. `tests/water.rs`: none gives the old bits, a cold tick equals a prepared one, the energy (0.997 to 1.002 of what it replaces; the hold takes at most 0.17%), what is refused, blends and batches. Renderer: `the_shader_reads_the_queried_grid` (height within 1.7e-5 m, normal within 9.4e-6, also from a grid of 64 to one of 256) and `the_drawn_grid_is_the_queried_grid` (drawn depth against the query: 99% within 1.5 mm, 5.1 mm at most). The sea's goldens did not move.
**Measured** (shared container, `a_cascade_costs_no_more_than_its_waves`): twelve waves 200 ns a sample and 7.6 µs a hull of 64 points; four waves and the grid 188 ns and 5.9 µs; a tick's table 0.031 ms.
**Person checks.** As in the scope: what a query answers with it on, and its determinism, before a game turns it on; the look goes to VER-23.

### ENV-34 Rain occlusion map

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-09 | review |

**Scope.** `reviews/p5/env09-ruling.md` D10 in full. Gates: `rain_covered` agrees with a CPU ray cast up
through box scenes everywhere but within one texel (0.125 m) of an edge; a roof's top is wet and the
floor under it is not covered-wet; no extra view and no texture in dry weather, and the dry frame keeps its
bits; moving the eye 31 m draws no new map, 33 m draws one; a reader with no publisher builds. Memory is
16 MB while it rains, reported. Re-blesses at most ENV-09's `city_rain.png` and `city_snow.png` (roof
tops), each a Person check.
**Spec.** "Weather on surfaces" (2k, 256 m, on demand); [vfx.md](../../modules/rendering/vfx.md) item 13.

**Built (review).** `euc_renderer/src/rain_occlusion.rs` is the contract: `rain.occlusion`, `rain.params`, `RAIN_OCCLUSION_WGSL`
(`rain_covered`), its CPU twin, `RainMap`, `rain_layout_entries` and `RainReads`. `euc_env_render/src/rain_map.rs` draws and
publishes the map in every view but shadows. The surface pass reads it: under open sky, water and snow are never less
than open ground's at the eye, so a roof is wet over a floor the shelter mask keeps dry. The puddle byte is untouched.
- **While it stays wet, not only while it rains.** The map is kept while the ground at the eye is still wet or white
  and drawn so. Freed with the last drop, every roof would have turned dry at once.
- **Drawn before it is read.** The map's view is the frame's first and its pass runs at `MaterialClassify`, so the surface
  pass and the particles read the map of the frame that draws it (found in review: at `PostOpaque` they read the old one).
- **Past the map's edge** the clipmap stands alone, so a floor its shelter mask keeps dry does not turn wet 128 m off.
- **A second is a real one.** The world's clock runs with the game's time scale taken out; without a `WorldClock`
  only moving 32 m, up and down included, draws a new map.
- No golden moved: the street's shelter mask takes its roofs' puddles and not their water.
- Counters: `env.rain_maps`, and `env.rain_map_bytes`, 16 MB while there is a map. The frame that draws one takes 16 MB
  more for its depth.

**Limits.** Only what casts a shadow covers. The map sees 512 m over and under the eye, and nothing past 128 m to a side is
covered. A steep face stands up to two texels of its slope low, as in any shadow view. What moves leaves its
cover behind for up to a second.

**Tests.** `tests/rain_map.rs`: `what_is_covered_is_what_a_ray_up_meets` (about 124,000 points at the origin and 109 km out,
none wrong but within a texel of an edge or 0.75 m of a surface), `a_map_is_drawn_when_the_eye_moves_and_once_a_second`,
`a_new_map_is_read_in_the_frame_that_draws_it`, `a_roof_is_wet_over_a_dry_floor`, `dry_weather_keeps_its_bits`. In `tests/wetness.rs`, `forgotten_views_free_the_wetness_targets`
settles once more before it counts, as the map's depth stays in the graph's pool for eight frames.

Still open: the map's draw time in a full city is VER-20's.

### ENV-35 What each surface takes of the weather

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-34 | review |

**Goal.** A material, a terrain layer and a shading model say how much water, puddle and snow they take, and nothing shows a puddle or snow it should not:
no mirrors on grass, no white shoulders. A game that says nothing gets better pictures with no work.

**Read first.** This ruling, item 2; `env09-ruling.md` D7 to D9; `fog_share.rs` (ENV-45, the pattern); `wetness_gpu.rs`; `surface_weather.rs`; `deferred.rs`'s model word;
`terrain-foliage.md` Interface requests.

**Change.**
- `euc_renderer`: `scene.rs` (`MaterialWeather`, `GpuScene::set_material_weather(MaterialId, MaterialWeather)`, `material_weather(MaterialId)`, `FLAG_MOVES`), `shading_model.rs`
  (`ModelWeather`, `ShadingModelTable::weather_wgsl()` beside `metallic_wgsl()`), `surface_weather.rs` (a `takes` argument: `EnvSurfaceTakes { porosity, water, puddles, snow }`,
  and its CPU twin), `deferred.rs` (the parameter's meaning for id 0).
- `euc_env_render/wetness_gpu.rs`: the pass binds `gbuffer.ids` and the scene group as `fog_share.rs` does, and no longer discards other models. `feature.rs`: `Read` of `gbuffer.ids`.
  The pipeline is keyed by `ShadingModelTable::generation` too.
- `euc_materials`: `Material::weather`, `MaterialInstance::weather`, `PbrMaterialData::weather`, applied where `fog` is. Foliage's `gb_model_word` writes parameter 64. `leaf.rs` and
  the constructors in `euc_char_render` (`sheen`, `skin`, `eye`, `teeth`) give their `ModelWeather`. `euc_geometry/impostor.rs` writes the word with parameter 64.
- `euc_terrain_render`: two bits a layer in `LayerTable`'s third row; the shares gathered while layers blend and written after the G-buffer; in the virtual texture path the composed normal
  page's alpha holds the share that takes water and the ORM page's the share that takes snow. Both write 1 today, so an unmarked terrain's pages keep their bytes.
- `euc_char_render/crowd.rs`: `FLAG_MOVES`.

**Steps.** 1. The word, the flag bits and the twins, with their tests. 2. The pass on ids. 3. Models. 4. Terrain, direct then virtual. 5. Foliage, impostors, crowd. 6. Docs.

**Tests** (`tests/wetness.rs` unless said; "the usual tolerance" is the one `every_kind_of_surface_gets_wet` holds the pass to its twin with).
- `material_weather_packs`: all 15 porosities, `None` and every mix of the other fields come back; the porosity within 1/28 (half a step). Flags 0 to 11 are untouched.
- `a_default_world_keeps_env34s_bits`: boxes, terrain, a proxy and a graph material at default, wet, puddled and snowy, against the pass with `takes` forced to all: equal bits.
- `a_dry_world_draws_the_same_bits`: unedited.
- `a_material_says_what_it_takes`: porosity 0, 0.5 and 1 at roughness 0.9, soaked: albedo and roughness as the twin, usual tolerance. `wets: false` keeps its bits.
- `terrain_layers_refuse_water_and_snow`: two layers, one refusing each: at weights 0, 0.5 and 1 the share is within 1/14 (half a seventh) plus the usual tolerance; the virtual path within
  1/7 of the direct one.
- `what_moves_takes_no_puddle_and_no_snow`: a skinned box and a crowd member under full puddle and 0.2 m of snow: normal's stored bits unchanged, albedo as the wet film alone; with
  `Some(true)` they are as a box's.
- `grass_and_treetops_are_no_mirrors`: foliage and an impostor over a full puddle texel: no pixel's roughness under 0.1. Without the bit the test must fail.
- `each_model_says_what_it_takes`: skin, cloth, leaf, eye and one game model: the twin, usual tolerance; `normal.w` and the word keep their bits; eye and the game model keep all bits.
- `skin_and_sky_are_left_alone` becomes `eyes_and_sky_are_left_alone`. This ruling allows that edit.
- Hash pins: only `standard.foliage`'s may move. Terrain's cooked pipelines are cooked again once.

**Goldens.** `city_rain.png` and `city_snow.png` must not move (boxes, default materials). Terrain, foliage and character goldens are dry and must not move. No new golden.
**Settings.** None. **Docs.** Spec: What to build 12, "Weather on surfaces", Limits (drop translucents and "other models stay dry"); terrain-foliage's Interface request met; the
`weather` row beside `fog` in `docs/guide/lighting-3d.md`; status and `progress.md`.
**Done when.** The tests; `cargo test -p` for each crate touched; `web-storage` (targets rewritten by its tool only); the affected gate.
**Review.** To VER-23: grass, a crowd and a face in rain and in snow. To VER-20: the pass's time, which now reads two more bindings a pixel.
**The implementer must not** widen or add a target, add a material graph output, touch a translucent module, or let the pass write occlusion, emissive, ids, motion or depth.
**Built (review).**
- As the Change says. Porosity given by a material is still nothing on metal. A material's nine bits are put in at upload and are
  not part of `material_flags`, so setting them remakes no draw table.
- A pixel whose surface refuses what lies there is discarded, so it keeps its bits. A model that stays dry is discarded before
  anything else is read.
- `mat_terrain_gbuffer` is unchanged: `euc_terrain_render` gathers the refused shares beside the blend and writes the word after it.
- **Cooked pipelines.** The standard foliage module changed, so its pipelines are cooked again: its model word says that no puddle lies
  on it. The other eleven standard modules hash as before.
- `FLAG_MOVES` shows in `GpuScene::flags`, so three assertions of a crowd member's exact flags in `euc_char_render`'s `crowds.rs` and
  `ecs.rs` name it too.

**Tests as built.** `euc_renderer`: `material_weather_packs`, `the_wgsl_matches_the_twin` (now with every source of `takes`),
`a_refused_share_comes_back_within_half_a_seventh`, `a_surface_keeps_what_it_refuses`. `euc_env_render` `tests/wetness.rs`: those named above,
`a_default_world_keeps_env34s_bits` as `what_a_default_material_takes_is_all_of_it`, on a plain and a graph material (terrain and the other kinds are held by `every_kind_of_surface_gets_wet`). The virtual path is
`composed_pages_hold_what_the_layers_refuse` in `euc_terrain_render`'s `tests/vt.rs`; the material's way to the scene
`a_materials_weather_reaches_the_scene_and_an_instance_overrides_it` in `euc_materials`.

**Ruling.** `reviews/p5/env35-42-ruling.md`, item 2.
**Spec.** [environment.md](../../modules/rendering/environment.md), "Water" and "Weather on surfaces".

### ENV-36 No line where a shelving bed is seen low

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | ENV-07 | review |

**Scope.** Filed by `reviews/p5/rendering-batch-signoffs.md` 8a. In `ocean_through`'s tries, a plane is no
longer refused for being further than its own bed pixel; the check that the bed is seen where the plane puts
it stays. Gates: a calm sea over a bed falling 1 in 8 to 14 m, seen from 9 m up, has a water path within 10%
of the exact one at every pixel from 20 to 150 m; ENV-07's other tests pass unedited. Re-blesses
`ocean_shore.png` only, a new check.
From `reviews/p5/env08-ruling.md`: if no try lands, the path is held to the straight distance. Gates also:
ponds of 60 m (sides 1 in 4, 3 m deep) and 200 m (1 in 3, 6 m), seen from 1.7 m up, within 10% of the exact
path at every pixel over at least 10 cm of water in a view 720 rows high (at 128 rows there are too few
pixels to find a far bed's plane).
**Spec.** [environment.md](../../modules/rendering/environment.md), "Water".

**Built (review).** `ocean_through`, `ocean_reach` and `ocean_pixel` in `ocean_gpu.rs`. A plane further than
its own bed pixel is no longer refused, and if no try lands the path is at most the straight distance.
Without the limit alone the gates still failed (31% of the pixels of the 200 m pond, 833 pixels of the 60 m
one), for reasons a model of one column of the picture does not show, so three things more changed:
- **The check is made along the look through the pixel that is read.** It compared the bed there with the
  exact point, and a pixel that sees a bed at 4 degrees covers metres of it, so right planes were refused.
  Now it asks where that pixel's own look meets the plane, and holds it to a tenth of the path instead of a
  quarter.
- **A point past the view's edge.** Near the bottom and the sides the bent look meets the bed outside the
  picture. The bed at the nearest edge pixel is used there, and it may only shorten the path.
- **The next try goes where the refused plane is**, when that is nearer than the last guess, and otherwise
  half as far as before. A second slope that cuts the first one off is found this way.

There are still at most three tries, and no new texel read in a try. No other water shading changed.

Measured on lavapipe, before and after (every pixel within 10%):

| Gate | Pixels | Over 10% before | Worst before | Over 10% now | Worst now |
|---|---|---|---|---|---|
| Shore, 9 m up, 160 rows, 20 to 150 m | 21,792 | 824 | 61% at 94 m | 0 | 0.55% |
| Shore, 720 rows | 441,966 | 14,007 | 37% at 82 m | 0 | 0.38% |
| Pond of 60 m, 1.7 m up, 720 rows | 483,462 | 51,598 | 109% | 0 | 4.4% |
| Pond of 200 m, 1.7 m up, 720 rows | 467,426 | 197,504 | 236% | 0 | 0.95% |

The tests read the path from the colour: a bed of one brightness under water that only absorbs. The ponds
are square, and the eye is over the middle of one shore, looking across. The distance is from the eye.
`water_with_no_bed_to_find_is_no_longer_than_the_straight_way` holds the last fallback: on a post in
bottomless water the path is the bent one on its face, and the straight one below, both within 2%.

`ocean_shore.png` is re-blessed (FLIP mean 0.0071 from the old one). The step from green to blue across the
far water is now a gradual change over the same five rows. The sides of the three rocks under water are one
to three rows shorter and bluer at the foot, as their faces are now seen bent too. The rest is unchanged,
and `ocean_noon.png` and `ocean_sunset.png` pass at FLIP mean 0.

Ran: every test of `euc_env_render`; clippy with `-D warnings`; `cargo fmt --all --check`; `check-plan`,
`check-settings`, `check-deps` and `check-code-pins`. The full `xtask ci` and `web-storage` have not run, nor
has anything on a real GPU.

Still open:
- Person check: (Delegated, Decision Maker, 2026-12-23: met, reviews/p5/env08-signoffs.md 1.) Approve the new `ocean_shore.png`.
- Person check: (Delegated, Decision Maker, 2026-12-23: carried to VER-23 and VER-20.) The sea on a real GPU and its shading time.
- ENV-38 replaced this search with one along the look's track, and its **Built** note has the gates' new
  numbers. What follows was measured before that.
- The bed is only known where the picture shows it, so other views than the gates' can still miss. In the
  200 m pond with the eye turned 35 degrees along the shore, 9% of the water's pixels, in one lower corner,
  take the floor's path (up to 8.3 m for 2.7 m), as the near side they should meet is out of the picture. A
  line can show where that corner begins. It was 26% before. From 6 m up the lowest 50 rows are up to 28%
  long. Two more views of that pond keep 2 stray pixels each. A 60 m pond has none over 10% in seven other
  views, 5.7% off at worst. These views are not tests.

### ENV-37 A water level the game can move

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | ENV-02 | review |

**Goal.** A game raises or lowers a lake, pool or river while playing, and every
machine agrees at each tick.

**Read first.** `reviews/p5/env08-ruling.md` D3, D4; `euc_env_water/src/{lib,body,world}.rs`; module spec "Water", Human review required.

**Change.** Those files and `tests/water.rs` (new tests only); docs.

**API.**
```rust
// One move: straight from `from_m` at `from_tick` to `to_m` at `to_tick`, held until the next key begins.
pub struct RiseKey { pub from_tick: u64, pub from_m: f64, pub to_tick: u64, pub to_m: f64 }
impl WaterBody { pub fn lake(outline: Vec<[f64; 2]>, level_m: f64, depth_m: f32) -> Self; pub fn pool(..same..) -> Self; }
impl WaterWorld {
    // From the rise at `at_tick`, straight to `rise_m` over `over_ticks` (0: at once). Later keys go.
    pub fn set_rise(&mut self, id: WaterBodyId, rise_m: f64, at_tick: u64, over_ticks: u32) -> Result<(), WaterError>;
    pub fn set_level(..the same, level_m..);                          // to a world height; lakes and pools
    pub fn rise_m(&self, id: WaterBodyId, tick: u64, alpha: f64) -> Option<f64>;
    pub fn rise_keys(&self, id: WaterBodyId) -> &[RiseKey];           // for saves and late joiners
    pub fn set_rise_keys(&mut self, id: WaterBodyId, keys: &[RiseKey]) -> Result<(), WaterError>;
}
// WaterError gains UnknownBody(id), CannotMove(id) (the ocean; a river's `set_level`), BadRise.
```

**Steps.** Keys and `rise_m`; the hit and bounds; tests; docs.

**Tests.** Every existing test and bench unedited, and:
- `an_unmoved_body_gives_the_same_bits`, also after moving away and back to a rise of 0.
- `a_level_moves_in_a_straight_line`: each tick is the formula's bits; the last tick is the target within 1e-12 m; `alpha` equals the
  mix of the two ticks within 1e-12 m and is clamped; `flow_mps.y` is rise over time.
- `a_rollback_reads_what_it_read`: `set_rise` every tick for 1,000 ticks; the last 64 ticks re-read, then replayed with the same calls,
  give the same bits, by `sample` and `sample_batch`.
- `a_late_joiner_agrees`: a second world given `rise_keys` answers every kept tick alike.
- `a_drained_body_is_dry`, and a falling river narrows to where its authored depth exceeds the fall. `has_water` is never false where a
  sample at a kept tick finds water. Each refusal: an unknown body, the ocean, a number that is not finite, keys out of order or over
  128.

**Settings.** None. **Done when.** `cargo test -p euc_env_water`, `xtask ci`; status `review`. **Review.** Person check: the semantics,
met in advance by D4 if its terms hold. The sign-off confirms them.
**Built (review).** As above, with `MAX_RISE_KEYS` (128) and `MAX_RISE_M` (1,000 km, so that no sum
overflows; past it is `BadRise`). `kernel.rs`, `waves.rs`, the ocean's path and both `hit` functions are
unchanged: the rise is applied to the hit, and only for a body that has keys. Choices the text leaves
open:
- **A key carries its own line, not the ruling's (tick, rise) pair.** Review found the pair wrong. Cutting a
  line short and rounding it again changes ticks already read, so the first build wrote those ticks out as
  keys, up to 128 of them, and the limit of 128 then dropped the start of the line. A lake rising 10 m over
  3,600 ticks jumped from 0.556 to 2.706 m at tick 200 when a call was made for tick 1,100. Now a call drops
  the keys from `at_tick` on and adds one. The key before it is untouched, so every earlier tick keeps its
  bits, and 128 keys are 128 calls.
- Each key begins at a later tick than the one before. A move at once at tick T is a key from T to T whose
  `from_m` is the rise at T - 1, and `alpha` is always the mix of two ticks. One case takes two keys: a body
  with no older key moves at once and, at the same tick, moves on over some ticks. The first of the two
  holds the rise from before.
- `flow_mps.y` gains `(rise(tick) - rise(tick - 1)) * tick_hz`. Looking back, a call at T cannot change what
  T - 1 answered. The first tick of a move has no speed yet and its last tick has; a move at once has its
  whole speed for one tick (1 m at 60 Hz is 60 m/s).
- Past 128 keys the oldest goes, and the ticks before the oldest one kept hold the rise it starts from.
- An end past the last `u64` tick is `BadRise`. `remove` drops the rise, as it returns only the body.
- A moved body's bounds go from its authored bed to 1 mm over the highest rise its keys give at any tick.

Measured: a line's ticks are the formula's bits, its last tick is within 1e-12 m of the target and `alpha`
within 1e-12 m of the mix; 1,000 ticks of calls on a lake, river and pool read back over the last 100 and
replay over the last 64 with no bit changed; 1,800 moves cut short at random, also past tick 2^53, change no
bit of the 125 ticks before them. A call 60 to 900 ticks ahead of a line that runs, and cuts of the later
legs of three planned ones, change no bit of any earlier tick (`a_call_far_ahead_keeps_the_line_that_runs`
and `cutting_a_planned_leg_keeps_the_ones_before_it`, which fail on the (tick, rise) keys). With a call
every tick the last 126 ticks read back to the bit. The benches read bodies that never moved, and for those
nothing changes: with the (tick, rise) keys and with these, a 64-point batch took 10.93 and 10.96 us and one
sample 256 and 256 ns, medians of three alternating runs on the shared container, whose single runs were 200
to 283 ns a sample either way. What a moved body's keys add to a query is not measured.

Ran: every test of `euc_env_water`, the existing ones unedited but for the test file's import list; clippy
with `-D warnings` on it; `cargo check --all-targets` of `euc_env_render`, its only direct user;
`cargo fmt --all`; `check-plan`, `check-settings`, `check-deps` and `check-code-pins`. The full `xtask ci`
has not run.

Still open:
- Person check: (Delegated, Decision Maker, 2026-12-23: met, reviews/p5/env08-signoffs.md 2.) The changed `WaterQuery` semantics,
  against the terms of D4.

### ENV-38 Lakes and pools, drawn

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-07, ENV-36, ENV-37 | review |

**Goal.** Every lake and pool in a `WaterWorld` is on screen at
its queried height, with its colour, ripples, the sky and lamps in it, in any 3D game, native or browser.

**Read first.** `reviews/p5/env08-ruling.md` D2, D5 to D11, D14; ENV-07's `Built`; `euc_env_render/src/{ocean,ocean_gpu,feature}.rs`;
`forward_light::twin`; `docs/guide/water.md`.

**Change.** `euc_env_water`: `body.rs`, `world.rs`, `lib.rs` (accessor; the outline becomes an `Arc`). `euc_env_render`: `water.rs`
(look, ripples, triangulation, uniform, CPU twin), `water_gpu.rs` (shared shading, pass), `ocean_gpu.rs` (uses the shared text),
`feature.rs` (short hooks), `lib.rs`, `tests/water.rs`, two goldens; `web-storage-targets.ron` by its tool. Nothing in `euc_renderer`,
`euc_lighting` or `euc_client`.

**API.**
```rust
// euc_env_water
pub struct StillSurface { pub id: WaterBodyId, pub kind: WaterBodyKind, pub priority: i16,
    pub outline: Arc<[[f64; 2]]>, pub level_m: f64 }
impl WaterWorld { pub fn still_surfaces(&self, tick: u64, alpha: f64) -> impl Iterator<Item = StillSurface> + '_ }
// euc_env_render
pub struct Ripples { pub slope: f32 /* rms, 0 to 0.2 */, pub length_m: f32 /* longest */, pub toward: Vec2 }
pub struct WaterLook { pub absorption_per_m: [f32; 3], pub scattering_per_m: [f32; 3], pub roughness: f32,
    pub ripples: Ripples, pub sky: f32 /* 0 to 1 */, pub visible: bool }
impl WaterLook { pub fn lake() -> Self; pub fn pool() -> Self; pub fn tinted(color: [f32; 3], clarity_m: f32) -> Self; }
impl EnvironmentHandle {
    pub fn draw_water(&self, water: &WaterWorld, tick: u64, alpha: f64);
    pub fn stop_drawing_water(&self);
    pub fn set_water_look(&self, id: WaterBodyId, look: Option<WaterLook>); // None: its kind's; the sea has its own
    pub fn undrawn_water(&self) -> Vec<(WaterBodyId, &'static str)>;  // and why
}
```
`lake()` is `tinted([0.10, 0.20, 0.16], 4.0)`, ripples 0.05 and 2 m; `pool()` is `tinted([0.15, 0.40, 0.45], 25.0)`,
0.02 and 0.8 m; both roughness 0.05, sky 1. Bad numbers are cleaned as `OceanLook`'s are. An outline that crosses itself is answered but
not drawn, and `undrawn_water` says so. A lake's own reflection fades in over its first 2 cm of water, so the shore is not a hard line.

**Steps.** 1. Shared shading text, the sea's goldens and tests passing before anything else is added. 2. Accessor, triangulation. 3.
Ripples and their twin. 4. The pass, both projections. 5. Sky order and lamps. 6. Goldens, guide.

**Tests.**
- Triangulation, seeded outlines of 3 to 4,096 points, both windings, concave: triangle areas sum to the outline's within 1e-9 of it, no
  vertex is added, all face up. 65,536 points: at most 64 containment tests a point (a count, not a time).
- `the_drawn_lake_is_the_queried_lake`: depth against `WaterQuery` within 60 m, 1e-3 m at most, still, half way through a rise at
  `alpha` 0.5, and at 90 km. Drawn or not agrees with `sample` but within one pixel of the outline.
- `ripples_keep_their_slope`: over 100,000 points the rms slope is the asked one within 2%; kept plus lost variance is the whole within
  1e-4 at any pixel size; shader within 1e-3 of the twin.
- `ripples_do_not_repeat`: `mean cos(k . d)` at most 0.85 for shifts of 4 `L` to 200 m, 5 cm by 1 m apart.
- `the_far_lake_is_still`: beyond 200 m from 1.7 m up, two frames a third of a second apart differ by at most 0.5%.
- ENV-07's Beer-Lambert (2%) and Fresnel (0.002 of the fit) checks on a lake with ripples 0, in both projections. Deep, seen straight
  down and less the reflection, tinted water keeps `C`'s channel ratios within 2%.
- `a_lamp_glints_where_it_should`: dark sky, ripples 0: brightest pixel within 1.5 of the mirror point, pixels within 2% of
  `twin::local`; none past the lamp's range. With ripples 0.05, seen 10 degrees low, the streak is at least twice as long as it is wide.
- Sky: gradient and plain analytic; sky off gives lighting's hemisphere within 2%; a game's cubemap is mirrored; `sky: 0` takes none;
  ENV-07's stale-capture test unedited. The sky-off and cubemap cases on the sea too.
- Two lakes 1 m apart in height, two within 2 cm (no pixel changes winner over 30 frames), 100 bodies draw the nearest 64, an eye below,
  `no_water_draws_the_same_bits`, and every buffer freed by `forget_view`, `remove` and `destroy`.

**Goldens.** Two new: `lake_day.png` (analytic sky, 1.7 m up, a bed cutting the outline) and `lake_lamps.png` (night, three lamps). FLIP
mean 0.01. No existing one is re-blessed. **Settings.** None. **Done when.** Both crates' tests, `cargo check` of the client for wasm32,
`xtask ci`; status `review`.

**Review.** Person checks: the two goldens; `WaterWorld`'s accessor; web storage targets (pair `env.water`, at most 4 storage buffers);
a real GPU (VER-23); shading time (VER-20).

**Built (review).** As above. `water.rs` has the look, the ripples, the triangles, the 2 cm rule and the
uniform; `water_gpu.rs` the text both surfaces share, `env.ocean_copy` and `env.water`; `ocean_gpu.rs` keeps
the sea's surface alone. The GPU tests' rig moved from `tests/ocean.rs` to `tests/common/mod.rs`, and the
sea's test functions are unedited. Where it differs from the text, or the text leaves it open:
- **The search for what lies beneath is new, for the sea too.** ENV-36's tries drew ragged patches and
  lines over an uneven bed seen from 1.7 m up. Now the bent look's track is followed in clip space, where
  the gap to a flat bed falls in a straight line. Four depths are mixed at each sample, but only where they
  lie on one surface, so a thing's edge is never mixed with the bed behind it. At the picture's edge the
  fall over the last twentieth of the picture's height goes on, so what is guessed there meets what is
  found. Where the gap falls three times faster than over a flat bed, the look passes behind something, and
  the bed goes on from before it; without that rule every rock has a bright halo. It takes at most 12
  samples, against 3 tries before; over an even bed it is one or two.
- **A look that leaves the picture also reads along its edge.** Up to six more planes, of four depths each,
  are read farther along the edge, and the nearest one that closes the hollow is kept. That finds the side
  of a pond that is in the picture elsewhere. The guess is held between nothing and the straight way.
- **The colour's place eases off toward the picture's edge.** From two thirds of the way out, the place the
  bed's colour is read from nears the edge without reaching it, on both axes. Before, every look that left
  the picture read its last row, which drew long smears up from it. Now what lies there is stretched, up to
  about three times.
- **A ripple seen square to the look fades too.** Only by the ruling's rule, the few ripples whose crests
  run away from the eye stayed past 200 m, as spokes, and changed a pixel by 0.53% (0.5% allowed). A pixel
  now counts as at least a tenth of its longer side wide.
- **The uniform** is 320 bytes a body, 20,496 in all; the ruling estimated 592 and 37,888.
- **Rivers** are named by `undrawn_water` until ENV-08.
- A drained body, or one out of view, makes no pass. It keeps its triangles, as does a hidden one, until the
  body leaves the world. A new outline is cut when the body is next shown.
- **The 2 cm rule** compares only bodies whose bounds meet, found by a sweep along the axis they are spread
  furthest on, and does nothing while no level moves.

Measured on lavapipe:

| Gate | Allowed | Measured |
|---|---|---|
| Triangles' area; containment tests a point at 65,536 points | 1e-9; 64 | within 1e-9; 18.5 (a noisy shore), 0.7 (a comb), 0.9 (a smooth ring), 5.1 (a smooth ring in a ring), 36.7 (a smooth spiral) |
| The 2 cm rule over 1,024 separate pools: pairs looked at; pairs kept | 64 a pool; none | 15.5 a pool; none |
| Drawn height against the query, still, mid-rise and 90 km out | 1e-3 m | 1.2e-5 m |
| Rms slope; kept plus lost variance; shader against twin | 2%; 1e-4; 1e-3 | 0.3%; within 1e-4; 2.3e-8 |
| Ripples like themselves, 4 `L` to 200 m | 0.85 | 0.821 at 2 m, 0.778 at 0.8 m |
| Two frames a third of a second apart, past 200 m | 0.5% | 0.10% |
| Beer-Lambert, both projections | 2% | 0.09% |
| Reflectance against the fit, 0 and 85 degrees, both projections | 0.002 | 0.0002 |
| Deep tint's channel ratios | 2% | 0.08% |
| Lamp: brightest pixel; against `twin::local`; past its range | 1.5 px; 2%; none | 0.6 px; 0.12%; none |
| Lamp's streak, length over width | 2 | 3.7 |
| Sky: gradient, plain, off, a game's cubemap, no share, half | 2% | 0.4%; the sea's cases 0.4% |
| The shore's fade at 0.5, 1, 1.5 and 2.5 cm deep, share of the reflection | 0.01 | 0.2500, 0.5000, 0.7498, 1.0000 |
| Motion vectors against the camera's move, share of the screen | 1e-4 | 6.1e-5 |
| A bar at the picture's lower edge: rows covered, against without water | 4 times | 21 against 7 (62 before the colour's place eased) |
| Goldens, second run | FLIP 0.01 | 0 |

ENV-36's gates over the new search, every pixel within 10%: the shore 1.13% at worst at 160 rows and 0.47% at
720 (0.55% and 0.38% before), the 60 m pond 1.7% (4.4%), the 200 m pond 3.1% (0.95%). The post's two paths hold
within 2%. `ocean_noon.png` and `ocean_sunset.png` are at FLIP mean 0 and `ocean_shore.png` at 0.0010; none is
re-blessed.

`no_line_shows_where_the_bent_look_leaves_the_view` turns the camera through 13 directions at two heights
over a hollow with an uneven bed. How far off the path is changes by at most 4.7% from a pixel to the next
(6% allowed); with ENV-36's search it was 87%. The path is over 10% wrong at 0.9% of the lower water from
1.7 m up (4.6% before) and at none from 6 m up. That test measures the length of the path only. It does not
judge the colour, which is stretched near the edge.

`a_side_out_of_the_picture_is_still_found` turns the eye 20, 35 and 50 degrees along the shore of the 200 m
pond from 1.7 m up, and 35 degrees from 6 m up: no pixel is over 10% wrong (0.5% allowed), where 14% of
them were at 1.7 m before the planes along the edge.

On the CPU, optimised: the 2 cm rule takes 0.05 ms for 1,000 separate pools and 0.15 ms for 2,000. Cutting
an outline of 16,384 points takes 4 to 23 ms and one of 65,536 points 19 to 113 ms, by its shape, once.

Ran: every test of `euc_env_water`, `euc_env_render` and `euc_client`; the lake's tests again with
`EUC_RHI_WEB_PROFILE=1`; clippy with `-D warnings` on the two changed crates; `cargo check` of the client for
wasm32 as the browser builds it, and of `euc_terrain_render` and `euc_env_render_cook`;
`cargo fmt --all --check`; `check-plan`, `check-settings`, `check-deps`, `check-server` and
`check-code-pins`. After the review's fixes, which touch `euc_env_render` only, its tests ran again, the
lake's with the web profile too, with clippy, format, the checks above and `cargo check` of the crate for
wasm32 and of its three users; the tests of `euc_env_water` and `euc_client` did not. The full `xtask ci` and
`web-storage --update` have not run, nor has anything on a real GPU.

Still open:
- Person check: (Delegated, Decision Maker, 2026-12-23: met, reviews/p5/env08-signoffs.md 3.) Approve `lake_day.png` and `lake_lamps.png`.
- Person check: (Delegated, Decision Maker, 2026-12-23: met, reviews/p5/env08-signoffs.md 4 to 6.) `WaterWorld::still_surfaces` and
  `StillSurface`, the sea's changed search, and the limits near the picture's lower edge.
- Person check: (Delegated, Decision Maker, 2026-12-23: met in advance on the terms of reviews/p5/env08-signoffs.md 7.) The web storage
  targets once `web-storage --update` adds `env.water`.
- Person check: (Delegated, Decision Maker, 2026-12-23: carried to VER-23 and VER-20.) Lakes on a real GPU, and their shading
  time, with the longer search.
- The bed out of the picture is still a guess where the picture shows it nowhere. In the 200 m pond, looking
  straight out from 6 m up, the near side is out of the picture and 9% of the water's pixels are over 10%
  wrong, down to a fifth of the true path at worst.
- Near the lower edge what lies under the water is drawn stretched, so rocks and shadows there bend, and a
  crease in the bed can show as a faint line away from its place. They move as the camera turns. A rock
  about to leave the picture can have a thin bright outline, and faint short streaks on its steep face.
- Beside a thing standing in the water, single pixels along its outline can still be off.

### ENV-39 The shore in the water, and water for phones

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-38 | review |

**Goal.** Lakes mirror the bank, trees and lit windows; a phone gets a cheaper
lake that is still a lake.

**Read first.** `reviews/p5/env08-ruling.md` D8, D14; `settings.md`; `euc_env_render/src/settings.rs`. **Change.** `water_gpu.rs`, `settings.rs`,
`environment.settings.ron`, `feature.rs`, tests, docs.

**Settings.** `r.env.water_quality`, live, Game scope, player row, default `high`, tiers low, medium, high, high:
- `low`: one straight look, no tries, the sun's shadow left out of the scattering, and the copy held to the lakes' screen rectangle (all
  the bed seen through water lies in it). Sky, sixteen ripples and lamps stay.
- `medium`: ENV-38's picture. The key also sets the sea's tries.
- `high`: 24 steps along the reflected ray through the scene and depth copies already bound, then 4 halvings; a hit is within 0.5 m plus
  2% of the distance; fades over the last 10% of the screen and from roughness 0.25 to 0.4; a miss is the sky. Lakes and pools only: the
  sea's look does not change.

**Steps.** The setting; low; the march; golden and docs.

**Tests.** A glowing box on the far bank of still water shows within 1.5 pixels of its mirror place, at Fresnel times its light within
5%; one off screen gives the sky and no NaN. `medium` is ENV-38's frame to the bit. `low` keeps Beer-Lambert (2%) over a flat bed and
the lamp test, and its rectangle changes no water pixel. Every tier parses.

**Goldens.** One new, `lake_far_shore.png`. ENV-38's two are drawn at `medium`, set in the test, and not re-blessed. **Done when.**
Crate tests, `check-settings`, `xtask ci`; status `review`. **Review.** Person checks: the golden; a phone and a real GPU (VER-23,
VER-20).

**Built (review).** `settings.rs` has `WaterQuality` and reads the key; `water_gpu.rs` puts each tier's text together, so a tier
compiles nothing it does not run, and has the march (`WATER_MIRROR_WGSL`); `water.rs` has the lakes' part of the picture
(`screen_part`). ENV-38's functions are moved apart and not edited, but for three calls. How the text maps onto ENV-38, which replaced
the tries by a walk of up to 12 samples along the bent look (`water_through`):
- `low` has its own `water_through`: one read, at the pixel. The colour is what is straight behind it, and the way through is that of the
  bent look to a flat bed at that height. The cascades' shadow is left out. The far shadow map and the probes' stay: they are cheap, and
  keep the day out of a pool under a roof. The sea takes `low` too. While a sea is drawn the copy is whole.
- `medium` is ENV-38's walk, for lakes and the sea. `high` is the same walk and the march, and the sea's text is `medium`'s.

Where it goes past the text, or differs from it:
- **The sides do not fade inside the picture.** A ray off still water runs all but straight up the picture. Fading the last 10% toward
  the sides took the shore out of the water there, and cutting at the side left a wedge of sky. The picture's last column stands in past
  a side instead, and fades out over the next 5% of the width. The top and bottom fade as ruled.
- **More halvings where a step alone misses.** A step can go past the last pixels under a thing's top, so where a ray comes out further
  off than what it was before, 4 halvings look at the top itself. Where it passes behind something, 4 more find where it comes out. If it
  has by then gone further than the scenery it was before, it takes that scenery's light. Before that, slits of bright sky showed in
  the images of trees.
- **What runs away from the eye is one thing.** A deck, a pontoon or a flat roof seen from just over it goes metres further off from
  one pixel to the next. A ray that passes under it does not take that for the next thing (`mirror_runs_on`): the two sides are one
  surface where they are within the 0.5 m plus 2%, or keep their height where a step to another thing would run along the look. The
  first alone was enough for a jetty by the eye and not for a low roof 30 m off. Before that, the water between a jetty and its image
  filled with bars of sunlit plank.
- **A small bright thing is dimmed.** What is over 4 times as bright as the sky mirrored there is held to 4 times what stands about it,
  0.8% of the picture's height off (`mirror_light`). A bulb a few pixels wide left single white pixels in ripples that jumped each
  frame, and `fwd_direct` draws the glint of its lamp. A lit window has itself about it and keeps its light.
- **Rough water spreads the image.** Ripples too fine for a pixel turn the ray up and down by twice their lean. Where that is over a
  pixel, eight places over the spread are read. One place made far water a mirror behind near water that was not. Their pattern is
  another each frame, moved on as `fwd_ign` is, in a view that is jittered, as temporal anti-aliasing and temporal upscalers do. In any
  other view it is fixed on the screen, so it does not crawl.
- **Fog.** The height fog and the haze between the water and the thing dim it toward the mirrored sky.
- The uniform's spare word holds the scene origin's height, for the fog. No binding, buffer or pass is new.

Measured on lavapipe:

| Gate | Allowed | Measured |
|---|---|---|
| The box's image from its place: perspective, by the picture's side, parallel | 1.5 px | 1.04, 0.50, 0.84 |
| Its light against Fresnel times the box's | 5% | 0.06% |
| Through haze, against the whole way's | 2% | 0.06% |
| A box over the picture's top: against `medium`'s frame, NaN | the sky; none | the same bits; none |
| Holes of sky in a bank's image, boards before it, four turns; to both sides of the picture | none | 0 of 77,536 pixels |
| A deck on posts before a bank, 11 m off and 30 m off, against the scene from the eye's mirror place: pixels of a false deck; of the bank there | 150; 95% | 78, 53; 96.3%, 96.4% |
| Four 0.15 m bulbs of 40,000 nits in ripples, 6 frames: the brightest water, against a 3,000 nit window's | 1.1 times | 1.0 (2.9 without the hold) |
| That window's light in still water | 5% | 0.1% |
| The scene's share at roughness 0.2, 0.25, 0.325, 0.37, 0.4 | 1, 1, 0.5, 0.2, 0, within 0.02 | 1.000, 1.000, 0.500, 0.200, 0.000 |
| The grain: a pixel's most change from a frame to the next without jitter; what is left of it in the mean of 16 frames with it | 0.3%; 40% | 0.1%; 11% |
| The light in shaded water, of that in the sun: `low`; `medium` and `high` | 1 within 0.02; 0.3 | 0.987; 0.0002 |
| `medium` against ENV-38's commit, 198 frames of its 15 tests that read one | the same bits | the same bits |
| The sea at `high` against ENV-38's commit, 63 frames of its tests | the same bits | the same bits |
| `low`: Beer-Lambert straight down; the way over a flat bed, 8 to 65 degrees down | 2% | 0.09%; 0.16% |
| `low`: the lamp's place; against `twin::local`; its streak | 1.5 px; 2%; 2 | 0.6 px; 0.12%; 3.7 |
| `low`: a lake's pixels, with the copy's part and with all of it | the same bits | the same bits, 2,916 pixels |
| Goldens, second run | FLIP 0.01 | 0 |

The two comparisons with ENV-38's commit were made once, by hashing every target the tests read. In the repository the goldens and
`the_sea_mirrors_no_scene` hold them. ENV-38's path has since been mended below this commit, and `medium` has its text unchanged.
`no_line_shows_where_the_bent_look_leaves_the_view` and `a_side_out_of_the_picture_is_still_found` run at `medium`, as their beds glow
and would be mirrored in the light they measure. Each of the tests of the deck, the bulbs, the fade, the grain and the shadow at `low`
was seen to fail with what it tests taken out of the shader.

Ran: every test of `euc_env_render`, `euc_settings` and `euc_client`; the new tests and the lamp's again with `EUC_RHI_WEB_PROFILE=1`; clippy with
`-D warnings` on `euc_env_render`; `cargo check` of `euc_env_render` for wasm32; `cargo fmt --all --check`; `check-plan`,
`check-settings`, `check-deps` and `check-code-pins`. The full `xtask ci` and `web-storage --update` have not run,
nor has anything on a real GPU or a phone.
After the review's fixes, which touch the shader and `tests/water.rs` only, every test of `euc_env_render` ran again, all of
`tests/water.rs` with `EUC_RHI_WEB_PROFILE=1` too, and clippy, the wasm32 check and the four `xtask` checks. The tests of `euc_settings`
and `euc_client` did not.

Still open:
- Person check: (Delegated, Decision Maker, 2026-12-23: met, reviews/p5/env08-signoffs.md 10.) Approve `lake_far_shore.png`.
- Person check: (Delegated, Decision Maker, 2026-12-23: met, reviews/p5/env08-signoffs.md 11 and 12.) The sides, the extra halvings, what counts as
  one thing, the hold on small bright things and the spread, which go past the ruling's text, and the jetty's underside.
- Person check: (Delegated, Decision Maker, 2026-12-23: carried to VER-23 and VER-20.) A phone at `low` and a real GPU, and the tiers' shading time. What `high`
  costs over `medium` is counted, not timed. The march read the depth 23.6 to 24.8 times a pixel on average and 74 times at most, in
  three scenes of 430,000 to 480,000 water pixels (a copy of it on the CPU). The search for a thing's top can run at every step, so the
  most its text allows is 192. The light then takes 4 or 8 depth and colour reads, one more
  colour read where something hides a part of it, and 4 more for each that is over 4 times as bright as the sky.
- Only what the picture holds is mirrored. Where a jetty's underside would show, the water has what is behind the jetty, and what is
  over the picture's top is sky.
- Thin level things can drop out of the image: a rail, a wire, or a deck 0.4 m thick 38 m off, as the 24 steps go over them. More steps
  would cost every pixel.
- Volumetric fog and aerial perspective do not dim an image.
- A lamp's bulb with a mesh of its own is mirrored on top of the lamp's glint, dimmed where it is small. Small things that are bright
  and no lamp are dimmed too, such as a window 1 m wide over about 120 m off at a view angle of 0.9.
- The spread's pattern shows as a fine grain in rough water seen without temporal anti-aliasing. With it the pattern changes each frame.
  That was tested by the mean of 16 frames, not through post's own pass.

### ENV-40 White water

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-08 | review |

**Goal.** Rapids, weirs and steep streams are white where the water is fast, shallow or steep, and so is the water where a fall lands, with nothing for the game to author.
**Change.** `euc_env_render` only: `water.rs` (`WaterLook::foam: f32`, 0 to 1; river and lake 1, pool 0; `ocean_look`'s conversion 0), `river.rs` (`Meetings::fall(r, about) -> Option<Foot { at, radius_m, strength, into }>`, a uniform `vec4`, CPU twin
`foam_amount(speed, depth, fall)`), `river_gpu.rs`, `water_gpu.rs` (`medium.foam`, the shared text, the falls' table in both uniforms).
**Steps.** 1. Twin and its test. 2. The shared text and the river. 3. `Foot` and the disc. 4. Goldens, docs.
**Tests** (`tests/rivers.rs`).
- `foam_amount_by_hand`: Froude 0.7, 1.0, 1.3 give 0, 0.5, 1 on a level river; fall 0.2, 0.4, 0.6 at 2 m/s in deep water the same; within 1e-6.
- `slow_rivers_keep_their_bits`: the goldens' brook with `foam` 0 and 1: equal bits.
- `rapids_are_white`: 3 m/s over 0.3 m (Froude 1.75) under an even sky of 1,000 nits: the brightest tenth of the middle of the river is 800 nits within 5% (albedo 0.8, even light); no pixel over 1,000. With `foam: 0`, none of that.
- `foam_goes_with_the_river`: the pattern's best match one second on is 3 m downstream within 0.3 m, as the ripples' test measures it.
- `the_foot_of_a_fall_is_white`: drops of 0.05, 0.3 and 2 m: 0, half and all of the strength within 1e-3 on the CPU; in the picture the disc's middle is at least twice the lake's luma, and beyond 1.1 radii the lake has the bits it has with no fall.
- `the_nearest_sixteen_falls`: 20 falls: the 16 nearest are drawn, and no error.
- `WaterQuery`'s bit tests: unedited.
**Goldens.** All eight water goldens must not move. New: `river_rapids.png`, a steep rocky reach ending in a 1.5 m fall into a pool by day, FLIP 0.01, a Person check from the enlarged sheet.
**Settings.** None. **Docs.** Spec "Water" and Limits; guide `water.md`: speed and depth make white water; `foam` turns it down.
**Done when.** The tests, `web-storage`, the affected gate. **Review.** To VER-23: the foam's motion and scale on a real GPU. To VER-20: a screen full of rapids.
**The implementer must not** add a storage buffer, change `euc_env_water`, spawn particles or give foam a height.
**Built (review).**
- As the Change says. Both uniforms open with the same head (`view_head`): the falls' table, the anchor on the foam's pattern and its clock. The rivers' uniform is 60,960 bytes.
- The pattern is three octaves of world noise that repeat each 64 m, spread so that the share it covers is the share asked for (within 0.06), and that share itself where a pixel is over 40 cm.
- About a fall on still water, which has no current to carry it, the pattern runs out from the foot at 0.6 m/s in two copies put back in turn. On a river it goes with the river's own.
- A fall is white by the `foam` of the water it lands in, so a pool shows none unless its look says so. It lands in the body a query would name there, which is the sea where it has flooded a lake.
- Depth counts how far the river has risen or fallen, scaled across as the current is, so no bank turns white.
- Foam is not drawn from under water, and fades with the water's last 2 cm at a shore.

**Tests as built.** Those named above; the drawn ones that compare bits use a renderer each, as lighting takes many frames to settle to the bit. `foam_covers_its_share` (the shader's share against
the twin, and the cover) and `a_fall_has_a_foot` are library tests. Measured: 800.0 nits; 3.02 m on after a second at 3 m/s.

**Ruling.** `reviews/p5/env35-42-ruling.md`, item 3.
**Spec.** [environment.md](../../modules/rendering/environment.md), "Water" and "Weather on surfaces".

### ENV-41 Currents round rocks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-08, ENV-40 | review |

**Goal.** What floats down a river goes round the rocks and piers a game names, on server and client alike, and the water shows them.
**Change.** `euc_env_water`: `body.rs` (`RiverRock { x: f64, z: f64, radius_m: f32 }`, the index, the current in `CompiledRiver::hit`), `world.rs` (`WaterWorld::set_rocks(id, &[RiverRock]) -> Result<(), WaterError>`, `rocks(id)`; refused for a body that is no river; kept by `insert` of the same river only if set again),
`RiverSurface::rocks`. `euc_env_render`: `river.rs`, `river_gpu.rs`: the nearest 64 rocks in a view as one `vec4` each (1,024 bytes: with ENV-40, 61,968 of 65,536) and the foam's amount.
**Tests.** `euc_env_water/tests/water.rs`:
- `no_rocks_no_change`: a river with no list and with an empty list: equal bits at 10,000 points; bit tests and benches unedited.
- `nothing_flows_through_a_rock`: 720 points on the circle: `|v.h| <= 1e-5 |U|` (the flow is `f32`); a grid about it: `|v| <= 2.001 |U|`. A pair 1 m apart: at most `0.25 |U|`.
- `the_current_has_no_jump`: along 1,000 lines at 1 cm steps no step over 0.03 `|U|` outside a rock of 1 m (*modelled* 0.021).
- `rocks_change_only_the_flow`: height, normal, depth and body are equal bits with and without.
- `a_float_goes_round`: 31 floats from 1.5 radii either side, carried with 20 Hz steps: none comes nearer than 0.98 radii (*modelled* 1.00), and all pass within 20 s but the one that starts dead centre.
- `the_same_bits_everywhere`: a pinned hash of 4,096 samples, a library test on the host and in `xtask wasm-test` (see ENV-33, 7; whichever package comes first adds the crate).
- `one_sample_costs_little`: with 8 rocks in reach, under twice the time without in the same run.

`tests/rivers.rs`: `a_rock_wears_foam` (collar's mean luma at least 1.5 times the river's; past 6 radii the bits are those without it); more than 64 in view draws the nearest.
**Goldens.** None moves; `river_rapids.png` keeps its bits (it has rocks but no list). No new one: a picture for the sheet only, a Person check.
**Settings.** None; the `flow_maps` value goes from `r.env.debug_view`. **Docs.** Spec (`FlowMap`, `flow_map`, cook processors, phases 7, What to build 7, "Water", agent table); guide `water.md` and `surfaces.md`.
**Review.** Ocean and water determinism is on the module's "Human review required" list: ruled here by delegation, and the diff of `hit` is a Person check. To VER-23: a boat drifting past piers.
**The implementer must not** make rocks collide (that is physics), read terrain or meshes for them, let the list change by tick, or use `std` trigonometry.
**Built (review).**
- `rocks.rs` holds the closed form and the index (which rocks reach each section, conservatively: `no_rock_ends_at_a_line` checks it in bends). `WaterWorld::rocks` returns the list as given, and `RiverSurface::rocks` each rock with the way the river runs there, which is the way its slack lies, also in a bend. Errors are `NotARiver` and `BadRocks`.
- The rivers' uniform is 61,984 bytes: the rocks of the view, by river, with each river's range of them in its `white` lane.
- The foam: a collar to 1.4 radii on the upstream half and the shoulders, and the slack's own shape behind, from 0.4 to 1.6 m/s, over what the river's speed and depth make.

**Tests as built.** Those named above, `rocks_that_cannot_be_are_refused`, `no_rock_ends_at_a_line` and `a_rocks_foam_is_the_twins`; `the_same_bits_everywhere` is in `xtask wasm-test`'s required list. Measured: 1.000 radii at the nearest
float; 0.170 of the current through the edge of a pair a metre apart; 0.0228 at most in a centimetre; the collar 573 nits and the slack 460 on a river of 61. `one_sample_costs_little`: 134 ns without and 216 ns with eight rocks in reach, on a shared container.

**Ruling.** `reviews/p5/env35-42-ruling.md`, item 4.
**Spec.** [environment.md](../../modules/rendering/environment.md), "Water" and "Weather on surfaces".

### ENV-42 The sea stays out of a lower basin

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | ENV-08 | review |

**Goal.** A pool, lake or river the query prefers to the sea and that stands lower than its highest crest is seen, not covered by the sea.
**Change.** `euc_env_render`: `ocean_gpu.rs`, `water.rs`. `basins(...)` picks the visible bodies of greater priority than the sea whose surface is below its highest crest and which are within 256 m of the eye. If there is any, a pass draws their meshes from above into `env.sea_mask`, `R8Unorm`, 1024 squared, fitted to their bounds
about the eye (at worst 0.5 m a texel); the sea's fragment is discarded where the mask is over a half. A basin the river runs out of (a mouth, strength over 0) is not one. With none there is no pass, no texture and today's pipeline.
**Tests** (`tests/ocean.rs`). `the_sea_stays_out_of_a_lock`: a pool 4 m under the sea, walls between: every pixel over the pool more than two texels from its edge shows the pool, every one as far outside the sea. `the_picture_says_what_the_query_says`: 2,000 points about it: the drawn body is the queried one, but within two texels of the edge.
`no_basin_no_pass`: bits, passes and memory as before with a lake above the sea and a river's mouth. `it_follows_the_eye`: moved 300 m and back, no stale mask.
**Goldens.** None moves, none new. **Settings.** None. **Docs.** Spec "Water"; guide `water.md`: give a flooded mouth or lake the sea's priority; build a wall round a basin.
**Review.** To VER-23: a lock at low sun. **The implementer must not** change `WaterQuery`, mask lakes or rivers, or cut the underwater fog by it.
**Noted, not filed.** A dry room below sea level is still under water to the query and to a swimmer. That needs a body that says "dry", which is a change to the query. File it when a game asks.
**Ruling.** `reviews/p5/env35-42-ruling.md`, item 5.
**Spec.** [environment.md](../../modules/rendering/environment.md), "Water" and "Weather on surfaces".

**Built (review).** `euc_env_render`'s `sea_mask.rs`, as ruled. `OceanSurface::priority` carries the sea's priority to the renderer.
- The basins are drawn from the meshes the water already has, the 64 nearest within 255 m of the eye, into texels of a power of two of a metre that lie
  on the world's grid, so the edge does not creep. A 16 m pool has texels of 3 cm; the worst is 0.5 m. A body stood on its side of the view still counts: its place in the mask costs nothing.
- A fallen river's dry banks are left to the sea, as the query and the river's own drawing have them.
- The crest it is measured against is the highest the sea can draw, ENV-32's finest waves among it.
- The sea has a second pipeline that reads the mask, made the first time there is a basin; without one it runs today's text.
- A mouth is the renderer's `Mouth` into the sea, so a river that ends below the sea's level is not a basin wherever it starts. One that runs into a sunken
  pool or lake is.
- Orthographic views draw no sea, so they make no mask.

Tests: the four above. The second holds every clear pixel of two pictures (over 4,000 places) to the query, with a trench into the pool and a lake the sea is preferred to.

Still open:
- Decision Maker or person: the look of a lock at low sun, with VER-23.

## Module rules for implementers

1. `euc_env_water` builds for servers: no renderer or GPU dependency.
2. Water queries are deterministic; boats agree on client and server.
3. Every GPU environment pass has a CPU reference.

### ENV-31 The analytic sky lights by direction

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ENV-14, ENV-27 | review |

**Goal.** Filed from engine feedback by a game built on the engine. A scene under the analytic sky was lit by two flat colours, so a sunset gradient showed in
the sky and not on what stood under it.

**Scope.** Project the sky as drawn onto L2 SH on the CPU when it changes and feed it to lighting, with
a switch back to the flat pair; never over what a game sets itself.

**Tests.** `the_sky_lights_by_direction_as_it_is_drawn` (within 6% of the brightest side),
`lighting_gets_the_analytic_sky_by_direction`, `lighting_takes_the_sky_sh_and_cubemap` (atmosphere to
analytic and back).

**Done when.** `cargo test -p euc_env_render`; `cargo run -p xtask -- ci`.

**Review.** The look of a scene under the analytic sky changes by default;
`directional_ambient: false` is the look before.

**Spec.** [environment.md](../../modules/rendering/environment.md) (analytic sky); ENV-14, ENV-27.

**Built (review).** As scoped: 512 equal-area directions, projected only when the sky or sun changes. Also
fixed: an atmosphere that came back with an unmoved sun was never captured again, and its cubemap
stayed in reflections under the analytic sky. The projection takes about 0.05 ms (optimised, one core) and runs only with
`directional_ambient` on, each frame while the sun moves. `masked_card.png` is re-blessed: the old
golden was at FLIP 0.0177 against the new image (bound 0.01; no channel by more than 4 of 255) and
the full-history run is at 0.0139 (bound 0.019). Ruling: `reviews/engine-feedback-ruling.md`.

Still open:
- Person check: the re-blessed `masked_card.png` and `directional_ambient` on by default, both ruled by delegation (Decision Maker, 2026-12-23), for the owner to overrule.

### ENV-43 The surface of water seen from below

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | ENV-08 | review |

**Goal.** From a game's feedback list, entry 10. A camera under water looked up at black where the surface reflected and had nothing to reflect.

**Built (review).** `WaterLook::underside` and `OceanLook::underside` (0 to 1, 0.1 at first): how much of
the water's own scattered light, from the light coming down, the whole underside adds. 0 is the look
before.

**Tests.** `the_underside_of_water_has_its_own_colour` in `euc_env_render`'s `tests/water.rs`.

**Decided (the Decision Maker, 2026-12-25, not Ollie).** See `reviews/engine-feedback-5-ruling.md`.

**Spec.** [environment.md](../../modules/rendering/environment.md).

### ENV-44 Fog that never hides what is far

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | ENV-14 | review |

**Goal.** From a game's feedback list, entry 3. A tower had to stay visible through thick fog. There was no way to limit the fog or to leave one object out of it.

**Built (review).** `DistanceFog::max_opacity` (0 to 1, 1 at first): the most of the picture the fog may
cover, however far. It holds for the haze over the sky too, and for the CPU's copy of the same sum.

**Not built here.** Leaving one object out of the fog: ENV-45.

**Tests.** The fog tests of `sky.rs`, and a fogged frame on the GPU against the CPU's sum.

**Decided (the Decision Maker, 2026-12-25, not Ollie).** See `reviews/engine-feedback-5-ruling.md`.

**Spec.** [environment.md](../../modules/rendering/environment.md).

### ENV-45 A material's share of the fog

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | ENV-44, MAT-01 | review |

**Goal.** From a game's feedback list, the second half of entry 3: some objects stay clear in fog that hides the rest.

**Built (review).**
- `Material::fog`, and `MaterialInstance::fog` to override it: 1 takes all of the fog, as before, and 0 none.
  `Scene::set_material_fog` is the same for a game that fills the material table itself.
- The distance and height fog, the atmosphere's haze and the froxel fog all follow it.
- The scene's material table holds it, so moving it costs one small upload. The first material that asks for less
  than 1 turns on one full-screen pass, which writes each pixel's share to an 8-bit texture; with none, the fog
  passes read a white texel and draw as they did.

**Limits.** Impostors, terrain, foliage and far-off merged meshes take all of the fog, so give a distant landmark that
must stay clear a mesh of its own. Transparent materials are not covered: they are fogged where they are drawn. A
cloud in front of the object still covers it, and water in front of it takes all of the fog, the object's reflection
included.

**Decided (the Decision Maker, 2026-12-26, not Ollie).** `reviews/engine-feedback-7-ruling.md`.

**Tests.** `a_material_takes_its_share_of_every_kind_of_fog` in `euc_env_render`, on the GPU;
`a_materials_fog_reaches_the_scene_and_an_instance_overrides_it` in `euc_materials`.

**Spec.** [environment.md](../../modules/rendering/environment.md).

### ENV-46 An even sky lights evenly

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XS | ENV-31 | review |

**Goal.** Found while building ENV-08: since ENV-31, a nearly black surface under a sky of one
brightness changed by up to 2% from a frame to the next.

**The cause.** The sky was not even. In the band from the horizon to 0.1 under it, where the sky gives
way to the ground, the sky's shape and its scale were each blended, and the product of two blends is not
the blend of two products. With `SkyBrightness::Hemispheres` or `Lighting` and the default
`ground_albedo`, an even sky of 1,000 nits was drawn as a line of up to 1,560 there. ENV-31 fed that line to
lighting by direction, and a rough reflection looks another way each frame.

**Built (review).** The sky and the ground are scaled first and blended after, in the shader and its CPU
twin. `SkyBrightness::Sun` has one scale and is drawn as it was. The directions `sky_light_sh` reads are moved so
that an even sky has no direction to within rounding (they had 0.2% of one). Measured on lavapipe: a frame
differed from the next by up to 1.7% on black ground, and by 0.3% now, as with the flat pair.
`city_rain.png` and `city_snow.png` are re-blessed (FLIP 0.0112 and 0.0110 against the old ones, bound 0.01). Their
ground is much darker than their sky, and there the old band was too dark rather than too bright: it is now up to
13 of 255 lighter and fades later. Only the sky changed. The water tests light by direction again.
`water_over_a_clear_bed_takes_all_of_the_fog` asks that its bed's own share of the fog shows by over 0.15, not 0.2: the
moved rings took that number from 0.2003 to 0.1992.
The moved rings give 0.7% more sky light to what faces up, about 0.1% of all the light on sunlit ground, and closer to a
fine sum than before. `euc_client`'s `masked_card.png` is re-blessed for it (FLIP 0.0142 against the old one, nearly all of it steps of 1 of
255 in the compact history). Main was already 0.0016 from the old one, with one-pixel lines at the card's cell edges that this did not
make (POST-49).

**Decided (the Decision Maker, 2026-12-29, not Ollie).** All three pictures: `reviews/p5/env35-42-ruling.md`, item 1 and
its first addendum.

**Tests.** `an_even_sky_has_no_line_under_the_horizon` in `sky.rs`; `an_even_sky_lights_alike_from_everywhere`
in `tests/water.rs`.

**Spec.** [environment.md](../../modules/rendering/environment.md); ENV-31.

### ENV-47 Rain on surfaces: rings, runs and settled snow

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-34, ENV-35 | review |

**Goal.** While it rains, puddles ring with drops and wet walls show water running down; deep snow looks deep. Nothing moves when it does not rain.

**Change.** `euc_renderer/surface_weather.rs`, WGSL and twins; `wetness_gpu.rs` (uniform gains `rain: vec4<f32>`: rain rate in mm/h, seconds wrapped on the CPU from `f64`, 0, 0); the
pass takes `rain_covered` through ENV-34's declare and resolve pair. No other crate.

**API** (WGSL, each with a twin of the same name):
- `env_rain_rings(cell, frac, rate, seconds, footprint_m) -> RainRings { slope: vec2<f32>, lost: f32 }`. Two layers of 0.35 m cells, the second half a cell over. In a cell one drop each 0.7 s,
  its place (within 7 cm of the cell's middle), phase and whether it falls hashed from the cell and the period's number; the share that falls is `min(1, sqrt(rate / 50))`. A ring 3 cm from crest to crest runs out at 0.15 m/s,
  so 10.5 cm at most, its slope 0.35 at first and gone by the end: it never leaves its cell. As a ring's 3 cm come from 4 pixels to 2 the slope fades and its mean square goes to `lost`, as the water's ripples do.
- `env_rain_runs(p, normal, seconds, rate) -> vec3<f32>`: how much water runs there and the lean of the normal along the wall. World noise, 4 cm across and 60 cm down, sliding at 0.2 m/s, on the axis
  the wall faces least. 0 where `up >= 0.5`.
- `env_snow` gains the settled look: thin snow (under 5 cm) lies in patches by the puddle noise, and from 2 to 25 cm the normal leans to straight up, all of it at 25 cm.

**Rules.** Rings: slope times puddle cover, only where cover is over 0. Runs: strength is wetness times the rate's share; they lower roughness by up to half and lean the normal by up to 0.1. Both are 0 where
`rain_covered` of the point pushed 0.2 m along its normal. Snowfall gives neither. The clipmap's snow may be a share of the cap or metres: read `wetness.rs` first and convert once, in the pass. Rate 0 takes
a branch that is ENV-35's code.

**Tests.**
- `no_rain_no_rings`: rate 0 and snowfall: ENV-35's bits, but for settled snow.
- `rings_match_their_twin`: 4,096 points and 8 times, slopes within 1e-4 of the twin (f32 rounding of a few operations on values under 1), and equal at a time and one wrap later within 1e-3.
- `a_ring_stays_in_its_cell`: on every cell edge the slope is 0 exactly, over 1,000 cells.
- `rings_keep_their_energy`: mean of `slope^2 + lost` at footprints of 1 mm, 1 cm and 10 cm within 10% of each other (sampling noise of 65,536 points is under 1%).
- `more_rain_more_rings`: at 2.5, 10 and 50 mm/h the share of cells ringing is 0.22, 0.45 and 1 within 0.02 (4 standard errors of 10,000 cells).
- `under_a_roof_nothing_rings`: a slab over half a puddle: no pixel more than one map texel (0.125 m) inside differs from rate 0; at least 10% of the open puddle's pixels do.
- `runs_go_down`: the noise at `(y, t)` equals that at `(y - 0.2, t + 1)` within 1e-3, on all four walls; none on floors.
- `deep_snow_lies_smooth`: on a slab with bumped normals, 0.25 m of snow gives `up > 0.99`; the mean albedo does not fall as snow deepens from 0 to 0.3 m.

**Goldens.** `city_rain.png` has rate 0 and must not move. `city_snow.png` may be blessed again. New: `city_rain_falling.png`, the same street at 20 mm/h at a fixed time. FLIP 0.01. The pictures are a Person check
(Decision Maker, from the enlarged sheet) before the package is called done.
**Settings.** None. **Docs.** Spec "Weather on surfaces" and What to build 12 (snow height and why not); guide `lighting-3d.md`, one line.
**Review.** To VER-23: rings and runs in motion under temporal antialiasing, which a still on lavapipe cannot judge. To VER-20: pass time at 50 mm/h; aim for at most 0.15 ms over ENV-35 at 1440p.
**The implementer must not** use `sin` on world coordinates, move geometry, spawn particles (VFX-23 has the splashes) or ring under a roof.
**Built (review).**
- `env_rain_rings` and `env_rain_runs` as the API says, behind `env_rained`, which the pass calls between `env_wetness` and `env_snow`; twins of the same names, with
  `RainFall`. A position is `cell` and `frac`, as `env_wetness` takes it, not one `p`. `env_rain_runs` also takes the pixel's footprint: its 4 cm noise goes flat from
  1 to 2 cm a pixel and leaves its mean. A ring wholly under a pixel leaves its mean too.
- The waves are parabolas, so nothing calls `sin`. Rings and runs come round each 168 s, and the runs' pattern each 33.6 m of height (`RAIN_CYCLE_S`, `RAIN_CYCLE_M`).
- The clipmap's snow is a share of the cap. `WetView.open_sky.w` holds `snow_cap_m`, and the pass turns the share into metres before any shared function sees it.
- Snow's cover is `s(0.04 n, 0.04 n + 0.01, metres)`, `n` the puddles' noise. Leaves of `ModelWeather::snow` take the patches too, and keep their normals.
- Past the rain map's edge, or with no map, the clipmap's shelter alone says where the rain arrives.
- The clock is the frame's time (`u_view.params.z`), wrapped in the shader, not the world's: at the default time scale of 120 the drops of the first build fell 120 times too fast.
- Runs are left off what is skinned (`FLAG_MOVES`), over which a pattern fixed to the world would slide.

**Tests as built.** `euc_renderer`: `the_wgsl_matches_the_twin` (rings and runs too, 10,000 points; worst 2.1e-7), `more_rain_more_rings`, `a_ring_stays_in_its_cell`,
`rings_keep_their_energy_and_come_round_again` (also at 2 cm), `runs_go_down_the_walls`, `no_rain_is_the_identity`, `deep_snow_lies_smooth`, `snow_lies_on_what_faces_up` (no point
darker as snow deepens). `tests/wetness.rs`: `no_rain_no_rings`, `rain_falls_at_any_time_scale`, `under_a_roof_nothing_rings`, `snow_is_as_deep_as_its_metres`, `city_rain_falling_golden`. `city_rain.png` and `city_snow.png` kept their bytes. A close-up of the rings passed the Decision Maker's look. The new
golden is 512 by 320 and taken from the pavement: from the others' camera a ring is less than a pixel.

**Ruling.** `reviews/p5/env35-42-ruling.md`, item 2.
**Spec.** [environment.md](../../modules/rendering/environment.md), "Weather on surfaces".

### ENV-48 Rain on lakes, pools and rivers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | ENV-47, ENV-40 | todo |

**Scope.** `env_rain_rings` added to the ripples of still water and rivers where not `rain_covered`; the sea only within 30 m of the eye. Drawn only: `WaterQuery` keeps its bits. Rate 0 keeps the drawn bits. Expand it
from ENV-47's text once that has passed VER-23's look; it needs no new decision.
**Spec.** [environment.md](../../modules/rendering/environment.md), "Water".

### ENV-49 Sea foam with holes and strands

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | ENV-32 | review |

**Scope.** Filed by the Decision Maker when the pictures of ENV-32 were judged (reviews/p5/env35-42-ruling.md, addendum of 2026-12-29). In strong wind the sea's foam reads as ice floes near the eye: solid patches metres across, even inside, with hard edges, because `water_foam` gives full cover where the fold is fully white. Foam on the sea keeps holes and strands inside a patch at any strength, thins into lace as it dries instead of turning an even grey, and tends to lie in streaks along the wind. The white share stays within the bounds of `a_stronger_wind_is_whiter`. A golden it moves goes back for a ruling. The foam of rivers and falls (ENV-40) keeps its bits.
**Built.** `sea_foam` (`ocean_foam.rs`) takes `water_foam`'s place on the open sea: strands where three noises pass their middle, with holes of 80, 30 and 11 cm, bent and drawn out 2.2 times along the wind. A share `a` of white water has `a (1 - 0.35 a)` of itself in strands, so thin foam is all strands and wholly white water is a third holes, where bubbles make the water 12% white. Fresh foam goes by the small holes and drying foam by the wide ones. Holes finer than a pixel are left out one size at a time, so foam keeps its shapes about four times as far as before. While the sea turns to one with another wind, the two ways are mixed.
**Tests.** `a_seas_foam_covers_its_share_and_keeps_its_holes`; `a_stronger_wind_is_whiter` also holds what is drawn to its bounds; the golden `ocean_gale` is new and `ocean_noon` moved. `sea_foam` alone is new shader text, so the foam of rivers and falls keeps its bits.
**Spec.** [environment.md](../../modules/rendering/environment.md), "Water".
