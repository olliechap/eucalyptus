//! Bodies across region edges (PHYS-06e): which region simulates each body, moving bodies
//! between regions, and ghosts.
//!
//! All of it runs once at the start of a step, on the calling thread, in engine handle order, so
//! nothing depends on job timing or on the worker count:
//!
//! 1. **Groups.** Bodies in different regions whose solid colliders' boxes, swept over the coming
//!    tick, overlap are linked, and so are bodies of one region that share a contact pair or a
//!    joint. A group reached from a link across regions, or from a body outside its region's
//!    core, is simulated in one region: the one that holds every member's centre, or else the
//!    region of the member with the lowest handle ([`PhysicsWorld::settle_seams`]).
//! 2. **Transfers.** Members in another region move there with their colliders and joints
//!    ([`PhysicsWorld::transfer`]). The pose is re-based once, through `f64`.
//! 3. **Ghosts.** Each region that will step gets kinematic copies of its neighbours' moving
//!    bodies near the edge, detected but never solved, and solid copies of the loose static
//!    bodies that reach into it, as a static batch already has.
//!
//! Because a pair is linked before the step in which its bodies can meet, both are in one region
//! when they do; a contact is solved by exactly one region. After the step the regions' contact
//! events are merged against the pairs already reported, so a body that changes region raises no
//! end and no second beginning for a contact it keeps.

use super::grid::{BodyRoute, ColliderRoute, Grid};
use super::*;
use crate::region::SEAM_MARGIN_M;

/// Set in the user data of a ghost's colliders, above the layer's byte.
pub(super) const GHOST: u128 = 1 << 8;

/// Two engine colliders, the lower handle first.
type Pair = (ColliderHandle, ColliderHandle);

fn pair_of(a: ColliderHandle, b: ColliderHandle) -> Pair {
    (a.min(b), a.max(b))
}

/// What a region's state keeps for the seams.
#[derive(Clone, Default)]
pub(super) struct RegionSeam {
    ghosts: BTreeMap<BodyHandle, Ghost>,
    /// The ghosts' colliders as the backend names them, to the engine's handles.
    ghost_colliders: BTreeMap<ColliderHandle, ColliderHandle>,
    /// Something bodies may rest on went or came, so the next step must run even if every body
    /// here is asleep.
    pub(super) unsettled: bool,
    /// The last tick a body moved from here to another region.
    pub(super) left_at: Option<u64>,
}

/// A copy of another region's body.
#[derive(Clone)]
struct Ghost {
    raw: rp::RigidBodyHandle,
    /// The body's region and its colliders there, which the copy was made from.
    from: RegionId,
    source: Vec<rp::ColliderHandle>,
    /// The copies: the backend's handle and the engine's.
    colliders: Vec<(rp::ColliderHandle, ColliderHandle)>,
    /// A copy of a static body: solid, and kept until that body changes.
    fixed: bool,
}

/// A region's contact events of one step, in its backend's handles.
#[derive(Default)]
pub(super) struct RawEvents {
    collisions: Vec<(ColliderHandle, ColliderHandle, bool)>,
    forces: Vec<RawForce>,
}

impl RawEvents {
    pub(super) fn take(&mut self, collector: Collector) {
        self.collisions.clear();
        self.forces.clear();
        for e in collector
            .collisions
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
        {
            let (a, b, started) = match e {
                rp::CollisionEvent::Started(a, b, _) => (a, b, true),
                rp::CollisionEvent::Stopped(a, b, _) => (a, b, false),
            };
            self.collisions
                .push((collider_handle(a), collider_handle(b), started));
        }
        self.forces.append(
            &mut collector
                .forces
                .into_inner()
                .unwrap_or_else(PoisonError::into_inner),
        );
    }
}

/// One side of a pair in touch: enough to report its end after the collider has gone.
#[derive(Clone, Copy, Debug)]
struct Side {
    body: BodyHandle,
    entity: Option<Entity>,
    sensor: bool,
    material: PhysicsMaterialId,
}

/// What a grid world keeps between steps for the seams. A full snapshot copies it.
#[derive(Clone, Default)]
pub(super) struct SeamState {
    /// Every pair whose beginning was seen and whose end was not, with its sides.
    touching: BTreeMap<Pair, [Side; 2]>,
    /// Pairs to look at after the next step: the end of a contact may have gone unseen, since a
    /// collider moved to another region or was removed.
    check: Vec<Pair>,
    /// Pairs over the impact threshold in the last step.
    impacts: BTreeSet<Pair>,
    /// Loose static bodies whose copies in other regions may be out of date.
    pub(super) statics: BTreeSet<BodyHandle>,
    /// Regions made since the last step, which have no copies of static bodies yet.
    pub(super) made: BTreeSet<RegionId>,
    pub(super) transfers: u64,
    pub(super) groups: u32,
    pub(super) splits: u32,
    pub(super) ghosts: u32,
}

/// A moving body close enough to an edge to matter to another region.
#[derive(Clone, Copy, Debug)]
struct Near {
    body: BodyHandle,
    route: BodyRoute,
    kind: BodyKind,
    at: WorldPos,
    /// From the body's origin to the farthest its colliders can be this tick.
    reach: f64,
    /// How far the body can move this tick, for growing its boxes.
    motion: f32,
    /// The farthest a collider is from the body's origin.
    radius: f64,
    /// Whether any of it can be outside its region's core this tick.
    crosses: bool,
}

/// Buffers reused from step to step.
#[derive(Default)]
pub(super) struct SeamScratch {
    near: Vec<Near>,
    crossers: Vec<u32>,
    links: Vec<(BodyHandle, BodyHandle)>,
    boxes: [Vec<WorldBox>; 2],
    /// `mark[body index] == epoch` for a body whose group is found.
    mark: Vec<u32>,
    epoch: u32,
    group: Vec<Member>,
    moves: Vec<(BodyHandle, RegionId)>,
    /// `step_subset`: the members of groups that moved or were split.
    forced: Vec<BodyHandle>,
    wanted: Vec<GhostPose>,
}

#[derive(Clone, Copy, Debug)]
struct Member {
    body: BodyHandle,
    region: RegionId,
    home: RegionId,
    at: WorldPos,
    /// The joint cluster it is in, as an index into the group; set only for a split.
    cluster: u32,
}

#[derive(Clone, Copy, Debug)]
struct WorldBox {
    lo: [f64; 3],
    hi: [f64; 3],
    layer: CollisionLayer,
}

/// A ghost to have in region `to`, and how its body moves.
#[derive(Clone, Copy, Debug)]
struct GhostPose {
    to: RegionId,
    body: BodyHandle,
    route: BodyRoute,
    held_still: bool,
}

