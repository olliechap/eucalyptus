//! What each region's in-house step keeps, in the engine's handles, for body-state snapshots (PHYS-10e).

use super::super::grid::GridMaps;
use super::super::step::kept::Names;
use super::*;
use crate::snapshot::kept::{Kept, KeptBody, KeptJoint, KeptPair};

/// The engine's names for what is in a region.
struct InRegion<'a> {
    maps: &'a GridMaps,
    id: RegionId,
    state: &'a State,
    /// The region's handles of the joints that matter, sorted, with the engine's.
    joints: Vec<(JointHandle, JointHandle)>,
}

impl Names for InRegion<'_> {
    fn region(&self) -> RegionId {
        self.id
    }

    fn body(&self, body: BodyHandle) -> Option<BodyHandle> {
        self.maps.handles.body(self.id, body)
    }

    fn collider(&self, collider: ColliderHandle) -> (ColliderHandle, bool) {
        let ghost = self.state.seam.ghost_colliders.get(&collider).copied();
        let engine = ghost.or_else(|| self.maps.handles.collider(self.id, collider));
        engine.map_or((collider, true), |h| (h, false))
    }

    fn joint(&self, joint: JointHandle) -> Option<JointHandle> {
        let at = self.joints.binary_search_by_key(&joint, |j| j.0).ok()?;
        Some(self.joints[at].1)
    }
}

/// Adds to `out` what the regions keep of the moving bodies in it.
pub(in crate::world) fn keep_regions<'a>(
    maps: &GridMaps,
    regions: impl Iterator<Item = (RegionId, &'a State)>,
    out: &mut BodyStates,
) {
    let moving = out.bodies.iter().filter(|b| b.kind != BodyKind::Static);
    let kept = out.kept.get_or_insert_default();
    kept.clear();
    keep_bodies(maps, regions, moving.map(|b| b.handle), kept);
}

/// Adds to `kept` what the regions keep of `bodies`.
fn keep_bodies<'a>(
    maps: &GridMaps,
    regions: impl Iterator<Item = (RegionId, &'a State)>,
    bodies: impl Iterator<Item = BodyHandle>,
    kept: &mut Kept,
) {
    let mut bodies: Vec<(RegionId, BodyHandle)> = bodies
        .filter_map(|b| {
            let route = route_of(maps, b).ok()?;
            Some((route.region, route.inner))
        })
        .collect();
    bodies.sort_unstable();
    for (id, state) in regions {
        let first = bodies.partition_point(|b| b.0 < id);
        let count = bodies[first..].partition_point(|b| b.0 == id);
        let mine = &bodies[first..first + count];
        if mine.is_empty() {
            continue;
        }
        let mut joints: Vec<(JointHandle, JointHandle)> = mine
            .iter()
            .filter_map(|(_, inner)| maps.handles.body(id, *inner))
            .flat_map(|b| maps.joints.of_body(b))
            .filter_map(|(i, g)| Some((maps.joints.get(i, g)?.inner, JointHandle::new(i, g))))
            .collect();
        joints.sort_unstable();
        let names = InRegion {
            maps,
            id,
            state,
            joints,
        };
        state.keep(mine.iter().map(|b| b.1), &names, kept);
    }
}

impl Grid {
    /// What bodies about to go to other regions keep, for [`Grid::put_kept`] once they are there.
    pub(super) fn take_kept(&self, moves: &[(BodyHandle, RegionId)]) -> Kept {
        let mut kept = Kept::default();
        let regions = self.regions.iter().map(|(id, w)| (*id, &w.state));
        keep_bodies(&self.maps, regions, moves.iter().map(|m| m.0), &mut kept);
        kept
    }

