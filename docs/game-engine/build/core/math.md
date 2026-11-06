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
| P3b | M | MATH-02 | todo |

**Goal.** Strict mode covers `exp`, `ln` and `pow` with bit-identical results on every target, and
one function reports every approximation's tested error bound.

**Tests.** Golden bits at 1,000 inputs per function; bound tests at 10⁶ samples (10⁷ in the
`#[ignore]`d long run).

**Done when.** `cargo test -p euc_math`; `cargo run -p xtask -- ci`.

**Review.** Implementations from IEEE basic operations only, like `det::soft`.

### MATH-06 `f64` world v2: `DAabb`, `QuantizedWorldPos`, SoA kernels

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | MATH-01, WPART-01 | todo |

**Scope.** `DAabb`, cell-relative `QuantizedWorldPos`, SoA batch kernels for culling and bounds, and
the precision soak (≤ 0.1 mm anywhere in a 100 km world).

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

## Module rules for implementers

1. Right-handed, Y-up, −Z forward, metres, radians.
2. Store and send `WorldPos`; compute in local `f32`; never cast `WorldPos` components to `f32`.
3. Strict mode is bit-identical on every supported target.
4. RNG, noise and quantiser outputs never change without a person approving the new goldens.
5. No heap allocation in math functions except spline construction.
6. Every approximation has a documented, tested error bound.
