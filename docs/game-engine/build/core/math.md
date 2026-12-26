# Math build spec (`euc_math`)

| | |
|---|---|
| Module spec | [core/math.md](../../modules/core/math.md) |
| Crates | `euc_math` (L0) |
| Level now | v1 partial plus phase 3 quantisers, bit packing and determinism helpers; `DAabb` and cell-relative `QuantizedWorldPos` (MATH-06, done); frustum, plane and sphere types and 8-wide SoA batch kernels (MATH-12, done) |
| Next level | v1 complete (M1), deterministic transcendentals (P3b), `f64` world and SoA kernels (P4) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `src/lib.rs` (658 lines): `Vec2`, `Vec3`, `DVec3`, `Quat`, `Transform`, `Aabb`, `WorldPos`, `Rng`
  (PCG32, SplitMix-derived streams, unbiased `range_u32`), `HashRng`, `StreamId`.
- `src/quant.rs`, `src/bits.rs`, `src/det.rs` (+ `soft`): quantisers, `BitWriter`/`BitReader`, strict
  mode with soft `sin`/`cos`/`atan2`, `det_sum`. 20 tests.
- **Missing:** `Vec3A`, `Vec4`, matrices (the renderer keeps its own in
  `euc_renderer/src/math.rs`), `DAabb`, SIMD and SoA kernels, deterministic `exp`/`ln`/`pow`, reading
  `math.strict` at boot, the FP-environment assertion, fixed point, `QuantizedWorldPos`, `f16`, noise,
  splines, the agent surface. (Since built: see each WP's Built paragraph; `QuantizedWorldPos` is
  MATH-06, and the SoA kernels are MATH-12.) Settings: 2 keys, none live.

> **From NETC-04's review.** `Quat` has `inverse` but no product. Netcode keeps local
> quaternion product, normalise and nlerp helpers in `euc_netcode/src/smooth.rs` until
> `euc_math` adds `Quat` multiplication (and normalise); then those helpers go. A note for the
> math owner, not a Decided item.
> MATH-15 added both (`Quat * Quat`, `Quat::normalize_or_identity`); netcode's helpers are its
> owner's to remove.

## Work packages

### MATH-01 `Vec4`, `Vec3A`, `Mat3` and `Mat4`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** One set of matrix and 4-vector types for the engine, so the renderer and others stop keeping
their own.

