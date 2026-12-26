//! What the ground beside a body's contact makes of it, in the step (PHYS-09d).
//!
//! The backend finds the contacts of one pair at a time. So before each step [`Detector::look_around`]
//! lists the static colliders near each awake body, and once a pair's contacts are found
//! [`Detector::weigh`] judges each of them with that list, by `narrow/beside.rs`. A body with one piece of
//! ground near it is not listed, and costs nothing more.
//!
//! The list is made from the backend's broad phase as last tick left it. A static collider made or moved since,
//! and a body that only wakes during the step, are left out until the next, and contacts with them are not weighed.
//!
//! A contact is judged from this tick alone, so a snapshot has nothing more to keep.

use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::prelude as rp;

use super::*;
use crate::narrow::{weigh, Placed, Push, Seen, Weighed, Weighing};

/// In a manifold's user data: those of its points, a bit each from the first, that the solver was not given.
type Unsent = u32;

/// The points of a patch this much farther than its nearest, in metres, do not say where it pushes from.
const NEAREST: f32 = 1e-3;

struct Ground {
    collider: rp::ColliderHandle,
    form: Form,
    at: Placement,
}

/// The ground near each awake body that has more than one piece of it near.
#[derive(Default)]
pub(crate) struct Around {
    /// By body's collider: where its ground is in `ground`.
    bodies: Vec<(rp::ColliderHandle, [u32; 2])>,
    ground: Vec<Ground>,
}

/// What one job knows of that ground.
#[derive(Default)]
pub(super) struct Beside {
    /// What `memory` knows of each of `ground`.
    seen: Vec<Seen>,
    points: Vec<Vec3>,
    placed: Vec<Placed<'static>>,
    memory: Weighing,
}

/// The same vector, empty, for things that live another while. Its allocation is kept.
fn emptied<'b>(mut v: Vec<Placed<'_>>) -> Vec<Placed<'b>> {
    v.clear();
    v.into_iter().map(|_| unreachable!()).collect()
}

/// Notes which points of a manifold the solver is not given, once nothing takes any more away.
pub(crate) fn note_unsent(ctx: &mut rp::ContactModificationContext) {
    let Some(m) = ctx.rigid_mut() else {
        return;
    };
    let count = m.manifold.points.len().min(Unsent::BITS as usize);
    let mut unsent: Unsent = (0..count).fold(0, |bits, i| bits | 1 << i);
    for contact in m.solver_contacts.iter() {
        // The highest bit says that it is new.
        let i = contact.contact_id[0] & (u32::MAX >> 1);
        unsent &= !(1u32.checked_shl(i).unwrap_or(0));
    }
    *m.user_data = unsent;
}

/// Whether the solver was given the point `i` of a manifold. What it was not given still has its impulse of
/// before.
pub(crate) fn is_sent(manifold: &Manifold, i: usize) -> bool {
    let bit = u32::try_from(i).ok().and_then(|i| 1u32.checked_shl(i));
    bit.is_none_or(|bit| manifold.data.user_data & bit == 0)
}

/// Forgets the impulses of points that the solver was not given: it did not write them.
pub(super) fn forget(manifold: &mut Manifold) {
    if manifold.data.user_data != 0 {
        for i in 0..manifold.points.len() {
            if !is_sent(manifold, i) {
                manifold.points[i].data = ContactData::default();
            }
        }
        manifold.data.user_data = 0;
    }
}

fn key(collider: rp::ColliderHandle) -> (u32, u32) {
    collider.into_raw_parts()
}

/// Whether the body of a collider was moved since the last step, which moves the collider only in the next.
fn is_elsewhere(c: &rp::Collider, bodies: &rp::RigidBodySet) -> bool {
    let body = c.parent().and_then(|b| bodies.get(b));
    body.zip(c.position_wrt_parent())
        .is_some_and(|(body, local)| *body.position() * *local != *c.position())
}

impl Detector {
    /// Lists the ground near each awake dynamic body, for the step about to be taken. `may_have` is whether a collider can have more
    /// than one piece of it near.
    pub fn look_around(
        &self,
        params: &rp::IntegrationParameters,
        broad_phase: &rp::BroadPhaseBvh,
        (bodies, colliders): (&rp::RigidBodySet, &rp::ColliderSet),
        joints: &rp::ImpulseJointSet,
        may_have: impl Fn(rp::ColliderHandle) -> bool,
        meets: impl Fn(&rp::Collider, &rp::Collider) -> bool,
    ) {
        let mut around = self.around.write().unwrap_or_else(PoisonError::into_inner);
        let Around {
            bodies: list,
            ground,
        } = &mut *around;
        list.clear();
        ground.clear();
        self.works.each(|work| {
            work.beside.seen.clear();
            work.beside.memory.start();
        });
        #[cfg(feature = "test-faults")]
        if crate::faults::seams_kept() {
            return;
        }
        let near = broad_phase.as_query_pipeline(
            &DefaultQueryDispatcher,
            bodies,
            colliders,
            rp::QueryFilter::only_fixed().exclude_sensors(),
        );
        for (of, body) in bodies.iter() {
            if !body.is_dynamic() || body.is_sleeping() || !body.is_enabled() {
                continue;
            }
            for handle in body.colliders().iter().filter(|c| may_have(**c)) {
                let Some(collider) = colliders.get(*handle).filter(|c| !c.is_sensor()) else {
                    continue;
                };
                let local = collider.position_wrt_parent().copied().unwrap_or_default();
                let here = collider.shape().compute_aabb(&(*body.position() * local));
                // As far ahead as the backend looks for contacts.
                let ahead = body.linvel() * params.dt;
                let ahead = ahead.clamp_length_max(body.soft_ccd_prediction());
                let mut reach = here.merged(&Aabb::new(here.mins + ahead, here.maxs + ahead));
                reach.loosen(params.prediction_distance());
                let first = ground.len();
                for (other, c) in near.intersect_aabb_conservative(reach) {
                    let is_apart = !c.compute_aabb().intersects(&reach);
                    if is_apart || !meets(collider, c) || is_elsewhere(c, bodies) {
                        continue;
                    }
                    // A joint may turn the contacts of its two bodies off.
                    let is_off = c.parent().is_some_and(|to| {
                        let mut between = joints.joints_between(of, to);
                        between.any(|(_, joint)| !joint.data.contacts_enabled)
                    });
                    if is_off {
                        continue;
                    }
                    if let Some(form) = self.shapes.form(c.shape()) {
                        ground.push(Ground {
                            collider: other,
                            form,
                            at: placed(c.position()),
                        });
                    }
                }
                if ground.len() - first < 2 {
                    ground.truncate(first);
                    continue;
                }
                ground[first..].sort_unstable_by_key(|g| key(g.collider));
                list.push((*handle, [first as u32, ground.len() as u32]));
            }
        }
        list.sort_unstable_by_key(|(c, _)| key(*c));
    }

