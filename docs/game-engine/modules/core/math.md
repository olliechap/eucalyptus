# Math (`euc_math`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | core |
| Layer | L0 Foundation |
| Crate(s) | `euc_math` |
| Depends on | None (pure library; `Reflect` impls for math types live in [reflection](reflection.md), which depends on math) |
| Used by | Every crate that touches space, time curves, randomness or network-compressed vectors: [platform](platform.md), [reflection](reflection.md), [diagnostics](diagnostics.md), all of L1–L6 |
| Phase first needed | P1 (v1), v2 by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** 2D and 3D vectors, quaternions, transforms, AABBs, world positions, and PCG32 `Rng` streams. `matrix` adds `Vec4`, `Vec3A` (16-byte aligned, zero fourth lane), `Mat3` and column-major `Mat4`: `from_transform`, `perspective_rh_reverse_z` (infinite far), reverse-Z `orthographic_rh`, `look_to_rh`, `inverse` (cofactors in `f64`, `None` when singular), `transpose`, `mul_vec4`, `transform_point` and `project_point`, and `Mul`. The renderer uses them (REND-01); a renderer test checks its view and projection matrices against its old implementation within 1e-6. `Vec4` and `Mat4` are 4-byte aligned for now, as the build spec sketches them; the 16-byte alignment in Data formats comes with the SIMD types. `apply_settings(strict)` takes `math.strict` at boot (`euc_client` applies `ClientDesc::strict_math` for windowed and headless clients before the game starts). `assert_fp_environment` panics in debug builds when the thread flushes denormals (FTZ), reads them as zero (DAZ) or rounds other than to nearest; the client checks at boot and each frame. It checks by behaviour (`fp_environment`, a few `black_box`ed operations) rather than reading MXCSR or FPCR, so `euc_math` stays free of `unsafe`; `euc_platform/tests/fp_environment.rs` sets each MXCSR mode for real and proves it is caught.

**Done (phase 3).** `Rng::stream` derives state and increment with SplitMix64 from `seed ^ mix64(stream)` (the stream id is mixed first, so small numeric ids do not cancel against the seed); `range_u32` is Lemire's multiply-shift with rejection, so unbiased; `f64` and `chance` helpers; golden values pin the first outputs. Every seeded sequence in the engine changed with this; the tests of the crates that use `Rng` (gameplay, audio, weather, VFX, animation, verification, navigation) still pass. `HashRng` is the stateless counter-based generator. Quantisers in `quant`: floats in a range to 1 to 32 bits (round to nearest, error at most half a step, `bits_for_precision`), `QuantizedVec3<BITS>`, octahedral unit vectors (`OctNormal16`, `OctNormal32`, any width per axis), and smallest-three `QuantizedQuat` at 29, 32 and 47 bits, every one tested against its bound over 10⁵ random inputs. `bits` has `BitWriter` (a 64-bit scratch word flushing 32-bit little-endian words into a caller's buffer) and `BitReader`, with ranged integers, zig-zag and unsigned varints, quantised floats, quaternions and byte runs; neither allocates or panics, and both return `BitError::Overrun` at the end of the buffer. `det` has `set_strict` and `sin`, `cos` and `atan2` that use `det::soft` (implementations from IEEE basic operations in `f64`, so identical on every platform) when strict mode is on, and the fixed-tree `det_sum`.

**Done (noise and splines).** `noise::Noise` (MATH-03) is a seeded field with `value2`, `perlin2`, `perlin3`, `simplex2`, `simplex3`, `fbm3(p, octaves, lacunarity, gain)` and `domain_warp3(p, amplitude, frequency)`, all in [−1, 1] and allocation-free. Gradients come from a SplitMix hash of the lattice coordinates keyed by the seed (the design above), not a permutation table, so fields never repeat; the build plan's review line asked for tables drawn from `Rng`; the hash was accepted instead (delegated review, Decision Maker, 2026-11-20, `reviews/done-sweep/batch1-ruling-b.md` B15). Perlin is the improved form (quintic fade, unit edge gradients scaled by 2/√N). The simplex functions are classic simplex noise in Gustavson's formulation, not OpenSimplex2, scaled by their measured peaks and clamped. Golden values at 16 points pin each function; the tests also check the range over 10⁵ samples, seeds, zeros on the lattice and continuity. `spline::Spline` (MATH-04) takes `SplineKind::CatmullRomCentripetal` (through every point, ends mirrored) or `SplineKind::Bezier` (3n + 1 points) and stores each segment as a cubic. Construction builds a 32-sample-per-segment arc-length table with 5-point Gauss-Legendre quadrature and double-reflection rotation-minimising normals at the same samples; `sample`, `tangent`, `length`, `t_at_distance` (table search plus a Newton step) and `frame_at_distance` (forward −Z along the tangent, up +Y the transported normal) do not allocate. `with_anchor` and `sample_world` place it at a `WorldPos`. `MathError` covers too few points, a Bézier count that is not 3n + 1, repeated Catmull-Rom points and non-finite input. Tests check arc length and `t_at_distance` within 0.1% of a dense polyline, a helix's frames for flips and for the twist its torsion predicts, Bézier endpoints and tangents, and the errors.

**Done (glyph grids).** `glyph_grid::GlyphGrid` is the layout of a font drawn from fixed-size glyphs in one image: a cell's rectangle, the line height and whole-pixel pen positions for text with `\n`. The canvas `BitmapFont` (renderer) and the UI's bitmap fonts both use it.

**Done (sight volumes, VFX-11, done).** `sight::SightVolume` is a sight-blocking medium in world space: a centre, a `SightShape` (`Sphere { radius }` or `Box { half_extents, rotation }`) and a `core_depth`, the optical depth along the core line (a sphere's diameter, a box's shortest axis through its centre). `optical_depth(from, to)` is the extinction (core depth over core length) times the length of the segment inside the shape: a sphere quadratic or an oriented-box slab test using only + − × ÷ and sqrt, with the endpoints ordered first, so reversed endpoints give the same bits and the result is bit-identical on every target. Gameplay's line of sight, bots' perception and VFX's occluding smoke share it. It has no serde derive, since `euc_math` has no dependencies; a crate that stores one serialises its fields.

**Done (one smoke cap, VFX-25, done).** `MAX_LIVE_SIGHT_BLOCKERS` (64) is the one bound on sight-blocking volumes live at once: gameplay refuses smoke past it, and VFX's `MAX_OCCLUDERS` and its composite shader's loop bound are defined as it.

**Done (Vec2 operations, MATH-09, done).** `Vec2` has `X`, `Y`, `splat`, `length_squared`, `distance`, `distance_squared`, `try_normalize` (`None` for a zero, subnormal or non-finite length), `perp` (+90°), `from_angle` and `to_angle` (through `det::cos`, `det::sin` and `det::atan2`, so simulation code may call them), `min`, `max` and `abs`; `Vec2` and `Vec3` both have `Neg`, `Div<f32>`, `f32 * v`, `+=`, `-=`, `*= f32` and `/= f32`, with `glam`'s names. `det::soft::atan2` now gives -π for `(-0.0, x < 0)`, as IEEE does, where it gave π.

**Done (Poisson-disc sampling, MATH-10, done).** `distributions::poisson_disc(rng, bounds, min_distance, max_tries, accept)` is Bridson's algorithm over a grid of `r / √2` cells, with an `accept` filter for masks. Points come in generation order, and the same `Rng` state gives the same points on every platform. Annulus candidates are drawn by rejection, with only `+ - * /`, so this holds without strict mode. The pattern grows from one seed point, so a region a mask cuts off gets none. A bad distance or bound returns `MathError::NonFinite`, and a grid over 2²⁴ cells returns `MathError::GridTooLarge`.

**Done (deterministic `exp`, `ln` and `pow`, and the error-bound report, MATH-05, done).** Strict mode covers `det::exp`, `det::ln` and `det::pow`: `det::soft` builds them from IEEE basic operations in `f64` (a Cody-Waite reduction and Taylor terms for `exp`, the bits' exponent and 2 atanh for `ln`, `e^(y ln|x|)` with C `powf`'s special cases for `pow`), pinned by golden bits at 1,000 inputs per function. `error_bounds()` returns every approximation's tested bound (the six strict transcendentals at 1 ulp, the octahedral normals and the quaternion widths in degrees), each measured at 10⁶ inputs in tests and 10⁷ in the ignored long run.