**Read first.** Module spec conventions (right-handed, Y-up, −Z forward) and the
[Public API sketch](../../modules/core/math.md#public-api-sketch); `euc_renderer/src/math.rs`.

**Change.** New `src/matrix.rs`; re-exports in `lib.rs`. Do not migrate the renderer in this WP; list
its call sites in the PR for REND-01.

**API.**

```rust
#[repr(C)] pub struct Vec4 { pub x: f32, pub y: f32, pub z: f32, pub w: f32 }
#[repr(C, align(16))] pub struct Vec3A { pub x: f32, pub y: f32, pub z: f32, _pad: f32 }
#[repr(C)] pub struct Mat3 { pub cols: [Vec3; 3] }
#[repr(C)] pub struct Mat4 { pub cols: [Vec4; 4] }
impl Mat4 {
    pub const IDENTITY: Self;
    pub fn from_transform(t: &Transform) -> Self;
    pub fn perspective_rh_reverse_z(fov_y: f32, aspect: f32, near: f32) -> Self; // infinite far
    pub fn orthographic_rh(l: f32, r: f32, b: f32, t: f32, near: f32, far: f32) -> Self;
    pub fn look_to_rh(eye: Vec3, dir: Vec3, up: Vec3) -> Self;
    pub fn inverse(&self) -> Option<Self>; pub fn transpose(&self) -> Self;
    pub fn mul_vec4(&self, v: Vec4) -> Vec4; pub fn transform_point(&self, p: Vec3) -> Vec3;
}
impl core::ops::Mul for Mat4 { type Output = Mat4; }
```

**Tests.** Size and alignment asserts; `inverse_times_self_is_identity` (1,000 random invertible
matrices, tolerance 1e-4); `perspective_maps_near_to_one_far_to_zero` (reverse Z);
`transform_round_trip_through_mat4`; `look_to_matches_quat_basis`.

**Done when.** `cargo test -p euc_math`; `cargo run -p xtask -- ci`.

**Review.** Projection conventions match what the renderer uses today (compare against
`euc_renderer/src/math.rs` numerically in a test).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-a.md` A10; record `reviews/done-sweep/MATH-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### MATH-02 Strict mode at boot and the FP-environment check

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** `math.strict` is read when an app starts, and a debug assertion catches a changed floating
point environment (flush-to-zero, rounding mode) on the sim thread.

**API.** `pub fn apply_settings(strict: bool); pub fn assert_fp_environment();` (debug builds check
MXCSR on x86-64 and FPCR on aarch64 via `core::arch`; release builds are a no-op).

**Tests.** `apply_settings_sets_strict`, `fp_environment_default_passes`.

**Settings.** `math.strict` gets `live: true` once `euc_client` and headless apps call `apply_settings`.

**Done when.** `cargo test -p euc_math`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** No `unsafe` outside reading the control register, with `// SAFETY:`. `euc_math` is not on
README §7.3's unsafe list: if the register read needs `unsafe`, put it behind
`euc_platform` instead and say so in the PR.

Note from the done sweep (not blocking, `reviews/done-sweep/batch2-ruling-a.md` A2): the
aarch64 path (FPCR) has no register test; only x86-64's MXCSR cases are tested.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-a.md` A2; record `reviews/done-sweep/MATH-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### MATH-03 Noise

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** Seeded value, gradient (Perlin) and simplex noise in 2D and 3D, plus fBm and domain warp,
with golden outputs, for terrain, VFX, weather and procedural generation.

**API.**

```rust
pub struct Noise { seed: u64 }
impl Noise {
    pub fn new(seed: u64) -> Self;
    pub fn perlin2(&self, p: Vec2) -> f32; pub fn perlin3(&self, p: Vec3) -> f32;
    pub fn simplex2(&self, p: Vec2) -> f32; pub fn simplex3(&self, p: Vec3) -> f32;
    pub fn value2(&self, p: Vec2) -> f32;
    pub fn fbm3(&self, p: Vec3, octaves: u32, lacunarity: f32, gain: f32) -> f32;
}
```

**Tests.** Golden values for each function at 16 fixed points; `noise_in_range` (outputs within
[−1, 1] over 10⁵ samples); `same_seed_same_field`.

**Done when.** `cargo test -p euc_math`; `cargo run -p xtask -- ci`.

**Review.** No allocation; permutation tables derived from the seed with `Rng`, not a fixed table
copied from elsewhere.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-b.md` B15; record `reviews/done-sweep/MATH-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### MATH-04 Splines with arc-length parameterisation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | MATH-01 | done |

**Goal.** Catmull-Rom (centripetal) and cubic Bézier splines over `Vec3` and `WorldPos`, with an
arc-length table and rotation-minimising frames, for camera rails, roads and lanes.

**API.**

```rust
pub struct Spline { /* control points, kind */ }
pub enum SplineKind { CatmullRomCentripetal, Bezier }
impl Spline {
    pub fn new(kind: SplineKind, points: Vec<Vec3>) -> Result<Self, MathError>;
    pub fn sample(&self, t: f32) -> Vec3; pub fn tangent(&self, t: f32) -> Vec3;
    pub fn length(&self) -> f32; pub fn t_at_distance(&self, d: f32) -> f32;
    pub fn frame_at_distance(&self, d: f32) -> Transform; // rotation-minimising
}
```

**Tests.** `arc_length_error_under_point_one_percent` (vs dense sampling, module spec gate);
`frames_are_continuous` (no flip over a helix); `bezier_hits_endpoints`.

**Done when.** `cargo test -p euc_math`; `cargo run -p xtask -- ci`.

**Review.** Allocation only in construction.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-a.md` A8; record `reviews/done-sweep/MATH-04.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### MATH-05 Deterministic `exp`, `ln`, `pow` and the error-bound report

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | MATH-02 | done |

**Goal.** Strict mode covers `exp`, `ln` and `pow` with bit-identical results on every target, and
one function reports every approximation's tested error bound.

**Tests.** Golden bits at 1,000 inputs per function; bound tests at 10⁶ samples (10⁷ in the
`#[ignore]`d long run).

**Done when.** `cargo test -p euc_math`; `cargo run -p xtask -- ci`.

**Review.** Implementations from IEEE basic operations only, like `det::soft`.

**Built (review).**
- `det::exp`, `det::ln` and `det::pow` dispatch on strict mode like `sin`, `cos` and `atan2`.
  Their `det::soft` implementations, `exp64` and `ln64`, use IEEE basic operations in `f64`
  only:
  - `exp64`: a Cody-Waite reduction by ln 2, Taylor terms to r¹⁴, and 2ᵏ built from bits in
    two steps near the ends of the range.
  - `ln64`: the exponent split from the bits (subnormals scaled first), a mantissa in
    [√½, √2), and 2 atanh(s) to s²⁵.
  - `pow`: `e^(y ln|x|)` in `f64`, with C `powf`'s special cases. `pow(x, 0)` and `pow(1, y)`
    are 1 even for NaN, a negative base takes integer powers only, and the zero and infinite
    cases are signed by an odd power.
  - A test checks 24 special cases bit for bit against `powf`, and the edges of `exp` and `ln`.
- Golden bits: an FNV hash of the result bits at 1,000 inputs per function and range. `exp`
  is pinned over [-103, 88]. `ln` is pinned over three ranges from 1e-30 to 1e30. `pow` is
  pinned for a varying base, a varying exponent, and negative integer bases.
- `euc_math::error_bounds()` (new `bounds` module) returns one `ErrorBound` row per
  approximation: the function, the domain, the unit (`Ulp` or `Degrees`) and the bound.
  - Strict `sin`, `cos`, `atan2`, `exp`, `ln` and `pow` are bounded at 1 ulp, against the
    platform's `f64` function rounded to `f32`.
  - `OctNormal16` and `OctNormal32` are bounded at 1° and 0.004°.
  - `QuantizedQuat` at each width is bounded by `max_error_degrees`.
  - `every_bound_holds_at_a_million_inputs` measures every row at 10⁶ inputs.
    `every_bound_holds_at_ten_million_inputs` (ignored) does the same at 10⁷.
- The 10⁷ run measured 0 ulps for all six functions, so the 1 ulp bound has margin.
  `OctNormal16` reached 0.950°, `OctNormal32` 0.0037° and W47 0.0078°. W29 reached 0.4997°
  against its 0.5° bound, the closest row.
- Not built: the `math.error_bounds` agent tool and the `xtask math-report` table. Both can
  read `error_bounds()`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-a.md` A9; record `reviews/done-sweep/MATH-05.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### MATH-06 `f64` world v2: cell-relative `QuantizedWorldPos` and the precision soak

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MATH-01, WPART-01 | done |

**Goal.** A world position packs into 54 or 78 bits relative to a streaming cell and unpacks to
within half a step, with the same bits on every platform; and a test flies a 100 km world and
shows that the local `f32` frame and the packed form keep a tenth of a millimetre everywhere.

This WP was outlined as "`DAabb`, `QuantizedWorldPos`, SoA kernels" at size L. `DAabb` was built
with WPART-01, which needed it for cell bounds. Expanding the rest showed two halves with no code
in common, so the SoA batch kernels for culling and bounds are now MATH-12 and this WP is size M.

**Read first.** Module spec: What to build items 3 and 14, "Coordinate spaces and precision" (the
table), "Network quantisation" (world positions), the wire-format table in "Data formats and
schemas", the API sketch (`QuantizedWorldPos`), invariants 2, 4 and 7. `euc_math/src/quant.rs`
(how the other quantisers stay in `f64` basic operations), `src/bits.rs` (`write_quat`,
`read_quat`), `src/bounds.rs` (the error-bound report), `WorldPos` and `DAabb` in `src/lib.rs`.
`euc_world/src/grid.rs` (`CellId::bounds`: what a cell's corner and size are), to read only:
`euc_math` is L0 and takes no dependency on it.

**Change.**
- `crates/core/euc_math/src/world_quant.rs` (new): `QuantBits`, `CellFrame`,
  `QuantizedWorldPos`, `WorldPos::encode`, `BitWriter::write_world_pos` and
  `BitReader::read_world_pos`, with unit tests.
- `src/lib.rs`: the `mod` line and re-exports.
- `src/bounds.rs`: `BoundUnit::Metres` and one row per width in `error_bounds()`.
- `crates/core/euc_math/tests/precision_soak.rs` (new): the soak.

**API.**

```rust
pub enum QuantBits { U16, U24 }
impl QuantBits {
    pub const fn horizontal_bits(self) -> u32; // 16, 24
    pub const fn vertical_bits(self) -> u32;   // 22, 30
    pub const fn total_bits(self) -> u32;      // 54, 78
}

/// A cell on the ground plane and a vertical range around a reference height. `origin` is the
/// cell's minimum corner on X and Z and the reference height on Y.
pub struct CellFrame { /* origin, size_m, vertical_half_range_m */ }
impl CellFrame {
    pub const VERTICAL_HALF_RANGE_M: f64 = 2048.0;
    pub fn new(origin: WorldPos, size_m: f64) -> Result<CellFrame, MathError>;
    pub fn with_vertical_half_range(self, half_range_m: f64) -> Result<CellFrame, MathError>;
    pub fn origin(&self) -> WorldPos;
    pub fn size_m(&self) -> f64;
    pub fn vertical_half_range_m(&self) -> f64;
    pub fn contains(&self, pos: WorldPos) -> bool; // half open on every axis
    pub fn horizontal_step_m(&self, bits: QuantBits) -> f64;
    pub fn vertical_step_m(&self, bits: QuantBits) -> f64;
    pub fn max_error_m(&self, bits: QuantBits) -> DVec3; // half a step per axis
}

pub struct QuantizedWorldPos { pub horizontal: [u32; 2], pub vertical: u32, pub bits: QuantBits }
impl QuantizedWorldPos {
    pub fn encode(pos: WorldPos, frame: &CellFrame, bits: QuantBits) -> QuantizedWorldPos;
    pub fn decode(self, frame: &CellFrame) -> WorldPos;
}
impl WorldPos { pub fn encode(self, frame: &CellFrame, bits: QuantBits) -> QuantizedWorldPos; }
impl BitWriter<'_> { pub fn write_world_pos(&mut self, q: QuantizedWorldPos) -> Result<(), BitError>; }
impl BitReader<'_> { pub fn read_world_pos(&mut self, bits: QuantBits) -> Result<QuantizedWorldPos, BitError>; }

pub enum BoundUnit { Ulp, Degrees, Metres }
```

**Steps.**
1. `CellFrame` takes the cell as numbers: `CellId` and `GridDesc` live in `euc_world`, above this
   crate. Its fields are private and `new` refuses a non-finite origin and a size that is not
   finite and positive, so `encode` and `decode` have no bad frame to guard against.
2. A step is `size_m / 2^bits` horizontally and `2 × vertical_half_range_m / 2^bits` vertically:
   1/512 m and 0.98 mm at `U16` in a 128 m cell, the spec's table. Encoding takes the step that
   holds the position (floor); decoding returns the middle of the step. Then the error is at
   most half a step everywhere, a decoded position is inside the cell it was encoded in, and
   encoding a decoded position gives the same bits. Round-to-nearest over `2^bits` steps would
   put the last half step of a cell in the neighbouring cell or clamp it a whole step back.
3. `encode` never panics: a position outside the frame clamps to the nearest face, a NaN
   coordinate is step 0. `decode` clamps step numbers past the width, which untrusted bits can
   hold. Only `f64` add, subtract, multiply and divide, and an integer cast of a clamped value.
4. The bit stream form is X, Z, then Y, each with its width; the cell id is the caller's.
5. Two rows in `error_bounds()`, in metres, measured like the others at 10⁶ inputs.
6. The soak, as an integration test on the public API. It flies seven paths across a 100 km
   world (both diagonals, the four edges, a climb through the middle) in 37.3 m steps with a
   local origin that follows the viewer the way WPART-07's policy will (snap to a 1 km grid
   point, move when the viewer is 2 km away), and at each step checks the viewer and twelve
   points within 64 m of it.

**Tests.** `src/world_quant.rs`: `bit_widths_match_the_spec_table`,
`steps_of_a_128_m_cell_match_the_spec_table`, `round_trip_error_is_at_most_half_a_step` (five
frames out to 100 km, 128 m, 100 m and 1,024 m cells, both widths, 20,000 positions each),
`a_decoded_position_stays_in_its_cell_and_encodes_to_the_same_bits`,
`positions_outside_the_frame_clamp_and_nan_encodes_as_step_zero`,
`a_frame_refuses_sizes_and_origins_it_cannot_use`, `encoded_bits_are_pinned` (golden wire bits)
and `a_position_round_trips_through_the_bit_stream`. `src/bounds.rs`: the existing
`every_bound_holds_at_a_million_inputs` measures the two new rows. `tests/precision_soak.rs`:
`a_flight_across_a_100_km_world_keeps_a_tenth_of_a_millimetre` (the gate),
`a_million_positions_anywhere_in_the_world_keep_the_bound`,
`local_coordinates_do_not_depend_on_where_in_the_world_they_are` and
`world_positions_hold_far_more_than_the_bound_at_the_worlds_edge`.

**Settings.** None.

**Done when.** `cargo test -p euc_math` and `cargo run -p xtask -- ci` pass.

**Review.** No `f32` in the encoder. No dependency added to `euc_math`. The soak's worst case
is reached, not only bounded (it asserts a floor on the worst error it saw, so a soak that only
samples the easy middle of the frame fails). The golden bits are wire format: a change to them
is a person's to approve.

**Built (review).** As above.
What the soak measured, over 272,396 points and 443 origin moves: the local `f32` round trip is
off by at most 0.061 mm on an axis (half an ulp of an `f32` between 1,024 and 2,048), `U16` by
0.977 mm and `U24` by 3.8 µm. Choices made here:
- **The 0.1 mm promise is per axis, inside 2,048 m of the local origin on each axis.** In 3D the
  worst point was 0.101 mm off, when all three coordinates are past 1,024 m. Past 2,048 m an
  `f32` rounds to 0.12 mm, so the promise needs the origin kept within about 2 km of what is
  looked at closely; WPART-07's defaults do that. The module spec's precision table already
  says 0.12 mm at 2 km; nothing there changes.
- **Floor and mid-step, not round to nearest** (step 2). A position on a whole metre does not
  decode to exactly itself; it decodes to within half a step, like any other.
- **`CellFrame` in place of the sketch's `cell_origin: WorldPos`**: the size is a parameter
  too, because `world.leaf_size_m` is a setting and replication may pack against a coarser
  level. The vertical range defaults to the spec's ±2,048 m and can be widened.
- **`QuantBits`, the sketch's name**, though only this type uses it.
- The spec's `OutOfRange` error is not built: `encode` clamps, as the other quantisers do, and
  `CellFrame::contains` is the check for a caller that must not clamp.
- Follow-up, not built here: `euc_world` has no `CellId` to `CellFrame` helper yet (three lines
  over `CellId::bounds`); the first replication WP that sends a `QuantizedWorldPos` adds it.

Still open:
- Person check (delegated, Decision Maker, 2026-11-20): golden wire bits met, each value recomputed from the documented layout (reviews/done-sweep/batch9-ruling-b.md B9). A later change still needs a person or delegate.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-b.md` B9 and B13 (full read), with the golden wire bits approved (delegated); record `reviews/done-sweep/MATH-06.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### MATH-07 Fixed-point types

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | MATH-05 | todo |

**Scope.** `Fixed32` and `Fixed64` with the operations a rollback mode needs; scheduled when the first
rollback mode is.

**Spec.** Task slicing step 10.

### MATH-08 v3 determinism matrix

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | MATH-06, MATH-12 | todo |

**Scope.** Determinism across PC, consoles, ARM and WASM; wider SIMD where present; GPU header
generation; auto-tuned quantisation from replication telemetry.

**Spec.** [Evolution path](../../modules/core/math.md#evolution-path) v3.

### MATH-09 The usual `Vec2` operations

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | — | done |

**Scope.** `Vec2` has only `new`, `dot`, `length`, `normalize_or_zero`, `lerp`, `+`, `-` and
`* f32`, so every top-down game writes its own extension trait first (a 2D game asked on
2026-11-07). Add `ZERO`, `ONE`, `X`, `Y`, `splat`, `length_squared`, `distance`,
`distance_squared`, `try_normalize` (`None` for a zero or non-finite vector), `perp` (+90°),
`from_angle` and `to_angle` (radians, through the deterministic `atan2`/`sin`/`cos` in `det.rs`
so sim code may call them), `min`, `max`, `abs`, `Neg`, `Div<f32>`, `Mul<Vec2> for f32`,
`AddAssign`, `SubAssign`, `MulAssign<f32>` and `DivAssign<f32>`. Same names as `glam`, so a
reader knows them. `Vec3` gets the same operators where it lacks them. Tests: each operation on
known values, `try_normalize` on zero and NaN, and `from_angle`/`to_angle` round trips at the
quadrant boundaries.

**Spec.** The math spec's vector section and its determinism rules.

**Built (review).** In `euc_math`'s `lib.rs`: the constants, `splat`, the lengths and distances,
`try_normalize` (`None` when the reciprocal of the length is not finite and positive, as `glam`
does, so a subnormal length counts as zero), `perp`, `from_angle`, `to_angle`, `min`, `max` and
`abs` on `Vec2`, and one `vector_ops!` macro that gives `Vec2` and `Vec3` `Neg`, `Div<f32>`,
`f32 * v` and the four assigning operators. Building it found a strict-mode bug: `det::soft::atan2`
tested `y >= 0.0` on the negative x axis, so `(-0.0, -1.0)` gave π where IEEE and the platform
`atan2` give -π, and strict and non-strict runs disagreed. It now tests the sign, with a test.
`from_angle(π)` reads back as -π, because f32 π lies just past π, so the round-trip test compares
angles round the circle.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the MATH-09 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### MATH-10 Poisson-disc sampling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | — | done |

**Scope.** The math spec lists Poisson-disc sampling (Bridson 2007) under distributions, but it is
not built, so a game placing trees or points of interest apart writes rejection sampling over an
occupancy grid. Add `poisson_disc(rng, bounds, min_distance, max_tries, accept)` in a new
`distributions.rs`: Bridson's background grid of `r / √2` cells, candidates drawn from the
caller's `Rng` stream, an `accept(point) -> bool` filter for masks (water, roads), and points
returned in generation order, so the same seed gives the same points on every platform. Tests:
no two points closer than `min_distance`, every point inside the bounds and accepted, the same
seed gives the same points, and coverage (no empty disc of radius `2r` inside the bounds on a
fixed seed). Road and lot layout stays with procedural generation.

**Spec.** The math spec's distributions item and its determinism rules; the procedural-generation
spec's scatter section, which will call it.

**Built (review).** `euc_math::distributions::poisson_disc(rng, bounds: Range<Vec2>, min_distance,
max_tries, accept) -> Result<Vec<Vec2>, MathError>`, re-exported from the crate root. Bounds are
min inclusive, max exclusive. Candidates are drawn in the `[r, 2r]` annulus by rejection from its
square, using squared lengths only, so the points need no `sin`, `cos` or `sqrt` and are
bit-identical on every platform without strict mode. `accept` filters the first point too. The
pattern grows from one seed point, so an accepted region cut off by a mask wider than `2r` gets
no points (said in the doc comment). The inputs are usually authored world-generation data, so
bad values are errors (the PR #343 review): `MathError::NonFinite` for a `min_distance` that is
not finite and positive or a non-finite bound, and the new `MathError::GridTooLarge { cells,
max }` for a grid over `MAX_POISSON_CELLS` (2²⁴). Bounds with no area, `max_tries` of 0 or an
`accept` that takes nothing give `Ok` with no points. Tests cover spacing, bounds and a mask over
eight seeds; same seed, same bits, with the count and first three points pinned; no empty `2r`
disc on a 0.1 probe grid; and each error and empty case.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the MATH-10 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.


### MATH-11 One quaternion slerp

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** One shortest-arc quaternion slerp, `Quat::slerp` in `euc_math`, built on the `det::`
functions so strict mode makes it the same on every platform. Physics' rewind and tick
interpolation and netcode's snapshot interpolation call it instead of keeping copies. Every simulation-side caller gets the same bits as before.

**Read first.** This module's spec: "Deterministic mode", What to build item 15 and the `Quat`
sketch in the API section. Physics spec on tick interpolation (REND-17's note on the shared
slerp); the renderer build spec's REND-17 paragraph. `euc_math/src/lib.rs` (`Quat`) and
`det.rs`. The copies, found by grep for `slerp` and `nlerp` over the workspace:

| Site | Kind | Side | What happens |
|---|---|---|---|
| `euc_physics/src/rewind.rs` `slerp` (`[f32; 4]`), also called by `tick_interp.rs` | `det` slerp, nlerp below 0.9995 | simulation (lag-compensated rewind) and render (tick interpolation) | replaced by `Quat::slerp`, bit for bit |
| `euc_netcode/src/interp.rs` `slerp` (`Blend for Quat`, `blended_at`) | the same algorithm as physics' | client presentation, press views sent for lag compensation | replaced by `Quat::slerp`, bit for bit |
| `euc_asset_pipeline/src/ir.rs` `pub fn slerp` (`AnimChannelIr::sample`) | platform `acos`/`sin` slerp | offline: resampling linear rotation keys before clip compression | kept for now: moving it changes resampled keys by up to 1.8e-7, and the version bump that needs recooks every asset (see Built) |
| `euc_animation/src/math.rs` `slerp` (clip sampling, aim, foot IK) | platform `acos`/`sin` slerp | simulation (the fixed tick, servers, prediction) | kept: unifying it changes pose bits |
| `euc_animation/src/math.rs` `nlerp`, `euc_iso/src/figure.rs` `nlerp`, `euc_netcode/src/smooth.rs` `toward` | nlerp | various | out of scope: nlerps, each with its own operation order |

**Change.** `euc_math/src/lib.rs` (`Quat::dot`, `Quat::slerp`, tests). `euc_physics/src/rewind.rs`
and `tick_interp.rs`: the local `slerp` goes. `euc_netcode/src/interp.rs`: the local `slerp` goes.
`euc_animation/src/math.rs` and `euc_asset_pipeline/src/ir.rs`: a comment on why each slerp
stays.

**API.**

```rust
impl Quat {
    pub fn dot(self, rhs: Quat) -> f32;
    /// Shortest arc; nlerp above a 0.9995 cosine; `self` when the blend has no length.
    pub fn slerp(self, rhs: Quat, t: f32) -> Quat;
}
```

**Steps.**
1. `Quat::slerp`: physics' algorithm with its operation order unchanged (flip `rhs` into
   `self`'s hemisphere; above a cosine of 0.9995 weights `1 - t` and `t`; else
   `theta = det::atan2(sqrt(1 - dot²), dot)` and weights `det::sin((1 - t) theta) / sin` and
   `det::sin(t theta) / sin`; divide by the length, or return `self` when the length is not
   positive). The endpoints are not special-cased: the result at `t = 0` is `self` renormalised,
   which is what physics and netcode have drawn and sent so far. A caller that needs the endpoint
   bit for bit returns it itself, as tick interpolation and rewind do.
2. Physics and netcode call it. Both crates belong to other P4m/P3b owners, so the change there is
   mechanical: the local function goes and the call sites convert.
3. The asset pipeline was to call it and bump `ANIM_PROCESSOR_VERSION`. Measured first: its
   keys move by up to 1.8e-7, and the version is in every asset's cache key, so the bump
   recooks every asset. It keeps its slerp with a comment, and the move is left open.
4. Animation keeps its slerp with a comment: it runs on the fixed tick, its pose hashes and
   predicted root motion are compared across runs, and `Quat::slerp` uses a different formula
   (`atan2` for `acos`), so moving it changes simulation bits.

**Tests.** In `euc_math`: `slerp_endpoints` (`t = 0` and `t = 1` within 2 ulp of `self` and of
`rhs` on its hemisphere, over seeded pairs), `slerp_takes_the_short_arc` (`rhs` and `-rhs` give the
same result; the half-way rotation angle is half the short angle), `slerp_small_angle` (a pair
1e-4 rad apart stays unit length and between them), `slerp_is_unit_and_monotonic` and
`slerp_matches_the_old_copies_bit_for_bit` (the removed physics and netcode function kept as a
test reference, over seeded pairs at small and large angles and `t` in [−0.25, 1.25], in normal
and strict mode). Every existing test of physics (`tests/rewind.rs`, `tests/tick_interp.rs`), netcode, animation and
the asset pipeline passes unchanged, and no golden changes.

**Settings.** None.

**Done when.** The tests above pass; `cargo run -p xtask -- ci` passes.

**Review.** The operation order in `Quat::slerp` is the old one; the reference test runs both
modes; no simulation crate's bits move.

**Built.** `Quat::dot` and `Quat::slerp` in `euc_math`'s `lib.rs`, tested in the new
`src/quat_tests.rs`. Provisional on: nothing (no dependencies). Choices made here:

- **The canonical slerp is physics' one, bit for bit.** Physics' rewind (lag-compensated hit
  tests, simulation), its tick interpolation and netcode's snapshot interpolation and press views
  already shared one algorithm on `det::atan2` and `det::sin`; `Quat::slerp` is that function with
  its operation order unchanged, and `slerp_matches_the_old_copies_bit_for_bit` holds it to a
  verbatim copy over 1,024 seeded pairs from 0.02 rad to π apart and 25 values of `t` in
  [−0.25, 1.25], plus equal, opposite, zero and NaN inputs, in normal and strict mode. Physics and
  netcode lose their copies with a mechanical change (the local function goes, the callers
  convert), so no simulation or replicated bit moves; their suites pass unchanged.
- **Endpoints are not special-cased.** The outline asked for exact endpoints. Returning `self` at
  `t = 0` and `rhs` at `t = 1` would change what netcode draws and what its press views send at
  those values (its extrapolation blend can call it with `t = 1`), so the result at
  each end is the endpoint renormalised, within 2 ulp per component (`slerp_endpoints`). Callers
  that need an endpoint exactly return it themselves, as tick interpolation (alpha 0 and 1) and
  rewind (fraction 0) already do. Said in the doc comment.
- **The asset pipeline keeps its slerp for now.** `ir::slerp` (on the platform's `acos` and
  `sin`) resamples linear rotation keys before clip compression, offline. On `Quat::slerp` its
  results moved by at most 1.8e-7 per component (4,000 seeded pairs at four spreads, 15 values of
  `t` each, measured on this branch), and the pipeline's other library tests passed. But cooked clips could still move by a quantisation step, so the move
  needs `ANIM_PROCESSOR_VERSION` bumped, and that version is in every asset's cache key
  (`cook.rs`, the `versions` input): two pinned key tests (`a_png_key_is_pinned_and_sheets_key_on_their_own_input`,
  `png_scene_and_sound_keys_are_pinned_and_ktx2_ignores_the_colour_default`) failed, and every
  game would recook every asset once for a one-ulp change. So it stays, with a comment saying
  why, until the animation processor's version keys only animation cooks (as APIPE-20 did for
  sprite sheets).
- **Animation keeps its own slerp.** `euc_animation`'s slerp runs on the fixed tick (clip
  sampling, aim and foot IK, on servers and in prediction) and uses `acos` and a different
  normalisation, so moving it would change every pose's bits. It stays, with a comment saying why.
