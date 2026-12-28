//! What the step keeps, put into body-state snapshots and taken back out of them (PHYS-10e).

use super::*;
use crate::snapshot::kept::{Kept, KeptBody, KeptJoint, KeptPair, KeptPatch, Rounds};

/// How the bodies, colliders and joints of a world are named in a snapshot. By their own handles, unless a method says otherwise.
pub(in crate::world) trait Names {
    fn region(&self) -> RegionId {
        RegionId::ZERO
    }

    fn body(&self, body: BodyHandle) -> Option<BodyHandle> {
        Some(body)
    }

    /// Its name, and whether that is the backend's handle.
    fn collider(&self, collider: ColliderHandle) -> (ColliderHandle, bool) {
        (collider, false)
    }

    fn joint(&self, joint: JointHandle) -> Option<JointHandle> {
        Some(joint)
    }
}

/// Of a world without regions.
pub(in crate::world) struct Same;

impl Names for Same {}

/// Some of a world's bodies, to ask of one whether it is among them.
struct Chosen {
    /// Each one's generation, by index.
    generations: Vec<Option<u32>>,
    count: usize,
}

/// What is among so many things for each chosen body is found by a look at all of them, sooner than body by body.
const LOOKS: usize = 16;

/// Whether to look through all of `count` things for those of `chosen` bodies.
pub(in crate::world) fn looks_through(count: usize, chosen: usize) -> bool {
    #[cfg(feature = "test-faults")]
    if let Some(times) = crate::faults::looks() {
        return count <= chosen.saturating_mul(times);
    }
    count <= chosen * LOOKS
}

impl Chosen {
    fn new(own: &Own) -> Chosen {
        Chosen {
            generations: vec![None; own.known.len()],
            count: 0,
        }
    }

    fn add(&mut self, body: Body) {
        let (i, generation) = body.into_raw_parts();
        let i = i as usize;
        if self.generations.len() <= i {
            self.generations.resize(i + 1, None);
        }
        self.generations[i] = Some(generation);
        self.count += 1;
    }

    fn has(&self, body: Body) -> bool {
        let (i, generation) = body.into_raw_parts();
        self.generations.get(i as usize) == Some(&Some(generation))
    }

    /// Whether one of the pair's colliders is on one of them, and still there.
    fn has_of(&self, pair: &Pair, colliders: &rp::ColliderSet) -> bool {
        let mut sides = pair.bodies.iter().zip(&pair.colliders);
        sides.any(|(b, c)| self.has(*b) && colliders.contains(*c))
    }

    /// Whether to look through all of `count` things for theirs.
    fn looks_through(&self, count: usize) -> bool {
        looks_through(count, self.count)
    }

    /// The joints on them, each once or twice, in no order.
    fn joints(&self, st: &State, out: &mut Vec<rp::ImpulseJointHandle>, bodies: &[Body]) {
        let joints = &st.impulse_joints;
        if self.looks_through(joints.len()) {
            let theirs = |j: &rp::ImpulseJoint| self.has(j.body1()) || self.has(j.body2());
            out.extend(joints.iter().filter(|(_, j)| theirs(j)).map(|(h, _)| h));
        } else {
            let each = bodies.iter().flat_map(|b| joints.attached_joints(*b));
            out.extend(each.map(|(_, _, h, _)| h));
        }
    }
}