    /// Gives bodies that have come from other regions what they touched there, where that is in their new region too.
    pub(super) fn put_kept(&mut self, moves: &[(BodyHandle, RegionId)], mut kept: Kept) {
        self.sync_statics();
        for i in 0..kept.pairs.len() {
            let mut pair = kept.pairs[i];
            let from = pair.region;
            let mut to = from;
            for (c, is_inner) in pair.colliders.iter().zip(pair.is_inner) {
                let body = self.collider_route(*c).filter(|_| !is_inner);
                if let Some(route) = body
                    && moves.binary_search_by_key(&route.body, |m| m.0).is_ok()
                {
                    to = route.region;
                }
            }
            for (c, is_inner) in pair.colliders.iter_mut().zip(&mut pair.is_inner) {
                if *is_inner {
                    match self.same_part(from, *c, to) {
                        Some(there) => *c = there,
                        // It is not in the new region, and this names nothing.
                        None => {
                            *is_inner = false;
                            *c = ColliderHandle::new(u32::MAX, u32::MAX);
                            pair.is_touching = false;
                        }
                    }
                }
            }
            let (a, b) = (self.grid.origin(from), self.grid.origin(to));
            pair.centres = pair.centres.map(|c| a.offset(c).relative_to(b));
            pair.region = to;
            kept.pairs[i] = pair;
        }
        for (id, kept) in self.split_kept(&kept) {
            let here = moves.iter().filter_map(|(b, _)| {
                let route = route_of(&self.maps, *b).ok()?;
                (route.region == id).then_some(route.inner)
            });
            let mut here: Vec<BodyHandle> = here.collect();
            here.sort_unstable();
            if let Some(w) = self.regions.get_mut(&id) {
                w.state.restore_kept(here.into_iter(), &kept);
            }
        }
    }

    /// The part in region `to` of a static batch that is in both, by its part in region `from`.
    fn same_part(
        &self,
        from: RegionId,
        part: ColliderHandle,
        to: RegionId,
    ) -> Option<ColliderHandle> {
        let state = &self.regions.get(&from)?.state;
        let part = raw_collider(part);
        let body = state.colliders.get(part)?.parent()?;
        let (id, batch) = state.batches.iter().find(|(_, b)| b.body == body)?;
        let at = batch.colliders.iter().position(|c| *c == Some(part))?;
        let mut all = self.maps.batches.values();
        let placed = all.find(|v| v.contains(&(from, *id)))?;
        let (_, there) = placed.iter().find(|(r, _)| *r == to)?;
        let there = self.regions.get(&to)?.state.batches.get(there)?;
        there.colliders.get(at).copied()?.map(collider_handle)
    }

    /// `kept` by the regions that hold the bodies now, in each region's own handles. A copy that a contact needs and that is
    /// gone is made again.
    pub(in crate::world) fn split_kept(&mut self, kept: &Kept) -> BTreeMap<RegionId, Kept> {
        let mut out: BTreeMap<RegionId, Kept> = BTreeMap::new();
        for b in &kept.bodies {
            if let Ok(route) = route_of(&self.maps, b.body) {
                out.entry(route.region).or_default().bodies.push(KeptBody {
                    body: route.inner,
                    ..*b
                });
            }
        }
        for j in &kept.joints {
            let route = self.maps.joints.get(j.joint.index(), j.joint.generation());
            if let Some(route) = route {
                out.entry(route.region).or_default().joints.push(KeptJoint {
                    joint: route.inner,
                    ..*j
                });
            }
        }
        for (pair, patches) in kept.pairs() {
            let mut is_here = false;
            let inner = [0, 1].map(|i| {
                let c = pair.colliders[i];
                if pair.is_inner[i] {
                    return Some(c);
                }
                let route = self.collider_route(c)?;
                if route.region == pair.region {
                    is_here |= !self.is_static(route.body);
                    return Some(route.inner);
                }
                self.copied_collider(route.body, c, pair.region)
            });
            // Where a body of the two has gone elsewhere, with what it was joined to.
            let ([Some(a), Some(b)], true) = (inner, is_here) else {
                continue;
            };
            let to = out.entry(pair.region).or_default();
            to.pairs.push(KeptPair {
                colliders: [a, b],
                is_inner: [true; 2],
                ..*pair
            });
            to.patches.extend_from_slice(patches);
        }
        for k in out.values_mut() {
            k.substep = kept.substep;
            k.bodies.sort_by_key(|b| b.body);
        }
        // What lay on something that is gone does not go on lying there.
        for pair in kept.pairs.iter().filter(|p| p.is_touching && p.is_solid) {
            let route = |i: usize| match pair.is_inner[i] {
                true => None,
                false => Some(self.collider_route(pair.colliders[i])),
            };
            let ([Some(None), Some(Some(left))] | [Some(Some(left)), Some(None)]) =
                [route(0), route(1)]
            else {
                continue;
            };
            let place = route_of(&self.maps, left.body).ok();
            let bodies = place.and_then(|r| Some((out.get_mut(&r.region)?, r.inner)));
            if let Some((k, inner)) = bodies
                && let Ok(at) = k.bodies.binary_search_by_key(&inner, |b| b.body)
            {
                k.bodies[at].is_roused = true;
            }
        }
        out
    }

