//! Batch kernels over [`Aabbx8`]: frustum culling, sphere overlap, and the union and transform
//! of bounds (MATH-12).
//!
//! Each kernel computes, lane by lane, the same expression in the same order as its scalar
//! reference in [`crate::volumes`], so a batch result is the scalar result, bit for bit, on
//! every platform. The loops over the eight lanes are plain Rust that the compiler vectorises;
//! nothing here allocates, and nothing reads a platform intrinsic.
//!
//! Results come back as one `u8` per batch with a bit per lane. Empty lanes (see [`Aabbx8`])
//! are never set. Where a kernel takes an input and an output slice it handles as many batches
//! as the shorter one has.

use crate::soa::{Aabbx8, LANES};
use crate::volumes::{sphere_aabb, transform_aabb};
use crate::{Aabb, Frustum, Mat4, Sphere, Vec3};

#[inline(always)]
fn lane_center(b: &Aabbx8, l: usize) -> [f32; 3] {
    [b.center.x[l], b.center.y[l], b.center.z[l]]
}

#[inline(always)]
fn lane_half(b: &Aabbx8, l: usize) -> [f32; 3] {
    [
        b.half_extents.x[l],
        b.half_extents.y[l],
        b.half_extents.z[l],
    ]
}

#[inline(always)]
fn pack_flags(lanes: [u32; LANES]) -> u8 {
    let mut bits = 0u32;
    for (l, on) in lanes.iter().enumerate() {
        bits |= *on << l;
    }
    bits as u8
}

#[inline(always)]
fn pack_bits(lanes: [bool; LANES]) -> u8 {
    let mut bits = 0u8;
    for (l, on) in lanes.iter().enumerate() {
        bits |= u8::from(*on) << l;
    }
    bits
}

/// One batch against the planes in `plane_mask`: the lanes not outside, and the lanes wholly
/// inside every tested plane.
///
/// Per plane this is [`plane_aabb`]'s two expressions, term for term and in its order, written
/// over whole arrays so the compiler keeps the eight lanes in SIMD registers.
#[inline]
fn classify(f: &Frustum, plane_mask: u8, b: &Aabbx8) -> (u8, u8) {
    let (c, h) = (&b.center, &b.half_extents);
    let mut visible = [1u32; LANES];
    let mut inside = [1u32; LANES];
    for (i, plane) in f.planes.iter().enumerate() {
        if plane_mask & (1 << i) == 0 {
            continue;
        }
        let n = plane.normal;
        let (ax, ay, az) = (n.x.abs(), n.y.abs(), n.z.abs());
        let mut dist = [0.0f32; LANES];
        let mut reach = [0.0f32; LANES];
        for l in 0..LANES {
            dist[l] = n.x * c.x[l] + n.y * c.y[l] + n.z * c.z[l] + plane.d;
            reach[l] = ax * h.x[l] + ay * h.y[l] + az * h.z[l];
        }
        for l in 0..LANES {
            visible[l] &= u32::from(dist[l] >= -reach[l]);
            inside[l] &= u32::from(dist[l] >= reach[l]);
        }
    }
    // An empty lane's NaN fails every plane tested. With no plane tested it has passed
    // nothing, so it is masked out here.
    let occupied = if plane_mask & Frustum::ALL_PLANES == 0 {
        b.occupied()
    } else {
        0xff
    };
    (
        pack_flags(visible) & occupied,
        pack_flags(inside) & occupied,
    )
}

/// Frustum culling: sets bit `l` of `out_visible[i]` when lane `l` of `bounds[i]` is not
/// [`Containment::Outside`](crate::Containment::Outside) of `f`, as [`Frustum::test_aabb`]
/// decides it.
pub fn frustum_cull_batch(f: &Frustum, bounds: &[Aabbx8], out_visible: &mut [u8]) {
    for (b, out) in bounds.iter().zip(out_visible.iter_mut()) {
        *out = classify(f, Frustum::ALL_PLANES, b).0;
    }
}

/// Frustum culling against only the planes in `plane_mask` (bit `i` is plane `i`), with both
/// answers [`Frustum::test_aabb_masked`] gives: `out_visible` has the lanes that are not
/// outside a tested plane, and `out_inside` the lanes wholly inside all of them, which need no
/// further test below them in a hierarchy. A lane in neither is outside; a lane in
/// `out_visible` only is intersecting.
pub fn frustum_classify_batch(
    f: &Frustum,
    plane_mask: u8,
    bounds: &[Aabbx8],
    out_visible: &mut [u8],
    out_inside: &mut [u8],
) {
    for ((b, vis), ins) in bounds
        .iter()
        .zip(out_visible.iter_mut())
        .zip(out_inside.iter_mut())
    {
        (*vis, *ins) = classify(f, plane_mask, b);
    }
}