- **Nlerps are out of scope.** Animation's `nlerp`, `euc_iso`'s figure `nlerp` and netcode's
  `smooth::toward` are normalised lerps, each with its own operation order; none is a slerp copy.

Still open:
- (Delegated, Decision Maker, 2026-12-08: since VER-41 animation's `acos` and `sin` are `det`'s, so only the optional move onto `Quat::slerp` is left, for the animation owner; batch42-ruling-a R1.) Animation onto `Quat::slerp` (or a `Quat::nlerp`/`slerp` pair on `det`) is a deliberate
  simulation change: pose hashes, predicted root motion and net-state tests would need
  re-checking. It is also the step that makes animation's sampling the same across platforms in
  strict mode, which its platform `acos` and `sin` are not today. A WP for the animation owner.
- One `Quat::nlerp` for the three nlerps, the same way, if their owners want it.
- (Filed as APIPE-48, batch42-ruling-a F1.) The asset pipeline's slerp onto `Quat::slerp`, once `ANIM_PROCESSOR_VERSION` keys only
  animation cooks (an asset-pipeline WP). Its clip resampling uses the platform's `acos` and
  `sin` and the anim cook step is not keyed `PerHost`, so two hosts can resample a key a ulp
  apart today; moving it and cooking in strict mode, or keying the step per host as audio's
  are, would close that.