    /// The copy in region `to` of a collider of `body`, which is in another.
    fn copied_collider(
        &mut self,
        body: BodyHandle,
        collider: ColliderHandle,
        to: RegionId,
    ) -> Option<ColliderHandle> {
        self.regions.get(&to)?;
        let route = route_of(&self.maps, body).ok()?;
        if !self.regions[&to].state.seam.ghosts.contains_key(&body) {
            let copy = self.copy_of(route, to)?;
            self.regions.get_mut(&to)?.insert_ghost(body, copy);
        }
        let ghost = self.regions[&to].state.seam.ghosts.get(&body)?;
        let of = ghost.colliders.iter().find(|(_, e)| *e == collider);
        of.map(|(c, _)| collider_handle(*c))
    }

    /// Forgets what the copies of `restored`, moving bodies in handle order, touch in every region.
    pub(in crate::world) fn forget_copies(&mut self, restored: &[BodyHandle]) {
        for w in self.regions.values_mut() {
            let State { own, seam, .. } = &mut w.state;
            let Some(own) = own else {
                continue;
            };
            for g in restored.iter().filter_map(|b| seam.ghosts.get(b)) {
                let colliders = g.colliders.iter().map(|(c, _)| *c);
                own.forget(colliders);
            }
        }
    }

    /// Puts the copies of `restored` where the bodies are again, and what touches in `kept` in the place of what the world has
    /// told of them since.
    pub(in crate::world) fn settle_copies(&mut self, restored: &[BodyHandle], kept: &Kept) {
        let ghosts: Vec<GhostPose> = self
            .regions
            .iter()
            .flat_map(|(to, w)| {
                let ghosts = &w.state.seam.ghosts;
                let here = restored.iter().filter(|b| ghosts.contains_key(b));
                here.map(|b| (*to, *b))
            })
            .filter_map(|(to, body)| {
                Some(GhostPose {
                    to,
                    body,
                    route: route_of(&self.maps, body).ok()?,
                    held_still: false,
                })
            })
            .collect();
        let changed: BTreeSet<BodyHandle> = kept
            .bodies
            .iter()
            .filter(|b| b.is_changed)
            .map(|b| b.body)
            .collect();
        for g in &ghosts {
            self.sync_ghost(g);
            let Some(w) = self.regions.get_mut(&g.to) else {
                continue;
            };
            if let Some(ghost) = w.state.seam.ghosts.get(&g.body) {
                let (raw, of) = (ghost.raw, ghost.of);
                w.state
                    .settle_copy(raw, of == BodyKind::Dynamic || changed.contains(&g.body));
            }
        }
        let colliders = restored.iter().filter_map(|b| {
            let r = route_of(&self.maps, *b).ok()?;
            let bodies = &self.regions.get(&r.region)?.state.bodies;
            Some((r.region, bodies.get(raw_body(r.inner))?.colliders()))
        });
        let touched: Vec<Pair> = colliders
            .flat_map(|(id, all)| all.iter().map(move |c| (id, collider_handle(*c))))
            .filter_map(|(id, c)| self.maps.handles.collider(id, c))
            .flat_map(|c| self.seams.touching.of(c))
            // The end of a contact with what is gone has yet to be told.
            .filter(|p| self.side(p.0).is_some() && self.side(p.1).is_some())
            .collect();
        let now = kept.pairs.iter().filter(|p| p.is_touching);
        let now = now.filter(|p| p.is_inner == [false; 2]);
        let mut now: Vec<Pair> = now
            .map(|p| pair_of(p.colliders[0], p.colliders[1]))
            .collect();
        now.sort_unstable();
        // Most touch in both.
        for p in touched {
            if now.binary_search(&p).is_err() {
                self.seams.touching.remove(p);
            }
        }
        for (a, b) in now {
            if let (Some(sa), Some(sb)) = (self.side(a), self.side(b)) {
                self.seams.touching.put((a, b), [sa, sb]);
            }
        }
    }
}