/// `v` measured from `from`, measured from `to`: added and subtracted in `f64`, rounded once.
fn rebase(from: WorldPos, to: WorldPos, v: Vector) -> Vector {
    v3(from.offset(m3(v)).relative_to(to))
}

fn rebase_pose(from: WorldPos, to: WorldPos, p: &Pose) -> Pose {
    Pose::from_parts(rebase(from, to, p.translation), p.rotation)
}

/// A body taken out of a region's world with everything the world kept about it.
struct Taken {
    rb: rp::RigidBody,
    meta: BodyMeta,
    colliders: Vec<TakenCollider>,
    held: bool,
    rested: bool,
    jump: bool,
}

struct TakenCollider {
    inner: ColliderHandle,
    collider: rp::Collider,
    meta: ColliderMeta,
    hit: Option<BodyKind>,
    /// Its pose in the newest rewind slot.
    slot: Option<(Pose, ColliderRecord)>,
}

struct TakenJoint {
    data: rp::GenericJoint,
    impulses: rapier3d::math::SpatialVector,
    meta: JointMeta,
    origin: WorldPos,
}

/// One region's side of a transfer.
impl PhysicsWorld {
    fn take_joint(&mut self, joint: JointHandle) -> Option<TakenJoint> {
        let meta = self.state.joint_meta.remove(&joint)?;
        let j = self.state.impulse_joints.remove(raw_joint(joint), false)?;
        Some(TakenJoint {
            data: j.data,
            impulses: j.impulses,
            meta,
            origin: self.desc.origin,
        })
    }

    fn put_joint(
        &mut self,
        mut j: TakenJoint,
        a: BodyHandle,
        b: Option<BodyHandle>,
    ) -> Result<JointHandle, PhysicsError> {
        let b = match b {
            Some(b) => b,
            None => {
                // The world frame is measured from the region's origin.
                let t = &mut j.data.local_frame2.translation;
                *t = rebase(j.origin, self.desc.origin, *t);
                self.world_anchor()?
            }
        };
        let joints = &mut self.state.impulse_joints;
        let raw = joints.insert(raw_body(a), raw_body(b), j.data, false);
        if let Some(new) = joints.get_mut(raw, false) {
            new.impulses = j.impulses;
        }
        let h = joint_handle(raw);
        self.state.joint_meta.insert(h, j.meta);
        Ok(h)
    }

    /// Takes a body and its colliders out, without the events, cover and geometry changes a
    /// destroyed body leaves. Its joints are taken first.
    fn take_body(&mut self, body: BodyHandle) -> Option<Taken> {
        let tick = self.state.tick;
        let jump = self.rewind_jumps.remove(&body);
        let held = self.held.remove(&body);
        let rested = self.rested.remove(&body);
        let st = &mut self.state;
        let meta = st.body_meta.remove(&body)?;
        let rb = st.bodies.get(raw_body(body))?.clone();
        let mut colliders = Vec::with_capacity(rb.colliders().len());
        for raw in rb.colliders() {
            let inner = collider_handle(*raw);
            let (Some(c), Some(meta)) = (st.colliders.get(*raw), st.collider_meta.remove(&inner))
            else {
                continue;
            };
            let hit = st.hit_index.remove(&inner).map(|(_, kind)| kind);
            let slot = match self.rewind.as_mut() {
                Some(buf) if hit.is_some() && !jump => buf.leave(inner, tick),
                _ => None,
            };
            colliders.push(TakenCollider {
                inner,
                collider: c.clone(),
                meta,
                hit,
                slot,
            });
        }
        st.bodies.remove(
            raw_body(body),
            &mut st.islands,
            &mut st.colliders,
            &mut st.impulse_joints,
            &mut st.multibody_joints,
            &mut st.soft_bodies,
            true,
        );
        st.moves.remove(&body);
        if let Some(e) = meta.entity
            && st.entity_bodies.get(&e.to_bits()) == Some(&body)
        {
            st.entity_bodies.remove(&e.to_bits());
        }
        st.seam.left_at = Some(tick);
        self.invalidate(false);
        Some(Taken {
            rb,
            meta,
            colliders,
            held,
            rested,
            jump,
        })
    }

    /// Puts a taken body in, its pose re-based from `from`. Gives its new handle and each
    /// collider's old and new handle.
    fn put_body(
        &mut self,
        taken: Taken,
        from: WorldPos,
    ) -> (BodyHandle, Vec<(ColliderHandle, ColliderHandle)>) {
        let to = self.desc.origin;
        let tick = self.state.tick;
        let mut rb = taken.rb;
        let (now, next) = (*rb.position(), *rb.next_position());
        rb.set_position(rebase_pose(from, to, &now), false);
        if taken.meta.kind == BodyKind::Kinematic {
            rb.set_next_kinematic_position(rebase_pose(from, to, &next));
        }
        let st = &mut self.state;
        let raw = st.bodies.insert(rb);
        let body = body_handle(raw);
        let mut made = Vec::with_capacity(taken.colliders.len());
        for c in taken.colliders {
            let h = collider_handle(st.colliders.insert_with_parent(
                c.collider,
                raw,
                &mut st.bodies,
            ));
            made.push((c.inner, h));
            if let Some(kind) = c.hit {
                st.hit_index.insert(h, (body, kind));
            }
            st.collider_meta.insert(h, ColliderMeta { body, ..c.meta });
            if let (Some(buf), Some((at, record))) = (self.rewind.as_mut(), c.slot) {
                let record = ColliderRecord { body, ..record };
                buf.arrive(h, tick, &rebase_pose(from, to, &at), record);
            }
        }
        st.body_meta.insert(body, taken.meta);
        if let Some(e) = taken.meta.entity {
            st.entity_bodies.insert(e.to_bits(), body);
        }
        if taken.held {
            self.held.insert(body);
        }
        if taken.rested {
            self.rested.insert(body);
        }
        if taken.jump {
            self.rewind_jumps.insert(body);
        }
        self.invalidate(false);
        (body, made)
    }

    fn remove_ghost(&mut self, body: BodyHandle) {
        let st = &mut self.state;
        let Some(g) = st.seam.ghosts.remove(&body) else {
            return;
        };
        for (c, _) in &g.colliders {
            st.seam.ghost_colliders.remove(&collider_handle(*c));
        }
        st.bodies.remove(
            g.raw,
            &mut st.islands,
            &mut st.colliders,
            &mut st.impulse_joints,
            &mut st.multibody_joints,
            &mut st.soft_bodies,
            true,
        );
        if g.fixed {
            st.seam.unsettled = true;
        }
    }