- (Delegated, Decision Maker, 2026-12-08: accepted; callers return exact endpoints before the blend, batch42-ruling-a R1.) Person check: accept endpoints within 2 ulp of the inputs instead of exact (above).
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-a.md` R1, #779 (`95c3701b`) retro read on main: bit-identical to the three copies in both modes, no wire change; 2-ulp endpoints accepted; APIPE-48 filed; record `reviews/done-sweep/MATH-11.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). It has no dependencies.

### MATH-12 SoA batch kernels for culling and bounds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MATH-01, MATH-06 | done |

**Goal.** A view frustum, a plane and a sphere exist as math types, a box can be tested against
them one at a time, and batch kernels do the same for eight boxes per pass over SoA data, giving
the scalar answer bit for bit on every platform. World partition, the renderer and lighting can
cull, range-query and merge bounds through one implementation.

This is the half of the old MATH-06 that is not about `f64` positions (see MATH-06).

**Read first.** Module spec: What to build items 5, 6 and 7, "SIMD strategy", the API sketch
(Bounds and queries), the frustum row of the performance budgets, the culling row of Testing,
invariants 3 and 5, and the trap about benchmarks the optimiser removes. `euc_math/src/lib.rs`
(`Aabb`, `DAabb`), `src/matrix.rs` (`Mat4`, the reverse-Z projections and `look_to_rh`),
`src/det.rs` (what strict mode promises), `euc_world/src/spatial.rs` (`WorldFrustum`, the `f64`
frustum world partition wrote because this crate had none; it stays). An existing budget bench:
`euc_world/tests/bench_sphere_query.rs`.

**Change.** In `crates/core/euc_math`:
- `src/volumes.rs` (new): `Plane`, `Sphere`, `Containment`, `Frustum`, `Aabb::transformed`.
- `src/soa.rs` (new): `Vec3x8`, `Aabbx8`, `pack_aabbs`, `pack_world_aabbs`, `world_aabb_local`.
- `src/query.rs` (new): the batch kernels and their scalar references.
- `src/lib.rs`: `mod` lines and re-exports.
- `tests/bench_frustum_batch.rs` (new): the budget bench and a test of its scene.
- `Cargo.toml`: `euc_verify_harness` as a dev-dependency without its fixtures, for
  `bench::record`. `Cargo.lock` follows.

**API.**

