//! PHYS-29: a composite's parts in a frame centred on the query (`reviews/phys29-plan-review.md`,
//! D1 to D3).
//!
//! parry queries a triangle mesh's or height field's triangles, and a compound's parts, in the
//! composite's own frame: a contact far from that origin loses about 3e-7 m per metre of the
//! distance (PHYS-24's interim limit). Here every part is taken to a frame centred on the query
//! before it is queried. The centre is the segment's midpoint in the composite's frame, rounded
//! to `f32` once per query; a triangle's vertices go there as `vertex − centre`, computed in
//! `f64` from their `f32` values and rounded to `f32`, so two triangles that share a vertex share
//! its rebased value exactly (D3). A compound's part has its pose composed in `f64` with the
//! normalised rotation (PHYS-24's F1), and is queried as `core_contact` queries a whole shape:
//! a cuboid on its sub-box, a hull in its own frame, a round form through its inner shape.
//!
//! The parts come from one enumerator, [`for_each_part`], in a fixed order: a mesh's BVH leaves
//! sorted by triangle index, a height field's cells as parry walks them (holes skipped), a
//! compound's parts in index order. `composite_contact` is the minimum over them with a strict
//! `<`, so the lowest index wins a tie, and reports the part's index as `subshape2`, as parry's
//! composite query does. PHYS-25 PR B's mover reuses the enumerator with its own query box (D2).

use std::cell::Cell;

use rapier3d::math::{Pose, Vector};
use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::parry::query as pq;
use rapier3d::parry::shape::{Capsule, Shape, Triangle};

use super::{
    core_steps_with, d, f, hull_steps, rotate, segment_world, sub, Frame, SubBox, D3, M_DEEP,
};

/// Whether composites' parts are queried in a query-centred frame: always, except under the
/// `test-faults` switches that restore PHYS-24's composite path (`rebase`, and `clip`, `phys24`
/// which imply it).
pub(crate) fn rebases() -> bool {
    if PR1.with(Cell::get) {
        return false;
    }
    #[cfg(feature = "test-faults")]
    if crate::faults::rebase_off() {
        return false;
    }
    super::clips()
}

/// Whether a composite's contact is its parts' core results while the nearest part's core is at
/// least `CORE_EXACT_GAP` away, and PHYS-24's composite path below it (D28): always with the
/// rebase, except under the `test-faults` switch `handover`.
pub(crate) fn hands_over_by_composite() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::handover_off() {
        return false;
    }
    rebases()
}

/// `f` with PHYS-29 switched off on this thread: no rebase, no triangle clip, no hull shift, so
/// a composite takes PHYS-24's path exactly (D28 below `CORE_EXACT_GAP`).
pub(crate) fn as_pr1<R>(f: impl FnOnce() -> R) -> R {
    let was = PR1.with(|p| p.replace(true));
    let r = f();
    PR1.with(|p| p.set(was));
    r
}

/// Whether a hull is queried through its support map moved to the query's centre (D6): always
/// with the rebase, except under the `test-faults` switch `hullshift`.
pub(crate) fn hull_shifts() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::hullshift_off() {
        return false;
    }
    rebases()
}

/// Whether a triangle reaching past the query's neighbourhood is cut to it (D4): always with the
/// rebase, except under the `test-faults` switch `triclip` (and those that imply it).
pub(crate) fn triclips() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::triclip_off() {
        return false;
    }
    rebases()
}

/// One part of a composite, as [`for_each_part`] hands it over.
pub(crate) enum Part<'a> {
    /// A triangle of a mesh or height field, in the composite's frame.
    Triangle(Triangle),
    /// A compound's part with its pose in the compound.
    Shape {
        pose: &'a Pose,
        shape: &'a dyn Shape,
    },
}