impl State {
    /// Adds to `out` what the in-house step keeps of `bodies`, in the order of their handles: how each was left, its contacts and
    /// what its joints hold.
    pub(in crate::world) fn keep(
        &self,
        bodies: impl Iterator<Item = BodyHandle>,
        names: &impl Names,
        out: &mut Kept,
    ) {
        let Some(own) = &self.own else {
            return;
        };
        if out.substep == 0.0 {
            out.substep = own.substep;
        }
        let mut chosen = Chosen::new(own);
        let mut there = Vec::with_capacity(bodies.size_hint().1.unwrap_or(0));
        for h in bodies {
            let raw = raw_body(h);
            let Some(rb) = self.bodies.get(raw) else {
                continue;
            };
            let Some(body) = names.body(h) else {
                continue;
            };
            chosen.add(raw);
            there.push(raw);
            let known = own.known.get(index(raw));
            let known = known.filter(|k| k.generation == h.generation());
            out.bodies.push(match known {
                Some(k) => KeptBody {
                    body,
                    is_changed: k.colliders != rb.colliders().len() || k.pose != *rb.position(),
                    is_settled: k.is_settled,
                    is_roused: k.is_roused,
                    speed: k.speed,
                    kicked: k.kicked,
                    steady: k.steady,
                },
                None => KeptBody {
                    body,
                    is_changed: true,
                    is_settled: rb.is_sleeping(),
                    is_roused: false,
                    speed: speed(rb),
                    kicked: 0.0,
                    steady: [Vec3::ZERO; 2],
                },
            });
        }
        let mut pairs = Vec::new();
        if chosen.looks_through(own.pairs.len()) {
            let all = own.pairs.iter().enumerate();
            let theirs = all.filter(|(_, p)| chosen.has_of(p, &self.colliders));
            pairs.extend(theirs.map(|(i, _)| i as u32));
        } else {
            for rb in there.iter().filter_map(|b| self.bodies.get(*b)) {
                for c in rb.colliders() {
                    let [first, second] = own.places_of(*c);
                    pairs.extend(first.map(|i| i as u32));
                    pairs.extend(own.turned[second].iter().map(|(_, i)| *i));
                }
            }
            pairs.sort_unstable();
            pairs.dedup();
        }
        let mut joints = Vec::new();
        chosen.joints(self, &mut joints, &there);
        let mut joints: Vec<_> = joints.into_iter().map(joint_handle).collect();
        for i in pairs {
            let pair = &own.pairs[i as usize];
            // One that was never near enough is found anew all the same.
            if !pair.is_near() {
                continue;
            }
            let named = pair.colliders.map(|c| names.collider(collider_handle(c)));
            out.pairs.push(KeptPair {
                region: names.region(),
                colliders: named.map(|n| n.0),
                is_inner: named.map(|n| n.1),
                is_touching: pair.is_touching,
                is_solid: pair.is_solid,
                asked: pair.asked.map(|(at, ahead)| {
                    let t = at.translation;
                    ([t.x, t.y, t.z], mquat(at.rotation), ahead)
                }),
                centres: pair.centres,
                patches: pair.held.len() as u32,
            });
            let patches = pair.patches.iter().zip(&pair.held);
            let Kept {
                patches: to,
                rounds,
                ..
            } = &mut *out;
            to.extend(
                patches.map(|(patch, held)| {
                    KeptPatch::new(patch, &held.manifold, held.of, &mut *rounds)
                }),
            );
        }
        joints.sort_unstable();
        joints.dedup();
        for h in joints {
            let Some(joint) = names.joint(h) else {
                continue;
            };
            let raw = raw_joint(h);
            let tie = own.joints.get(place(raw));
            let tie = tie.filter(|t| t.joint.is_some_and(|(old, _)| old == raw));
            out.joints.push(KeptJoint {
                joint,
                hold: tie.map(|t| t.hold),
            });
        }
    }