    fn insert_ghost(&mut self, body: BodyHandle, copy: GhostCopy) {
        let st = &mut self.state;
        let raw = st.bodies.insert(copy.rb);
        let mut colliders = Vec::with_capacity(copy.colliders.len());
        for (c, engine) in copy.colliders {
            let h = st.colliders.insert_with_parent(c, raw, &mut st.bodies);
            st.seam.ghost_colliders.insert(collider_handle(h), engine);
            colliders.push((h, engine));
        }
        if copy.fixed {
            st.seam.unsettled = true;
        }
        st.seam.ghosts.insert(
            body,
            Ghost {
                raw,
                from: copy.from,
                source: copy.source,
                colliders,
                fixed: copy.fixed,
            },
        );
    }

    /// Whether a moving body of this region that holds still would still have to be put in
    /// another region: it is awake, or a kinematic body on its way.
    fn is_active(&self, body: BodyHandle, kind: BodyKind) -> bool {
        self.state
            .bodies
            .get(raw_body(body))
            .is_some_and(|rb| match kind {
                BodyKind::Dynamic => !rb.is_sleeping(),
                BodyKind::Kinematic => rb.position() != rb.next_position(),
                BodyKind::Static => false,
            })
    }
}

/// What a ghost is made of, before it goes into its region.
struct GhostCopy {
    rb: rp::RigidBody,
    from: RegionId,
    source: Vec<rp::ColliderHandle>,
    colliders: Vec<(rp::Collider, ColliderHandle)>,
    fixed: bool,
}

impl Grid {
    fn copy_of(&self, route: BodyRoute, to: RegionId, fixed: bool) -> Option<GhostCopy> {
        let w = self.regions.get(&route.region)?;
        let (from, to) = (self.grid.origin(route.region), self.grid.origin(to));
        let src = w.state.bodies.get(raw_body(route.inner))?;
        let mut rb = src.clone();
        if !fixed {
            let kind = if src.is_kinematic() {
                rp::RigidBodyType::KinematicPositionBased
            } else {
                rp::RigidBodyType::KinematicVelocityBased
            };
            rb.set_body_type(kind, false);
            rb.enable_ccd(false);
            rb.set_soft_ccd_prediction(0.0);
            rb.wake_up(true);
        }
        rb.set_position(rebase_pose(from, to, src.position()), false);
        let mut colliders = Vec::with_capacity(src.colliders().len());
        for raw in src.colliders() {
            let c = w.state.colliders.get(*raw)?;
            let engine = self
                .maps
                .handles
                .collider(route.region, collider_handle(*raw))?;
            let mut c = c.clone();
            if !fixed {
                c.user_data |= GHOST;
            }
            colliders.push((c, engine));
        }
        Some(GhostCopy {
            rb,
            from: route.region,
            source: src.colliders().to_vec(),
            colliders,
            fixed,
        })
    }

    /// Brings one loose static body's copies in the other regions up to date: one in every
    /// region whose core plus margin its bounds reach.
    fn sync_static(&mut self, body: BodyHandle, only: Option<RegionId>) {
        let route = self.maps.bodies.get(body.index(), body.generation());
        let bounds = route.and_then(|r| {
            let w = self.regions.get(&r.region)?;
            let rb = w.state.bodies.get(raw_body(r.inner))?;
            let mut out: Option<Aabb> = None;
            for c in rb
                .colliders()
                .iter()
                .filter_map(|c| w.state.colliders.get(*c))
            {
                let b = c.shape().compute_aabb(&w.parent_pose(c));
                out = Some(out.map_or(b, |o| o.merged(&b)));
            }
            out.map(|b| (r.region, w.world_pos(b.mins), w.world_pos(b.maxs)))
        });
        let ids: Vec<RegionId> = match only {
            Some(id) => vec![id],
            None => self.regions.keys().copied().collect(),
        };
        for id in ids {
            let reaches = bounds.is_some_and(|(home, min, max)| {
                let (lo, hi) = self.grid.bounds(id);
                let m = SEAM_MARGIN_M;
                home != id
                    && max.0.x >= lo.0.x - m
                    && min.0.x < hi.0.x + m
                    && max.0.z >= lo.0.z - m
                    && min.0.z < hi.0.z + m
            });
            let copy = route
                .filter(|_| reaches)
                .and_then(|r| self.copy_of(r, id, true));
            let Some(w) = self.regions.get_mut(&id) else {
                continue;
            };
            w.remove_ghost(body);
            if let Some(copy) = copy {
                w.insert_ghost(body, copy);
            }
        }
    }

    /// Every change to a loose static body since the last step, and the regions made since.
    fn sync_statics(&mut self) {
        for body in std::mem::take(&mut self.seams.statics) {
            self.sync_static(body, None);
        }
        let made = std::mem::take(&mut self.seams.made);
        if made.is_empty() {
            return;
        }
        let statics: Vec<BodyHandle> = self
            .regions
            .iter()
            .flat_map(|(id, w)| {
                w.state
                    .body_meta
                    .iter()
                    .filter(|(_, m)| m.kind == BodyKind::Static && m.radius > 0.0)
                    .filter_map(|(h, _)| self.maps.handles.body(*id, *h))
            })
            .collect();
        for id in made {
            for body in &statics {
                self.sync_static(*body, Some(id));
            }
        }
    }

    /// The moving bodies near an edge or outside their region's core, in handle order.
    fn find_near(&self, s: &mut SeamScratch, dt: f32, listed: Option<&[BodyHandle]>) {
        s.near.clear();
        let half = self.grid.size_m / 2.0;
        for (id, w) in &self.regions {
            let gravity = w.desc.gravity.length();
            let margin = w.state.params.prediction_distance();
            for (inner, meta) in &w.state.body_meta {
                if meta.kind == BodyKind::Static {
                    continue;
                }
                let Some(rb) = w.state.bodies.get(raw_body(*inner)) else {
                    continue;
                };
                let t = rb.translation();
                let over = f64::from(t.x.abs().max(t.z.abs()));
                let radius = f64::from(meta.radius);
                let mut motion = match meta.kind {
                    BodyKind::Kinematic => (rb.next_position().translation - t).length(),
                    _ => {
                        (rb.linvel().length()
                            + gravity * rb.gravity_scale().abs() * dt
                            + rb.angvel().length() * meta.radius)
                            * dt
                    }
                } + margin;
                // Far from every edge, whatever it does this tick.
                if over + radius.max(SEAM_MARGIN_M) < half
                    && over + radius + f64::from(motion) < half
                {
                    continue;
                }
                let Some(body) = self.maps.handles.body(*id, *inner) else {
                    continue;
                };
                // Unlisted, it is held where it is.
                if meta.kind == BodyKind::Dynamic
                    && listed.is_some_and(|l| l.binary_search(&body).is_err())
                {
                    motion = margin;
                }
                let reach = radius + f64::from(motion);
                let crosses = over + reach >= half;
                s.near.push(Near {
                    body,
                    route: BodyRoute {
                        region: *id,
                        inner: *inner,
                    },
                    kind: meta.kind,
                    at: w.world_pos(t),
                    reach,
                    motion,
                    radius,
                    crosses,
                });
            }
        }
    }