```rust
// volumes
pub struct Plane { pub normal: Vec3, pub d: f32 } // inside: normal · p + d >= 0
impl Plane {
    pub const fn new(normal: Vec3, d: f32) -> Plane;
    pub fn from_point_normal(point: Vec3, normal: Vec3) -> Plane;
    pub fn signed_distance(&self, p: Vec3) -> f32;
    pub fn normalized(&self) -> Plane;
}
pub struct Sphere { pub center: Vec3, pub radius: f32 }
impl Sphere {
    pub const fn new(center: Vec3, radius: f32) -> Sphere;
    pub fn intersects_aabb(&self, aabb: &Aabb) -> bool;
}
pub enum Containment { Outside, Intersecting, Inside }
pub struct Frustum { pub planes: [Plane; 6] }
impl Frustum {
    pub const LEFT: usize = 0; pub const RIGHT: usize = 1; pub const BOTTOM: usize = 2;
    pub const TOP: usize = 3; pub const NEAR: usize = 4; pub const FAR: usize = 5;
    pub const ALL_PLANES: u8 = 0b11_1111;
    pub fn from_view_proj(view_proj: &Mat4) -> Frustum; // reverse Z, clip 0 <= z <= w
    pub fn test_aabb(&self, aabb: &Aabb) -> Containment;
    pub fn test_aabb_masked(&self, aabb: &Aabb, mask: &mut u8) -> Containment;
    pub fn test_sphere(&self, sphere: &Sphere) -> Containment;
    pub fn contains_point(&self, p: Vec3) -> bool;
}
impl Aabb { pub fn transformed(self, m: &Mat4) -> Aabb; } // Arvo; m affine

// soa
pub const LANES: usize = 8;
#[repr(C, align(32))] pub struct Vec3x8 { pub x: [f32; 8], pub y: [f32; 8], pub z: [f32; 8] }
#[repr(C, align(32))] pub struct Aabbx8 { pub center: Vec3x8, pub half_extents: Vec3x8 }
impl Aabbx8 {
    pub const EMPTY: Aabbx8; // NaN centres: outside everything, in no union
    pub const fn splat(aabb: Aabb) -> Aabbx8;
    pub fn lane(&self, lane: usize) -> Option<Aabb>;
    pub fn set_lane(&mut self, lane: usize, aabb: Aabb);
    pub fn clear_lane(&mut self, lane: usize);
    pub fn occupied(&self) -> u8;
}
pub const fn batches_for(count: usize) -> usize;
pub fn pack_aabbs(src: &[Aabb], out: &mut [Aabbx8]) -> usize;
pub fn pack_world_aabbs(src: &[DAabb], origin: WorldPos, out: &mut [Aabbx8]) -> usize;
pub fn world_aabb_local(b: DAabb, origin: WorldPos) -> Aabb;

// query
pub fn frustum_cull_batch(f: &Frustum, bounds: &[Aabbx8], out_visible: &mut [u8]);
pub fn frustum_classify_batch(f: &Frustum, plane_mask: u8, bounds: &[Aabbx8],
    out_visible: &mut [u8], out_inside: &mut [u8]);
pub fn sphere_overlap_batch(sphere: &Sphere, bounds: &[Aabbx8], out: &mut [u8]);
pub fn union_batch(bounds: &[Aabbx8]) -> Option<Aabb>;
pub fn union_of(boxes: &[Aabb]) -> Option<Aabb>;
pub fn bounds_of_points(points: &[Vec3]) -> Option<Aabb>;
pub fn transform_batch(m: &Mat4, bounds: &[Aabbx8], out: &mut [Aabbx8]);
```

**Steps.**
1. `Plane`, `Sphere` and `Frustum` in the local `f32` frame. `from_view_proj` takes the planes
   from sums and differences of the matrix's rows (Gribb and Hartmann) for the engine's clip
   volume, reverse Z with depth 1 at the near plane, and normalises them. The far plane of an
   infinite projection has no direction: it becomes "holds everything". A NaN anywhere makes a
   box outside, never visible.
2. The scalar tests are the reference. A box against a plane is two numbers: the centre's
   signed distance and the box's reach along the normal. `test_aabb_masked` tests only the
   planes in the mask and returns the planes the box straddles, for hierarchical culling.
3. The batch types are plain arrays, 32-byte aligned, eight lanes. A lane with no box has a NaN
   centre, which every kernel reads as outside everything, so a batch that is not full needs no
   count.
4. The kernels are loops over the eight lanes in safe Rust that the compiler vectorises for the
   target. No `core::arch` intrinsics: they need `unsafe`, which this crate forbids, and the
   same Rust source gives the same IEEE operations everywhere, which is what strict mode
   promises. Each kernel writes the scalar reference's expression term for term (Rust does not
   reorder or fuse float operations), and the tests compare bits. Results are a `u8` per batch,
   a bit per lane.
5. `pack_world_aabbs` takes `DAabb`s into a local frame: the centre is subtracted in `f64` and
   only then rounded, and half extents round up, so a box 100 km out packs as precisely as one
   at the world origin and never shrinks.
6. `bench_frustum_batch`: a million boxes against five planes (the far plane masked out), both
   answers taken, recorded per box through `euc_verify_harness::bench::record`.

**Tests.** `src/volumes.rs`: `plane_distance_and_normalisation`,
`frustum_planes_of_a_perspective_camera_face_inwards`,
`frustum_of_an_orthographic_box_is_that_box`,
`boxes_classify_as_outside_intersecting_or_inside` (NaN boxes and NaN frustums too),
`the_plane_mask_keeps_only_straddled_planes`,
`masked_and_unmasked_tests_agree_down_a_hierarchy` (20,000 parent and child boxes),
`a_box_test_is_never_wrong_about_a_point_it_holds`,
`spheres_classify_against_the_frustum_and_overlap_boxes` and
`a_transformed_box_holds_every_transformed_corner`. `src/soa.rs`: `layouts_are_pinned`,
`lanes_read_back_and_empty_lanes_are_none`,
`packing_fills_batches_in_order_and_pads_with_empty_lanes`,
`world_bounds_pack_precisely_far_from_the_world_origin` and
`packed_half_extents_never_round_below_the_world_box`. `src/query.rs`:
`frustum_batch_matches_the_scalar_test_for_every_box` (the gate: 100,003 boxes, three views),
`masked_batch_matches_the_masked_scalar_test_for_every_mask` (all 64 masks),
`sphere_batch_matches_the_scalar_test_for_every_box`,
`union_batch_matches_the_scalar_union_bit_for_bit`, `bounds_of_points_is_their_tight_box`,
`transform_batch_matches_the_scalar_transform_bit_for_bit`, `culling_results_are_pinned` (a
golden hash of the masks of a fixed scene) and `short_outputs_take_what_fits`.
`tests/bench_frustum_batch.rs`: `the_bench_scene_has_every_verdict` and the ignored
`bench_frustum_batch`.

**Settings.** None.

**Done when.** `cargo test -p euc_math`,
`cargo test --release -p euc_math --test bench_frustum_batch -- --ignored --nocapture` and
`cargo run -p xtask -- ci` pass.

**Review.** No `unsafe` and no intrinsic. No allocation in any kernel. The golden scene is built
without a platform `tan` or `sin`. A kernel and its scalar reference cannot drift apart without
a test failing. The bench does work the optimiser cannot remove (`black_box` on inputs and
outputs).

**Built (review).** As above. Choices made
here:
- **Portable kernels, no intrinsics** (step 4), decided under the owner's delegation of design
  choices: `euc_math` stays free of `unsafe`, and one Rust source gives the same bits on every
  machine. The module spec's "SIMD strategy" plans runtime AVX2 dispatch through `core::arch`;
  that is left as a later option, to be taken behind this budget row if the reference
  machine's bench shows the need. On x86-64 the compiler uses SSE2, four lanes at a time: in
  this container the bench measured 4.1 ns per box on an idle machine, against the budget's
  1.2 ns target and 2.5 ns hard limit, which the spec states for AVX2. A faster kernel would be
  held to the same bits by the tests here.
- **The batch unit is `Aabbx8`, not a growable SoA container**, so no math function allocates
  (invariant 5); callers keep a `Vec<Aabbx8>`.
- **Empty lanes are NaN centres** rather than a count per batch.
- **`Frustum` is `f32` and local**; `euc_world::WorldFrustum` stays the `f64` one for queries
  in world space. `pack_world_aabbs` is the bridge from world bounds to a local cull.
- **`Aabb::transformed` takes a `Mat4`** (its bottom row unread): there is no `Affine3` yet.
- `Aabb` keeps `Vec3` fields; `Vec3x4`, `Obb`, `Ray`, the ray queries and the conservative cone
  of the spec's lists are not built. `bounds_of_points` and `union_of` skip a NaN coordinate on
  its own axis only.