    /// Puts back what [`State::keep`] gave of `restored`, moving bodies whose state is set already, all by this world's
    /// own handles and in their order, as `kept`'s bodies are. `pairs` are taken in place of `kept`'s. What they touched since is forgotten, and what is gone is left out.
    pub(in crate::world) fn restore_kept<'a>(
        &mut self,
        restored: impl Iterator<Item = BodyHandle>,
        kept: &Kept,
        pairs: impl Iterator<Item = (&'a KeptPair, &'a [KeptPatch])>,
        rounds: &[Rounds],
    ) {
        let Some(mut own) = self.own.take() else {
            return;
        };
        let mut bodies = kept.bodies.iter().peekable();
        let mut chosen = Chosen::new(&own);
        let mut there = Vec::with_capacity(kept.bodies.len());
        for h in restored {
            let raw = raw_body(h);
            let Some(rb) = self.bodies.get(raw) else {
                continue;
            };
            chosen.add(raw);
            there.push(raw);
            let colliders = rb.colliders();
            let known = own.known_of(raw);
            known.is_displaced = true;
            while bodies.next_if(|k| k.body < h).is_some() {}
            let Some(k) = bodies.next_if(|k| k.body == h) else {
                continue;
            };
            known.pose = *rb.position();
            // One made or taken away since the last step has yet to be counted.
            let is_recounted = ![colliders.len(), usize::MAX].contains(&known.colliders);
            known.colliders = if k.is_changed || is_recounted {
                usize::MAX
            } else {
                colliders.len()
            };
            known.is_settled = k.is_settled;
            known.is_roused = k.is_roused;
            known.speed = k.speed;
            known.kicked = k.kicked;
            known.steady = k.steady;
        }
        if chosen.looks_through(own.pairs.len()) {
            own.forget_chosen(&chosen, &self.colliders);
        } else {
            for rb in there.iter().filter_map(|b| self.bodies.get(*b)) {
                own.forget(rb.colliders().iter().copied());
            }
        }
        let mut ties = Vec::new();
        chosen.joints(self, &mut ties, &there);
        // From one length of tick to another as the step itself does it.
        let by = if own.substep > 0.0 && kept.substep > 0.0 && own.substep != kept.substep {
            (own.substep / kept.substep).min(LONGER)
        } else {
            1.0
        };
        if own.substep == 0.0 {
            own.substep = kept.substep;
        }
        // One made since holds nothing yet, as in every restore.
        for h in ties {
            own.tie(h).hold = Hold::default();
        }
        // Woken as the step wakes what lay on something that was taken away, its time to sleep begun anew.
        let left = own.put_pairs(pairs, rounds, by, &self.colliders, &self.covers);
        for body in &left {
            if let Some(rb) = self.bodies.get_mut(*body) {
                rb.wake_up(true);
            }
        }
        // A region where all sleep takes no step unless it is told to.
        self.seam.unsettled |=
            own.has_guests || !left.is_empty() || own.known.iter().any(|k| k.is_roused);
        for k in &kept.joints {
            let raw = raw_joint(k.joint);
            let Some(joint) = self.impulse_joints.get(raw) else {
                continue;
            };
            *own.tie(raw) = match k.hold {
                Some(mut hold) => {
                    if by != 1.0 {
                        hold.scale(by);
                    }
                    Tie {
                        joint: Some((raw, [joint.body1(), joint.body2()])),
                        hold,
                        ..Tie::default()
                    }
                }
                None => Tie::default(),
            };
        }
        self.own = Some(own);
    }

    /// Notes that the copy of another region's body is where that body is, set there by a restore. `is_changed` if it is somewhere
    /// else than the last step left it.
    pub(in crate::world) fn settle_copy(&mut self, body: Body, is_changed: bool) {
        let Some(own) = &mut self.own else {
            return;
        };
        let Some(rb) = self.bodies.get(body) else {
            return;
        };
        let known = own.known.get(index(body));
        let is_new = known.is_none_or(|k| k.generation != body.into_raw_parts().1);
        let known = own.known_of(body);
        known.pose = *rb.position();
        known.is_displaced = true;
        if is_changed {
            known.colliders = usize::MAX;
        } else if is_new {
            known.colliders = rb.colliders().len();
            known.is_remade = true;
        }
    }

    /// Notes that a restore brought a body back from another region: its colliders are new here, which is no change to one that was
    /// left alone.
    pub(in crate::world) fn settle_moved(&mut self, body: BodyHandle) {
        let raw = raw_body(body);
        let known = self.own.as_mut().map(|own| own.known_of(raw));
        if let Some((known, rb)) = known.zip(self.bodies.get(raw)) {
            known.is_remade = known.colliders == rb.colliders().len();
        }
    }

    /// Whether nothing was done to a static body since the last step.
    pub(in crate::world) fn is_undisturbed(&self, body: Body) -> bool {
        let known = self.own.as_ref().and_then(|own| own.known.get(index(body)));
        let known = known.filter(|k| k.generation == body.into_raw_parts().1);
        known
            .zip(self.bodies.get(body))
            .is_some_and(|(k, rb)| k.is_undisturbed(rb))
    }
}