    /// `n`'s collider boxes over the coming tick, in world space: its solid colliders, or for a
    /// subset step every collider, as its proxy search counts them.
    fn boxes(&self, n: &Near, all: bool, out: &mut Vec<WorldBox>) {
        out.clear();
        let Some(w) = self.regions.get(&n.route.region) else {
            return;
        };
        let Some(rb) = w.state.bodies.get(raw_body(n.route.inner)) else {
            return;
        };
        if !rb.is_enabled() {
            return;
        }
        for c in rb
            .colliders()
            .iter()
            .filter_map(|c| w.state.colliders.get(*c))
        {
            if c.is_sensor() && !all {
                continue;
            }
            let b = c
                .shape()
                .compute_aabb(&w.parent_pose(c))
                .loosened(n.motion + c.contact_skin());
            let (lo, hi) = (w.world_pos(b.mins).0, w.world_pos(b.maxs).0);
            out.push(WorldBox {
                lo: [lo.x, lo.y, lo.z],
                hi: [hi.x, hi.y, hi.z],
                layer: CollisionLayer::new(c.user_data as u8).unwrap_or_default(),
            });
        }
    }

    /// Links between bodies of different regions that can meet in the coming tick, both ways
    /// round and sorted. Two bodies each wholly inside its own region's core cannot, so one of
    /// each pair is a crosser.
    fn find_links(&self, s: &mut SeamScratch, matrix: &CollisionMatrix, subset: bool) {
        s.links.clear();
        s.crossers.clear();
        if !s.near.iter().any(|n| n.crosses) {
            return;
        }
        s.near
            .sort_unstable_by(|a, b| (a.at.0.x.total_cmp(&b.at.0.x)).then(a.body.cmp(&b.body)));
        s.crossers.extend(
            s.near
                .iter()
                .enumerate()
                .filter(|(_, n)| n.crosses)
                .map(|(i, _)| i as u32),
        );
        let widest = s.near.iter().map(|n| n.reach).fold(0.0, f64::max);
        let [ours, theirs] = &mut s.boxes;
        for i in &s.crossers {
            let a = &s.near[*i as usize];
            let mut boxed = false;
            let from = s
                .near
                .partition_point(|n| n.at.0.x < a.at.0.x - a.reach - widest);
            for (j, b) in s.near.iter().enumerate().skip(from) {
                if b.at.0.x > a.at.0.x + a.reach + widest {
                    break;
                }
                // Each pair of crossers once.
                let moving = a.kind == BodyKind::Dynamic || b.kind == BodyKind::Dynamic;
                if a.route.region == b.route.region
                    || !moving
                    || (b.crosses && j < *i as usize)
                    || a.at.distance(b.at) > a.reach + b.reach
                {
                    continue;
                }
                if !boxed {
                    self.boxes(a, subset, ours);
                    boxed = true;
                }
                self.boxes(b, subset, theirs);
                let meets = |p: &WorldBox, q: &WorldBox| {
                    (0..3).all(|k| p.lo[k] <= q.hi[k] && q.lo[k] <= p.hi[k])
                        && (subset || matrix.collides(p.layer, q.layer))
                };
                if ours.iter().any(|p| theirs.iter().any(|q| meets(p, q))) {
                    s.links.push((a.body, b.body));
                    s.links.push((b.body, a.body));
                }
            }
        }
        s.links.sort_unstable();
    }

    fn member(&self, body: BodyHandle) -> Option<(Member, BodyRoute)> {
        let route = self.maps.bodies.get(body.index(), body.generation())?;
        let w = self.regions.get(&route.region)?;
        let rb = w.state.bodies.get(raw_body(route.inner))?;
        let at = w.world_pos(rb.translation());
        Some((
            Member {
                body,
                region: route.region,
                home: self.grid.region_of(at),
                at,
                cluster: u32::MAX,
            },
            route,
        ))
    }

    /// Calls `f` for every moving body of `route`'s region that `route`'s body is jointed to,
    /// and with `contacts` every one it shares a contact pair with.
    fn neighbours(
        &self,
        route: BodyRoute,
        contacts: Option<(&CollisionMatrix, bool)>,
        mut f: impl FnMut(BodyHandle),
    ) {
        let Some(w) = self.regions.get(&route.region) else {
            return;
        };
        let st = &w.state;
        let raw = raw_body(route.inner);
        let Some(rb) = st.bodies.get(raw) else {
            return;
        };
        let mut consider = |other: rp::RigidBodyHandle, contact: bool| {
            let h = body_handle(other);
            if other == raw {
                return;
            }
            // A ghost is not in the metadata; a static body links nothing.
            let ok = st.body_meta.get(&h).is_some_and(|m| match m.kind {
                BodyKind::Dynamic => true,
                BodyKind::Kinematic => !contact || rb.is_dynamic(),
                BodyKind::Static => false,
            });
            if ok && let Some(engine) = self.maps.handles.body(route.region, h) {
                f(engine);
            }
        };
        for (a, b, _, _) in st.impulse_joints.attached_joints(raw) {
            consider(if a == raw { b } else { a }, false);
        }
        let Some((matrix, any_layer)) = contacts.filter(|_| rb.is_enabled()) else {
            return;
        };
        let layer = |c: &rp::Collider| CollisionLayer::new(c.user_data as u8).unwrap_or_default();
        for own in rb.colliders() {
            let Some(c) = st.colliders.get(*own) else {
                continue;
            };
            for pair in st.narrow_phase.contact_pairs_with(*own) {
                let other = if pair.collider1 == *own {
                    pair.collider2
                } else {
                    pair.collider1
                };
                let Some(o) = st.colliders.get(other) else {
                    continue;
                };
                if (any_layer || matrix.collides(layer(c), layer(o)))
                    && let Some(parent) = o.parent()
                {
                    consider(parent, true);
                }
            }
        }
    }