/// Sphere overlap: sets bit `l` of `out[i]` when lane `l` of `bounds[i]` overlaps or touches
/// `sphere`, as [`Sphere::intersects_aabb`] decides it. For range queries, light lists and
/// distance culling.
pub fn sphere_overlap_batch(sphere: &Sphere, bounds: &[Aabbx8], out: &mut [u8]) {
    let s = [sphere.center.x, sphere.center.y, sphere.center.z];
    for (b, out) in bounds.iter().zip(out.iter_mut()) {
        let mut hit = [false; LANES];
        for (l, hit) in hit.iter_mut().enumerate() {
            *hit = sphere_aabb(s, sphere.radius, lane_center(b, l), lane_half(b, l));
        }
        *out = pack_bits(hit);
    }
}

/// A running union as corners. Comparisons are explicit, so a NaN never enters and the zero
/// that wins a tie does not depend on the platform's `min`.
#[derive(Clone, Copy)]
struct Corners {
    min: [f32; 3],
    max: [f32; 3],
}

impl Corners {
    const NONE: Corners = Corners {
        min: [f32::INFINITY; 3],
        max: [f32::NEG_INFINITY; 3],
    };

    #[inline(always)]
    fn add(&mut self, c: [f32; 3], h: [f32; 3]) {
        for i in 0..3 {
            let (lo, hi) = (c[i] - h[i], c[i] + h[i]);
            if lo < self.min[i] {
                self.min[i] = lo;
            }
            if hi > self.max[i] {
                self.max[i] = hi;
            }
        }
    }

    fn finish(self) -> Option<Aabb> {
        (self.min[0] <= self.max[0] && self.min[1] <= self.max[1] && self.min[2] <= self.max[2])
            .then(|| {
                Aabb::from_min_max(
                    Vec3::new(self.min[0], self.min[1], self.min[2]),
                    Vec3::new(self.max[0], self.max[1], self.max[2]),
                )
            })
    }
}

/// The box around every box in `bounds`, or `None` when there is none (no batches, or only
/// empty lanes).
pub fn union_batch(bounds: &[Aabbx8]) -> Option<Aabb> {
    let mut acc = Corners::NONE;
    for b in bounds {
        for l in 0..LANES {
            // An empty lane's NaN corners fail both comparisons.
            acc.add(lane_center(b, l), lane_half(b, l));
        }
    }
    acc.finish()
}

/// The scalar reference of [`union_batch`]: the box around every box in `boxes`, or `None` for
/// an empty slice. A NaN corner coordinate is skipped on its axis.
pub fn union_of(boxes: &[Aabb]) -> Option<Aabb> {
    let mut acc = Corners::NONE;
    for b in boxes {
        acc.add(
            [b.center.x, b.center.y, b.center.z],
            [b.half_extents.x, b.half_extents.y, b.half_extents.z],
        );
    }
    acc.finish()
}

/// The box around `points`, or `None` for an empty slice. A NaN coordinate is skipped on its
/// axis; the point's other coordinates still count.
pub fn bounds_of_points(points: &[Vec3]) -> Option<Aabb> {
    let mut acc = Corners::NONE;
    for p in points {
        acc.add([p.x, p.y, p.z], [0.0; 3]);
    }
    acc.finish()
}

