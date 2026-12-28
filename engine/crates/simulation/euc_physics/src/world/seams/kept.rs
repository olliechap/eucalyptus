//! What each region's in-house step keeps, in the engine's handles, for body-state snapshots (PHYS-10e).

use super::super::grid::GridMaps;
use super::super::step::kept::{looks_through, Names};
use super::*;
use crate::snapshot::kept::{Kept, KeptBody, KeptJoint, KeptPair, KeptPatch, Rounds};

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

/// A region's part of what is kept.
#[derive(Default)]
pub(in crate::world) struct Part<'a> {
    /// Without the patches.
    pub kept: Kept,
    /// Those of each pair, where they are in the whole.
    patches: Vec<&'a [KeptPatch]>,
    /// The whole's.
    pub rounds: &'a [Rounds],
}

impl Part<'_> {
    pub fn pairs(&self) -> impl Iterator<Item = (&KeptPair, &[KeptPatch])> {
        let patches = self.patches.iter().copied();
        self.kept.pairs.iter().zip(patches)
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
                w.state
                    .restore_kept(here.into_iter(), &kept.kept, kept.pairs(), kept.rounds);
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
    pub(in crate::world) fn split_kept<'a>(
        &mut self,
        kept: &'a Kept,
    ) -> BTreeMap<RegionId, Part<'a>> {
        let mut out: BTreeMap<RegionId, Part> = BTreeMap::new();
        // Room for a fair share and a half, for to grow a list of this length costs more than to fill it.
        let share = |all: usize| all.min(all / self.regions.len().max(1) * 3 / 2 + 8);
        let [bodies, pairs] = [kept.bodies.len(), kept.pairs.len()].map(share);
        let part = || {
            let mut part = Part::default();
            part.kept.bodies.reserve(bodies);
            part.kept.pairs.reserve(pairs);
            part.patches.reserve(pairs);
            part
        };
        for b in &kept.bodies {
            if let Ok(route) = route_of(&self.maps, b.body) {
                out.entry(route.region)
                    .or_insert_with(part)
                    .kept
                    .bodies
                    .push(KeptBody {
                        body: route.inner,
                        ..*b
                    });
            }
        }
        for j in &kept.joints {
            let route = self.maps.joints.get(j.joint.index(), j.joint.generation());
            if let Some(route) = route {
                out.entry(route.region)
                    .or_default()
                    .kept
                    .joints
                    .push(KeptJoint {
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
            let to = out.entry(pair.region).or_insert_with(part);
            to.kept.pairs.push(KeptPair {
                colliders: [a, b],
                is_inner: [true; 2],
                ..*pair
            });
            to.patches.push(patches);
        }
        for Part {
            kept: k, rounds, ..
        } in out.values_mut()
        {
            *rounds = &kept.rounds;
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
            let bodies = place.and_then(|r| Some((&mut out.get_mut(&r.region)?.kept, r.inner)));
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
            let State {
                own,
                seam,
                colliders,
                ..
            } = &mut w.state;
            let Some(own) = own else {
                continue;
            };
            let copies = copies_of(&seam.ghosts, restored);
            own.forget_all(copies.map(|(_, g)| (g.raw, &g.colliders[..])), colliders);
        }
    }

    /// Puts the copies of `restored` where the bodies are again, and what touches in `kept` in the place of what the world has
    /// told of them since.
    pub(in crate::world) fn settle_copies(&mut self, restored: &[BodyHandle], kept: &Kept) {
        let changed: BTreeSet<BodyHandle> = kept
            .bodies
            .iter()
            .filter(|b| b.is_changed)
            .map(|b| b.body)
            .collect();
        let routes: Vec<Option<BodyRoute>> = restored
            .iter()
            .map(|b| route_of(&self.maps, *b).ok())
            .collect();
        let regions: Vec<RegionId> = self.regions.keys().copied().collect();
        let mut settled = Vec::new();
        let mut others = Vec::new();
        for to in regions {
            let origin = self.grid.origin(to);
            for (i, g) in copies_of(&self.regions[&to].state.seam.ghosts, restored) {
                let Some(route) = routes[i] else {
                    continue;
                };
                let is_changed = g.of == BodyKind::Dynamic || changed.contains(&restored[i]);
                let source = &self.regions[&route.region].state.bodies;
                let rb = source.get(raw_body(route.inner));
                // One that is as it was made, as nearly all are, only goes there.
                let same = |rb: &&rp::RigidBody| {
                    !g.new && g.from == route.region && g.source == rb.colliders()
                };
                match rb.filter(same) {
                    Some(rb) => {
                        let from = self.grid.origin(route.region);
                        let poses = [rb.position(), rb.next_position()];
                        let poses = poses.map(|p| rebase_pose(from, origin, p));
                        let speeds = [rb.linvel(), rb.angvel()];
                        settled.push((g.raw, poses, speeds, is_changed));
                    }
                    None => others.push((restored[i], route, is_changed)),
                }
            }
            if let Some(w) = self.regions.get_mut(&to) {
                for (raw, poses, speeds, is_changed) in settled.drain(..) {
                    if let Some(ghost) = w.state.bodies.get_mut(raw) {
                        put_copy(ghost, poses, speeds);
                    }
                    w.state.settle_copy(raw, is_changed);
                }
            }
            for (body, route, is_changed) in others.drain(..) {
                self.sync_ghost(&GhostPose {
                    to,
                    body,
                    route,
                    held_still: false,
                });
                if let Some(w) = self.regions.get_mut(&to)
                    && let Some(ghost) = w.state.seam.ghosts.get(&body)
                {
                    let raw = ghost.raw;
                    w.state.settle_copy(raw, is_changed);
                }
            }
        }
        self.settle_touching(restored, &routes, kept);
    }

    /// Has what lies still on a static body's copy in one of `regions`, all made anew by a restore, lie on: the copy was there when
    /// the snapshot was taken.
    pub(in crate::world) fn settle_statics(&mut self, regions: &BTreeSet<RegionId>) {
        for id in regions {
            let ghosts = self.regions.get(id).map(|w| &w.state.seam.ghosts);
            let ghosts = ghosts.into_iter().flatten();
            let copies = ghosts.filter(|(_, g)| g.of == BodyKind::Static);
            let undisturbed = copies.filter(|(body, _)| {
                let route = route_of(&self.maps, **body).ok();
                let home = route.and_then(|r| Some((&self.regions.get(&r.region)?.state, r.inner)));
                home.is_some_and(|(state, inner)| state.is_undisturbed(raw_body(inner)))
            });
            let undisturbed: Vec<rp::RigidBodyHandle> = undisturbed.map(|(_, g)| g.raw).collect();
            if let Some(w) = self.regions.get_mut(id) {
                for raw in undisturbed {
                    w.state.settle_copy(raw, false);
                }
            }
        }
    }

    /// What touches in `kept` takes the place of what the world has told of `restored` since.
    fn settle_touching(
        &mut self,
        restored: &[BodyHandle],
        routes: &[Option<BodyRoute>],
        kept: &Kept,
    ) {
        let now = kept.pairs.iter().filter(|p| p.is_touching);
        let now = now.filter(|p| p.is_inner == [false; 2]);
        let mut now: Vec<Pair> = now
            .map(|p| pair_of(p.colliders[0], p.colliders[1]))
            .collect();
        // They come region by region, each in an order near this one.
        now.sort();
        now.dedup();
        // Most touch in both.
        let (mut gone, mut new) = (Vec::new(), Vec::new());
        let told = &self.seams.touching.pairs;
        if looks_through(told.len(), restored.len()) {
            let mut left = now.iter().peekable();
            for p in told.keys() {
                while let Some(n) = left.next_if(|n| *n < p) {
                    new.push(*n);
                }
                if left.next_if_eq(&p).is_none() {
                    gone.push(*p);
                }
            }
            new.extend(left);
            gone.retain(|p| {
                [p.0, p.1].into_iter().any(|c| {
                    let route = self.collider_route(c);
                    route.is_some_and(|r| restored.binary_search(&r.body).is_ok())
                })
            });
        } else {
            let colliders = routes.iter().flatten().filter_map(|r| {
                let bodies = &self.regions.get(&r.region)?.state.bodies;
                Some((r.region, bodies.get(raw_body(r.inner))?.colliders()))
            });
            let theirs = colliders
                .flat_map(|(id, all)| all.iter().map(move |c| (id, collider_handle(*c))))
                .filter_map(|(id, c)| self.maps.handles.collider(id, c))
                .flat_map(|c| self.seams.touching.of(c));
            gone.extend(theirs.filter(|p| now.binary_search(p).is_err()));
            new = now;
            new.retain(|p| !told.contains_key(p));
        }
        // The end of a contact with what is gone has yet to be told.
        gone.retain(|p| self.side(p.0).is_some() && self.side(p.1).is_some());
        for p in gone {
            self.seams.touching.remove(p);
        }
        for (a, b) in new {
            if let (Some(sa), Some(sb)) = (self.side(a), self.side(b)) {
                self.seams.touching.insert((a, b), [sa, sb]);
            }
        }
    }
}

/// Those of a region's copies that are of `restored`, in handle order as those are, each with its place there.
fn copies_of<'a>(
    ghosts: &'a BTreeMap<BodyHandle, Ghost>,
    restored: &'a [BodyHandle],
) -> impl Iterator<Item = (usize, &'a Ghost)> + Clone {
    let is_few = !looks_through(ghosts.len(), restored.len());
    let few = is_few.then(|| restored.iter().enumerate());
    let few = few.into_iter().flatten();
    let few = few.filter_map(|(i, b)| Some((i, ghosts.get(b)?)));
    let mut at = 0;
    let all = (!is_few).then(|| ghosts.iter());
    let all = all.into_iter().flatten().filter_map(move |(b, g)| {
        while restored.get(at).is_some_and(|r| r < b) {
            at += 1;
        }
        (restored.get(at) == Some(b)).then_some((at, g))
    });
    few.chain(all)
}
