# Math build spec (`euc_math`)

| | |
|---|---|
| Module spec | [core/math.md](../../modules/core/math.md) |
| Crates | `euc_math` (L0) |
| Level now | v1 partial plus phase 3 quantisers, bit packing and determinism helpers |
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
  splines, the agent surface. Settings: 2 keys, none live.

> **From NETC-04's review.** `Quat` has `inverse` but no product. Netcode keeps local
> quaternion product, normalise and nlerp helpers in `euc_netcode/src/smooth.rs` until
> `euc_math` adds `Quat` multiplication (and normalise); then those helpers go. A note for the
> math owner, not a Decided item.

## Work packages

### MATH-01 `Vec4`, `Vec3A`, `Mat3` and `Mat4`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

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

### MATH-02 Strict mode at boot and the FP-environment check

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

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

### MATH-03 Noise

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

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

### MATH-04 Splines with arc-length parameterisation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | MATH-01 | review |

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

### MATH-05 Deterministic `exp`, `ln`, `pow` and the error-bound report

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | MATH-02 | review |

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

### MATH-06 `f64` world v2: `DAabb`, `QuantizedWorldPos`, SoA kernels

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | MATH-01, WPART-01 | todo |

**Scope.** Cell-relative `QuantizedWorldPos`, SoA batch kernels for culling and bounds, and
the precision soak (≤ 0.1 mm anywhere in a 100 km world). `DAabb` itself was built with WPART-01,
which needed it for cell bounds; this WP adds what the module spec lists beyond that.

**Spec.** Task slicing steps 3 and 4; [Evolution path](../../modules/core/math.md#evolution-path) v2.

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
| P7 | L | MATH-06 | todo |

**Scope.** Determinism across PC, consoles, ARM and WASM; wider SIMD where present; GPU header
generation; auto-tuned quantisation from replication telemetry.

**Spec.** [Evolution path](../../modules/core/math.md#evolution-path) v3.

### MATH-09 The usual `Vec2` operations

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | — | review |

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

### MATH-10 Poisson-disc sampling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | — | review |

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


### MATH-11 One quaternion slerp

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | todo |

**Scope.** `Quat::slerp` in `euc_math`, on the deterministic `det::` functions, in place of the four copies
(physics' `rewind.rs`, which tick interpolation reuses, and the others the WP lists when it
starts). Each caller's results stay bit for bit, or its goldens are listed and reviewed. Tests:
endpoints exact, the short arc, a small-angle pair, and each caller's existing tests unchanged.

**Spec.** This module's spec; physics spec (REND-17's note on the shared slerp).

## Module rules for implementers

1. Right-handed, Y-up, −Z forward, metres, radians.
2. Store and send `WorldPos`; compute in local `f32`; never cast `WorldPos` components to `f32`.
3. Strict mode is bit-identical on every supported target.
4. RNG, noise and quantiser outputs never change without a person approving the new goldens.
5. No heap allocation in math functions except spline construction.
6. Every approximation has a documented, tested error bound.