**Done (`DAabb`, with WPART-01, done).** World-space `f64` bounds as two `WorldPos` corners: `from_center_half_extents`, `union`, `contains_point`, `contains`, `intersects` (touching counts), `center`, `size` and `relative_to` (local `f32` bounds, debug-asserting `MAX_LOCAL_RANGE`).

**Done (cell-relative world positions and the precision soak, MATH-06, done).** `world_quant::QuantizedWorldPos` packs a `WorldPos` into step numbers inside a `CellFrame` (a cell's minimum corner, its size, and a vertical range of ±2,048 m by default around a reference height; given as numbers, because `CellId` and `GridDesc` are world partition's, above this crate). `QuantBits::U16` is 2 × 16 + 22 bits and `U24` is 2 × 24 + 30. Encoding takes the step that holds the position and decoding returns its middle, in `f64` basic operations only, so the error is at most half a step per axis (0.98 mm horizontally and 0.49 mm vertically at `U16` in a 128 m cell, 3.8 µm at `U24`), a decoded position never leaves its cell, and it re-encodes to the same bits. A position outside the frame clamps (`CellFrame::contains` is the check) and NaN is step 0. `WorldPos::encode` is the short form, which takes a `&CellFrame` where the sketch below takes a bare origin; `BitWriter::write_world_pos` and `BitReader::read_world_pos` carry it; `error_bounds()` has a row per width in the new `BoundUnit::Metres`; golden bits pin the encoding. The precision soak (`tests/precision_soak.rs`) flies seven paths across a 100 km world with a local origin that snaps to a 1 km grid and follows the viewer at 2 km: over 272,396 points the local `f32` round trip is off by at most 0.061 mm on an axis wherever the origin is within 2,048 m per axis, local coordinates are the same bits anywhere in the world for origins on whole metres, and `f64` positions drift under a micrometre over 10,000 steps at the world's edge. The 0.1 mm promise is per axis: in 3D the worst point was 0.101 mm off.