- No consumer is moved onto the kernels here: the renderer's and the spatial index's culling
  loops are theirs to change (REND and WPART-16 respectively).

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-21): MATH-12: run bench_frustum_batch on the reference machine and record its baseline in verify/baselines/reference/euc_math.json (the row exists, with no samples). If it is over the 2.5 ns hard limit there, as it is here, either the row is restated for SSE2 or intrinsic kernels are scheduled (they need euc_math on README §7.3's unsafe list).
- Person check (delegated, Decision Maker, 2026-11-21): approve the golden hash in culling_results_are_pinned: met; GOLDEN_CULL 0xcd25_e538_b812_357d passes (ci-logs/done-sweep/main-ci-9a64816a.log L5125); the scene uses no platform transcendental (fixed perspective matrix, query.rs:468 to :473) and the kernels only + − × ÷, abs, sqrt and comparisons, with no FMA or target-specific path in euc_math. reviews/done-sweep/batch14-ruling-c.md C8.
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-21): MATH-12: run culling_results_are_pinned (euc_math src/query.rs) on an ARM machine and on Windows; GOLDEN_CULL must hold there.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-c.md` C8, with check 2 met (delegated), the reference-machine bench carried to VER-20 and the ARM and Windows golden run to VER-23; record `reviews/done-sweep/MATH-12.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### MATH-13 A word-at-a-time `BitReader` refill

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** `euc_math`'s `BitReader` refills byte by byte. A refill that loads up to a word at a
time (bounded at the slice end, little-endian by construction, no `unsafe`) helps every decoder
on one code path. Filed by TRAN-23's plan ruling (`reviews/tran23-plan-review.md`, delegated
review, 2026-11-19, T23), as the simpler alternative to transport-only fast paths.

**Tests.** Every read width at every bit offset against today's reader, cut-short input giving
the same errors, and the transport and replication pins unchanged.

**Done when.** `cargo test -p euc_math -p euc_transport -p euc_replication`; `cargo run -p xtask
-- ci`; decoders' instructions before and after, reported.

**Built (review).** `BitReader::refill` loads eight bytes as one little-endian word
(`first_chunk::<8>` and `u64::from_le_bytes`, safe Rust) whenever eight bytes are left from the
next unread byte, and keeps the whole bytes that fit above the bits it holds (`(64 −
scratch_bits) / 8`); within eight bytes of the end it reads byte by byte as before. `pull`
refills only when the scratch word holds fewer bits than the read needs, instead of on every
read. The bit format, `BitWriter` and every public signature are unchanged.

Provisional on: nothing; the reader's results are the old reader's, checked bit for bit.

Choices made here:
- **No `unsafe`.** `euc_math` forbids it (`unsafe_code = "forbid"`), and the bounded slice
  load compiles to one unaligned 8-byte load, so Miri has nothing to check here.
- **The partial byte is not masked off.** A word load puts the next byte's low bits above
  `scratch_bits` too; they are the stream's own next bits, so the next refill ORs the same
  values over them and `pull` never returns them. Masking would cost two instructions per
  refill for no change in any result. The doc comment on `refill` states the invariant.
- **The old reader is kept in the tests** (`bits::tests::byte_reader`) as the reference:
  `every_width_at_every_offset_matches_the_byte_reader` reads every width from 0 to 65 after
  every prefix of 0 to 127 bits over inputs of 0 to 24 bytes, until both readers fail;
  `random_read_sequences_match_the_byte_reader` runs seeded sequences of every read (bits,
  bool, varints, ranged, quantised floats, quaternions, align, byte runs) over 3,000 random
  inputs and writer output cut short at every length, comparing each result, each error and
  `bits_remaining` after every call. An off-by-one in the refill fails both.
- **Decode benches in `euc_math`**, since transport's `bench_bitpack` times only encoding:
  `tests/bench_bits.rs` has `bench_bitunpack` (1,000,000 ranged 10-bit values) and
  `bench_bitunpack_mixed` (1,000,000 reads of widths 0 to 64 with a varint every eighth). They
  have no budget row, so `budgets-sync` has no baseline for them. Measured in a cloud container
  (release, median of 15 samples over several runs; instructions from callgrind over the decode
  function alone):

  | Bench | Before | After |
  |---|---|---|
  | `bench_bitunpack` | 1.60 to 1.88 ms, 28.25 M instructions | 0.53 to 0.69 ms, 14.17 M instructions |
  | `bench_bitunpack_mixed` | 17.5 to 18.1 ms, 104.9 M instructions | 12.3 to 12.8 ms, 68.06 M instructions |

- `read_bits` above 32 bits still takes two 32-bit pulls, and `read_bytes` still pulls a byte
  at a time; both give the same results faster than before, and changing them was not needed
  for this package.

Still open:
- (Delegated, Decision Maker, 2026-12-08: decided, unbudgeted reports; a decode budget comes with its owner and a VER-20 baseline, batch39-ruling-b R1.) Person check: whether the decode benches get a budget row in the math spec's Performance
  budgets table (and a baseline through `budgets-sync`), or stay unbudgeted reports.
- (Delegated, Decision Maker, 2026-12-08: decided, out of scope as built, batch39-ruling-b R1.) Person check: `euc_asset_format`'s own `BitReader` (BC texture blocks, `bc.rs`) is a separate
  type and was not changed.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-b.md` R1, #764 (`31ca41cd`) read on main; the refill checked against the byte reader at every width and offset; both checks decided; record `reviews/done-sweep/MATH-13.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). It has no dependencies.

### MATH-14 `Quat::from_axis_angle` through `euc_math::det`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** `Quat::from_axis_angle` takes its sine and cosine from `det::sin` and `det::cos`, so
every rotation built from an angle is the same bits on every platform in strict mode, as
`Vec2::from_angle` (MATH-09) and `Quat::slerp` (MATH-11) already are. Outside strict mode its bits
do not change. Gameplay's crate-private `rotation_about`, a `det` copy of it kept by GAME-48, goes.
Filed from GAME-48's Still open (gameplay-framework build spec).

**Read first.** This module's spec: "Deterministic mode" and the `Quat` sketch in the API
section. MATH-11's Built paragraph above (the same move for slerp). `euc_math/src/det.rs`: outside
strict mode each `det::` function calls the platform's own, so a `det` route keeps the old bits
there; inside it, `det::soft`, from IEEE basic operations only. The gameplay-framework build
spec's GAME-48 and `euc_gameplay`: `movement.rs` `rotation_about` and its callers, and
`tests/movement_strict.rs` (the pinned trace hash and `no_platform_transcendentals_in_the_crate`,
which bans `from_axis_angle(` in the crate today).

**Change.** `euc_math/src/lib.rs` (`Quat::from_axis_angle` and its doc comment) and
`src/quat_tests.rs` (tests). `euc_gameplay`: `rotation_about` is deleted from `src/movement.rs` and
its callers (`aim.rs`, `anim.rs`, `harness.rs`, `player.rs`, `plugin.rs`) call
`Quat::from_axis_angle`; `tests/movement_strict.rs` drops `from_axis_angle(` from its banned list
and keeps every platform transcendental in it. No other crate changes.

**API.** Unchanged:

```rust
impl Quat {
    /// `radians` about `axis` (normalised; a zero axis gives `w` alone), on `det::sin`/`det::cos`.
    pub fn from_axis_angle(axis: Vec3, radians: f32) -> Quat;
}
```

`euc_math` has no other constructor that takes an angle (no `from_rotation_x/y/z`, `from_euler`
or matrix rotation), so this is the whole route.

**Steps.**
1. `from_axis_angle`: `half.sin()` and `half.cos()` become `det::sin(half)` and `det::cos(half)`;
   the operation order is otherwise unchanged, which is what `rotation_about` already was.
2. Gameplay calls it and `rotation_about` goes; the guard stops banning `from_axis_angle(`.
3. Run every crate with strict-mode goldens (`set_strict(true)` in their tests) and every crate
   that builds rotations on the tick, and confirm no golden moves. A golden of a crate this
   package does not own that moves is reported, not re-pinned.

**Tests.** In `euc_math` (`quat_tests.rs`), over 16,384 cases (64 axes: zero, unit, tiny, huge
and seeded unnormalised; 256 angles: signed zeros, multiples of π/2, ±∞, NaN and seeded values
up to ±64π): `from_axis_angle_is_the_det_formula_bit_for_bit` in both modes;
`from_axis_angle_keeps_its_old_bits_outside_strict_mode` against the pre-MATH-14 function kept
verbatim; `from_axis_angle_strict_bits_are_pinned`, an FNV-1a hash of the strict-mode results (NaN
canonicalised). GAME-48's `a_scenarios_trace_hash_is_pinned_in_strict_mode`
(`0x66a669934b5a0fb2`) passes unchanged.

**Settings.** None.

**Done when.** The tests above pass; the strict-mode tests of `euc_gameplay`,
`euc_gameplay_weapons`, `euc_gameplay_topdown`, `euc_world`, `euc_iso`, `euc_env_water` and
`euc_animation` and the suites of physics, netcode and `euc_gameplay_net` pass unchanged;
`cargo run -p xtask -- ci` passes.

**Review.** Outside strict mode the bits are the old ones (the reference test); in strict mode
they are the `det` formula; no golden moved.

