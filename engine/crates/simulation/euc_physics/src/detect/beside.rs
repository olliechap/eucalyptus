//! What the ground beside a body's contact makes of it, in the step (PHYS-09d).
//!
//! The backend finds the contacts of one pair at a time. So before each step [`Detector::look_around`]
//! lists the static colliders near each awake body, and once a pair's contacts are found
//! [`Detector::weigh`] judges each of them with that list, by `narrow/beside.rs`. A body with one piece of
//! ground near it is not listed, and costs nothing more.
//!
//! The list is made from the backend's broad phase as last tick left it. A static collider made or moved since,
//! and a body that only wakes during the step, are listed a tick later.
//!
//! A contact is judged from this tick alone, so a snapshot has nothing more to keep.

use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::prelude as rp;

use super::*;
use crate::narrow::{weigh, Placed, Push, Seen, Weighed, Weighing};

/// In a manifold's user data: the solver was not given its contacts.
const DROPPED: u32 = 1;

/// The points of a patch this much farther than its nearest, in metres, do not say where it pushes from.
const NEAREST: f32 = 1e-3;

struct Ground {
    collider: rp::ColliderHandle,
    form: Form,
    at: Placement,
}

/// The ground near each awake body that has more than one piece of it near.
#[derive(Default)]
pub(super) struct Beside {
    /// By body's collider: where its ground is in `ground`.
    bodies: Vec<(rp::ColliderHandle, [u32; 2])>,
    ground: Vec<Ground>,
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

/// Forgets the impulses of contacts that the solver was not given: it did not write them.
pub(super) fn forget(manifold: &mut Manifold) {
    if manifold.data.user_data == DROPPED {
        for point in &mut manifold.points {
            point.data = ContactData::default();
        }
        manifold.data.user_data = 0;
    }
}

fn key(collider: rp::ColliderHandle) -> (u32, u32) {
    collider.into_raw_parts()
}

impl Detector {
    /// Lists the ground near each awake dynamic body, for the step about to be taken.
    pub fn look_around(
        &self,
        params: &rp::IntegrationParameters,
        broad_phase: &rp::BroadPhaseBvh,
        bodies: &rp::RigidBodySet,
        colliders: &rp::ColliderSet,
        meets: impl Fn(&rp::Collider, &rp::Collider) -> bool,
    ) {
        let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        let Beside {
            bodies: list,
            ground,
            seen,
            memory,
            ..
        } = &mut work.beside;
        list.clear();
        ground.clear();
        seen.clear();
        memory.start();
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
        for (_, body) in bodies.iter() {
            if !body.is_dynamic() || body.is_sleeping() || !body.is_enabled() {
                continue;
            }
            for handle in body.colliders() {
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
                    if !meets(collider, c) || !c.compute_aabb().intersects(&reach) {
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
        seen.resize(ground.len(), Seen::default());
    }

    /// Drops the contacts of a manifold, before the solver has them, if other ground near the body makes
    /// them needless, or turns them to where the ground does hold it.
    pub fn weigh(&self, ctx: &mut rp::ContactModificationContext) {
        let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        let Work {
            scratch, beside, ..
        } = &mut *work;
        let Beside {
            bodies: list,
            ground,
            seen,
            points,
            placed: kept,
            memory,
        } = beside;
        let find = |c| list.binary_search_by_key(&key(c), |(c, _)| key(*c));
        // One of the two is ground, so at most one is listed with the other.
        let (range, own, is_first) = match (find(ctx.collider1), find(ctx.collider2)) {
            (Ok(i), Err(_)) => (list[i].1, ctx.collider2, false),
            (Err(_), Ok(i)) => (list[i].1, ctx.collider1, true),
            _ => return,
        };
        let range = range[0] as usize..range[1] as usize;
        let (ground, seen) = (&ground[range.clone()], &mut seen[range]);
        let Ok(own) = ground.binary_search_by_key(&key(own), |g| key(g.collider)) else {
            return;
        };
        let mover = if is_first {
            ctx.collider2
        } else {
            ctx.collider1
        };
        let Some(mover) = ctx.colliders.get(mover) else {
            return;
        };
        let Some(form) = self.shapes.form(mover.shape()) else {
            return;
        };
        let body = Placed {
            shape: form.shape(),
            at: placed(mover.position()),
        };
        let Some(manifold) = ctx.rigid_mut() else {
            return;
        };
        let contacts = &mut *manifold.solver_contacts;
        let gap = contacts
            .iter()
            .map(|c| c.dist)
            .fold(f32::INFINITY, f32::min);
        if contacts.is_empty() {
            return;
        }
        let toward = if is_first { 1.0 } else { -1.0 };
        points.clear();
        points.extend(
            contacts
                .iter()
                .filter(|c| c.dist <= gap + NEAREST)
                .map(|c| m3(if is_first { c.anchor1 } else { c.anchor2 })),
        );
        let push = Push {
            normal: m3(*manifold.normal * toward),
            gap,
            points,
        };
        let mut pieces = emptied(std::mem::take(kept));
        pieces.extend(ground.iter().map(|g| Placed {
            shape: g.form.shape(),
            at: g.at,
        }));
        match weigh(&pieces, own, &body, &push, seen, memory, scratch) {
            Weighed::Kept => {}
            Weighed::Needless => {
                contacts.clear();
                *manifold.user_data = DROPPED;
            }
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
        *kept = emptied(pieces);
    }
}