**Done (culling volumes and SoA batch kernels, MATH-12, done).** `volumes` has `Plane`, `Sphere`, `Containment` and `Frustum` in a local `f32` frame: `Frustum::from_view_proj` takes six inward unit planes from a reverse-Z view-projection matrix (the far plane of an infinite projection holds everything), `test_aabb`, `test_aabb_masked` (tests the planes in a mask and returns the ones the box straddles, for hierarchical culling), `test_sphere` and `contains_point`; `Sphere::intersects_aabb`; and `Aabb::transformed` (Arvo's method, by an affine `Mat4`). `soa` has `Vec3x8` and `Aabbx8`, plain 32-byte-aligned arrays of eight lanes where an unused lane has a NaN centre and counts as outside everything, `pack_aabbs`, and `pack_world_aabbs`, which takes `DAabb`s into a local frame with the subtraction in `f64` and half extents rounded up. `query` has the batch kernels: `frustum_cull_batch`, `frustum_classify_batch` (a plane mask in; visible and wholly-inside bits out), `sphere_overlap_batch`, `union_batch` and `transform_batch`, with `union_of` and `bounds_of_points` beside them. The kernels are safe Rust loops the compiler vectorises, with no intrinsics, and each gives its scalar reference's answer bit for bit (tests compare 100,003 boxes against three views, all 64 plane masks, and a golden hash). `bench_frustum_batch` records the budget row; with SSE2 only it measured 4.1 ns per box in a cloud container, over the 2.5 ns limit the table states for AVX2, and its baseline is not recorded yet; intrinsic kernels are a later option if the reference machine shows the need. Not built from the lists below: `Vec3x4`, `Obb`, `Ray` and the ray queries, the conservative cone, `Affine3`, runtime AVX2 dispatch.

**Built (word-at-a-time `BitReader` refill, MATH-13, done).** `BitReader` refills its 64-bit scratch word with one little-endian 8-byte load whenever eight bytes are left, keeping the whole bytes that fit, and byte by byte within eight bytes of the end; it refills only when a read needs more bits than it holds. Safe Rust; the bit format and every result, error and `bits_remaining` are the old reader's, which the tests keep as the reference (every width at every offset, random read sequences, cut-short input). `tests/bench_bits.rs` adds the decode benches `bench_bitunpack` (1M ranged 10-bit values: about 1.7 ms to 0.6 ms, 28.3 M to 14.2 M instructions) and `bench_bitunpack_mixed` (about 17.7 ms to 12.5 ms), with no budget row.

**Built (one quaternion slerp, MATH-11, done).** `Quat::dot` and `Quat::slerp`: the shortest arc on `det::atan2` and `det::sin`, a normalised lerp above a cosine of 0.9995, and `self` when the blend has no length; strict mode makes it the same on every platform. It is the slerp physics' rewind and tick interpolation and netcode's interpolation already used, with the same operation order, so their bits are unchanged (tested against the old copy in both modes); both now call it. The endpoints are the inputs renormalised, within 2 ulp, not special-cased. Animation keeps its own `acos` slerp, since moving it would change simulation bits. `Quat::slerp_strict` is the same slerp on `det::soft` whatever the process-wide mode, for a tool whose output is shared between hosts; the asset pipeline resamples clips with it (APIPE-48, done).

**Built (`Quat::from_axis_angle` through `det`, MATH-14, done).** `Quat::from_axis_angle` takes its sine and cosine from `det::sin` and `det::cos`, so in strict mode every rotation built from an angle is the same bits on every platform; outside strict mode its bits are unchanged (tested against the old function over 16,384 axis and angle pairs, and the strict-mode results are pinned by a hash). `euc_math` has no other constructor that takes an angle. Gameplay's `det` copy, `rotation_about`, is gone.

**Built (one quaternion product, Euler angles and transform composition, MATH-15, done).** `Quat * Quat` (and `*=`) is the Hamilton product, the rotation on the right first, in the operation order every copy in the engine used. `Quat::normalize_or_identity` divides by the length, or gives the identity for a zero or non-finite one. `EulerOrder` names the six Tait-Bryan orders (`YAW_PITCH_ROLL` is `YXZ`: yaw about +Y, then pitch about +X, then roll about +Z); `Quat::from_euler(order, a, b, c)` is `A(a) * B(b) * C(c)`, each factor `from_axis_angle`, so on `det`; `Quat::to_euler(order)` inverts it by the direct quaternion method of Bernardes and Viollet on `det::atan2` (middle angle in [−π/2, π/2], the others in [−π, π]; at gimbal lock the last angle is 0 and the first carries the turn). `Transform::mul_transform` (and `Transform * Transform`) is `parent * child` in TRS form. Strict-mode results are pinned by hashes; outside strict mode the bits are those the replaced copies gave. The script nodes, gameplay, the camera, animation, world instances, VFX, the client and `euc_iso` now call them; netcode and physics keep their copies (their owners' crates).

**Built (`tan`, `asin`, `acos` and two `f64` forms in `det`, VER-41, done).** `det::tan`, `det::asin`, `det::acos`, `det::tan_f64` and `det::exp_f64` call the platform's function with strict mode off, so callers moved onto them keep their bits, and `det::soft`'s with it on: `tan64` is the sine over the cosine polynomial of one reduction, `asin64` and `acos64` are `atan2_64` of `x` and `sqrt((1 - x)(1 + x))`; `-0` keeps its sign. `error_bounds()` has rows for `det::tan` (|x| ≤ 1000), `det::asin` and `det::acos` (|x| ≤ 1) at 1 ulp, each measuring 0 at 10⁶ inputs. `perspective_rh_reverse_z` takes its `tan` from `det`, and `quat_angle_degrees` its `asin` from `soft`. Shared crates are held to `det` by `xtask check-det-math` (verification's VER-41); `det`'s own non-strict branches carry an item allow.

**Still to do.** `Affine3`, intrinsic or wider SIMD kernels, `Obb`, `Ray` and the ray queries, fixed point (`Fixed32`, `Fixed64`, first needed by a rollback mode in v2), `f16`, OpenSimplex2, Worley and ridged noise, `f64` noise inputs and the 8-wide batch API, Hermite and uniform B-spline curves, closed splines, `closest_distance`, the `bench_noise` and `bench_spline` benchmarks, the error-bound report, 10⁷-sample bound tests and the agent surface. The smallest-three bounds measured here (0.5°, 0.26° and 0.008° at 29, 32 and 47 bits) are looser than this spec's design targets (0.3°, 0.15° and 0.005°), which plain smallest-three quantisation does not reach; `max_error_degrees` returns the measured bounds.

**`det::pow_f64` (TRAN-36, done).** `det::pow_f64` and `soft::pow64`, the `f64` form of strict-mode `pow` with the same special cases, for the transport conditioner's seeded jitter.

**Built (a rotation from three axes, MATH-16, review).** `Quat::from_basis(x, y, z)`.

## Purpose and scope

`euc_math` is the shared numeric vocabulary of the engine: vectors, matrices, quaternions,
transforms, bounds, random numbers, noise, curves and the compact encodings used on the wire.
Two engine-wide requirements shape it. **GTA scale** needs positions that stay precise anywhere in
a 100 km × 100 km world, so world positions are `f64` (`WorldPos`, decision D11) and everything
GPU- or physics-facing is converted to camera- or island-relative `f32`. **Competitive netcode**
needs determinism and compactness: a cross-platform-deterministic float mode, fixed-point types
for rollback games, seeded random streams that split per system and per entity, and quantised
quaternions and vectors that fit the bandwidth budget.

**In scope**

- SIMD `f32` types (`Vec2`, `Vec3`, `Vec3A`, `Vec4`, `Quat`, `Mat3`, `Mat4`, `Affine3`) and `f64` types (`DVec3`, `DQuat`, `DAffine3`).
- `WorldPos` (`f64`) and conversions to camera-relative / island-relative `f32`; `Transform` (TRS) and transform composition.
- Bounding volumes (`Aabb`, `Obb`, `Sphere`, `Frustum`, `Plane`) and geometric queries (ray/segment vs primitives, overlap tests, closest points).
- Deterministic math: fixed-point (`Fixed32`, `Fixed64`), deterministic transcendental functions, a strict-float mode.
- Random numbers (`Rng`): PCG/xoshiro generators, stream splitting, counter-based hashing RNG for parallel determinism.
- Noise: Perlin, OpenSimplex2, Worley/cellular, fBm and domain warping, SIMD batch evaluation.
- Curves and splines (`Spline`): Hermite, centripetal Catmull-Rom, cubic Bézier, uniform B-spline, arc-length parameterisation.
- Compression for networking and storage: `QuantizedQuat` (smallest-three), bounded-range vector quantisation, octahedral normal encoding, half floats.
- Small numeric helpers: easing functions, interpolation (lerp, slerp, nlerp, smoothstep), angle utilities, unit-safe helpers.

**Out of scope (owned elsewhere)**

- Collision detection algorithms (GJK/EPA, broadphase, contact generation): [physics](../simulation/physics.md).
- Spatial acceleration structures (BVH, grids) for world queries: [world-partition](../world/world-partition.md), [physics](../simulation/physics.md), [geometry](../rendering/geometry.md).
- Bit-level packet writing: [transport](../networking/transport.md) `BitWriter`/`BitReader` (math provides the quantised values to write).
- Origin rebasing policy and `OriginShift` events: [world-partition](../world/world-partition.md) (math provides the conversions).
- Shader-side math: [materials-shaders](../rendering/materials-shaders.md) (with a shared constant/layout definition, see Integration points).
- Serialisation of math types: [reflection](reflection.md).

## What to build

1. **Core `f32` SIMD types**: `Vec2`, `Vec3` (12 B, unaligned), `Vec3A` (16 B, SIMD-aligned), `Vec4`, `Quat`, `Mat3`, `Mat4`, `Affine3`; SSE2/AVX2 on x86-64, NEON on ARM, scalar fallback; identical results across backends in strict mode.
2. **`f64` types**: `DVec3`, `DQuat`, `DAffine3` (scalar or 2-wide SIMD), for world-space math and offline tools.
3. **`WorldPos`**: newtype over `DVec3` in metres, with `relative_to(origin) -> Vec3`, `offset(Vec3) -> WorldPos`, cell-local encode/decode, and explicit precision documentation.
4. **`Transform`**: translation (`WorldPos` for root entities, `Vec3` for local), rotation (`Quat`), non-uniform scale (`Vec3`); composition, inverse, interpolation; `GlobalTransform` helper for propagated results.
5. **Bounding volumes**: `Aabb` (centre/half-extent and min/max forms), `Obb`, `Sphere`, `Plane`, `Frustum` (6 planes, plus conservative cone), `DAabb` for world-space bounds.
6. **Geometric queries**: ray/segment vs AABB (slab method), sphere, plane, triangle (watertight, Woop et al. 2013), OBB (SAT); frustum vs AABB/sphere (with plane masks for hierarchical culling); closest point on segment/triangle/AABB; batch versions over SoA arrays.
7. **SoA batch types**: `Vec3x8`, `Vec3x4`, `Aabbx8` for wide processing in culling, animation and crowds.
8. **Deterministic float mode**: `strict` feature + runtime-verified rules: no FMA contraction, deterministic `sin/cos/tan/atan2/exp/log/pow/sqrt` implementations (correctly rounded or fixed polynomial), FTZ/DAZ state asserted, no platform intrinsics with implementation-defined results (`rsqrt` estimates excluded).
9. **Fixed-point types**: `Fixed32` (Q16.16), `Fixed64` (Q32.32) with saturating/wrapping variants, `FVec2/FVec3` and deterministic trig via lookup + polynomial, for rollback games.
10. **`Rng`**: PCG32 and xoshiro256++ generators; `Rng::stream(seed, StreamId)` derives independent streams with SplitMix64; `HashRng` counter-based generator (squares/Philox-style) giving `random(seed, entity, tick, purpose)` without shared state.
11. **Distributions**: uniform ints/floats without modulo bias (Lemire 2019), unit vectors, points in sphere/disk/triangle, weighted choice (alias method, Vose 1991), Poisson disk sampling (Bridson 2007) for scatter.
12. **Noise**: gradient Perlin (improved, Perlin 2002), OpenSimplex2 (2D/3D/4D), Worley (F1, F2, F1–F2), value noise; fBm, ridged multifractal, domain warping; tileable variants; SIMD 8-wide batch API; `f64` inputs for world-space sampling.
13. **Curves and splines (`Spline`)**: Hermite, centripetal Catmull-Rom (Yuksel et al. 2011), cubic Bézier, uniform B-spline; arc-length table with binary search; closest-point-on-spline; rotation-minimising frames (double reflection, Wang et al. 2008) for roads and rails.
14. **Network compression**: `QuantizedQuat` smallest-three (2-bit index + 3 × 10 bits = 32 bits, or 3 × 9 = 29 bits), bounded-range `QuantizedVec3`, `QuantizedWorldPos` relative to a cell origin, octahedral `OctNormal` (16/24/32 bit), `f16` helpers; all with exact round-trip error bounds documented.
15. **Interpolation and easing**: lerp/slerp/nlerp with shortest-path handling, spring-damper (critically damped, for camera smoothing), standard easing curves, `smooth_damp`.
16. **Layout contract for GPU**: `#[repr(C)]` GPU-compatible variants (`GpuVec4`, `GpuMat4`) with documented std140/std430 layout, plus a generated WGSL/Slang header kept in sync by a build test.
17. **Agent surface**: evaluate expressions over math types, convert coordinates, quantise/dequantise values, sample noise and RNG streams for debugging.
18. **Test oracles**: `f64`/`rug`-backed reference implementations for every approximated function, used by property tests and error-bound reports.

## How it works

### Coordinate spaces and precision

```mermaid
flowchart LR
    W["WorldPos (f64, metres)<br/>storage, networking, streaming, saves"] -->|"relative_to(camera_origin)"| C["Camera-relative Vec3 (f32)<br/>GPU scene, culling, VFX"]
    W -->|"relative_to(island_origin)"| P["Island-relative Vec3 (f32)<br/>physics islands, nav tiles"]
    W -->|"encode(cell_origin)"| Q["QuantizedWorldPos<br/>cell id + 2 horizontal offsets + 1 vertical offset"]
    C -->|"offset()"| W
    P -->|"offset()"| W
```

Precision rules (right-handed, Y-up, −Z forward, metres):

| Representation | Range used | Precision at range edge | Used for |
|---|---|---|---|
| `f64` `WorldPos` | ±100 km | ≈ 1.5 × 10⁻¹¹ m | Authoritative positions, saves, replication source data |
| `f32` camera-relative | ≤ 2 km from camera | 0.24 mm ulp at 2,048 m (≤ 0.12 mm rounding error) | Rendering; beyond 2 km, HLOD/imposter precision is enough |
| `f32` island-relative | ≤ 1 km from island origin | 0.12 mm ulp (≤ 0.06 mm rounding error) | Physics solver, character controllers |
| `QuantizedWorldPos` | Cell-local: 128 m horizontally (X, Z); ±2,048 m vertically (Y), because cells are 2D columns | Horizontal 1/512 m = 1.95 mm step (u16) or 1/131072 m (u24); vertical 0.98 mm step (22 bits) or 3.8 µm (30 bits) | Network snapshots |

The rule for all modules: **store and transmit `WorldPos`; compute in local `f32`; convert at
boundaries.** Converting a `WorldPos` near the camera is one `f64` subtraction then a cast, exact
to `f32` rounding. Physics islands and render origins are chosen by
[world-partition](../world/world-partition.md) and [physics](../simulation/physics.md); math only
provides conversions and documents their error.

### SIMD strategy

- `Vec3A`, `Vec4`, `Quat` and matrix columns are 16-byte aligned and map to one 128-bit register
  (`__m128` / `float32x4_t`). `Vec3` (12 B, no padding) is the storage type for large arrays and
  components where memory matters; it is converted to `Vec3A` in registers.
- Hot batch work (culling, skinning bounds, crowd steering) uses SoA types (`Vec3x8` = three
  `f32x8` lanes) so 8 items are processed per instruction on AVX2 and two NEON registers per lane.
- Backend selection is compile-time per target (`target_feature`), with runtime dispatch only in
  batch kernels (`is_x86_feature_detected!("avx2")`), never per scalar operation.
- In `strict` mode every backend must produce bit-identical results: only IEEE-754 basic operations
  (add, sub, mul, div, sqrt) are used, no FMA unless explicitly requested via `mul_add` (which is
  then also used on the scalar path), and no approximate reciprocal instructions.

### Deterministic mode

Rust does not contract `a * b + c` into FMA and does not enable fast-math, so basic arithmetic is
already IEEE-exact. Non-determinism across platforms comes from:

1. **Transcendentals** (`sin`, `exp`, `pow`) delegated to the platform libm. Fix: our own
   implementations (ported from a correctly-rounded or fixed-polynomial reference, e.g. CORE-MATH
   or musl via `libm`) used in `strict` mode on every platform.
2. **SIMD approximations** (`_mm_rsqrt_ps`). Fix: excluded in `strict` mode.
3. **Denormal handling** (FTZ/DAZ). Fix: kernel workers and main thread set the same MXCSR/FPCR
   state at start; math asserts it in debug builds.
4. **Compiler reordering**: not done by Rust for floats; we forbid `-ffast-math`-style crates.
5. **Parallel reduction order**: summing in different job splits gives different results. Fix:
   deterministic reductions (`det_sum` with fixed pairwise tree independent of thread count).

`strict` mode is a runtime toggle for transcendentals (function pointer table set at boot) plus a
compile-time feature that removes approximate intrinsics. Fixed-point types are the fallback for
games needing cross-architecture lockstep (fighting/arcade rollback) where even correctly-rounded
floats are not trusted.

### Random numbers

```text
master seed (u64, per match / per world)
  └─ SplitMix64(seed ^ hash("physics"))   -> Rng stream "physics"
  └─ SplitMix64(seed ^ hash("vfx"))       -> Rng stream "vfx"      (cosmetic, seeded for net determinism)
  └─ HashRng(seed): random(entity, tick, purpose)  -> stateless, order-independent
```

- **Stateful streams** (`Rng`, PCG32 default for 8-byte state, xoshiro256++ for long periods) are
  used where a system draws many numbers in a fixed order.
- **Stateless hashing** (`HashRng`) solves the parallel problem: `random(seed, entity.to_bits(), tick, purpose)`
  is a pure function (a 4-round counter-based mix, Squares/Philox-style), so results are the same
  whatever the job split or iteration order. Recommended for all per-entity randomness in systems.
- Unbiased bounded integers use Lemire's multiply-shift with rejection; floats use the 24/53-bit
  mantissa method (`(x >> 40) as f32 * 2^-24`).

### Noise

Noise is evaluated with `f64` world inputs reduced to a per-octave lattice cell and an `f32` local
offset, which keeps 100 km worlds free of the banding that `f32` noise inputs produce far from
the origin. Gradient noise uses a permutation-free integer hash of the lattice coordinates (so
infinite worlds need no tables) and the improved quintic fade (Perlin 2002). OpenSimplex2 is the
default for 3D/4D (no axis artefacts, patent-free). Worley noise uses a 3×3(×3) cell search with
one hashed feature point per cell. Batch APIs evaluate 8 points per call with SIMD.

### Network quantisation

- **Smallest-three quaternion**: drop the component with the largest magnitude (2-bit index),
  enforce it positive by negating `q` if needed, encode the other three in [−1/√2, 1/√2] with
  `n` bits each. Design targets (asserted by tests): 10 bits each (32-bit total) → max angular
  error ≤ 0.15°; 9 bits (29-bit total) → ≤ 0.3°; 15 bits (47-bit total, cinematic/owned pawns) → ≤ 0.005°.
- **Bounded vectors**: `QuantizedVec3<BITS>` maps `[min, max]` per axis to `BITS`-bit integers
  with round-to-nearest; error ≤ (max − min) / 2^(BITS+1).
- **World positions**: cell id (from [world-partition](../world/world-partition.md)) plus
  cell-local offsets; replication picks bit depth per entity class. The two horizontal axes
  (X, Z) cover the 128 m cell. The vertical axis (Y) has its own ±2,048 m range around the cell
  origin's height, because cells are 2D columns and a tower or a valley leaves a 128 m range.
- **Normals**: octahedral mapping (Cigolle et al. 2014), 2 × 8 to 2 × 16 bits.

All encoders are `const fn`-friendly and branch-light, and every one has a test asserting its
documented error bound over 10⁷ random inputs.

### Splines

Splines store control points as `Vec3` relative to a `WorldPos` anchor (roads span kilometres).
Evaluation uses de Casteljau (Bézier) or matrix form (Catmull-Rom, B-spline). Arc length is
precomputed into a table of 32 samples per segment with Gauss-Legendre quadrature; `sample_at_distance`
binary-searches and refines with one Newton step. Rotation-minimising frames avoid the twisting of
Frenet frames on roads and rails.

## Public API sketch

Signatures only; bodies omitted. Names here are canonical for the rest of the engine. Operator
impls (`Add`, `Mul`, `Neg`, ...) exist for all vector/matrix/quaternion types and are not listed.

```rust
// ---------- Vectors ----------
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[repr(C)]
pub struct Vec3 { pub x: f32, pub y: f32, pub z: f32 }          // 12 bytes, storage type

#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[repr(C, align(16))]
pub struct Vec3A { /* 128-bit SIMD register, w lane undefined-but-zeroed */ }

impl Vec3 {
    pub const ZERO: Vec3; pub const ONE: Vec3;
    pub const X: Vec3; pub const Y: Vec3; pub const Z: Vec3;
    pub const UP: Vec3;        // +Y
    pub const FORWARD: Vec3;   // -Z
    pub const fn new(x: f32, y: f32, z: f32) -> Vec3;
    pub fn dot(self, rhs: Vec3) -> f32;
    pub fn cross(self, rhs: Vec3) -> Vec3;
    pub fn length(self) -> f32;
    pub fn normalize_or_zero(self) -> Vec3;
    pub fn lerp(self, rhs: Vec3, t: f32) -> Vec3;
    pub fn to_simd(self) -> Vec3A;
}
// Vec2, Vec4, Vec3A have the analogous API; DVec3 is the f64 version.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct DVec3 { pub x: f64, pub y: f64, pub z: f64 }

// ---------- Rotation and matrices ----------
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(C, align(16))]
pub struct Quat { /* x, y, z, w */ }

impl Quat {
    pub const IDENTITY: Quat;
    pub fn from_axis_angle(axis: Vec3, radians: f32) -> Quat;
    pub fn from_euler(order: EulerOrder, a: f32, b: f32, c: f32) -> Quat;
    pub fn look_to(forward: Vec3, up: Vec3) -> Quat;
    pub fn slerp(self, rhs: Quat, t: f32) -> Quat;       // shortest path
    pub fn nlerp(self, rhs: Quat, t: f32) -> Quat;
    pub fn rotate(self, v: Vec3) -> Vec3;
    pub fn inverse(self) -> Quat;
    pub fn is_normalized(self) -> bool;
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(C, align(16))]
pub struct Mat4 { /* 4 column Vec4s */ }

impl Mat4 {
    pub const IDENTITY: Mat4;
    /// Right-handed, reverse-Z, infinite far plane (renderer default).
    pub fn perspective_infinite_reverse_rh(fov_y: f32, aspect: f32, near: f32) -> Mat4;
    pub fn orthographic_rh(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> Mat4;
    pub fn from_affine(a: Affine3) -> Mat4;
    pub fn inverse(&self) -> Mat4;
    pub fn transform_point(&self, p: Vec3) -> Vec3;
}

/// 3x3 linear part + translation; cheaper than Mat4 for object transforms.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Affine3 { pub matrix3: Mat3A, pub translation: Vec3A }

// ---------- World coordinates ----------
/// Authoritative world position in metres (f64). Store and transmit this.
#[derive(Clone, Copy, PartialEq, PartialOrd, Debug, Default)]
#[repr(transparent)]
pub struct WorldPos(pub DVec3);

impl WorldPos {
    pub const ORIGIN: WorldPos;
    /// Camera- or island-relative f32 offset. Debug-asserts |result| <= MAX_LOCAL_RANGE.
    pub fn relative_to(self, origin: WorldPos) -> Vec3;
    pub fn offset(self, local: Vec3) -> WorldPos;
    pub fn distance(self, rhs: WorldPos) -> f64;
    pub fn encode(self, cell_origin: WorldPos, bits: QuantBits) -> QuantizedWorldPos;
    pub const MAX_LOCAL_RANGE: f32 = 4096.0;
}

/// Translation-rotation-scale. Root entities use `WorldPos` translation via `Transform::world`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Transform { pub translation: Vec3, pub rotation: Quat, pub scale: Vec3 }

impl Transform {
    pub const IDENTITY: Transform;
    pub fn mul_transform(&self, child: &Transform) -> Transform;
    pub fn inverse(&self) -> Transform;
    pub fn transform_point(&self, p: Vec3) -> Vec3;
    pub fn to_affine(&self) -> Affine3;
    pub fn interpolate(&self, rhs: &Transform, alpha: f32) -> Transform;  // render interpolation
}

/// World-space transform for entities placed directly in the world.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct WorldTransform { pub position: WorldPos, pub rotation: Quat, pub scale: Vec3 }

// ---------- Bounds and queries ----------
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Aabb { pub center: Vec3A, pub half_extents: Vec3A }

impl Aabb {
    pub fn from_min_max(min: Vec3, max: Vec3) -> Aabb;
    pub fn union(self, rhs: Aabb) -> Aabb;
    pub fn transformed(self, by: &Affine3) -> Aabb;    // Arvo 1990 method
    pub fn contains_point(self, p: Vec3) -> bool;
    pub fn intersects(self, rhs: Aabb) -> bool;
}

/// World-space bounds in f64 metres. Use for cells, regions, cook bounds and anything that is
/// not inside one local f32 frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DAabb { pub min: WorldPos, pub max: WorldPos }

impl DAabb {
    pub fn from_center_half_extents(center: WorldPos, half_extents: DVec3) -> DAabb;
    pub fn union(self, rhs: DAabb) -> DAabb;
    pub fn contains_point(self, p: WorldPos) -> bool;
    pub fn intersects(self, rhs: DAabb) -> bool;
    pub fn center(self) -> WorldPos;
    /// Local f32 bounds. Debug-asserts the result is within MAX_LOCAL_RANGE of `origin`.
    pub fn relative_to(self, origin: WorldPos) -> Aabb;
}

pub struct Sphere { pub center: Vec3A, pub radius: f32 }
pub struct Obb { pub center: Vec3A, pub half_extents: Vec3A, pub rotation: Quat }
pub struct Plane { pub normal: Vec3A, pub d: f32 }
pub struct Ray { pub origin: Vec3A, pub dir: Vec3A, pub inv_dir: Vec3A }

#[derive(Clone, Copy, Debug)]
pub struct Frustum { pub planes: [Plane; 6] }

impl Frustum {
    pub fn from_view_proj(view_proj: &Mat4) -> Frustum;
    pub fn test_aabb(&self, aabb: &Aabb) -> Containment;          // Outside, Intersecting, Inside
    /// Hierarchical culling: skip planes the parent was fully inside of.
    pub fn test_aabb_masked(&self, aabb: &Aabb, mask: &mut u8) -> Containment;
    pub fn test_sphere(&self, s: &Sphere) -> Containment;
}

pub mod query {
    pub fn ray_aabb(ray: &Ray, aabb: &Aabb, t_max: f32) -> Option<f32>;
    pub fn ray_sphere(ray: &Ray, s: &Sphere, t_max: f32) -> Option<f32>;
    pub fn ray_triangle(ray: &Ray, a: Vec3, b: Vec3, c: Vec3) -> Option<TriHit>; // watertight
    pub fn obb_obb(a: &Obb, b: &Obb) -> bool;                                   // SAT
    pub fn closest_point_segment(p: Vec3, a: Vec3, b: Vec3) -> Vec3;
    pub fn frustum_cull_batch(f: &Frustum, bounds: &[Aabbx8], out_visible: &mut [u8]);
}

// ---------- Deterministic math ----------
pub mod det {
    /// Selects deterministic transcendental implementations process-wide. Call at boot.
    pub fn set_strict(enabled: bool);
    pub fn sin(x: f32) -> f32; pub fn cos(x: f32) -> f32; pub fn atan2(y: f32, x: f32) -> f32;
    pub fn exp(x: f32) -> f32; pub fn ln(x: f32) -> f32; pub fn pow(x: f32, y: f32) -> f32;
    /// Pairwise sum with a fixed tree shape, independent of how the slice was produced.
    pub fn det_sum(values: &[f32]) -> f32;
    pub fn assert_fp_env();
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Fixed32(i32);   // Q16.16
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Fixed64(i64);   // Q32.32

// ---------- Random ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct StreamId(pub u64);
impl StreamId { pub const fn from_name(name: &str) -> StreamId; } // const FNV-1a hash

#[derive(Clone, Debug)]
pub struct Rng { /* PCG32 state + increment */ }

impl Rng {
    pub fn stream(seed: u64, stream: StreamId) -> Rng;
    pub fn split(&mut self, stream: StreamId) -> Rng;
    pub fn next_u32(&mut self) -> u32;
    pub fn next_u64(&mut self) -> u64;
    pub fn range_u32(&mut self, range: Range<u32>) -> u32;     // Lemire, unbiased
    pub fn f32(&mut self) -> f32;                              // [0, 1)
    pub fn unit_vec3(&mut self) -> Vec3;
    pub fn in_sphere(&mut self) -> Vec3;
    pub fn choose_weighted<'a, T>(&mut self, table: &'a AliasTable<T>) -> &'a T;
}

/// Stateless counter-based RNG: same inputs, same output, any thread, any order.
#[derive(Clone, Copy, Debug)]
pub struct HashRng { seed: u64 }
impl HashRng {
    pub fn new(seed: u64) -> HashRng;
    pub fn u64(self, a: u64, b: u64, purpose: StreamId) -> u64;
    pub fn f32(self, a: u64, b: u64, purpose: StreamId) -> f32;
}

// ---------- Noise ----------
pub mod noise {
    pub fn perlin3(p: DVec3, seed: u32) -> f32;
    pub fn simplex2(p: DVec2, seed: u32) -> f32;     // OpenSimplex2
    pub fn simplex3(p: DVec3, seed: u32) -> f32;
    pub fn worley3(p: DVec3, seed: u32) -> WorleyResult; // f1, f2, cell id
    pub fn fbm3(p: DVec3, desc: &FbmDesc) -> f32;
    pub fn domain_warp3(p: DVec3, desc: &WarpDesc) -> DVec3;
    pub fn simplex3_batch(points: &[DVec3], seed: u32, out: &mut [f32]); // SIMD 8-wide
    pub struct FbmDesc { pub octaves: u8, pub lacunarity: f32, pub gain: f32, pub frequency: f64, pub seed: u32 }
}

// ---------- Splines ----------
pub enum SplineKind { Hermite, CatmullRomCentripetal, CubicBezier, UniformBSpline }

#[derive(Clone, Debug)]
pub struct Spline { pub kind: SplineKind, pub anchor: WorldPos, pub points: Vec<Vec3>, /* arc table */ }

impl Spline {
    pub fn new(kind: SplineKind, anchor: WorldPos, points: Vec<Vec3>) -> Result<Spline, MathError>;
    pub fn length(&self) -> f32;
    pub fn sample(&self, t: f32) -> Vec3;                       // parametric
    pub fn sample_at_distance(&self, s: f32) -> SplineSample;    // position, tangent, frame
    pub fn closest_distance(&self, p: Vec3) -> f32;
    pub fn rotation_minimizing_frames(&self, step: f32, out: &mut Vec<Frame>);
}

// ---------- Quantisation ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct QuantizedQuat { pub bits: u64, pub width: QuatBits }   // W29, W32, W47
pub enum QuatBits { W29, W32, W47 }

impl QuantizedQuat {
    pub fn encode(q: Quat, width: QuatBits) -> QuantizedQuat;
    pub fn decode(self) -> Quat;
    pub const fn max_error_degrees(width: QuatBits) -> f32;
}

pub struct QuantizedVec3<const BITS: u32> { pub x: u32, pub y: u32, pub z: u32 }
impl<const BITS: u32> QuantizedVec3<BITS> {
    pub fn encode(v: Vec3, min: Vec3, max: Vec3) -> Self;
    pub fn decode(&self, min: Vec3, max: Vec3) -> Vec3;
}

/// Horizontal offsets on X and Z cover the 128 m cell; the vertical (Y) offset has its own
/// ±2,048 m range (U16: 22 bits, U24: 30 bits).
pub struct QuantizedWorldPos { pub horizontal: [u32; 2], pub vertical: u32, pub bits: QuantBits }
pub struct OctNormal16(pub u16); pub struct OctNormal32(pub u32);

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum MathError {
    #[error("spline of kind {kind:?} needs at least {needed} points, got {got}")]
    TooFewPoints { kind: &'static str, needed: usize, got: usize },
    #[error("non-finite input: {0}")]
    NonFinite(&'static str),
    #[error("value {value} outside quantisation range [{min}, {max}]")]
    OutOfRange { value: f32, min: f32, max: f32 },
}
```

Example: render extraction converts world positions to camera-relative floats.

```rust
fn extract_instance(world_tf: &WorldTransform, camera_origin: WorldPos) -> Affine3 {
    let local = Transform {
        translation: world_tf.position.relative_to(camera_origin),
        rotation: world_tf.rotation,
        scale: world_tf.scale,
    };
    local.to_affine()
}
```

## Data formats and schemas

- **In-memory layouts** are part of the contract: `Vec3` 12 B, `Vec3A`/`Vec4`/`Quat` 16 B aligned,
  `Mat4` 64 B column-major, `Affine3` 48 B, `WorldPos` 24 B, `Transform` 40 B (12 + 16 + 12, with
  padding to 48 when stored in SIMD columns). Changing a layout is a breaking change to snapshots,
  GPU structs and network schemas, so layouts are pinned by `const` size/align assertions.
- **Serialisation**: math types implement `Reflect` in [reflection](reflection.md); text form is
  RON tuples (`(1.0, 2.0, 3.0)`), quaternions as `(x, y, z, w)`, with an editor display option for
  Euler degrees. `WorldPos` serialises full `f64` precision (17 significant digits) in text forms.
- **Wire formats** (consumed by [replication](../networking/replication.md) through `BitWriter`):

| Type | Bits | Layout | Max error |
|---|---|---|---|
| `QuantizedQuat` W29 | 29 | 2-bit index + 3 × 9 | ≤ 0.3° |
| `QuantizedQuat` W32 | 32 | 2-bit index + 3 × 10 | ≤ 0.15° |
| `QuantizedQuat` W47 | 47 | 2-bit index + 3 × 15 | ≤ 0.005° |
| `QuantizedWorldPos` U16 | 2 × 16 + 22 (+ cell id) | horizontal offsets over 128 m; vertical over ±2,048 m | ≤ 0.98 mm horizontal, ≤ 0.49 mm vertical |
| `QuantizedWorldPos` U24 | 2 × 24 + 30 (+ cell id) | horizontal offsets over 128 m; vertical over ±2,048 m | ≤ 4 µm per axis |
| `OctNormal16` | 16 | 2 × 8 octahedral | ≤ 1.2° |
| `OctNormal32` | 32 | 2 × 16 octahedral | ≤ 0.005° |
| `f16` | 16 | IEEE binary16 | 3 significant digits |

- **GPU layout header**: `shaders/generated/euc_math.slang` (and `.wgsl`) generated from the `Gpu*`
  types by `xtask codegen`; a test compiles it and checks offsets via reflection data from
  [materials-shaders](../rendering/materials-shaders.md).
- **Spline asset form**: `{kind, anchor: WorldPos, points: [Vec3], tension?: f32, closed: bool}`,
  reflected; road and rail assets in [terrain-foliage](../world/terrain-foliage.md) embed it.
- **CVars owned** (registered by [reflection](reflection.md) on math's behalf, since math has no deps):
  `math.strict` (default false; forced true in deterministic sessions and replays),
  `math.assert_fp_env` (default true in debug).

## Integration points

| Module | Math consumes | Math provides |
|---|---|---|
| [reflection](reflection.md) | — | Types to reflect; reflection implements `Reflect` for all math types and registers `math.*` cvars |
| [runtime-kernel](runtime-kernel.md) | — | `det::assert_fp_env` called at worker start; FP environment setup |
| [ecs](ecs.md) | — | `Transform`, `WorldTransform` as components (via reflection), `Rng` resources per stream |
| [platform](platform.md), [diagnostics](diagnostics.md) | — | Vectors, colours (`Vec4`), bounds for windows, debug draw shapes; diagnostics hosts the `math.*` adapter |
| [world-partition](../world/world-partition.md) | — | `WorldPos`, `DAabb`, `QuantizedWorldPos` encode/decode given a `CellId` origin; consumes nothing, owns `OriginShift` |
| [physics](../simulation/physics.md) | — | `Vec3A`, `Quat`, `Aabb`, `Ray`, island-relative conversions, `det` functions in determinism mode |
| [renderer](../rendering/renderer.md), [geometry](../rendering/geometry.md) | — | `Mat4` projections (reverse-Z), `Frustum` masked culling, SoA batch culling, GPU layouts |
| [materials-shaders](../rendering/materials-shaders.md) | Shader reflection data to verify GPU layouts | Generated shader math header |
| [replication](../networking/replication.md), [prediction-lag-compensation](../networking/prediction-lag-compensation.md) | — | `QuantizedQuat`, `QuantizedVec3`, `QuantizedWorldPos`, `OctNormal*`, `f16`, error bounds for budget planning |
| [terrain-foliage](../world/terrain-foliage.md), [procedural-generation](../world/procedural-generation.md) | — | Noise, Poisson disk, `Spline`, `HashRng` for placement |
| [animation](../simulation/animation.md), [character-rendering](../rendering/character-rendering.md) | — | Quaternion blending, SoA batch types, compression helpers |
| [vfx](../rendering/vfx.md) | — | Seeded `Rng`/`HashRng` for networked cosmetic determinism |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` trait (via a hosted adapter; see Interface requests) | `math.*` commands |
| [verification](../ai-tooling/verification.md) | — | Reference oracles and error-bound reports |

**Interface requests**

- **Agent surface for a dependency-free crate**: like [memory](memory.md), math cannot
  implement `AgentSurface` or `#[cvar]` itself. [Reflection](reflection.md) accepted the `Reflect`
  impls and `math.*` cvars (REFL-D6), not the `math.*` adapter. [Diagnostics](diagnostics.md)
  hosts the `math.*` adapter under `tools`, the same way it hosts `mem.*`. Accepted there.
- **`WorldTransform` component**: besides `Transform`, this doc adds `WorldTransform` (root
  transform with `WorldPos`) as a math-owned helper type; [ecs](ecs.md) transform propagation and
  [world-partition](../world/world-partition.md) should confirm they use it rather than a
  `WorldPos` field elsewhere.

## Performance budgets

Measured on the console-baseline reference machine (README §2.1), single core unless stated.
Benchmarks live in `euc_math/benches` and run as CI perf gates.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| `Mat4 × Mat4` | ≤ 4 ns | 8 ns | `bench_mat4_mul` |
| `Quat::rotate(Vec3)` | ≤ 2 ns | 4 ns | `bench_quat_rotate` |
| `Transform::mul_transform` | ≤ 4 ns | 8 ns | `bench_transform` |
| Frustum vs AABB, masked, SoA batch | ≤ 1.2 ns per AABB (AVX2) | 2.5 ns | `bench_frustum_batch` (1M AABBs ≤ 1.2 ms on 1 core) |
| Ray vs triangle (watertight) | ≤ 5 ns | 10 ns | `bench_ray_tri` |
| `simplex3` scalar / batch per sample | ≤ 15 ns / ≤ 4 ns | 30 / 8 ns | `bench_noise` |
| `Rng::next_u32` (PCG32) | ≤ 1 ns | 2 ns | `bench_rng` |
| `HashRng::u64` | ≤ 2 ns | 4 ns | `bench_hashrng` |
| `QuantizedQuat::encode` + `decode` W32 | ≤ 6 ns | 12 ns | `bench_quant_quat` |
| `det::sin` strict vs platform `sin` | ≤ 2× platform cost | 3× | `bench_det_trig` |
| `Spline::sample_at_distance` | ≤ 40 ns | 80 ns | `bench_spline` |
| Strict mode overall cost on physics determinism bench | ≤ 5% | 10% | physics determinism bench |
| Heap allocations in any math function except `Spline` construction | 0 | 0 | allocation guard test |

Engine-level context: culling 1M+ instances per view and transforming 2,000 animated characters
per tick depend on these kernels; math throughput sits inside the 4 ms render-submission and 5 ms
simulation budgets of README §2.3.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `glam` | 0.2x/0.3x (verify at implementation time) | 1 | Core `f32`/`f64` vector, quaternion and matrix types in P1, re-exported through `euc_math` newtypes or type aliases | No `WorldPos` semantics; strict cross-platform mode not guaranteed (uses platform `sin`/`cos` via std); no SoA wide types; API changes between minor versions | Wrap from day one (consumers import only `euc_math`). Fork in v2 (P4) to add `strict` dispatch and pin layouts; keep tracking upstream for SIMD improvements. Why: determinism for netcode and replays, and a stable layout contract for snapshots |
| `wide` | latest stable | 1 | `f32x8`/`f32x4` lanes for SoA batch kernels | Portable but not always optimal per target | Use for v1 batch kernels; replace hot kernels with `core::arch` intrinsics where benches show > 20% gain; move to `std::simd` when stable |
| `libm` | latest stable | 1 | Deterministic transcendental implementations (musl port, pure Rust) for `strict` mode | Not correctly rounded; speed lower than platform libm | Use in v1 strict mode; in v2 replace hot functions (sin, cos, atan2, exp) with CORE-MATH-derived correctly-rounded or fixed-polynomial versions with SIMD batch forms. Why: correctness bounds we can document, plus speed |
| `fixed` | latest stable | 0 → 2 | Bootstrap `Fixed32`/`Fixed64` | Generic API is large; trig not included | Wrap in P1; in-house small fixed types with deterministic trig tables when the first rollback game needs them |
| `rand_core`, `rand_pcg`, `rand_xoshiro` | latest stable | 0 | Generator cores | Fine | Keep the cores; distributions are ours (exact algorithms pinned so results never change across crate updates) |
| `noise` crate / `fastnoise-lite` (Rust port) | latest stable | Reference | Noise algorithm references and comparison | `f64` input handling and SIMD batching vary; result stability across versions not guaranteed | In-house noise from P1 (small code, needs pinned outputs for procedural golden tests) |
| `half` | 2.x | 0 | `f16` conversions | — | Keep |
| `mint` | latest stable | 0 | Interop with third-party crates expecting math types (in wrapper crates only) | — | Keep, wrapper crates only |
| `approx` | latest stable | 0 | Float comparisons in tests | — | Keep |
| `rug` (MPFR/GMP) | latest stable | 0 (test-only) | High-precision oracles for error-bound tests | LGPL; never linked into runtime crates | Test-only dev-dependency; flagged for human licence approval; alternative `astro-float` (MIT) if rejected |

Licences: all MIT/Apache-2.0/zlib except `rug` (LGPL, dev-dependency only; needs approval).

## Everything needed to be fully operational

- **Wrapper layer** over `glam` with `euc_math` names only; `xtask check-deps` forbids `glam` imports outside `euc_math` (and wrapper crates that convert at third-party boundaries).
- **Strict-mode dispatch table** set at boot by the kernel's `App` (`det::set_strict` from `AppDesc.deterministic`), and FP-environment assertions in workers.
- **Reflection impls** for all math types (in [reflection](reflection.md)) with editor display hints (Euler degrees for quaternions, colour pickers for `Vec4` tagged as colour).
- **Editor widgets**: vector/quaternion/transform inspector widgets with unit display, spline handles in world-editor (studio), noise preview panel (2D slice, octave controls) for procedural work.
- **GPU header codegen** and its layout test.
- **Oracles and error-bound report**: `xtask math-report` produces a table of max/mean errors for every approximate function and quantiser; checked into docs and compared in CI.
- **Docs**: rustdoc with examples on every public item; coordinate-space guide (which space to use when) included in every rendering, physics and networking context pack.
- **CI gates**: unit, property, cross-backend determinism, error bounds, perf benches.

### Definition of done (v1, P1)

- [ ] All 18 "What to build" items exist behind the API in this doc (v1 may wrap the Tier 1 crates).
- [ ] Layout assertions for every type; GPU header generated and tested.
- [ ] Strict mode gives bit-identical outputs on x86-64 (SSE2 and AVX2 paths) and ARM64 for the determinism suite.
- [ ] All quantisers meet their documented error bounds over 10⁷ random inputs.
- [ ] Noise and RNG outputs pinned by golden tests (values must never change silently).
- [ ] Hard-limit budgets met; targets tracked.
- [ ] No third-party math type in any public engine API.

v2 (P4) adds: forked core types with strict dispatch, in-house deterministic transcendentals, SoA
kernels on intrinsics where justified, fixed-point types used by a rollback mode.
v3 (P7) adds: 100 km precision soak (fly the full world, verify no jitter in physics and rendering),
cross-platform determinism including consoles and WASM.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Every operation vs hand-computed values; handedness and axis conventions (Y-up, −Z forward) | All listed behaviours covered; line coverage ≥ 95% |
| Property | Algebraic identities (q·q⁻¹ = I, (AB)⁻¹ = B⁻¹A⁻¹, transform inverse round-trip) within tolerance | 10k cases per run, 1M nightly; max error ≤ 4 ulp (or documented bound) |
| Property | `WorldPos::relative_to` then `offset` round-trip within local range | Error ≤ 0.5 ulp of the local `f32` |
| Error bounds | Each quantiser and approximate function vs high-precision oracle | Within documented bound; report diff vs previous run must be zero unless approved |
| Determinism | Strict-mode suite (trig, noise, physics-like integrator over 10k steps) on all CI targets | Bit-identical hashes across x86-64 SSE2, AVX2, ARM64, WASM |
| Golden | Noise fields (256² slices per function), RNG sequences (first 1,000 values per stream), spline samples | Exact match; changes need human approval because they alter procedural content |
| Geometry | Ray/triangle watertightness on shared edges of random meshes | Zero misses through shared edges in 10⁷ rays |
| Culling | Frustum batch vs scalar reference | Identical classification |
| Perf | Bench suite above | Hard limits block merge; > 5% regression vs baseline blocks merge unless approved |
| Fuzz | Spline construction and quantiser decode from arbitrary bits | 1 CPU-hour per night, zero panics, no NaN outputs from finite inputs |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton and layout assertions**: all types from this doc, wrapping the Tier 1 crate; compile-only plus size/align tests.
2. **Core operations and conventions** (projection, handedness, Euler orders). Gate: unit + identity property tests.
3. **`WorldPos`, `Transform`, `WorldTransform`** with precision tests. Gate: round-trip property tests.
4. **Bounds and queries**, scalar then SoA batch. Gate: watertightness and culling equivalence tests.
5. **RNG and distributions**. Gate: RNG golden sequences, statistical tests (PractRand-style smoke run nightly).
6. **Noise**. Gate: noise goldens, perf.
7. **Splines**. Gate: arc-length accuracy (≤ 0.1% error vs dense sampling), frame continuity.
8. **Quantisation**. Gate: error-bound tests; replication team review.
9. **Strict mode and deterministic transcendentals**. Gate: cross-target determinism CI job.
10. **Fixed-point types** (when the first rollback mode is scheduled).
11. **GPU header codegen** and **agent surface**.

### Context to give agents

- This doc; coordinate conventions; the error-bound report; golden files; the target CPU feature
  matrix; the physics and replication sections that consume quantisers and strict mode.

### Invariants to put in every prompt

1. Right-handed, Y-up, −Z forward, metres, radians, everywhere.
2. Store and transmit `WorldPos`; compute in local `f32`; never cast `WorldPos` components to `f32` directly.
3. Strict mode produces bit-identical results on all supported targets.
4. RNG, noise and quantiser outputs never change without a golden update approved by a human.
5. No heap allocation in math functions (except spline construction).
6. No third-party math types in any public engine API.
7. Every approximation has a documented, tested error bound.

### Known traps for agents

- Replacing a slow exact function with a fast approximation that breaks strict-mode determinism or goldens.
- Using `f32` for distances between far-apart `WorldPos` values (precision loss beyond a few km).
- Mixing quaternion conventions (`w` first vs last) when importing reference code.
- Normalising quaternions after every operation "to be safe" (cost, and it masks real bugs); normalise at defined points only.
- Using modulo to bound random integers (biased) or `HashMap` order in seeded generation.
- Writing benchmarks that the optimiser removes (use `black_box`).

### Human review required

- Any change to layouts, conventions, strict-mode rules, RNG/noise algorithms (golden changes),
  quantiser bit layouts (wire-format change), and licence of test oracles.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under the `math.` namespace, hosted
by the adapter in [diagnostics](diagnostics.md) (see Interface requests). All commands are pure (no side effects) and need
`catalogue.read`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `math.convert` | `{value, from: "world" \| "camera" \| "island", to, origin: WorldPos}` | Converted value and precision estimate | None |
| `math.quantize` | `{type: "quat" \| "vec3" \| "world_pos" \| "normal", value, params}` | `{bits_hex, decoded, error}` | None |
| `math.error_bounds` | `{function?}` | Rows of the error-bound report | None |
| `math.noise_sample` | `{function, desc, region: DAabb, resolution}` | Grid of values (or PNG for 2D slices) | None |
| `math.rng_sequence` | `{seed, stream, count}` | First `count` values | None |
| `math.hash_rng` | `{seed, a, b, purpose}` | Value | None |
| `math.spline_eval` | `{spline, distances: [f32]}` | Samples with frames | None |
| `math.frustum_test` | `{view_proj, aabbs: [Aabb]}` | Containment per AABB | None |

Invariants exposed to agents (`surface.invariants {namespace: "math"}`): the seven invariants from "Implementing with AI".

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1–P3 | Wrapped `glam` + `wide`; in-house `WorldPos`, bounds, queries, RNG, noise, splines, quantisers; strict mode via `libm` | P3 netcode needs cross-platform determinism with lower cost; quantiser bandwidth targets; culling kernels exceed budget |
| v2 | P4–P6 | Forked core types with strict dispatch; in-house correctly-rounded trig/exp; intrinsic SoA kernels; fixed-point rollback types | Consoles and WASM in determinism matrix; flagship precision soak exposes jitter |
| v3 | P7 | Full cross-platform determinism matrix (PC, consoles, ARM, WASM), wider SIMD (AVX-512/SVE where present), compile-time unit types for critical APIs, auto-tuned quantisation bit depths from replication telemetry | — (10-year target) |

10-year notes: wider vectors and mixed-precision hardware will keep changing the fastest kernel
per platform. Agents can retune kernels safely only because goldens, error bounds and determinism
tests pin behaviour; that test harness is more durable than any particular implementation.

## Risks and open questions

- **Upstream `glam` changes** break layouts or semantics. Mitigation: pinned version, layout assertions, fork in v2.
- **Strict-mode cost** may be too high for physics at flagship scale. Mitigation: strict mode only in deterministic sessions; measure in P3; batch SIMD versions of strict functions.
- **ARM vs x86 differences** in `sqrt`/division are IEEE-exact, but denormal handling differs by default. Mitigation: set FTZ/DAZ identically everywhere and assert.
- **`f64` cost** in hot loops if agents use `WorldPos` everywhere. Mitigation: lint flags `WorldPos` arithmetic inside `par_iter` bodies; guide says convert once per island.
- **Golden churn**: improving noise changes procedural worlds. Mitigation: versioned noise functions (`simplex3_v1`, `_v2`); old content keeps its version.
- **Open question**: compile-time units (metres vs centimetres, radians vs degrees) via newtypes for public APIs: helpful for agents, costly in ergonomics. Lean: v3, starting with angles.
- **Open question: 2D axes and angles** (raised by the 2D engine recommendations, 2026-10-30). The module rule says right-handed, Y-up, −Z forward for 3D; 2D code had no stated convention.
  - **Resolution (delegated review, 2026-10-30):** 2D world space is x right, y down, in metres; 2D angles are radians from +x toward +y, so they grow clockwise on screen (0 right, π/2 down), and rotations use the standard matrix. A 2D point maps to the 3D ground plane as (x, y) → (x, height, y), so 2D north (−y) is 3D forward (−Z) with no sign flips. On the fixed tick, angles use `det::atan2`, `det::sin` and `det::cos`. The canvas, UI, tilemap and `euc_gameplay_grid` already follow it; 3D world-space sprites keep Y-up. See `reviews/2d-engine-recommendations-decision.md`. Ollie marks this Decided.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| MATH-D1 | `f64` `WorldPos` for storage, camera/island-relative `f32` for compute (implements D11) | Precision everywhere in 100 km worlds; GPU and solver stay fast | `f32` with origin shifting only; `i64` fixed-point world coordinates (awkward maths, little gain over `f64`) |
| MATH-D2 | Separate 12 B `Vec3` storage and 16 B `Vec3A` compute types | Memory-dense components, SIMD-friendly registers | Single padded type (25% memory waste in large arrays) |
| MATH-D3 | Reverse-Z infinite projection as the default | Best depth precision for long view distances | Standard Z (z-fighting at distance) |
| MATH-D4 | Strict mode as runtime dispatch plus a compile-time feature | Determinism only where needed, same binary for most builds | Always-strict (slower); never-strict (no cross-platform replays) |
| MATH-D5 | Stateless `HashRng` recommended for per-entity randomness | Order-independent results under parallel scheduling | Shared stateful RNG (contention, non-determinism) |
| MATH-D6 | In-house noise with pinned golden outputs and versioned functions | Procedural content must not change when a dependency updates | Third-party noise crate (unpinned outputs) |
| MATH-D7 | Smallest-three quaternion quantisation with 29/32/47-bit widths | Proven compact encoding with bounded error | Euler angle quantisation (singularities, worse error) |
| MATH-D8 | `WorldTransform` added as a math helper type for root entities | Makes the `WorldPos`-vs-local split explicit in components | One `Transform` with `f64` translation (doubles hot-path cost) |