impl Own {
    /// Forgets what these bodies touch, each given with its colliders.
    pub(in crate::world) fn forget_all<'a, T: 'a>(
        &mut self,
        bodies: impl Iterator<Item = (Body, &'a [(Collider, T)])> + Clone,
        colliders: &rp::ColliderSet,
    ) {
        let mut chosen = Chosen::new(self);
        bodies.clone().for_each(|(b, _)| chosen.add(b));
        if chosen.looks_through(self.pairs.len()) {
            self.forget_chosen(&chosen, colliders);
        } else {
            bodies.for_each(|(_, all)| self.forget(all.iter().map(|(c, _)| *c)));
        }
    }

    fn forget_chosen(&mut self, chosen: &Chosen, colliders: &rp::ColliderSet) {
        let pairs = self.pairs.iter_mut();
        pairs
            .filter(|p| chosen.has_of(p, colliders))
            .for_each(Pair::forget);
    }

    /// Forgets what these colliders touch, as if the tree had just found it.
    pub(in crate::world) fn forget(&mut self, colliders: impl Iterator<Item = Collider>) {
        for c in colliders {
            let [first, second] = self.places_of(c);
            self.pairs[first].iter_mut().for_each(Pair::forget);
            for (_, i) in &self.turned[second] {
                self.pairs[*i as usize].forget();
            }
        }
    }

    /// Where those with `c` are: as the first in `pairs`, and as the second in `turned`.
    pub(super) fn places_of(&self, c: Collider) -> [std::ops::Range<usize>; 2] {
        let Some(order) = self.order(c) else {
            return [0..0, 0..0];
        };
        let first = self.pairs.partition_point(|p| p.order()[0] < order);
        let as_first = self.pairs[first..]
            .iter()
            .take_while(|p| p.colliders[0] == c)
            .count();
        let second = self.turned.partition_point(|(b, _)| *b < order);
        let as_second = self.turned[second..]
            .iter()
            .take_while(|(b, _)| *b == order)
            .count();
        [first..first + as_first, second..second + as_second]
    }

    /// Has a body wake in the next step it is in.
    pub(super) fn rouse(&mut self, body: Body) {
        let (i, generation) = body.into_raw_parts();
        let known = self.known.get_mut(i as usize);
        if let Some(known) = known.filter(|k| k.generation == generation) {
            known.is_roused = true;
        }
    }

    /// Puts in kept contacts, and gives the bodies that lay on something that is gone.
    fn put_pairs<'a>(
        &mut self,
        pairs: impl Iterator<Item = (&'a KeptPair, &'a [KeptPatch])>,
        rounds: &[Rounds],
        by: f32,
        colliders: &rp::ColliderSet,
        covers: &Covers,
    ) -> Vec<Body> {
        let mut left = Vec::new();
        let known = self.pairs.len();
        // They come in the order that they are in here, but where handles have changed.
        let mut next = 0;
        for (k, patches) in pairs {
            let pair = k.colliders.map(raw_collider);
            let is_it = |p: &Pair| p.colliders == pair || p.colliders == [pair[1], pair[0]];
            let is_next = self.pairs[..known].get(next).is_some_and(is_it);
            let old = is_next.then_some(next).or_else(|| {
                let [a, b] = [self.order(pair[0])?, self.order(pair[1])?];
                self.pairs[..known]
                    .binary_search_by_key(&[a.min(b), a.max(b)], Pair::order)
                    .ok()
            });
            next = old.map_or(next, |at| at + 1);
            let at = match old {
                Some(at) => at,
                None => {
                    let Some(mut new) = Pair::new(pair, colliders, covers) else {
                        if k.is_touching && k.is_solid {
                            left.extend(pair.iter().filter_map(|c| colliders.get(*c)?.parent()));
                        }
                        continue;
                    };
                    new.is_guest = true;
                    self.has_guests = true;
                    self.note_ranks(&new);
                    self.pairs.push(new);
                    self.pairs.len() - 1
                }
            };
            let to = &mut self.pairs[at];
            to.forget();
            to.is_touching = k.is_touching;
            to.is_solid = k.is_solid;
            to.asked = k.asked.map(|([x, y, z], turn, ahead)| {
                let turn = crate::convert::rot(turn);
                (Pose::from_parts(Vector::new(x, y, z), turn), ahead)
            });
            to.centres = k.centres;
            to.patches.extend(patches.iter().map(|p| p.patch));
            to.held.extend(patches.iter().map(|p| Held {
                manifold: p.manifold(rounds),
                of: p.of,
                judged: None,
            }));
            if to.colliders != pair {
                to.turn_round();
            }
            if by != 1.0 {
                to.held.iter_mut().for_each(|h| scale(&mut h.manifold, by));
            }
        }
        if self.pairs.len() > known {
            self.pairs.sort_by_key(Pair::order);
            self.pairs.dedup_by_key(|p| p.colliders);
            self.turn();
        }
        left
    }
}

impl Pair {
    /// Forgets what it touched, as if the tree had just found it.
    fn forget(&mut self) {
        self.is_touching = false;
        self.is_met = false;
        self.is_solid = false;
        self.asked = None;
        self.centres = [Vec3::ZERO; 2];
        self.patches.clear();
        self.held.clear();
        if let Some(covered) = &mut self.covered {
            covered.grips.clear();
        }
    }

    /// Has what it keeps of the first and the second change places, for colliders whose handles have since.
    fn turn_round(&mut self) {
        let Some((at, _)) = &mut self.asked else {
            return self.forget();
        };
        *at = at.inverse();
        self.centres.reverse();
        let turn = at.rotation;
        for patch in &mut self.patches {
            let points = patch.points().iter().map(|p| {
                let [on_a, on_b] = [p.point.on_b, p.point.on_a];
                let [a, b] = p.point.feature;
                let point = crate::narrow::ContactPoint {
                    on_a,
                    on_b,
                    gap: p.point.gap,
                    feature: [b, a],
                };
                let [a, b] = p.parts;
                PatchPoint {
                    point,
                    parts: [b, a],
                }
            });
            let mut turned = [PatchPoint::default(); 4];
            let count = points.len();
            turned.iter_mut().zip(points).for_each(|(to, p)| *to = p);
            let normal = -m3(turn * v3(patch.normal));
            *patch = Patch::new(normal, &turned[..count]);
        }
        for m in self.held.iter_mut().map(|h| &mut h.manifold) {
            m.normal = -m.normal;
            m.drag = -m.drag;
            m.points.iter_mut().for_each(|p| p.round.reverse());
        }
    }
}