**Built (review).** `Quat::from_axis_angle` calls `det::sin(half)` and `det::cos(half)`, with
the rest of its operations in the old order, and has a doc comment saying simulation code may call
it. `euc_gameplay`'s `rotation_about` is deleted; its six call sites call `Quat::from_axis_angle`,
and `no_platform_transcendentals_in_the_crate` no longer bans `from_axis_angle(` (every platform
transcendental is still banned). Since VER-41 (#899) the crate's own scan is gone; `xtask check-det-math` guards `euc_gameplay` with every shared crate. Provisional on: nothing (no dependencies). Choices made here:

- **Route the one function, not a new one.** A `det_from_axis_angle` beside the old function would
  leave every other caller (gameplay's camera rig, netcode test fixtures, world and terrain
  placement, lighting) on the platform's trig and two names for one rotation. Outside strict mode
  `det::sin` and `det::cos` are the platform's own, so no caller's non-strict bits move
  (`from_axis_angle_keeps_its_old_bits_outside_strict_mode`, every input bit for bit).
- **The trace hash did not move, by construction.** `rotation_about` was `from_axis_angle`'s
  operations with the sine and cosine on `det`, which is now what `from_axis_angle` is, so GAME-48's
  strict-mode trace (`0x66a669934b5a0fb2`) is the same bits; the test passes unchanged.
- **No other golden moved.** Strict mode is switched on only in tests, and among those that call
  `from_axis_angle` only `euc_gameplay`'s does. The suites of every crate with a strict-mode test
  (`euc_gameplay`, `euc_gameplay_weapons`, `euc_gameplay_topdown`, `euc_world`, `euc_iso`,
  `euc_env_water`, `euc_animation`) and of `euc_math`, `euc_gameplay_camera`, `euc_physics`,
  `euc_netcode` and `euc_gameplay_net` pass with no file of theirs changed (153 test binaries).
- **The strict-mode pin canonicalises NaN.** A generated NaN's sign bit differs between x86 and ARM,
  so `from_axis_angle_strict_bits_are_pinned` hashes every NaN as `f32::NAN` and pins only finite
  bits and NaN-ness; the hash (`0xffb5930e87dc681f`) was taken on x86-64 Linux.
- **`euc_iso`'s `rotation_about` stays.** It is public renderer API and differs on a zero axis (it
  returns the identity, `from_axis_angle` returns `(0, 0, 0, cos)`), so it is not a copy.

Still open:
- `euc_gameplay_camera`'s rig rotation now uses the `det` route for free; its rotation lag (`exp`)
  and `euc_gameplay_topdown`'s follow camera (`exp`) run on the frame clock and are unchanged, as
  GAME-48 left them.
- `euc_iso::rotation_about` could become `from_axis_angle` behind its zero-axis check, if the
  renderer owner wants one route; its bits would not change.