    /// The ground that [`Detector::look_around`] listed.
    pub fn around(&self) -> std::sync::RwLockReadGuard<'_, Around> {
        self.around.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drops the contacts of a manifold, before the solver has them, if other ground near the body makes
    /// them needless, or turns them to where the ground does hold it.
    pub fn weigh(&self, ctx: &mut rp::ContactModificationContext) {
        let (pair, colliders) = ([ctx.collider1, ctx.collider2], ctx.colliders);
        let Some(manifold) = ctx.rigid_mut() else {
            return;
        };
        let contacts = &mut *manifold.solver_contacts;
        let ends = contacts
            .iter()
            .map(|c| ([m3(c.anchor1), m3(c.anchor2)], c.dist));
        let (around, mut work) = (self.around(), self.work());
        let normal = m3(*manifold.normal);
        let judged = self.judge(&around, &mut work, pair, colliders, normal, ends);
        let Some((weighed, is_first)) = judged else {
            return;
        };
        let toward = if is_first { 1.0 } else { -1.0 };
        match weighed {
            Weighed::Kept => {}
            Weighed::Leaned(normal) => *manifold.normal = v3(normal) * toward,
            Weighed::Needless => contacts.clear(),
            Weighed::Turned(turned) => {
                let normal = v3(turned.normal);
                // No more points than there were: each writes its impulse to one of the manifold's.
                contacts.truncate(turned.points().len());
                for (contact, (place, gap)) in contacts.iter_mut().zip(turned.points()) {
                    let on_ground = v3(*place);
                    let on_body = on_ground + normal * *gap;
                    (contact.anchor1, contact.anchor2) = if is_first {
                        (on_ground, on_body)
                    } else {
                        (on_body, on_ground)
                    };
                    contact.dist = *gap;
                }
                *manifold.normal = normal * toward;
            }
        }
    }

    /// What the ground near a body makes of its contact with one piece of it, and whether that piece is the first
    /// of the pair. `normal` is from the first collider to the second, and `points` where it is on each and how
    /// far those are apart. The answer's normal is from the ground to the body. `None` when nothing else is near.
    pub fn judge(
        &self,
        around: &Around,
        work: &mut Work,
        [first, second]: [rp::ColliderHandle; 2],
        colliders: &rp::ColliderSet,
        normal: Vec3,
        ends: impl Iterator<Item = ([Vec3; 2], f32)> + Clone,
    ) -> Option<(Weighed, bool)> {
        let Work {
            scratch, beside, ..
        } = work;
        let Around {
            bodies: list,
            ground,
        } = around;
        let Beside {
            seen,
            points,
            placed: kept,
            memory,
        } = beside;
        let find = |c| list.binary_search_by_key(&key(c), |(c, _)| key(*c));
        // One of the two is ground, so at most one is listed with the other.
        let (range, own, mover, is_first) = match (find(first), find(second)) {
            (Ok(i), Err(_)) => (list[i].1, second, first, false),
            (Err(_), Ok(i)) => (list[i].1, first, second, true),
            _ => return None,
        };
        let range = range[0] as usize..range[1] as usize;
        // A job that is new this tick has seen none of it.
        seen.resize(ground.len(), Seen::default());
        let (ground, seen) = (&ground[range.clone()], &mut seen[range]);
        let own = ground
            .binary_search_by_key(&key(own), |g| key(g.collider))
            .ok()?;
        let mover = colliders.get(mover)?;
        let form = self.shapes.form(mover.shape())?;
        let body = Placed {
            shape: form.shape(),
            at: placed(mover.position()),
        };
        let gap = ends.clone().map(|e| e.1).fold(f32::INFINITY, f32::min);
        if gap == f32::INFINITY {
            return None;
        }
        points.clear();
        points.extend(
            ends.filter(|e| e.1 <= gap + NEAREST)
                .map(|(on, _)| on[usize::from(!is_first)]),
        );
        let push = Push {
            normal: normal * if is_first { 1.0 } else { -1.0 },
            gap,
            points,
        };
        let mut pieces = emptied(std::mem::take(kept));
        pieces.extend(ground.iter().map(|g| Placed {
            shape: g.form.shape(),
            at: g.at,
        }));
        let weighed = weigh(&pieces, own, &body, &push, seen, memory, scratch);
        *kept = emptied(pieces);
        Some((weighed, is_first))
    }
}