thread_local! {
    /// Set while a composite takes PHYS-24's path (`as_pr1`).
    static PR1: Cell<bool> = const { Cell::new(false) };
    /// The mesh leaves of the query in progress, sorted: reused, so a warm query allocates
    /// nothing. Taken out while in use, so a nested enumeration cannot alias it.
    static LEAVES: Cell<Vec<u32>> = const { Cell::new(Vec::new()) };
}

/// The box `lo`–`hi` (composite frame, `f64`) rounded outward to `f32`, so no part that can
/// reach it is left out.
pub(crate) fn outward(lo: D3, hi: D3) -> Aabb {
    let down = |x: f64| {
        let v = x as f32;
        if f64::from(v) > x {
            v.next_down()
        } else {
            v
        }
    };
    let up = |x: f64| {
        let v = x as f32;
        if f64::from(v) < x {
            v.next_up()
        } else {
            v
        }
    };
    Aabb::new(
        Vector::new(down(lo[0]), down(lo[1]), down(lo[2])),
        Vector::new(up(hi[0]), up(hi[1]), up(hi[2])),
    )
}

/// The query box of the segment `la`–`lb` (composite frame) loosened by `reach`.
pub(crate) fn query_box(la: D3, lb: D3, reach: f64) -> Aabb {
    let lo = [0, 1, 2].map(|i| la[i].min(lb[i]) - reach);
    let hi = [0, 1, 2].map(|i| la[i].max(lb[i]) + reach);
    outward(lo, hi)
}

/// `v` (composite frame, `f32`) in the frame centred on `centre`: `v − centre` in `f64`, rounded
/// to `f32` once.
fn rebase(v: Vector, centre: D3) -> Vector {
    f(sub(d(v), centre))
}

fn rebase_triangle(t: &Triangle, centre: D3) -> Triangle {
    Triangle::new(
        rebase(t.a, centre),
        rebase(t.b, centre),
        rebase(t.c, centre),
    )
}

/// A box in the query frame, `f64`: `(lo, hi)`.
pub(super) type Box64 = (D3, D3);

/// At most 3 vertices plus one per clipping plane.
pub(super) const MAX_POLY: usize = 9;

/// `true` when `p` sorts before `q` (lexicographically on x, y, z): the order an edge's crossing
/// is computed in, so that both triangles sharing the edge get the same point (D4).
fn before(p: D3, q: D3) -> bool {
    (p[0], p[1], p[2]) < (q[0], q[1], q[2])
}