/// Transforms every box by the affine matrix `m` into `out`, lane for lane, as
/// [`Aabb::transformed`] does. Empty lanes stay empty.
pub fn transform_batch(m: &Mat4, bounds: &[Aabbx8], out: &mut [Aabbx8]) {
    let cols = m.to_cols_array();
    for (b, out) in bounds.iter().zip(out.iter_mut()) {
        for l in 0..LANES {
            let (c, h) = transform_aabb(&cols, lane_center(b, l), lane_half(b, l));
            out.center.x[l] = c[0];
            out.center.y[l] = c[1];
            out.center.z[l] = c[2];
            out.half_extents.x[l] = h[0];
            out.half_extents.y[l] = h[1];
            out.half_extents.z[l] = h[2];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::soa::{batches_for, pack_aabbs};
    use crate::{Containment, Quat, Rng, StreamId, Transform};

    fn span(rng: &mut Rng, r: f32) -> f32 {
        (rng.f32() * 2.0 - 1.0) * r
    }

    /// Boxes scattered through and around a view volume that looks down -Z from the origin.
    fn scene(rng: &mut Rng, count: usize) -> Vec<Aabb> {
        (0..count)
            .map(|_| Aabb {
                center: Vec3::new(span(rng, 300.0), span(rng, 120.0), span(rng, 300.0) - 100.0),
                half_extents: Vec3::new(
                    span(rng, 12.0).abs(),
                    span(rng, 12.0).abs(),
                    span(rng, 12.0).abs(),
                ),
            })
            .collect()
    }

    fn views() -> Vec<Frustum> {
        let look = |eye: Vec3, dir: Vec3| Mat4::look_to_rh(eye, dir, Vec3::UP);
        vec![
            Frustum::from_view_proj(
                &(Mat4::perspective_rh_reverse_z(1.0, 16.0 / 9.0, 0.1)
                    * look(Vec3::ZERO, Vec3::FORWARD)),
            ),
            Frustum::from_view_proj(
                &(Mat4::perspective_rh_reverse_z(0.4, 1.0, 1.0)
                    * look(Vec3::new(50.0, 30.0, 20.0), Vec3::new(-0.3, -0.2, -1.0))),
            ),
            Frustum::from_view_proj(
                &(Mat4::orthographic_rh(-80.0, 80.0, -40.0, 40.0, 1.0, 400.0)
                    * look(Vec3::new(0.0, 100.0, 0.0), Vec3::new(0.2, -1.0, -0.4))),
            ),
        ]
    }

    fn packed(boxes: &[Aabb]) -> Vec<Aabbx8> {
        let mut out = vec![Aabbx8::EMPTY; batches_for(boxes.len())];
        assert_eq!(pack_aabbs(boxes, &mut out), out.len());
        out
    }

    fn bit(masks: &[u8], i: usize) -> bool {
        masks[i / LANES] >> (i % LANES) & 1 == 1
    }

    #[test]
    fn frustum_batch_matches_the_scalar_test_for_every_box() {
        // The gate: identical classification, not close.
        let mut rng = Rng::stream(20, StreamId::from_name("query.frustum"));
        // Not a multiple of 8, so the last batch has empty lanes.
        let boxes = scene(&mut rng, 100_003);
        let batches = packed(&boxes);
        let mut visible = vec![0u8; batches.len()];
        let mut inside = vec![0u8; batches.len()];
        for f in views() {
            frustum_cull_batch(&f, &batches, &mut visible);
            let mut counts = [0usize; 3];
            for (i, b) in boxes.iter().enumerate() {
                let verdict = f.test_aabb(b);
                counts[verdict as usize] += 1;
                assert_eq!(bit(&visible, i), verdict != Containment::Outside, "{b:?}");
            }
            // Every verdict is well represented, and the padding lanes are not visible.
            assert!(counts.iter().all(|n| *n > 500), "{counts:?}");
            assert_eq!(visible.last().unwrap() >> (boxes.len() % LANES), 0);

            frustum_classify_batch(&f, Frustum::ALL_PLANES, &batches, &mut visible, &mut inside);
            for (i, b) in boxes.iter().enumerate() {
                let verdict = f.test_aabb(b);
                assert_eq!(bit(&visible, i), verdict != Containment::Outside);
                assert_eq!(bit(&inside, i), verdict == Containment::Inside);
            }
            assert_eq!(inside.last().unwrap() >> (boxes.len() % LANES), 0);
        }
    }

    #[test]
    fn masked_batch_matches_the_masked_scalar_test_for_every_mask() {
        let mut rng = Rng::stream(21, StreamId::from_name("query.masked"));
        let boxes = scene(&mut rng, 4_001);
        let batches = packed(&boxes);
        let mut visible = vec![0u8; batches.len()];
        let mut inside = vec![0u8; batches.len()];
        let f = views().remove(1);
        for plane_mask in 0..=Frustum::ALL_PLANES {
            frustum_classify_batch(&f, plane_mask, &batches, &mut visible, &mut inside);
            for (i, b) in boxes.iter().enumerate() {
                let mut mask = plane_mask;
                let verdict = f.test_aabb_masked(b, &mut mask);
                assert_eq!(bit(&visible, i), verdict != Containment::Outside);
                assert_eq!(bit(&inside, i), verdict == Containment::Inside);
            }
            // Empty lanes are in neither set, even with no plane to fail.
            assert_eq!(visible.last().unwrap() >> (boxes.len() % LANES), 0);
            assert_eq!(inside.last().unwrap() >> (boxes.len() % LANES), 0);
        }
    }

    #[test]
    fn sphere_batch_matches_the_scalar_test_for_every_box() {
        let mut rng = Rng::stream(22, StreamId::from_name("query.sphere"));
        let boxes = scene(&mut rng, 50_005);
        let batches = packed(&boxes);
        let mut hits = vec![0u8; batches.len()];
        for sphere in [
            Sphere::new(Vec3::new(0.0, 0.0, -100.0), 50.0),
            Sphere::new(Vec3::new(120.0, -40.0, 60.0), 150.0),
            Sphere::new(Vec3::new(-10.0, 5.0, -90.0), 0.0),
        ] {
            sphere_overlap_batch(&sphere, &batches, &mut hits);
            let mut count = 0;
            for (i, b) in boxes.iter().enumerate() {
                let hit = sphere.intersects_aabb(b);
                count += usize::from(hit);
                assert_eq!(bit(&hits, i), hit, "{b:?}");
            }
            assert!(sphere.radius == 0.0 || count > 200, "{count}");
            assert!(count < boxes.len());
            assert_eq!(hits.last().unwrap() >> (boxes.len() % LANES), 0);
        }
    }

    #[test]
    fn union_batch_matches_the_scalar_union_bit_for_bit() {
        let mut rng = Rng::stream(23, StreamId::from_name("query.union"));
        for count in [1usize, 7, 8, 9, 1_000, 4_097] {
            let boxes = scene(&mut rng, count);
            let all = union_batch(&packed(&boxes)).unwrap();
            let reference = union_of(&boxes).unwrap();
            let bits = |a: Aabb| {
                [
                    a.center.x,
                    a.center.y,
                    a.center.z,
                    a.half_extents.x,
                    a.half_extents.y,
                    a.half_extents.z,
                ]
                .map(f32::to_bits)
            };
            assert_eq!(bits(all), bits(reference));
            // It holds every box, up to the rounding of centre and half extent.
            for b in &boxes {
                let d = b.center - all.center;
                assert!(d.x.abs() + b.half_extents.x <= all.half_extents.x + 1e-3);
                assert!(d.y.abs() + b.half_extents.y <= all.half_extents.y + 1e-3);
                assert!(d.z.abs() + b.half_extents.z <= all.half_extents.z + 1e-3);
            }
        }
        assert_eq!(union_batch(&[]), None);
        assert_eq!(union_batch(&[Aabbx8::EMPTY; 3]), None);
        assert_eq!(union_of(&[]), None);
        // One box in a batch of empty lanes is its own union.
        let mut one = Aabbx8::EMPTY;
        let b = Aabb::from_min_max(Vec3::new(1.0, 2.0, 3.0), Vec3::new(2.0, 4.0, 6.0));
        one.set_lane(5, b);
        assert_eq!(union_batch(&[one]), Some(b));
    }

    #[test]
    fn bounds_of_points_is_their_tight_box() {
        let points = [
            Vec3::new(1.0, -2.0, 3.0),
            Vec3::new(-4.0, 6.0, 0.0),
            Vec3::new(2.0, 0.0, -8.0),
        ];
        let tight = Aabb::from_min_max(Vec3::new(-4.0, -2.0, -8.0), Vec3::new(2.0, 6.0, 3.0));
        assert_eq!(bounds_of_points(&points), Some(tight));
        assert_eq!(bounds_of_points(&[]), None);
        assert_eq!(
            bounds_of_points(&[Vec3::new(5.0, 5.0, 5.0)]),
            Some(Aabb {
                center: Vec3::new(5.0, 5.0, 5.0),
                half_extents: Vec3::ZERO
            })
        );
        // A NaN coordinate is skipped; the same point's other coordinates count.
        let mut with_nan = points.to_vec();
        with_nan.push(Vec3::new(f32::NAN, 0.0, 0.0));
        assert_eq!(bounds_of_points(&with_nan), Some(tight));
        assert_eq!(bounds_of_points(&[Vec3::new(f32::NAN, 0.0, 0.0)]), None);
    }

    #[test]
    fn transform_batch_matches_the_scalar_transform_bit_for_bit() {
        let mut rng = Rng::stream(24, StreamId::from_name("query.transform"));
        let boxes = scene(&mut rng, 1_003);
        let batches = packed(&boxes);
        let mut out = vec![Aabbx8::splat(boxes[0]); batches.len()];
        for _ in 0..8 {
            let m = Mat4::from_transform(&Transform {
                translation: Vec3::new(
                    span(&mut rng, 500.0),
                    span(&mut rng, 500.0),
                    span(&mut rng, 500.0),
                ),
                rotation: Quat::from_axis_angle(
                    Vec3::new(span(&mut rng, 1.0), 1.5, span(&mut rng, 1.0)),
                    span(&mut rng, 3.0),
                ),
                scale: Vec3::new(
                    span(&mut rng, 1.0) + 1.5,
                    span(&mut rng, 1.0) + 1.5,
                    span(&mut rng, 1.0) + 1.5,
                ),
            });
            transform_batch(&m, &batches, &mut out);
            for (i, b) in boxes.iter().enumerate() {
                let got = out[i / LANES].lane(i % LANES).unwrap();
                let want = b.transformed(&m);
                assert_eq!(got.center.x.to_bits(), want.center.x.to_bits());
                assert_eq!(got.center.y.to_bits(), want.center.y.to_bits());
                assert_eq!(got.center.z.to_bits(), want.center.z.to_bits());
                assert_eq!(got.half_extents.x.to_bits(), want.half_extents.x.to_bits());
                assert_eq!(got.half_extents.y.to_bits(), want.half_extents.y.to_bits());
                assert_eq!(got.half_extents.z.to_bits(), want.half_extents.z.to_bits());
            }
            // Empty lanes stay empty.
            assert_eq!(
                out.last().unwrap().occupied(),
                batches.last().unwrap().occupied()
            );
        }
    }

    #[test]
    fn culling_results_are_pinned() {
        // A golden hash of the visible and inside masks of a fixed scene: the same on every
        // platform, or strict determinism is broken.
        let mut rng = Rng::stream(25, StreamId::from_name("query.golden"));
        let boxes = scene(&mut rng, 10_000);
        let batches = packed(&boxes);
        let mut visible = vec![0u8; batches.len()];
        let mut inside = vec![0u8; batches.len()];
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        // `Mat4::perspective_rh_reverse_z` calls the platform's `tan`, so the perspective view
        // here is built from fixed numbers; the rest is add, multiply, divide and sqrt.
        let perspective = Mat4::from_cols_array([
            [1.25, 0.0, 0.0, 0.0],
            [0.0, 2.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, -1.0],
            [0.0, 0.0, 0.5, 0.0],
        ]);
        let look = |eye: Vec3, dir: Vec3| Mat4::look_to_rh(eye, dir, Vec3::UP);
        let fixed = [
            Frustum::from_view_proj(&(perspective * look(Vec3::ZERO, Vec3::FORWARD))),
            Frustum::from_view_proj(
                &(perspective * look(Vec3::new(50.0, 30.0, 20.0), Vec3::new(-0.3, -0.2, -1.0))),
            ),
            Frustum::from_view_proj(
                &(Mat4::orthographic_rh(-80.0, 80.0, -40.0, 40.0, 1.0, 400.0)
                    * look(Vec3::new(0.0, 100.0, 0.0), Vec3::new(0.2, -1.0, -0.4))),
            ),
        ];
        for f in fixed {
            frustum_classify_batch(&f, Frustum::ALL_PLANES, &batches, &mut visible, &mut inside);
            for byte in visible.iter().chain(inside.iter()) {
                hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        assert_eq!(hash, GOLDEN_CULL, "{hash:#018x}");
    }

    const GOLDEN_CULL: u64 = 0xcd25_e538_b812_357d;

    #[test]
    fn short_outputs_take_what_fits() {
        let batches = [Aabbx8::splat(Aabb {
            center: Vec3::new(0.0, 0.0, -10.0),
            half_extents: Vec3::ONE,
        }); 4];
        let f = views().remove(0);
        let mut out = [0u8; 2];
        frustum_cull_batch(&f, &batches, &mut out);
        assert_eq!(out, [0xff, 0xff]);
        let mut none: [u8; 0] = [];
        frustum_cull_batch(&f, &batches, &mut none);
        sphere_overlap_batch(&Sphere::new(Vec3::ZERO, 1.0), &batches, &mut none);
        transform_batch(&Mat4::IDENTITY, &batches, &mut []);
    }
}