    /// Decides every body's region for the coming step: fills `moves` in handle order, and for a
    /// subset step the members of groups that move or are split.
    fn find_moves(&mut self, s: &mut SeamScratch, matrix: &CollisionMatrix, subset: bool) {
        s.moves.clear();
        s.forced.clear();
        (self.seams.groups, self.seams.splits) = (0, 0);
        s.epoch = s.epoch.wrapping_add(1);
        if s.epoch == 0 {
            s.mark.iter_mut().for_each(|m| *m = 0);
            s.epoch = 1;
        }
        for i in 0..s.crossers.len() {
            let seed = s.near[s.crossers[i] as usize].body;
            let Some((m, _)) = self.member(seed) else {
                continue;
            };
            let first = s.links.partition_point(|l| l.0 < seed);
            let linked = s.links.get(first).is_some_and(|l| l.0 == seed);
            if m.home == m.region && !linked {
                continue;
            }
            self.find_group(s, seed, matrix, subset);
            if !s.group.is_empty() {
                self.place_group(s, subset);
            }
        }
        s.moves.sort_unstable();
        s.forced.sort_unstable();
    }

    /// Every body reached from `seed` through links, contact pairs and joints, into `s.group`;
    /// nothing if the group was found before or nothing in it moves.
    fn find_group(
        &self,
        s: &mut SeamScratch,
        seed: BodyHandle,
        matrix: &CollisionMatrix,
        subset: bool,
    ) {
        let SeamScratch {
            links,
            mark,
            epoch,
            group,
            ..
        } = s;
        group.clear();
        let mut reach = |group: &mut Vec<Member>, body: BodyHandle| {
            let i = body.index() as usize;
            if mark.len() <= i {
                mark.resize(i + 1, 0);
            }
            if mark[i] != *epoch
                && let Some((m, _)) = self.member(body)
            {
                mark[i] = *epoch;
                group.push(m);
            }
        };
        reach(group, seed);
        let (mut next, mut active, mut dynamic) = (0, false, false);
        while let Some(m) = group.get(next).copied() {
            next += 1;
            let Some(route) = self.maps.bodies.get(m.body.index(), m.body.generation()) else {
                continue;
            };
            let w = &self.regions[&route.region];
            let kind = w.state.body_meta.get(&route.inner).map(|b| b.kind);
            dynamic |= kind == Some(BodyKind::Dynamic);
            active |= kind.is_some_and(|k| w.is_active(route.inner, k));
            self.neighbours(route, Some((matrix, subset)), |b| reach(group, b));
            let from = links.partition_point(|l| l.0 < m.body);
            for l in links[from..].iter().take_while(|l| l.0 == m.body) {
                reach(group, l.1);
            }
        }
        // A sleeping group stays as it is: nothing would be simulated differently.
        if dynamic && !active {
            group.clear();
        }
    }

    /// Picks the region for the group in `s.group` and lists its members that are elsewhere.
    fn place_group(&mut self, s: &mut SeamScratch, subset: bool) {
        let SeamScratch {
            group,
            moves,
            forced,
            ..
        } = s;
        group.sort_unstable_by_key(|m| m.body);
        let low = group[0];
        let before = moves.len();
        let mut split = false;
        if group.iter().all(|m| m.home == low.home) {
            moves.extend(group.iter().map(|m| (m.body, low.home)));
        } else {
            self.seams.groups += 1;
            let fits = |r: RegionId| group.iter().all(|m| self.grid.within_margin(r, m.at));
            let owner = [low.region, low.home].into_iter().find(|r| fits(*r));
            if let Some(owner) = owner {
                moves.extend(group.iter().map(|m| (m.body, owner)));
            } else {
                split = self.split_group(group, moves);
                self.seams.splits += u32::from(split);
            }
        }
        // Only the members that are somewhere else move.
        let mut at = before;
        for i in before..moves.len() {
            let (body, to) = moves[i];
            let from = group
                .binary_search_by_key(&body, |m| m.body)
                .map(|j| group[j].region);
            if from != Ok(to) {
                moves[at] = (body, to);
                at += 1;
            }
        }
        moves.truncate(at);
        if subset && (split || at > before) {
            forced.extend(group.iter().map(|m| m.body));
        }
    }

    /// Cuts a group too large for one region at the edges: each body goes to the region holding
    /// its centre, and bodies joined together stay together, in the region holding the centre of
    /// the one with the lowest handle. Whether that cut anything.
    fn split_group(&self, group: &mut [Member], moves: &mut Vec<(BodyHandle, RegionId)>) -> bool {
        let mut queue = Vec::new();
        for i in 0..group.len() {
            if group[i].cluster != u32::MAX {
                continue;
            }
            group[i].cluster = i as u32;
            queue.push(group[i].body);
            while let Some(b) = queue.pop() {
                let Some(route) = self.maps.bodies.get(b.index(), b.generation()) else {
                    continue;
                };
                self.neighbours(route, None, |other| {
                    if let Ok(j) = group.binary_search_by_key(&other, |m| m.body)
                        && group[j].cluster == u32::MAX
                    {
                        group[j].cluster = i as u32;
                        queue.push(other);
                    }
                });
            }
        }
        let to = |m: &Member| group[m.cluster as usize].home;
        moves.extend(group.iter().map(|m| (m.body, to(m))));
        group.iter().any(|m| to(m) != to(&group[0]))
    }

    /// Brings the ghosts of every region that will step up to date with their bodies, in region
    /// order and then handle order. A copy stays in place while its body stays near, and only
    /// its pose and velocity are written.
    fn sync_ghosts(&mut self, s: &mut SeamScratch, listed: Option<&[BodyHandle]>) {
        s.wanted.clear();
        for n in &s.near {
            let Some(route) = self.maps.bodies.get(n.body.index(), n.body.generation()) else {
                continue;
            };
            let enabled = self.regions[&route.region]
                .state
                .bodies
                .get(raw_body(route.inner))
                .is_some_and(|rb| rb.is_enabled() && !rb.colliders().is_empty());
            if !enabled {
                continue;
            }
            let m = n.radius.max(SEAM_MARGIN_M);
            let home = self.grid.region_of(n.at);
            for dx in -1..=1 {
                for dz in -1..=1 {
                    let to = RegionId {
                        x: home.x.saturating_add(dx),
                        z: home.z.saturating_add(dz),
                    };
                    let (lo, hi) = self.grid.bounds(to);
                    let p = n.at.0;
                    let near = p.x >= lo.0.x - m
                        && p.x < hi.0.x + m
                        && p.z >= lo.0.z - m
                        && p.z < hi.0.z + m;
                    if to != route.region
                        && near
                        && self.regions.get(&to).is_some_and(|w| w.stepping)
                    {
                        s.wanted.push(GhostPose {
                            to,
                            body: n.body,
                            route,
                            held_still: n.kind == BodyKind::Dynamic
                                && listed.is_some_and(|l| l.binary_search(&n.body).is_err()),
                        });
                    }
                }
            }
        }
        s.wanted.sort_unstable_by_key(|w| (w.to, w.body));
        s.wanted.dedup_by_key(|w| (w.to, w.body));
        self.seams.ghosts = s.wanted.len() as u32;
        for (id, w) in self.regions.iter_mut().filter(|(_, w)| w.stepping) {
            let wanted = |b: &BodyHandle| {
                s.wanted
                    .binary_search_by_key(&(*id, *b), |w| (w.to, w.body))
                    .is_ok()
            };
            let gone: Vec<BodyHandle> = w
                .state
                .seam
                .ghosts
                .iter()
                .filter(|(b, g)| !g.fixed && !wanted(b))
                .map(|(b, _)| *b)
                .collect();
            for b in gone {
                w.remove_ghost(b);
            }
        }
        for want in &s.wanted {
            self.sync_ghost(want);
        }
    }