- (Delegated, Decision Maker, 2026-12-08: carried to VER-23, batch39-ruling-b R2.) Person check: run `cargo test -p euc_math --lib from_axis_angle_strict_bits_are_pinned` on an ARM
  machine and on Windows (VER-23's cross-platform run) and see the same hash.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-b.md` R2, #792 (`603e357d`) read on main; no golden moved; the ARM and Windows hash carried to VER-23; record `reviews/done-sweep/MATH-14.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). It has no dependencies.

### MATH-15 One quaternion product, from-Euler and transform compose

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | — | done |

**Goal.** One quaternion product, one Euler-angle pair (`Quat::from_euler` and its inverse
`Quat::to_euler`) and one transform composition, in `euc_math` and on `det`, so scripts,
gameplay, the camera, animation and world placement share one deterministic implementation
instead of a dozen copies. Every caller that already had a copy gets the bits it got before.
Filed from SCRIPT-20's Still open (scripting build spec); the same move MATH-11 made for slerp
and MATH-14 for `from_axis_angle`.

**Read first.** This module's spec: "Deterministic mode", the `Quat` and `Transform` sketches in
the API section (`from_euler(order: EulerOrder, a, b, c)`, `mul_transform`) and module rule 1
(right-handed, Y up, −Z forward). The Built paragraphs of MATH-11 and MATH-14 above, GAME-48
(gameplay-framework build spec) and SCRIPT-20 (scripting build spec). `euc_math/src/lib.rs`
(`Quat`, `Transform`) and `det.rs`: outside strict mode each `det::` function is the platform's
own, so routing through `det` keeps the old bits there. `euc_script/src/rotation.rs` and
`interp.rs` (SCRIPT-20's product, normalise, Euler and compose) and `tests/rotation_strict.rs`
(the pinned strict hash). The copies, found by grep for the Hamilton product's `w` row
(`a.w * b.w - a.x * b.x - ...`) and for Euler and compose helpers over the workspace:

| Site | What | Side | What happens |
|---|---|---|---|
| `euc_script/src/rotation.rs` `mul`, `normalize`, `from_euler_degrees`, `transform_mul` | product, normalise, Euler (`yaw * pitch * roll`), compose | simulation (graphs on the fixed tick) | onto `euc_math`, bit for bit; the degree and non-finite guards stay |
| `euc_gameplay_camera` `quat_mul` (public), `shake.rs` | product; shake's `(yaw * pitch) * roll` | frame (camera) | callers use `*`; shake is `from_euler`, bit for bit; `quat_mul` stays one release as a deprecated wrapper |
| `euc_gameplay` `riding.rs` `qmul`, `aim.rs` `look_rotation` | product | simulation | `*`, bit for bit |
| `euc_animation/src/math.rs` `qmul`, `compose`; `tests/net.rs` `mul` | product; TRS compose with its own renormalise | simulation | `*` and `mul_transform`, bit for bit; animation's `qnorm` stays |
| `euc_world/src/instance.rs` `quat_mul`, `quat_normalised` | product, normalise | world placement | `*` and `normalize_or_identity`, bit for bit |
| `euc_vfx` `decal.rs` `mul`, `attach.rs` `quat_mul`; `euc_client` `scene_spawn.rs` `quat_mul`; `euc_iso` `figure.rs` `qmul`; `euc_materials` test rig `quat_mul`; `euc_script` test fixture `spin` | product | render, spawn, tests | `*`, bit for bit |
| `euc_netcode/src/smooth.rs` `quat_mul`, `compose`; `euc_physics` `ecs.rs` `quat_mul_normalized`, `query.rs`, `ragdoll.rs` `qmul`, `tests/tick_interp.rs`, `tests/ragdoll.rs` | product (the same four expressions) | simulation, replicated | not touched: networking and physics belong to another agent this round; listed for their owners |

**Change.** `euc_math/src/lib.rs` (`Mul`/`MulAssign for Quat`, `Quat::normalize_or_identity`,
`EulerOrder`, `Quat::from_euler`, `Quat::to_euler`, `Transform::mul_transform`,
`Mul for Transform`) and new `src/rotation_tests.rs`. `euc_script`: `rotation.rs` keeps only
the degree helpers, `interp.rs` calls `euc_math`, a new `quat.to_euler` node (`ir.rs`,
`nodes.rs`, `interp.rs`) and its test in `tests/rotation_pins.rs`. The copies in the table go,
mechanically. No settings, no layer edges, no new dependencies.

**API.**

```rust
impl Mul for Quat { type Output = Quat; }   // Hamilton product: `rhs` first, then `self`
impl MulAssign for Quat {}
impl Quat {
    /// Divided by its length; the identity for a zero or non-finite length.
    pub fn normalize_or_identity(self) -> Quat;
    /// Intrinsic: `A(a) * B(b) * C(c)`, each factor `from_axis_angle` (so `det`).
    pub fn from_euler(order: EulerOrder, a: f32, b: f32, c: f32) -> Quat;
    /// The inverse: `b` in [-PI/2, PI/2], `a` and `c` in [-PI, PI]; at gimbal lock `c` is 0.
    pub fn to_euler(self, order: EulerOrder) -> (f32, f32, f32);
}
#[non_exhaustive]
pub enum EulerOrder { XYZ, XZY, YXZ, YZX, ZXY, ZYX }
impl EulerOrder {
    pub const YAW_PITCH_ROLL: EulerOrder;   // YXZ: yaw about +Y, pitch about +X, roll about +Z
    pub const ALL: [EulerOrder; 6];
    pub const fn axes(self) -> [usize; 3];
}
impl Transform {
    /// `self * child`: translation `self.transform_point(child.translation)`, rotation the
    /// product, scale per axis.
    pub fn mul_transform(&self, child: &Transform) -> Transform;
}
impl Mul for Transform { type Output = Transform; }
```

`Transform::inverse` and `transform_point` already exist and use only `+ - * /`, so they stay as
they are. `Quat::look_to` (in the spec's sketch) is not built here: see Built.

**Steps.**
1. `Mul for Quat` with the copies' four expressions in their order; `normalize_or_identity` as
   the script's and world's `normalize`. Test them against verbatim copies over awkward inputs.
2. `from_euler` as three `from_axis_angle` factors multiplied left to right, which is exactly
   what the script's `from_euler_degrees` and the camera shake did; `to_euler` by Bernardes and
   Viollet's direct method on `det::atan2` and `sqrt`.
3. `mul_transform` as the script's `transform_mul`.
4. The script nodes call them; `tests/rotation_strict.rs`'s hash must not move. Add
   `quat.to_euler` if it is a thin wrapper.
5. Replace each copy in the table that gives the same bits; keep and list any that does not.
6. Run the suites of every crate touched and every crate with a strict-mode golden.

**Tests.** In `euc_math` (`rotation_tests.rs`): `product_is_the_old_formula_bit_for_bit` (about
145,000 pairs of unit, unnormalised, tiny, huge, zero, signed-zero, infinite and NaN quaternions,
`*` and `*=`); `product_composes_rotations_right_first`; `normalize_or_identity_is_the_old_function_bit_for_bit`;
`from_euler_is_the_det_formula_bit_for_bit` (all six orders, 4,096 angle triples from signed
zeros, multiples of π/2, ±∞, NaN and seeded values to ±8π, in both modes);
`from_euler_keeps_the_old_script_bits_outside_strict_mode` (against the script's function with
the platform's `sin` and `cos`, as before MATH-14); `from_euler_follows_the_axis_conventions`;
`euler_round_trips_away_from_gimbal_lock` (angles back within 2e-4 rad with the middle angle at
least 0.05 rad from the lock, 24,000 cases; any rotation back within 2e-6 per component up to
sign, 24,000 cases); `euler_at_gimbal_lock_keeps_the_rotation_and_puts_the_turn_first`;
`to_euler_reads_single_axis_turns_and_ignores_length`; `euler_strict_bits_are_pinned` (FNV-1a
hashes of strict-mode `from_euler` and `to_euler` results, NaN canonicalised);
`mul_transform_is_the_old_composition_bit_for_bit`; `compose_then_inverse_round_trips`. In
`euc_script`: `to_euler_node_round_trips_from_euler`; `strict_rotation_nodes_are_pinned`
unchanged.

**Settings.** None.

**Done when.** The tests above pass; the suites of `euc_math`, `euc_script`,
`euc_script_bindgen`, `euc_animation`, `euc_gameplay`, `euc_gameplay_camera`,
`euc_gameplay_weapons`, `euc_gameplay_topdown`, `euc_world`, `euc_vfx`, `euc_iso`,
`euc_client`, `euc_materials`, `euc_env_water`, `euc_physics`, `euc_netcode` and
`euc_gameplay_net` pass with no golden changed; `cargo run -p xtask -- ci` passes.

**Review.** Each replaced copy is the same expressions in the same order (or a provably equal
rewrite, stated); the reference tests run both modes; no pinned hash or golden moves.

**Built.** As above: the product, `normalize_or_identity`, `EulerOrder`,
`from_euler`, `to_euler` and `mul_transform` in `euc_math`, tested in `src/rotation_tests.rs`;
the script nodes and every copy in the table outside networking and physics call them.
Provisional on: MATH-11 and MATH-14 (done; `from_euler` builds on `from_axis_angle`'s `det`
route), SCRIPT-20 (done). Choices made here:

- **The spec's signature, with glam's meaning.** `from_euler(order, a, b, c)` takes the angles
  in the order the axes are named and is intrinsic (`A(a) * B(b) * C(c)`), as the module spec
  sketches it and as glam's `EulerRot` reads, so `from_euler(YXZ, yaw, pitch, roll)` is the
  outline's `(order, yaw, pitch, roll)` and SCRIPT-20's `yaw * pitch * roll`.
  `EulerOrder::YAW_PITCH_ROLL` names that order for gameplay. Only the six Tait-Bryan orders;
  the enum is `#[non_exhaustive]` so proper Euler (`XYX` and so on) or extrinsic forms can come
  later without breaking callers.
- **`from_euler` is three `from_axis_angle` factors, multiplied left to right.** That is exactly
  what the script node and the camera shake computed, so both keep their bits; an angle of 0 is
  exactly the identity factor, which is how the script node keeps its "non-finite angle counts as
  no turn" guard with no extra branch. A closed-form product of half-angle sines and cosines
  would save a few multiplies but change every caller's bits.
- **`to_euler` by Bernardes and Viollet (2022)**, the direct quaternion method scipy uses: one
  algorithm for all six orders, only `det::atan2` and `sqrt` (no `asin`, which `det` lacks), and it
  needs no unit input. At gimbal lock (the middle angle within 1e-6 of ±π/2) the last angle is 0
  and the first carries the turn, so a yaw-pitch-roll camera looking straight up keeps its yaw.
  Round trips: angles within 2e-4 rad at least 0.05 rad from the lock, rotations within 2e-6.
- **`normalize_or_identity`, not `normalize`.** The name says what a zero gives. It is the
  script's and world's function (divide by the length); `euc_iso`'s figure `qnorm` (multiplies by
  `1 / n`) and animation's `qnorm` (`1 / sqrt(dot)`, a 1e-20 floor) give different bits and keep
  their own.
- **Copies replaced only where the bits match, and each proved.** Every product copy outside
  networking and physics is the same four expressions (some list `w` first, which changes no
  bit), so each became `*`; nested calls kept their grouping (`a * (b * c)` where the copy had
  `qmul(a, qmul(b, c))`). Animation's `compose` is `mul_transform` plus its own `qnorm` on the
  rotation: its translation `parent.t + rotate(scale ⊙ t)` is `rotate(t ⊙ scale) + parent.t`
  bit for bit, since IEEE `+` and `*` are commutative. The camera shake is `from_euler` exactly.
- **Two yaw-pitch products stay products.** Gameplay's `aim::look_rotation` and the camera rig's
  `yaw * pitch` are `from_euler(YXZ, yaw, pitch, 0.0)` mathematically, but multiplying by the
  identity roll factor can turn a `-0.0` component into `+0.0`, so they use `*` and not
  `from_euler`.
- **`euc_gameplay_camera::quat_mul` is deprecated, not deleted.** It is public; games outside
  this repository may call it. It is now `a * b`.
- **`quat.to_euler` is built; `quat.look_to` is not.** The first is three lines over
  `Quat::to_euler` (degrees, laid out as `quat.from_euler` reads them). `Quat::look_to` would
  need new math: a basis-to-quaternion conversion exists only privately in `spline.rs`
  (`rotation_from`, orthonormal input only), and a public one has to choose what a zero or
  up-parallel `forward` gives. Not a thin wrapper, so it stays open.
- **No golden moved.** SCRIPT-20's `strict_rotation_nodes_are_pinned` (`15578453476350865670`)
  passes unchanged, as do GAME-48's trace hash and every suite in Done when. The new strict
  pins (`0xbb409551cd9ecf35` for `from_euler`, `0x907546743e75e286` for `to_euler`) were taken
  on x86-64 Linux.

Still open:
- Netcode's `smooth.rs` `quat_mul` and `compose`, and physics' `ecs.rs` `quat_mul_normalized`,
  `query.rs`'s inline product, `ragdoll.rs` `qmul` and the products in its `tick_interp.rs` and
  `ragdoll.rs` tests are the same expressions as `Quat * Quat` and can become `*` with no bit
  change; their owners' crates were out of scope this round (the NETC-04 note above asked for
  exactly this).
- `Quat::look_to(forward, up)` from the spec's sketch, built on `spline.rs`'s `rotation_from`
  once its degenerate inputs are decided; then a `quat.look_to` node.
- `euc_iso::rotation_about` (MATH-14's listing) and its figure `qnorm`, and animation's `qnorm`,
  could move onto `euc_math` as deliberate bit changes by their owners.
- Remove the deprecated `euc_gameplay_camera::quat_mul` after a release.
- Decided (delegated, Decision Maker, 2026-12-08), batch47-ruling-b.md B2. the Euler convention (angles in axis order, intrinsic; `YAW_PITCH_ROLL` = `YXZ`)
  and the gimbal-lock choice (last angle 0, first carries the turn).
- Carried to VER-23 (batch47-ruling-b.md B2). run `cargo test -p euc_math --lib euler_strict_bits_are_pinned` on ARM and
  Windows (VER-23's cross-platform run) and see the same hashes.
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch47-ruling-b.md` B2: MARK WITH CARRY (VER-23), on SCRIPT-20's marking (`reviews/done-sweep/batch48-ruling-b.md` B3); record `reviews/done-sweep/MATH-15.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

## Module rules for implementers

1. Right-handed, Y-up, −Z forward, metres, radians.
2. Store and send `WorldPos`; compute in local `f32`; never cast `WorldPos` components to `f32`.
3. Strict mode is bit-identical on every supported target.
4. RNG, noise and quantiser outputs never change without a person approving the new goldens.
5. No heap allocation in math functions except spline construction.
6. Every approximation has a documented, tested error bound.

### MATH-16 A rotation from three axes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | MATH-15 | review |

**Goal.** From a game's feedback list, entry 6. Each game wrote its own turn from a right, an up and a forward to a quaternion.

**Built (review).** `Quat::from_basis(x, y, z)`, for three unit axes at right angles. The renderer's own
copy now calls it.

**Tests.** `euc_math`'s quaternion tests: it undoes `Quat::rotate` for turns about every axis, half turns
included.

**Spec.** [math.md](../../modules/core/math.md).