/// Where the edge `p`–`q` crosses the plane `axis = at`, computed from the edge's first end
/// in [`before`]'s order whichever way round the polygon walks it.
fn crossing(p: D3, q: D3, axis: usize, at: f64) -> D3 {
    let (a, b) = if before(q, p) { (q, p) } else { (p, q) };
    let t = (at - a[axis]) / (b[axis] - a[axis]);
    let mut x = [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
    x[axis] = at;
    x
}

/// One Sutherland–Hodgman step: the polygon `src[..n]` cut to the side of `axis = at` that
/// `above` names (`true`: at or above), into `dst`; returns its vertex count, or `None` when the
/// cut would need more than [`MAX_POLY`] vertices. Nine bounds a convex polygon, but crossings
/// are rounded, so a near-degenerate sliver lying within rounding of a later plane can alternate
/// sides and gain a vertex per edge (#466's F1); a panic there would take a server down.
pub(super) fn cut_plane(
    src: &[D3],
    dst: &mut [D3; MAX_POLY],
    axis: usize,
    at: f64,
    above: bool,
) -> Option<usize> {
    let inside = |p: &D3| if above { p[axis] >= at } else { p[axis] <= at };
    let mut m = 0;
    let mut push = |x: D3| {
        *dst.get_mut(m)? = x;
        m += 1;
        Some(())
    };
    for (i, &p) in src.iter().enumerate() {
        let q = src[(i + 1) % src.len()];
        let (pin, qin) = (inside(&p), inside(&q));
        if pin {
            push(p)?;
        }
        if pin != qin {
            push(crossing(p, q, axis, at))?;
        }
    }
    Some(m)
}

/// `t` (composite frame) in the query frame centred on `centre`, cut to the box `k` there when
/// it reaches outside it (D4), then fanned into triangles from the polygon's first vertex; each
/// piece's vertices are rounded to `f32` once. A triangle inside `k` is only rebased. Calls
/// `each` per piece. A piece whose `f32` vertices are not pairwise distinct is skipped: it is a
/// segment on the edge of a neighbouring piece of the fan, so it changes no minimum (#466's F1).
/// If every piece collapses so, or a cut would overflow [`MAX_POLY`], the whole rebased triangle
/// is queried instead, uncut.
pub(super) fn clip_triangle(t: &Triangle, centre: D3, k: &Box64, each: &mut dyn FnMut(Triangle)) {
    let v = [t.a, t.b, t.c].map(|p| sub(d(p), centre));
    let inside = v
        .iter()
        .all(|p| (0..3).all(|i| p[i] >= k.0[i] && p[i] <= k.1[i]));
    if inside {
        each(Triangle::new(f(v[0]), f(v[1]), f(v[2])));
        return;
    }
    #[cfg(feature = "test-faults")]
    crate::faults::count_triclipped();
    let mut a = [[0.0; 3]; MAX_POLY];
    let mut b = [[0.0; 3]; MAX_POLY];
    a[..3].copy_from_slice(&v);
    let mut n = 3;
    let whole = |each: &mut dyn FnMut(Triangle)| {
        #[cfg(feature = "test-faults")]
        crate::faults::count_clip_overflow();
        each(Triangle::new(f(v[0]), f(v[1]), f(v[2])));
    };
    for axis in 0..3 {
        let Some(m) = cut_plane(&a[..n], &mut b, axis, k.0[axis], true) else {
            return whole(each);
        };
        if m < 3 {
            return;
        }
        let Some(m) = cut_plane(&b[..m], &mut a, axis, k.1[axis], false) else {
            return whole(each);
        };
        if m < 3 {
            return;
        }
        n = m;
    }
    let first = f(a[0]);
    let distinct = |i: usize| {
        let (p, q) = (f(a[i]), f(a[i + 1]));
        first != p && p != q && q != first
    };
    if !(1..n - 1).any(distinct) {
        // Every piece collapsed to a segment when rounded (a sliver, or a degenerate triangle):
        // query the whole rebased triangle, as without the cut.
        each(Triangle::new(f(v[0]), f(v[1]), f(v[2])));
        return;
    }
    for i in (1..n - 1).filter(|&i| distinct(i)) {
        each(Triangle::new(first, f(a[i]), f(a[i + 1])));
    }
}

/// Every part of `shape` (a triangle mesh, height field or compound) that may meet `query` (a
/// box in the composite's frame), in a fixed order, with its index. `false` when `shape` is not
/// one of those.
pub(crate) fn for_each_part(
    shape: &dyn Shape,
    query: &Aabb,
    each: &mut dyn FnMut(u32, Part),
) -> bool {
    if let Some(mesh) = shape.as_trimesh() {
        let mut leaves = LEAVES.take();
        leaves.clear();
        leaves.extend(mesh.bvh().intersect_aabb(query));
        // parry's traversal order is deterministic, but sorting makes the order a rule, not a
        // property of how the BVH was built (D2).
        leaves.sort_unstable();
        for &i in &leaves {
            each(i, Part::Triangle(mesh.triangle(i)));
        }
        LEAVES.set(leaves);
        true
    } else if let Some(field) = shape.as_heightfield() {
        // Cell by cell as parry walks them, each cell's two triangles in parry's order and with
        // parry's ids; removed cells and triangles are skipped there.
        field.map_elements_in_local_aabb(query, &mut |i, t| {
            each(i, Part::Triangle(*t));
        });
        true
    } else if let Some(compound) = shape.as_compound() {
        for (i, ((pose, part), bounds)) in
            compound.shapes().iter().zip(compound.aabbs()).enumerate()
        {
            if bounds.intersects(query) {
                each(
                    i as u32,
                    Part::Shape {
                        pose,
                        shape: &**part,
                    },
                );
            }
        }
        true
    } else {
        false
    }
}

/// `core_contact` against a triangle mesh, height field or compound, part by part in a frame
/// centred on the query, or `None` when `shape2` is not one (or the rebase is off).
pub(crate) fn composite_contact(
    at: &Pose,
    capsule: &Capsule,
    pose2: &Pose,
    shape2: &dyn Shape,
    prediction: f32,
    handover: f32,
) -> Option<Option<pq::Contact>> {
    let mut best: Option<pq::Contact> = None;
    let composite = each_part_contact(
        at,
        capsule,
        pose2,
        shape2,
        prediction,
        handover,
        &mut |i, got| {
            if let Some(c) = got
                && best.is_none_or(|b| c.dist < b.dist)
            {
                best = Some(pq::Contact { subshape2: i, ..c });
            }
        },
    );
    composite.then_some(best)
}

/// Every part of `shape2` near the capsule with its index and its own contact (`None` beyond
/// the prediction), in [`for_each_part`]'s order; `composite_contact` is the minimum over them.
/// `false` when `shape2` is not a triangle mesh, height field or compound, or the rebase is off.
pub(crate) fn each_part_contact(
    at: &Pose,
    capsule: &Capsule,
    pose2: &Pose,
    shape2: &dyn Shape,
    prediction: f32,
    handover: f32,
    each: &mut dyn FnMut(u32, Option<pq::Contact>),
) -> bool {
    if !rebases()
        || (shape2.as_trimesh().is_none()
            && shape2.as_heightfield().is_none()
            && shape2.as_compound().is_none())
    {
        return false;
    }
    let r = capsule.radius;
    let (wa, wb) = segment_world(at, capsule);
    let (_, la, lb) = Frame::of(pose2, wa, wb);
    let centre = d(f([0, 1, 2].map(|i| (la[i] + lb[i]) * 0.5)));
    let frame = Frame {
        centre,
        pose: *pose2,
        part: None,
    };
    let seg = (sub(la, centre), sub(lb, centre));
    let cut = triclips();
    // A part farther than the radius and the prediction from the segment's box has no contact
    // within the prediction, clipped or not.
    let query = query_box(la, lb, f64::from(r + prediction));
    // D4's box: the segment's box in the query frame, loosened as the cuboid clip is.
    let m = f64::from(r + prediction + M_DEEP);
    let k: Box64 = (
        [0, 1, 2].map(|i| seg.0[i].min(seg.1[i]) - m),
        [0, 1, 2].map(|i| seg.0[i].max(seg.1[i]) + m),
    );
    for_each_part(shape2, &query, &mut |i, part| {
        #[cfg(feature = "test-faults")]
        crate::faults::count_rebased();
        let got = match part {
            Part::Triangle(t) if cut => {
                let mut near: Option<pq::Contact> = None;
                clip_triangle(&t, centre, &k, &mut |piece| {
                    if let Some(c) =
                        core_steps_with(&frame, &piece, seg, r, prediction, handover, true)
                        && near.is_none_or(|b| c.dist < b.dist)
                    {
                        near = Some(c);
                    }
                });
                near
            }
            Part::Triangle(t) => {
                let t = rebase_triangle(&t, centre);
                core_steps_with(&frame, &t, seg, r, prediction, handover, true)
            }
            Part::Shape { pose, shape } => {
                part_contact(pose2, pose, shape, (la, lb), r, prediction, handover)
            }
        };
        each(i, got);
    })
}

/// A compound's part at `part` (in the compound at `pose2`) against the segment `la`–`lb` (the
/// compound's frame), as `core_contact` queries a whole shape, with the part's pose composed in
/// `f64`.
fn part_contact(
    pose2: &Pose,
    part: &Pose,
    shape: &dyn Shape,
    (la, lb): (D3, D3),
    r: f32,
    prediction: f32,
    handover: f32,
) -> Option<pq::Contact> {
    let t = d(part.translation);
    let pa = rotate(part.rotation, sub(la, t), true);
    let pb = rotate(part.rotation, sub(lb, t), true);
    in_part_frame(pose2, part, shape, (pa, pb), r, prediction, handover)
}

fn in_part_frame(
    pose2: &Pose,
    part: &Pose,
    shape: &dyn Shape,
    (pa, pb): (D3, D3),
    r: f32,
    prediction: f32,
    handover: f32,
) -> Option<pq::Contact> {
    // A round form: its inner shape with the border added to the radius, the witnesses moved back
    // to each surface (PHYS-24's round-shape route).
    let round = if let Some(s) = shape.as_round_cuboid() {
        Some((&s.inner_shape as &dyn Shape, s.border_radius))
    } else {
        shape
            .as_round_convex_polyhedron()
            .map(|s| (&s.inner_shape as &dyn Shape, s.border_radius))
    };
    if let Some((inner, border)) = round {
        let mut c = in_part_frame(
            pose2,
            part,
            inner,
            (pa, pb),
            r + border,
            prediction,
            handover,
        )?;
        c.point1 -= c.normal1 * border;
        c.point2 += c.normal2 * border;
        return Some(c);
    }
    if let Some(b) = shape.as_cuboid() {
        #[cfg(feature = "test-faults")]
        crate::faults::count_clipped();
        let (sub_box, centre, a, b2) = SubBox::cut_local(b, pa, pb, r + prediction + M_DEEP)?;
        let frame = Frame {
            centre,
            pose: *pose2,
            part: Some(*part),
        };
        return core_steps_with(&frame, &sub_box, (a, b2), r, prediction, handover, true);
    }
    #[cfg(feature = "test-faults")]
    if super::rebases(shape) {
        crate::faults::count_clipped();
    }
    let frame = Frame {
        centre: [0.0; 3],
        pose: *pose2,
        part: Some(*part),
    };
    let flat = crate::query::hands_over(shape);
    hull_steps(&frame, shape, (pa, pb), r, prediction, handover, flat)
}

/// PHYS-25: part `i` of `shape2` alone, queried
/// exactly as [`each_part_contact`] queries it (D3's centre, D4's clip, the per-part core), with
/// no handover (`f32::NEG_INFINITY`, D28 above ε). `None` beyond `prediction`, or when `shape2`
/// is not a composite or has no part `i`.
pub(crate) fn one_part_contact(
    at: &Pose,
    capsule: &Capsule,
    pose2: &Pose,
    shape2: &dyn Shape,
    i: u32,
    prediction: f32,
) -> Option<pq::Contact> {
    let handover = f32::NEG_INFINITY;
    let r = capsule.radius;
    let (wa, wb) = segment_world(at, capsule);
    let (_, la, lb) = Frame::of(pose2, wa, wb);
    let centre = d(f([0, 1, 2].map(|i| (la[i] + lb[i]) * 0.5)));
    let frame = Frame {
        centre,
        pose: *pose2,
        part: None,
    };
    let seg = (sub(la, centre), sub(lb, centre));
    let m = f64::from(r + prediction + M_DEEP);
    let k: Box64 = (
        [0, 1, 2].map(|i| seg.0[i].min(seg.1[i]) - m),
        [0, 1, 2].map(|i| seg.0[i].max(seg.1[i]) + m),
    );
    let tri = |t: Triangle| {
        let mut near: Option<pq::Contact> = None;
        if triclips() {
            clip_triangle(&t, centre, &k, &mut |piece| {
                if let Some(c) = core_steps_with(&frame, &piece, seg, r, prediction, handover, true)
                    && near.is_none_or(|b| c.dist < b.dist)
                {
                    near = Some(c);
                }
            });
            near
        } else {
            let t = rebase_triangle(&t, centre);
            core_steps_with(&frame, &t, seg, r, prediction, handover, true)
        }
    };
    let got = if let Some(mesh) = shape2.as_trimesh() {
        if i as usize >= mesh.indices().len() {
            return None;
        }
        tri(mesh.triangle(i))
    } else if let Some(field) = shape2.as_heightfield() {
        tri(field.triangle_at_id(i)?)
    } else {
        let (pose, shape) = shape2.as_compound()?.shapes().get(i as usize)?;
        part_contact(pose2, pose, &**shape, (la, lb), r, prediction, handover)
    };
    got.map(|c| pq::Contact { subshape2: i, ..c })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_query_box_is_rounded_outward() {
        // Bounds not representable in `f32` round away from the box, never into it, so no part
        // within reach is culled by the rounding.
        let lo = [0.1f64, -1e3 - 1e-6, 123.456_789_012];
        let hi = [0.3f64, 1e3 + 1e-6, 987.654_321_098];
        let b = outward(lo, hi);
        for i in 0..3 {
            assert!(
                f64::from(b.mins[i]) <= lo[i] && f64::from(b.maxs[i]) >= hi[i],
                "{b:?}"
            );
            assert!(
                f64::from(b.mins[i].next_up()) > lo[i],
                "not the nearest below: {b:?}"
            );
            assert!(
                f64::from(b.maxs[i].next_down()) < hi[i],
                "not the nearest above: {b:?}"
            );
        }
    }

    #[test]
    fn an_edge_crossing_is_the_same_point_from_either_end() {
        // D4's rule in `f64`, before any rounding: the crossing of p–q with a plane is computed
        // from the same end whichever way round the edge is walked. Seeded edges across a plane.
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64 * 20.0 - 10.0
        };
        for _ in 0..1000 {
            let p = [next(), next(), next()];
            let q = [next(), next(), next()];
            let axis = (next().abs() as usize) % 3;
            let at = p[axis] + (q[axis] - p[axis]) * 0.37;
            let (x, y) = (crossing(p, q, axis, at), crossing(q, p, axis, at));
            assert_eq!(x.map(f64::to_bits), y.map(f64::to_bits), "{p:?} {q:?}");
        }
    }

    #[test]
    fn a_shared_edge_is_cut_at_the_same_point_from_both_triangles() {
        // Two triangles share the edge p–q, walked in opposite directions; the box's plane cuts
        // it. Both clipped polygons must put the crossing at the same point, bit for bit (D4),
        // so the mesh stays watertight after the clip.
        let p = Vector::new(-3.1, 0.0, -0.7);
        let q = Vector::new(2.9, 0.0, 0.53);
        let a = Triangle::new(p, q, Vector::new(0.3, 0.0, 2.2));
        let b = Triangle::new(q, p, Vector::new(-0.2, 0.0, -2.4));
        let centre = [0.013, 0.0, -0.021];
        let k: Box64 = ([-1.7, -1.0, -5.0], [1.3, 1.0, 5.0]);
        let on_edge = |t: &Triangle| {
            let mut pts = Vec::new();
            clip_triangle(t, centre, &k, &mut |piece| {
                for v in [piece.a, piece.b, piece.c] {
                    pts.push(v);
                }
            });
            // The crossings: points at the box's x planes.
            let mut x: Vec<[u32; 3]> = pts
                .into_iter()
                .filter(|v| {
                    (f64::from(v.x) - k.0[0]).abs() < 1e-6 || (f64::from(v.x) - k.1[0]).abs() < 1e-6
                })
                .map(|v| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()])
                .collect();
            x.sort_unstable();
            x.dedup();
            x
        };
        let (ea, eb) = (on_edge(&a), on_edge(&b));
        let shared: Vec<_> = ea.iter().filter(|v| eb.contains(v)).collect();
        assert_eq!(
            shared.len(),
            2,
            "both crossings of p–q shared bit for bit: {ea:?} {eb:?}"
        );
    }
}