    fn sync_ghost(&mut self, want: &GhostPose) {
        let GhostPose {
            to, body, route, ..
        } = *want;
        let source = &self.regions[&route.region];
        let Some(rb) = source.state.bodies.get(raw_body(route.inner)) else {
            return;
        };
        let (a, b) = (self.grid.origin(route.region), self.grid.origin(to));
        let now = rebase_pose(a, b, rb.position());
        let next = rebase_pose(a, b, rb.next_position());
        let (lin, ang) = if want.held_still {
            (Vector::ZERO, Vector::ZERO)
        } else {
            (rb.linvel(), rb.angvel())
        };
        let same = self.regions[&to]
            .state
            .seam
            .ghosts
            .get(&body)
            .is_some_and(|g| g.from == route.region && g.source == rb.colliders());
        if !same {
            let copy = self.copy_of(route, to, false);
            let Some(w) = self.regions.get_mut(&to) else {
                return;
            };
            w.remove_ghost(body);
            if let Some(copy) = copy {
                w.insert_ghost(body, copy);
            }
        }
        let Some(w) = self.regions.get_mut(&to) else {
            return;
        };
        let st = &mut w.state;
        let Some(ghost) = st
            .seam
            .ghosts
            .get(&body)
            .and_then(|g| st.bodies.get_mut(g.raw))
        else {
            return;
        };
        // Each setter leaves a value that is already set alone, so a still body's copy does
        // not wake what lies beside it.
        if *ghost.position() != now {
            ghost.set_position(now, true);
        }
        if ghost.body_type() == rp::RigidBodyType::KinematicPositionBased {
            ghost.set_next_kinematic_position(next);
        } else {
            ghost.set_linvel(lin, true);
            ghost.set_angvel(ang, true);
        }
    }

    /// The engine's handle of a region collider, its own or a ghost's. `None` for a static
    /// batch's part, which raises no events.
    fn engine_collider(&self, region: RegionId, inner: ColliderHandle) -> Option<ColliderHandle> {
        let w = self.regions.get(&region)?;
        match w.state.seam.ghost_colliders.get(&inner) {
            Some(h) => Some(*h),
            None => self.maps.handles.collider(region, inner),
        }
    }

    fn collider_route(&self, c: ColliderHandle) -> Option<ColliderRoute> {
        self.maps.colliders.get(c.index(), c.generation())
    }

    fn side(&self, c: ColliderHandle) -> Option<Side> {
        let route = self.collider_route(c)?;
        let m = self
            .regions
            .get(&route.region)?
            .state
            .collider_meta
            .get(&route.inner)?;
        Some(Side {
            body: route.body,
            entity: m.entity,
            sensor: m.sensor,
            material: m.material,
        })
    }

    /// Whether the pair touches now, in any region that has both: their own, or one of theirs
    /// with the other's ghost, if it stepped.
    fn touches(&self, pair: Pair) -> bool {
        let (Some(a), Some(b)) = (self.collider_route(pair.0), self.collider_route(pair.1)) else {
            return false;
        };
        let in_region = |here: ColliderRoute, there: ColliderRoute, other: ColliderHandle| {
            let Some(w) = self.regions.get(&here.region) else {
                return false;
            };
            let c1 = raw_collider(here.inner);
            let c2 = if there.region == here.region {
                Some(raw_collider(there.inner))
            } else {
                w.state
                    .seam
                    .ghosts
                    .get(&there.body)
                    .filter(|_| w.stepping)
                    .and_then(|g| g.colliders.iter().find(|(_, e)| *e == other))
                    .map(|(c, _)| *c)
            };
            let np = &w.state.narrow_phase;
            c2.is_some_and(|c2| {
                np.contact_pair(c1, c2)
                    .is_some_and(|p| p.has_any_active_contact())
                    || np.intersection_pair(c1, c2) == Some(true)
            })
        };
        in_region(a, b, pair.1) || in_region(b, a, pair.0)
    }

    /// Queues every reported pair of one of these colliders (sorted) for a look after the next
    /// step.
    pub(super) fn check_pairs_of(&mut self, colliders: &[ColliderHandle]) {
        let has = |c: &ColliderHandle| colliders.binary_search(c).is_ok();
        self.seams.check.extend(
            self.seams
                .touching
                .keys()
                .filter(|(a, b)| has(a) || has(b))
                .copied(),
        );
    }

    /// The pairs `body` is in name `to` where they named `from`.
    pub(super) fn rebind_pairs(&mut self, body: BodyHandle, from: Entity, to: Entity) {
        for sides in self.seams.touching.values_mut() {
            for s in sides.iter_mut() {
                if s.body == body && s.entity == Some(from) {
                    s.entity = Some(to);
                }
            }
        }
    }

