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
    core_steps_with, d, f, rotate, segment_world, sub, Frame, SubBox, D3, M_DEEP,
};

/// Whether composites' parts are queried in a query-centred frame: always, except under the
/// `test-faults` switches that restore PHYS-24's composite path (`rebase`, and `clip`, `phys24`
/// which imply it).
pub(crate) fn rebases() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::rebase_off() {
        return false;
    }
    super::clips()
}

/// One part of a composite, as [`for_each_part`] hands it over.
pub(crate) enum Part<'a> {
    /// A triangle of a mesh or height field, already in the query frame.
    Triangle(Triangle),
    /// A compound's part with its pose in the compound.
    Shape { pose: &'a Pose, shape: &'a dyn Shape },
}

thread_local! {
    /// The mesh leaves of the query in progress, sorted: reused, so a warm query allocates
    /// nothing. Taken out while in use, so a nested enumeration cannot alias it.
    static LEAVES: Cell<Vec<u32>> = const { Cell::new(Vec::new()) };
}

/// The box `lo`–`hi` (composite frame, `f64`) rounded outward to `f32`, so no part that can
/// reach it is left out.
pub(crate) fn outward(lo: D3, hi: D3) -> Aabb {
    let down = |x: f64| {
        let v = x as f32;
        if f64::from(v) > x { v.next_down() } else { v }
    };
    let up = |x: f64| {
        let v = x as f32;
        if f64::from(v) < x { v.next_up() } else { v }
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
    Triangle::new(rebase(t.a, centre), rebase(t.b, centre), rebase(t.c, centre))
}

/// Every part of `shape` (a triangle mesh, height field or compound) that may meet `query` (a
/// box in the composite's frame), in a fixed order, with its index; triangles are moved to the
/// frame centred on `centre`. `false` when `shape` is not one of those.
pub(crate) fn for_each_part(
    shape: &dyn Shape,
    query: &Aabb,
    centre: D3,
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
            each(i, Part::Triangle(rebase_triangle(&mesh.triangle(i), centre)));
        }
        LEAVES.set(leaves);
        true
    } else if let Some(field) = shape.as_heightfield() {
        // Cell by cell as parry walks them, each cell's two triangles in parry's order and with
        // parry's ids; removed cells and triangles are skipped there.
        field.map_elements_in_local_aabb(query, &mut |i, t| {
            each(i, Part::Triangle(rebase_triangle(t, centre)));
        });
        true
    } else if let Some(compound) = shape.as_compound() {
        for (i, ((pose, part), bounds)) in compound
            .shapes()
            .iter()
            .zip(compound.aabbs())
            .enumerate()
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
    if !rebases()
        || (shape2.as_trimesh().is_none()
            && shape2.as_heightfield().is_none()
            && shape2.as_compound().is_none())
    {
        return None;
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
    let query = query_box(la, lb, f64::from(r + prediction));
    let mut best: Option<pq::Contact> = None;
    for_each_part(shape2, &query, centre, &mut |i, part| {
        #[cfg(feature = "test-faults")]
        crate::faults::count_rebased();
        let got = match part {
            Part::Triangle(t) => core_steps_with(&frame, &t, seg, r, prediction, handover, true),
            Part::Shape { pose, shape } => {
                part_contact(pose2, pose, shape, (la, lb), r, prediction, handover)
            }
        };
        if let Some(c) = got
            && best.is_none_or(|b| c.dist < b.dist)
        {
            best = Some(pq::Contact {
                subshape2: i,
                ..c
            });
        }
    });
    Some(best)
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
        let mut c = in_part_frame(pose2, part, inner, (pa, pb), r + border, prediction, handover)?;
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
    core_steps_with(&frame, shape, (pa, pb), r, prediction, handover, flat)
}
