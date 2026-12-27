//! PHYS-49: `core_contact` finds out whether the `f64` band ([`super::band`]) will answer without
//! asking parry for a push out of an overlap. That query (EPA) allocates, and where the band
//! answers its result is thrown away. While a [`Probe`] lives, the core segment is queried with GJK
//! alone, which allocates nothing: a segment outside gets the same contact, bit for bit, and a
//! segment inside a flat-faced shape, or within the handover distance of it, only notes the
//! handover.

use rapier3d::math::{Pose, Vector};
use rapier3d::parry::query as pq;
use rapier3d::parry::query::gjk::{self, CsoPoint, GJKResult, VoronoiSimplex};
use rapier3d::parry::shape::{Shape, SupportMap};
use std::cell::Cell;

thread_local! {
    static PROBING: Cell<bool> = const { Cell::new(false) };
}

/// Whether `core_contact` probes before the band: always, except under the `test-faults` switch
/// that asks parry first, for the test that both give the same bits.
pub(crate) fn probes() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::probe_off() {
        return false;
    }
    true
}

/// Whether the queries on this thread only look for a handover.
pub(crate) fn probing() -> bool {
    PROBING.with(Cell::get)
}

/// While it lives, this thread's core queries look only for a handover: one that would hand over
/// to the whole capsule's query notes it ([`crate::query::note_handover`]) and returns `None`.
pub(crate) struct Probe(());

impl Probe {
    pub(crate) fn start() -> Probe {
        PROBING.set(true);
        Probe(())
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        PROBING.set(false);
    }
}

/// The two shapes overlap, or GJK could not tell them apart from overlapping.
#[derive(Debug)]
pub(crate) struct Overlap;

/// parry's `contact_support_map_support_map` between `g1` and `g2` at `pos12` from it, stopping
/// where that goes on to EPA: the same start and the same steps, so the same bits for shapes
/// apart.
pub(crate) fn apart(
    pos12: &Pose,
    g1: &(impl SupportMap + ?Sized),
    g2: &(impl SupportMap + ?Sized),
    prediction: f32,
) -> Result<Option<pq::Contact>, Overlap> {
    let dir = pos12.translation.try_normalize().unwrap_or(Vector::X);
    let mut simplex = VoronoiSimplex::new();
    simplex.reset(CsoPoint::from_shapes(pos12, g1, g2, dir));
    match gjk::closest_points(pos12, g1, g2, prediction, true, &mut simplex) {
        GJKResult::ClosestPoints(point1, point2_1, normal1) => {
            let dist = (point2_1 - point1).dot(normal1);
            let point2 = pos12.inverse_transform_point(point2_1);
            let normal2 = pos12.rotation.inverse() * -normal1;
            Ok(Some(pq::Contact::new(
                point1, point2, normal1, normal2, dist,
            )))
        }
        GJKResult::NoIntersection(_) => Ok(None),
        GJKResult::Intersection | GJKResult::Proximity(_) => Err(Overlap),
    }
}

/// parry's `contact` between two shapes in the world, or while probing its answer for shapes
/// apart. A shape with a closed form of its own (a half-space, a ball) is asked as ever.
pub(crate) fn contact(
    pos1: &Pose,
    g1: &dyn Shape,
    pos2: &Pose,
    g2: &dyn Shape,
    prediction: f32,
) -> Result<Option<pq::Contact>, Overlap> {
    if probing()
        && g1.as_ball().is_none()
        && g2.as_ball().is_none()
        && let (Some(s1), Some(s2)) = (g1.as_support_map(), g2.as_support_map())
    {
        let mut c = apart(&pos1.inv_mul(pos2), s1, s2, prediction)?;
        if let Some(c) = &mut c {
            c.transform_by_mut(pos1, pos2);
        }
        return Ok(c);
    }
    Ok(crate::query::counted(pq::contact(pos1, g1, pos2, g2, prediction)).flatten())
}

/// Notes that a probed query reached the handover, and gives no contact.
pub(crate) fn noted() -> Option<pq::Contact> {
    crate::query::note_handover();
    #[cfg(feature = "test-faults")]
    crate::faults::count_handover();
    None
}