    /// Turns the stepped regions' contact events into the world's, in region order: a pair
    /// begins when a region first sees it, whichever region that is, and ends when no region
    /// has it touching any more. With `only`, only pairs with a listed body are reported, as
    /// [`PhysicsWorld::step_subset`] does, and the rest are remembered.
    fn merge_contacts(
        &mut self,
        threshold: f32,
        only: Option<&[BodyHandle]>,
        out: &mut Vec<CollisionEvent>,
    ) {
        let listed =
            |s: &[Side; 2]| only.is_none_or(|l| s.iter().any(|s| l.binary_search(&s.body).is_ok()));
        let report = |sides: &[Side; 2], begins: bool, out: &mut Vec<CollisionEvent>| {
            let (Some(e1), Some(e2)) = (sides[0].entity, sides[1].entity) else {
                return;
            };
            if !listed(sides) {
                return;
            }
            out.push(if sides[0].sensor || sides[1].sensor {
                let (sensor, other) = if sides[0].sensor { (e1, e2) } else { (e2, e1) };
                if begins {
                    CollisionEvent::TriggerEnter { sensor, other }
                } else {
                    CollisionEvent::TriggerExit { sensor, other }
                }
            } else {
                let (a, b) = if e1.to_bits() <= e2.to_bits() {
                    (e1, e2)
                } else {
                    (e2, e1)
                };
                if begins {
                    CollisionEvent::ContactBegin { a, b }
                } else {
                    CollisionEvent::ContactEnd { a, b }
                }
            });
        };
        let ids: Vec<RegionId> = self
            .regions
            .iter()
            .filter(|(_, w)| w.stepping)
            .map(|(id, _)| *id)
            .collect();
        let mut impacts = BTreeSet::new();
        for id in ids {
            let Some(raw) = self
                .regions
                .get_mut(&id)
                .and_then(|w| w.region_events.as_mut())
                .map(|r| std::mem::take(&mut **r))
            else {
                continue;
            };
            for (a, b, started) in &raw.collisions {
                let (Some(a), Some(b)) =
                    (self.engine_collider(id, *a), self.engine_collider(id, *b))
                else {
                    continue;
                };
                let (a, b) = pair_of(a, b);
                let pair = (a, b);
                if !started {
                    self.seams.check.push(pair);
                    continue;
                }
                let (Some(sa), Some(sb)) = (self.side(a), self.side(b)) else {
                    continue;
                };
                if let std::collections::btree_map::Entry::Vacant(e) =
                    self.seams.touching.entry(pair)
                {
                    let sides = [sa, sb];
                    e.insert(sides);
                    report(&sides, true, out);
                }
            }
            for f in &raw.forces {
                if f.impulse < threshold {
                    continue;
                }
                let (Some(a), Some(b)) = (
                    self.engine_collider(id, collider_handle(f.c1)),
                    self.engine_collider(id, collider_handle(f.c2)),
                ) else {
                    continue;
                };
                // The lower handle first, as in a world without regions, whatever order this
                // region's own handles are in.
                let normal = if a < b { m3(f.normal) } else { -m3(f.normal) };
                let (a, b) = pair_of(a, b);
                let (Some(sa), Some(sb)) = (self.side(a), self.side(b)) else {
                    continue;
                };
                let pair = (a, b);
                if !listed(&[sa, sb]) {
                    continue;
                }
                impacts.insert(pair);
                if self.seams.impacts.contains(&pair) {
                    continue;
                }
                let (Some(e1), Some(e2)) = (sa.entity, sb.entity) else {
                    continue;
                };
                out.push(CollisionEvent::Impact {
                    a: e1,
                    b: e2,
                    point: self.grid.origin(id).offset(m3(f.point)),
                    normal,
                    impulse: f.impulse,
                    material_a: sa.material,
                    material_b: sb.material,
                });
            }
            // The buffers go back for the next step.
            if let Some(r) = self
                .regions
                .get_mut(&id)
                .and_then(|w| w.region_events.as_mut())
            {
                **r = raw;
            }
        }
        if let Some(l) = only {
            // An unlisted pair keeps its place, as it does without a grid.
            let unlisted = |c: &ColliderHandle| {
                self.collider_route(*c)
                    .is_none_or(|r| l.binary_search(&r.body).is_err())
            };
            impacts.extend(
                self.seams
                    .impacts
                    .iter()
                    .filter(|(a, b)| unlisted(a) && unlisted(b))
                    .copied(),
            );
        }
        self.seams.impacts = impacts;
        let mut check = std::mem::take(&mut self.seams.check);
        check.sort_unstable();
        check.dedup();
        for pair in check.drain(..) {
            if self.seams.touching.contains_key(&pair)
                && !self.touches(pair)
                && let Some(sides) = self.seams.touching.remove(&pair)
            {
                report(&sides, false, out);
            }
        }
        self.seams.check = check;
    }

    /// Forgets the joints that broke in the last step.
    fn forget_broken_joints(&mut self) {
        let live: usize = self
            .regions
            .values()
            .map(|w| w.state.joint_meta.len())
            .sum();
        if live == self.maps.joints.len() {
            return;
        }
        let gone: Vec<(u32, u32)> = self
            .maps
            .joints
            .iter()
            .filter(|(_, _, j)| {
                !self
                    .regions
                    .get(&j.region)
                    .is_some_and(|w| w.state.joint_meta.contains_key(&j.inner))
            })
            .map(|(i, g, _)| (i, g))
            .collect();
        for (i, g) in gone {
            self.maps.joints.remove(i, g);
        }
    }

    /// Every body joined to `body`, directly or through others, with it: in handle order.
    pub(super) fn joined_to(&self, body: BodyHandle) -> Vec<BodyHandle> {
        let mut out = vec![body];
        let mut next = 0;
        while let Some(b) = out.get(next).copied() {
            next += 1;
            if let Some(route) = self.maps.bodies.get(b.index(), b.generation()) {
                self.neighbours(route, None, |o| {
                    if !out.contains(&o) {
                        out.push(o);
                    }
                });
            }
        }
        out.sort_unstable();
        out
    }
}

/// The grid world's side.
impl PhysicsWorld {
    /// Moves bodies to other regions, in the order given, which must be handle order, with their
    /// colliders and joints. Bodies joined together must be given together. Handles, velocities,
    /// forces, the sleep flag and the hold state stay; the contact cache does not come along.
    /// Each recorded collider goes on in the new region's buffer from the newest
    /// slot, so a view across the move interpolates.
    pub(super) fn transfer(&mut self, moves: &[(BodyHandle, RegionId)]) {
        if moves.is_empty() {
            return;
        }
        let tick = self.state.tick;
        let desc = &self.desc;
        let g = self.grid.as_deref_mut().expect("grid world");
        let moved = |b: BodyHandle| moves.binary_search_by_key(&b, |m| m.0).is_ok();
        let joints: Vec<(u32, u32, TakenJoint)> = g
            .maps
            .joints
            .iter()
            .filter(|(_, _, j)| moved(j.a) || j.b.is_some_and(moved))
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|(i, gn, j)| {
                Some((i, gn, g.regions.get_mut(&j.region)?.take_joint(j.inner)?))
            })
            .collect();
        let mut colliders = Vec::new();
        for (body, to) in moves {
            let Some(route) = g.maps.bodies.get(body.index(), body.generation()) else {
                continue;
            };
            if route.region == *to {
                continue;
            }
            g.ensure_region(desc, *to, tick);
            let from = g.grid.origin(route.region);
            let Some(taken) = g.region_mut(route.region).take_body(route.inner) else {
                continue;
            };
            let (inner, made) = g.region_mut(*to).put_body(taken, from);
            let handles = Arc::make_mut(&mut g.maps.handles);
            handles.retire_body(*body, tick);
            handles.add_body(*to, inner, *body);
            if let Some(r) = g.maps.bodies.get_mut(body.index(), body.generation()) {
                *r = BodyRoute { region: *to, inner };
            }
            for (old, new) in made {
                let Some(h) = handles.collider(route.region, old) else {
                    continue;
                };
                handles.retire_collider(h, tick);
                handles.add_collider(*to, new, h);
                if let Some(r) = g.maps.colliders.get_mut(h.index(), h.generation()) {
                    r.region = *to;
                    r.inner = new;
                }
                colliders.push(h);
            }
            g.seams.transfers += 1;
        }
        for (i, gn, taken) in joints {
            let Some(j) = g.maps.joints.get(i, gn) else {
                continue;
            };
            let a = g.maps.bodies.get(j.a.index(), j.a.generation());
            let b = j.b.map(|b| g.maps.bodies.get(b.index(), b.generation()));
            let (Some(a), b) = (a, b.flatten()) else {
                continue;
            };
            assert!(
                b.is_none_or(|b| b.region == a.region),
                "joined bodies move together"
            );
            let inner = g
                .region_mut(a.region)
                .put_joint(taken, a.inner, b.map(|b| b.inner))
                .expect("a region has room for its anchor");
            if let Some(r) = g.maps.joints.get_mut(i, gn) {
                r.region = a.region;
                r.inner = inner;
            }
        }
        colliders.sort_unstable();
        g.check_pairs_of(&colliders);
    }

    /// The start of a step: groups, transfers, which regions step, and ghosts (the module
    /// documentation's three parts). `listed` for a subset step.
    pub(super) fn settle_seams(&mut self, dt: f32, listed: Option<&[BodyHandle]>) {
        let matrix = self.desc.matrix.clone();
        let g = self.grid.as_deref_mut().expect("grid world");
        let mut s = std::mem::take(&mut g.scratch);
        g.find_near(&mut s, dt, listed);
        g.find_links(&mut s, &matrix, listed.is_some());
        g.find_moves(&mut s, &matrix, listed.is_some());
        self.transfer(&s.moves);
        let g = self.grid.as_deref_mut().expect("grid world");
        g.sync_statics();
        for w in g.regions.values_mut() {
            w.subset.here.clear();
            w.subset.forced.clear();
        }
        for (list, forced) in [(listed.unwrap_or(&[]), false), (s.forced.as_slice(), true)] {
            for b in list {
                if let Some(r) = g.maps.bodies.get(b.index(), b.generation()) {
                    let w = g.region_mut(r.region);
                    if !forced {
                        w.subset.here.push(r.inner);
                    } else if w.state.body_meta.get(&r.inner).map(|m| m.kind)
                        == Some(BodyKind::Dynamic)
                    {
                        w.subset.forced.push(r.inner);
                    }
                }
            }
        }
        for w in g.regions.values_mut() {
            w.stepping = w.wants_step() || !w.subset.here.is_empty();
        }
        g.sync_ghosts(&mut s, listed);
        g.scratch = s;
    }

    /// The end of a step: the tick, the merged events in the world's order, and the regions left
    /// empty. A region a body has left stays while a rewound view may still find it there.
    pub(super) fn finish_grid_step(&mut self, listed: Option<&[BodyHandle]>) {
        self.state.tick += 1;
        self.hold_requests.clear();
        let mut events = std::mem::take(&mut self.events);
        events.clear();
        let threshold = self.desc.impact_impulse_threshold;
        let window = u64::from(self.desc.rewind_ticks);
        let tick = self.state.tick;
        let g = self.grid.as_deref_mut().expect("grid world");
        g.active = g.regions.values().filter(|w| w.stepping).count() as u32;
        g.merge_contacts(threshold, listed, &mut events);
        for w in g.regions.values() {
            events.extend_from_slice(w.events());
        }
        // Stable: events with one key keep their region order.
        events.sort_by_key(CollisionEvent::sort_key);
        g.forget_broken_joints();
        let empty: Vec<RegionId> = g
            .regions
            .iter()
            .filter(|(_, w)| {
                w.state.body_meta.is_empty()
                    && w.state.batches.is_empty()
                    && w.state.seam.left_at.is_none_or(|t| t + window < tick)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in empty {
            if let Some(mut w) = g.regions.remove(&id) {
                self.geometry_changes.append(&mut w.geometry_changes);
                // A dropped region's buffer stays for its window: its past bodies and removed
                // cover are still in rewound views.
                if let (Some(buf), Some(sub)) = (self.rewind.as_mut(), w.rewind.take()) {
                    buf.keep_dropped_region(id, sub);
                }
            }
        }
        self.events = events;
        self.invalidate(false);
    }

    /// [`PhysicsWorld::step_subset`] on a grid world: groups and transfers first, as in a step,
    /// so what a listed body can reach is in its region; then each region's own subset step.
    pub(super) fn grid_step_subset(
        &mut self,
        jobs: &JobSystem,
        dt: f64,
        bodies: &[BodyHandle],
    ) -> Result<(), PhysicsError> {
        let g = self.grid.as_deref().expect("grid world");
        let mut listed = bodies.to_vec();
        listed.sort_unstable();
        listed.dedup();
        for h in &listed {
            let (w, inner) = g.body(*h).ok_or(PhysicsError::StaleHandle(h.to_bits()))?;
            let kind = w.body_kind(inner);
            if kind != Some(BodyKind::Dynamic) {
                return Err(PhysicsError::InvalidValue(format!(
                    "body {:#x} is {kind:?}; step_subset steps dynamic bodies",
                    h.to_bits(),
                )));
            }
        }
        self.settle_seams(self.tick_dt(dt), Some(&listed));
        let g = self.grid.as_deref_mut().expect("grid world");
        let mut stepping: Vec<&mut PhysicsWorld> = Vec::with_capacity(g.regions.len());
        for w in g.regions.values_mut() {
            if w.stepping {
                stepping.push(w);
            } else {
                w.skip_step(false);
            }
        }
        jobs.parallel_chunks_mut(&mut stepping, 1, |_, part| {
            for w in part.iter_mut() {
                let here = std::mem::take(&mut w.subset.here);
                let stepped = w.step_subset(jobs, dt, &here);
                debug_assert!(stepped.is_ok(), "{stepped:?}");
                w.subset.here = here;
            }
        });
        drop(stepping);
        self.finish_grid_step(Some(&listed));
        Ok(())
    }
}
