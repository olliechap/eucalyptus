//! Bodies across region edges (PHYS-06e): which region simulates each body, moving bodies
//! between regions, and ghosts.
//!
//! All of it runs once at the start of a step, on the calling thread, in engine handle order, so
//! nothing depends on job timing or on the worker count:
//!
//! 1. **Groups.** Dynamic bodies in different regions whose solid colliders' boxes, swept over the coming
//!    tick, overlap are linked, and so are bodies of one region that share a contact pair or a
//!    joint. A group reached from a link across regions, or from a body outside its region's
//!    core, is simulated in one region: the one that holds every member's centre, or else the
//!    first whose core and margin fit them all of the region the member with the lowest handle
//!    is in, that member's home and each other member's home ([`PhysicsWorld::settle_seams`]).
//!    When none fits, it is in the one that holds most of it now, or once that is a margin further
//!    from holding it than the best of their homes, in that home (PHYS-53). Only a group that reaches further than a
//!    region's frame does, about 7 km, is split at the edges. A kinematic body joins a group by a joint only, and a
//!    static body never: it stays in its region whatever is joined to it.
//! 2. **Transfers.** Members in another region move there with their colliders and joints
//!    ([`PhysicsWorld::transfer`]). The pose is re-based once, through `f64`.
//! 3. **Ghosts.** Each region that will step gets kinematic copies of its neighbours' dynamic
//!    bodies near the edge, detected but never solved, solid copies of their kinematic bodies
//!    wherever its own bodies can meet them, and solid copies of the loose static bodies that
//!    reach into it, as a static batch already has, or that a joint in it holds on to. Where a
//!    region's bodies are past its margin it has copies of the loose statics and batches there too
//!    ([`Far`]).
//!
//! Because a pair is linked before the step in which its bodies can meet, both are in one region
//! when they do; a contact is solved by exactly one region. After the step the regions' contact
//! events are merged against the pairs already reported, so a body that changes region raises no
//! end and no second beginning for a contact it keeps.

pub(super) mod kept;

use super::grid::{route_of, BodyRoute, ColliderRoute, Grid, JointRoute};
use super::*;
use crate::region::SEAM_MARGIN_M;

/// Set in the user data of a ghost's colliders, above the layer's byte.
pub(super) const GHOST: u128 = 1 << 8;
/// Set beside [`GHOST`] for a kinematic body's ghost, whose contacts are solved.
pub(super) const SOLID: u128 = 1 << 9;
/// Set in the user data of a dynamic body's ghost while the body sleeps. A ghost has no entity there.
pub(super) const SLEEPS: u128 = 1;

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
    /// The colliders of dynamic bodies' copies that this step takes away because nothing here can come near them.
    pub(super) parted: Vec<rp::ColliderHandle>,
    /// The last tick a body moved from here to another region.
    pub(super) left_at: Option<u64>,
}

impl RegionSeam {
    /// The backend's handles of the kinematic bodies' copies, each with whether it was made for
    /// the coming step.
    pub(super) fn solid_ghosts(&self) -> impl Iterator<Item = (BodyHandle, bool)> + '_ {
        self.ghosts
            .values()
            .filter(|g| g.of == BodyKind::Kinematic)
            .map(|g| (body_handle(g.raw), g.new))
    }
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
    /// What it is a copy of. A static body's is solid, and kept until that body changes; a
    /// kinematic body's is solid; a dynamic body's is only detected.
    of: BodyKind,
    /// Made since the last step.
    new: bool,
}

/// A region's contact events of one step, in its backend's handles.
#[derive(Default)]
pub(super) struct RawEvents {
    collisions: Vec<(ColliderHandle, ColliderHandle, bool)>,
    forces: Vec<RawForce>,
}

impl RawEvents {
    /// Empties the collector.
    pub(super) fn take(&mut self, collector: &mut Collector) {
        self.collisions.clear();
        self.forces.clear();
        let collisions = collector.collisions.get_mut();
        for e in collisions.unwrap_or_else(PoisonError::into_inner).drain(..) {
            let (a, b, started) = match e {
                rp::CollisionEvent::Started(a, b, _) => (a, b, true),
                rp::CollisionEvent::Stopped(a, b, _) => (a, b, false),
            };
            self.collisions
                .push((collider_handle(a), collider_handle(b), started));
        }
        let forces = collector.forces.get_mut();
        self.forces
            .append(forces.unwrap_or_else(PoisonError::into_inner));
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

/// The pairs in touch, found by either collider.
#[derive(Clone, Default)]
struct Touching {
    pairs: BTreeMap<Pair, [Side; 2]>,
    /// The same pairs with the higher handle first.
    turned: BTreeSet<Pair>,
}

impl Touching {
    /// Whether the pair is new.
    fn insert(&mut self, pair: Pair, sides: [Side; 2]) -> bool {
        let new = self.turned.insert((pair.1, pair.0));
        if new {
            self.pairs.insert(pair, sides);
        }
        new
    }

    fn remove(&mut self, pair: Pair) -> Option<[Side; 2]> {
        self.turned.remove(&(pair.1, pair.0));
        self.pairs.remove(&pair)
    }

    fn of(&self, c: ColliderHandle) -> impl Iterator<Item = Pair> + '_ {
        let ends = (
            (c, ColliderHandle::new(0, 0)),
            (c, ColliderHandle::new(u32::MAX, u32::MAX)),
        );
        let first = self.pairs.range(ends.0..=ends.1).map(|(p, _)| *p);
        let second = self.turned.range(ends.0..=ends.1).map(|(b, a)| (*a, *b));
        first.chain(second)
    }
}

/// What a grid world keeps between steps for the seams. A full snapshot copies it.
#[derive(Clone, Default)]
pub(super) struct SeamState {
    /// Every pair whose beginning was seen and whose end was not, with its sides.
    touching: Touching,
    /// Pairs to look at after the next step: the end of a contact may have gone unseen, since a
    /// collider moved to another region or was removed.
    check: Vec<Pair>,
    /// Pairs over the impact threshold in the last step, sorted.
    impacts: Vec<Pair>,
    /// Loose static bodies whose copies in other regions may be out of date.
    pub(super) statics: BTreeSet<BodyHandle>,
    /// Regions made since the last step, which have no copies of static bodies yet.
    pub(super) made: BTreeSet<RegionId>,
    /// Where each region's bodies are past its margin, if any are.
    pub(super) far: BTreeMap<RegionId, Far>,
    pub(super) transfers: u64,
    pub(super) groups: u32,
    pub(super) splits: u32,
    pub(super) ghosts: u32,
}

/// The squares, [`FAR_CELL_M`] wide, that one region's dynamic bodies reach past its margin, each
/// with the last tick one did. What is static there is copied into the region as well.
#[derive(Clone, Default)]
pub(super) struct Far(BTreeMap<(i32, i32), u64>);

/// `p`'s x and z.
fn flat(p: WorldPos) -> [f64; 2] {
    [p.0.x, p.0.z]
}

const FAR_CELL_M: f64 = 64.0;

/// What a body's bounds may be wider by than its farthest point, for rounding.
const WIDER_M: f64 = 0.01;

/// The farthest on x and z that a group too large for the margin may reach from its region's
/// origin. The rest of [`WorldPos::MAX_LOCAL_RANGE`] is for its height.
const FAR_LIMIT_M: f64 = 3_500.0;

impl Far {
    /// The columns and rows between two points, each its x and z.
    fn cells(min: [f64; 2], max: [f64; 2]) -> [std::ops::RangeInclusive<i32>; 2] {
        let cell = |v: f64| (v / FAR_CELL_M).floor() as i32;
        [0, 1].map(|k| cell(min[k])..=cell(max[k]))
    }

    pub(super) fn len(&self) -> u32 {
        self.0.len() as u32
    }

    /// Whether these bounds touch any of it.
    pub(super) fn touches(&self, min: WorldPos, max: WorldPos) -> bool {
        self.meets(flat(min), flat(max))
    }

    fn meets(&self, min: [f64; 2], max: [f64; 2]) -> bool {
        let [x, z] = Self::cells(min, max);
        self.0
            .keys()
            .any(|(cx, cz)| x.contains(cx) && z.contains(cz))
    }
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
    /// Whether it has a sensor.
    has_sensor: bool,
    /// Whether it is swept against what is loose too, as fast as it is.
    is_bullet: bool,
    /// Whether any of it can be outside its region's core this tick.
    crosses: bool,
    /// Whether it is awake, or a kinematic body on its way.
    active: bool,
    /// Its cell on x, z and y when links are looked for, wider than any two bodies' reach.
    cell: Cell,
}

type Cell = (i64, i64, i64);

/// Where in the bodies sorted by their cells those in a body's own cell and beside it are: nine columns of three cells. For one
/// body after another in that order, so that each end only ever goes on.
#[derive(Default)]
struct Beside([std::ops::Range<usize>; 9]);

impl Beside {
    fn go(&mut self, near: &[Near], (x, z, y): Cell) -> &[std::ops::Range<usize>; 9] {
        for (i, range) in (0..).zip(&mut self.0) {
            let (x, z) = (x + i / 3 - 1, z + i % 3 - 1);
            let is_before = |at: usize, cell| near.get(at).is_some_and(|n| n.cell < cell);
            while is_before(range.start, (x, z, y - 1)) {
                range.start += 1;
            }
            range.end = range.end.max(range.start);
            while is_before(range.end, (x, z, y + 2)) {
                range.end += 1;
            }
        }
        &self.0
    }
}

/// Where a body of [`SeamScratch::near`] is once all have gone where they go.
struct Now {
    /// `None` for one that is not dynamic.
    region: Option<RegionId>,
    /// The place of the next that is not in the same region.
    until: u32,
}

/// Buffers reused from step to step.
#[derive(Default)]
pub(super) struct SeamScratch {
    near: Vec<Near>,
    /// The least way from a dynamic body that is far from every edge to the edge of its region.
    gap: f64,
    /// The squares under bodies that reach far into another region, sorted.
    reached: Vec<(i32, i32)>,
    /// Every kinematic body, near an edge or not, for its copies.
    movers: Vec<Near>,
    /// How far each region's own dynamic bodies can reach past its core this tick, for the
    /// regions where any can.
    overhang: BTreeMap<RegionId, f64>,
    /// Bodies that go to another region from far inside theirs.
    deep: Vec<BodyHandle>,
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
    /// The copies to take away, each with the region that it is in and whether its body is still within the margin of that.
    gone: Vec<(RegionId, BodyHandle, bool)>,
    /// By the place in `near`.
    now: Vec<Now>,
    /// The places in `near` of those that are swept against what is loose, and of those with a sensor while there are any such.
    bullets: Vec<u32>,
    sensors: Vec<u32>,
    /// What the rounds of one tick ask again and again.
    asked: Asked,
}

/// What does not change while the groups of one tick are looked for, kept from the first round that asked.
#[derive(Default)]
struct Asked {
    /// Which look this is, never 0.
    look: u32,
    /// By the body's index.
    bodies: Vec<Known>,
    neighbours: Vec<BodyHandle>,
    /// By the place in [`SeamScratch::near`]: where in `boxes` its own are.
    boxed: Vec<Option<[u32; 2]>>,
    boxes: Vec<WorldBox>,
    /// Two of one region whose boxes meet, by their places, for each first that was to move. Not those that are linked.
    meets: Vec<[u32; 2]>,
    /// Whose have been in `meets`.
    has_met: Vec<bool>,
    /// Where each body is to go, by its index, with the round that said so.
    goes: Vec<(u32, RegionId)>,
    round: u32,
}

/// One body for [`Asked`], if `look` is this one.
#[derive(Clone, Copy, Default)]
struct Known {
    look: u32,
    member: Option<Member>,
    /// Where in [`Asked::neighbours`] its own are, once they were asked for.
    neighbours: Option<[u32; 2]>,
    is_dynamic: bool,
    is_active: bool,
}

impl Asked {
    /// Forgets all of the last tick's.
    fn begin(&mut self, near: usize) {
        self.look = self.look.wrapping_add(1);
        if self.look == 0 {
            self.bodies.fill(Known::default());
            self.look = 1;
        }
        self.neighbours.clear();
        self.boxes.clear();
        self.meets.clear();
        self.boxed.clear();
        self.boxed.resize(near, None);
        self.has_met.clear();
        self.has_met.resize(near, false);
    }

    /// Notes where each of `moves` goes.
    fn begin_round(&mut self, moves: &[(BodyHandle, RegionId)]) {
        self.round = self.round.wrapping_add(1);
        if self.round == 0 {
            self.goes.iter_mut().for_each(|g| g.0 = 0);
            self.round = 1;
        }
        for (body, to) in moves {
            let i = body.index() as usize;
            if self.goes.len() <= i {
                self.goes.resize(i + 1, (0, *to));
            }
            self.goes[i] = (self.round, *to);
        }
    }

    fn goes(&self, body: BodyHandle) -> Option<RegionId> {
        let (round, to) = self.goes.get(body.index() as usize)?;
        (*round == self.round).then_some(*to)
    }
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

/// Whether any of one body's boxes meets any of another's, on layers that collide or, for a
/// subset step, on any.
fn any_meet(
    ours: &[WorldBox],
    theirs: &[WorldBox],
    matrix: &CollisionMatrix,
    any_layer: bool,
) -> bool {
    let meets = |p: &WorldBox, q: &WorldBox| {
        (0..3).all(|k| p.lo[k] <= q.hi[k] && q.lo[k] <= p.hi[k])
            && (any_layer || matrix.collides(p.layer, q.layer))
    };
    ours.iter().any(|p| theirs.iter().any(|q| meets(p, q)))
}

/// A ghost to have in region `to`, and how its body moves.
#[derive(Clone, Copy, Debug)]
struct GhostPose {
    to: RegionId,
    body: BodyHandle,
    route: BodyRoute,
    held_still: bool,
}

fn has_colliders(rb: &rp::RigidBody) -> bool {
    rb.is_enabled() && !rb.colliders().is_empty()
}

/// `v` measured from `from`, measured from `to`: added and subtracted in `f64`, rounded once.
fn rebase(from: WorldPos, to: WorldPos, v: Vector) -> Vector {
    v3(from.offset(m3(v)).relative_to(to))
}

fn rebase_pose(from: WorldPos, to: WorldPos, p: &Pose) -> Pose {
    Pose::from_parts(rebase(from, to, p.translation), p.rotation)
}

/// Puts a copy where its body is and will be, at its speeds.
fn put_copy(ghost: &mut rp::RigidBody, [now, next]: [Pose; 2], [lin, ang]: [Vector; 2]) {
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

pub(super) struct TakenJoint {
    data: rp::GenericJoint,
    impulses: rapier3d::math::SpatialVector,
    /// What the in-house step keeps of it.
    hold: crate::solve::Held,
    meta: JointMeta,
}

/// One region's side of a transfer.
impl PhysicsWorld {
    fn take_joint(&mut self, joint: JointHandle) -> Option<TakenJoint> {
        let meta = self.state.joint_meta.remove(&joint)?;
        let j = self.state.impulse_joints.remove(raw_joint(joint), false)?;
        let own = self.state.own.as_mut();
        Some(TakenJoint {
            hold: own.map_or_else(Default::default, |own| own.take_joint(raw_joint(joint))),
            data: j.data,
            impulses: j.impulses,
            meta,
        })
    }

    /// `a` and `b` are the backend's handles: of a body here, or of a static's copy. `anchor` is where one without a second body
    /// is held, or it would come to rest elsewhere for each region that it has been in.
    fn put_joint(
        &mut self,
        mut j: TakenJoint,
        a: BodyHandle,
        b: Option<BodyHandle>,
        anchor: WorldPos,
    ) -> Result<JointHandle, PhysicsError> {
        let b = match b {
            Some(b) => b,
            None => {
                // The world frame is measured from the region's origin.
                j.data.local_frame2.translation = v3(anchor.relative_to(self.desc.origin));
                self.world_anchor()?
            }
        };
        let joints = &mut self.state.impulse_joints;
        let raw = joints.insert(raw_body(a), raw_body(b), j.data, false);
        if let Some(new) = joints.get_mut(raw, false) {
            new.impulses = j.impulses;
        }
        if let Some(own) = &mut self.state.own {
            own.put_joint(raw, [raw_body(a), raw_body(b)], j.hold);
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
        let held = self.state.held.remove(&body);
        let rested = self.state.rested.remove(&body);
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

    /// Notes the engine's handle of a body made here, by which the step puts bodies in order.
    pub(super) fn rank_body(&mut self, inner: BodyHandle, engine: BodyHandle) {
        if let Some(rb) = self.state.bodies.get_mut(raw_body(inner)) {
            let rank = rank_bits(engine.index(), engine.generation());
            rb.user_data = ranked(rb.user_data, BODY_RANK, rank);
        }
    }

    /// The same for a collider.
    pub(super) fn rank_collider(&mut self, inner: ColliderHandle, engine: ColliderHandle) {
        let State {
            colliders, bodies, ..
        } = &mut self.state;
        if let Some(c) = colliders.get_mut(raw_collider(inner)) {
            let on = c.parent().and_then(|b| bodies.get(b));
            let is_still = on.is_some_and(|rb| rb.is_fixed());
            let rank = collider_rank_bits(engine.index(), engine.generation(), is_still);
            c.user_data = ranked(c.user_data, COLLIDER_RANK, rank);
        }
    }

    /// And for a joint.
    pub(super) fn rank_joint(&mut self, inner: JointHandle, engine: JointHandle) {
        let joint = self.state.impulse_joints.get_mut(raw_joint(inner), false);
        if let Some(joint) = joint {
            joint.data.user_data = rank_bits(engine.index(), engine.generation());
        }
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
            let of = c.meta.triangle_materials.as_ref();
            let cover = Cover::new(c.collider.shared_shape(), of, c.meta.material);
            let h = st
                .colliders
                .insert_with_parent(c.collider, raw, &mut st.bodies);
            st.covers.put(h, cover, &st.colliders);
            let h = collider_handle(h);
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
            self.state.held.insert(body);
        }
        if taken.rested {
            self.state.rested.insert(body);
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
        if g.of != BodyKind::Dynamic {
            st.seam.unsettled = true;
        }
    }

    /// Refuses a body a joint in this world cannot hold: neither its own nor a copy.
    pub(super) fn joinable(&self, body: BodyHandle) -> Result<(), PhysicsError> {
        let raw = raw_body(body);
        if self.state.seam.ghosts.values().any(|g| g.raw == raw) {
            return Ok(());
        }
        self.meta(body).map(|_| ())
    }

    fn insert_ghost(&mut self, body: BodyHandle, copy: GhostCopy) {
        let st = &mut self.state;
        let raw = st.bodies.insert(copy.rb);
        let mut colliders = Vec::with_capacity(copy.colliders.len());
        for (c, cover, engine) in copy.colliders {
            let h = st.colliders.insert_with_parent(c, raw, &mut st.bodies);
            st.covers.put(h, cover, &st.colliders);
            st.seam.ghost_colliders.insert(collider_handle(h), engine);
            colliders.push((h, engine));
        }
        if copy.of == BodyKind::Static {
            st.seam.unsettled = true;
        }
        st.seam.ghosts.insert(
            body,
            Ghost {
                raw,
                from: copy.from,
                source: copy.source,
                colliders,
                of: copy.of,
                new: true,
            },
        );
    }

    /// How far a moving body can go in the coming tick, and what the backend looks for beyond that.
    fn motion_of(&self, rb: &rp::RigidBody, meta: &BodyMeta, dt: f32) -> f32 {
        let way = match meta.kind {
            BodyKind::Kinematic => (rb.next_position().translation - rb.translation()).length(),
            _ => {
                (rb.linvel().length()
                    + self.desc.gravity.length() * rb.gravity_scale().abs() * dt
                    + rb.angvel().length() * meta.radius)
                    * dt
            }
        };
        way + self.state.params.prediction_distance()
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
    colliders: Vec<(rp::Collider, Option<Arc<Cover>>, ColliderHandle)>,
    of: BodyKind,
}

impl Grid {
    fn copy_of(&self, route: BodyRoute, to: RegionId) -> Option<GhostCopy> {
        let w = self.regions.get(&route.region)?;
        let of = w.state.body_meta.get(&route.inner)?.kind;
        let (from, to) = (self.grid.origin(route.region), self.grid.origin(to));
        let src = w.state.bodies.get(raw_body(route.inner))?;
        let mut rb = src.clone();
        if of != BodyKind::Static {
            let kind = if src.is_kinematic() {
                rp::RigidBodyType::KinematicPositionBased
            } else {
                rp::RigidBodyType::KinematicVelocityBased
            };
            rb.set_body_type(kind, false);
            rb.enable_ccd(false);
            rb.set_soft_ccd_prediction(0.0);
            rb.wake_up(true);
            rb.user_data = rb.user_data >> BODY_RANK << BODY_RANK;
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
            match of {
                BodyKind::Static => {}
                BodyKind::Kinematic => c.user_data |= GHOST | SOLID,
                BodyKind::Dynamic => c.user_data |= GHOST,
            }
            let cover = w.state.covers.get(*raw, &c).cloned();
            colliders.push((c, cover, engine));
        }
        Some(GhostCopy {
            rb,
            from: route.region,
            source: src.colliders().to_vec(),
            colliders,
            of,
        })
    }

    pub(super) fn is_static(&self, body: BodyHandle) -> bool {
        let body = self
            .body(body)
            .and_then(|(w, b)| w.state.bodies.get(raw_body(b)));
        body.is_some_and(rp::RigidBody::is_fixed)
    }

    /// The region that holds a joint between these bodies: a static never moves for a joint, so
    /// it is the region of the first body that is not static, or of the first when both are.
    /// A static of another region is held by its copy there.
    pub(super) fn joint_region(&self, a: BodyHandle, b: Option<BodyHandle>) -> Option<RegionId> {
        let moving = [Some(a), b]
            .into_iter()
            .flatten()
            .find(|h| !self.is_static(*h));
        self.body_region(moving.unwrap_or(a))
    }

    /// `body`'s backend handle in region `to`: its own, or for a static of another region that
    /// of its copy there, made now if there is none.
    pub(super) fn inner_for_joint(&mut self, body: BodyHandle, to: RegionId) -> Option<BodyHandle> {
        let route = self.maps.bodies.get(body.index(), body.generation())?;
        if route.region == to {
            return Some(route.inner);
        }
        debug_assert!(self.is_static(body), "joined bodies move together");
        if !self.regions.get(&to)?.state.seam.ghosts.contains_key(&body) {
            let copy = self.copy_of(route, to)?;
            self.regions.get_mut(&to)?.insert_ghost(body, copy);
        }
        let ghost = self.regions.get(&to)?.state.seam.ghosts.get(&body)?;
        Some(body_handle(ghost.raw))
    }

    /// The joints of these bodies that `pick` chooses, taken out of their regions, by their
    /// slots and in slot order.
    pub(super) fn take_joints(
        &mut self,
        bodies: impl Iterator<Item = BodyHandle>,
        pick: impl Fn(&JointRoute) -> bool,
    ) -> Vec<(u32, u32, TakenJoint)> {
        let mut picked: Vec<(u32, u32)> =
            bodies.flat_map(|b| self.maps.joints.of_body(b)).collect();
        picked.sort_unstable();
        picked.dedup();
        picked
            .into_iter()
            .filter_map(|(i, g)| {
                let j = self.maps.joints.get(i, g).filter(&pick)?;
                let w = self.regions.get_mut(&j.region)?;
                Some((i, g, w.take_joint(j.inner)?))
            })
            .collect()
    }

    /// Puts taken joints back where their bodies are now.
    pub(super) fn put_joints(&mut self, joints: Vec<(u32, u32, TakenJoint)>) {
        for (i, gn, taken) in joints {
            let Some(j) = self.maps.joints.get(i, gn) else {
                continue;
            };
            let Some(region) = self.joint_region(j.a, j.b) else {
                continue;
            };
            let anchor = j.anchor;
            let a = self.inner_for_joint(j.a, region);
            let b = j.b.map(|b| self.inner_for_joint(b, region));
            let (Some(a), None | Some(Some(_))) = (a, b) else {
                debug_assert!(false, "a joint's bodies are not both in its region");
                continue;
            };
            let inner = self
                .region_mut(region)
                .put_joint(taken, a, b.flatten(), anchor)
                .expect("a region has room for its anchor");
            self.maps.joints.set_place((i, gn), region, inner);
        }
    }

    /// Brings one loose static body's copies in the other regions up to date: one in every
    /// region whose core plus margin its bounds reach, or whose bodies past that are near it, or
    /// that has a joint to it. A joint held
    /// by a copy goes to the new one.
    fn sync_static(&mut self, body: BodyHandle, only: Option<RegionId>) {
        let route = self.maps.bodies.get(body.index(), body.generation());
        let bounds = route.and_then(|r| Some((r.region, self.static_bounds(r)?)));
        let ids: Vec<RegionId> = match only {
            Some(id) => vec![id],
            None => self.regions.keys().copied().collect(),
        };
        for id in ids {
            let reaches = bounds
                .is_some_and(|(home, (min, max))| home != id && self.copies_static(id, min, max));
            let pinned = {
                let joints = &self.maps.joints;
                let mut of = joints.of_body(body);
                of.any(|(i, g)| joints.get(i, g).is_some_and(|j| j.region == id))
            };
            let copy = route
                .filter(|r| r.region != id && (reaches || pinned))
                .and_then(|r| self.copy_of(r, id));
            // Removing the copy would remove its joints.
            let held = if pinned && route.is_some_and(|r| r.region != id) {
                self.take_joints(std::iter::once(body), |j| j.region == id)
            } else {
                Vec::new()
            };
            let Some(w) = self.regions.get_mut(&id) else {
                continue;
            };
            w.remove_ghost(body);
            if let Some(copy) = copy {
                w.insert_ghost(body, copy);
            }
            self.put_joints(held);
        }
    }

    /// Drops every copy of a body in other regions, for one that was static and moves from now on
    /// (PHYS-13a): the coming step copies it as a moving body where one is wanted.
    pub(super) fn drop_copies(&mut self, body: BodyHandle) {
        self.seams.statics.remove(&body);
        for w in self.regions.values_mut() {
            w.remove_ghost(body);
        }
    }

    /// Every change to a loose static body since the last step, and the regions made since.
    pub(super) fn sync_statics(&mut self) {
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

    /// The moving bodies near an edge or outside their region's core, in handle order, and then
    /// those further in that a dynamic body from outside their region can reach.
    fn find_near(&self, s: &mut SeamScratch, dt: f32, listed: Option<&[BodyHandle]>) {
        s.near.clear();
        s.movers.clear();
        s.reached.clear();
        let gap = self.find_near_in(s, dt, listed, false);
        s.gap = gap;
        let half = self.grid.size_m / 2.0;
        // How far past its region's core a body reaches: not past the nearest of those left out, with small bodies
        // that are no further out than an edge.
        let past = |n: &Near| {
            let from = self.regions[&n.route.region].desc.origin;
            let [a, b] = [flat(n.at), flat(from)];
            (a[0] - b[0]).abs().max((a[1] - b[1]).abs()) + n.reach - half
        };
        for n in s.near.iter().filter(|n| n.kind == BodyKind::Dynamic) {
            if past(n) > gap {
                s.reached
                    .extend(self.squares(n.body, n.at, n.radius, n.motion));
            }
        }
        for body in &s.deep {
            let Some((w, inner)) = self.body(*body) else {
                continue;
            };
            let st = &w.state;
            if let Some((rb, meta)) = st.bodies.get(raw_body(inner)).zip(st.body_meta.get(&inner)) {
                let at = w.world_pos(rb.translation());
                let motion = w.motion_of(rb, meta, dt);
                s.reached
                    .extend(self.squares(*body, at, f64::from(meta.radius), motion));
            }
        }
        if !s.reached.is_empty() {
            s.reached.sort_unstable();
            s.reached.dedup();
            self.find_near_in(s, dt, listed, true);
        }
    }

    /// Whether a body is to go to another region that was too far from every edge to be looked at, as in a group longer than a
    /// region: notes it, for it and what is beside it to be looked at from the start.
    fn finds_deep(&self, s: &mut SeamScratch) -> bool {
        let goes = |n: &&Near| s.asked.goes(n.body).is_some();
        if s.moves.is_empty() || s.near.iter().filter(goes).count() == s.moves.len() {
            return false;
        }
        let mut seen: Vec<BodyHandle> = s.near.iter().map(|n| n.body).collect();
        // A kinematic body in a group is noted once and stays unlooked at.
        seen.extend(&s.deep);
        seen.sort_unstable();
        let before = s.deep.len();
        let moves = s.moves.iter().map(|m| m.0);
        s.deep
            .extend(moves.filter(|b| seen.binary_search(b).is_err()));
        s.deep.len() > before
    }

    /// The squares, [`FAR_CELL_M`] wide, that a body is over with the way ahead of it: no more of that than the margin,
    /// however fast it goes, and none out of its region's frame.
    fn squares(
        &self,
        body: BodyHandle,
        at: WorldPos,
        radius: f64,
        motion: f32,
    ) -> impl Iterator<Item = (i32, i32)> + use<> {
        let region = self.body_region(body);
        let region = region.unwrap_or_else(|| self.grid.region_of(at));
        let (o, at) = (flat(self.grid.origin(region)), flat(at));
        let reach = radius + f64::from(motion).min(SEAM_MARGIN_M);
        let range = f64::from(WorldPos::MAX_LOCAL_RANGE);
        let end = |by: f64| [0, 1].map(|k| (at[k] + by).clamp(o[k] - range, o[k] + range));
        let [x, z] = Far::cells(end(-reach), end(reach));
        x.flat_map(move |x| z.clone().map(move |z| (x, z)))
    }

    /// [`Grid::find_near`]'s bodies at an edge, or with `further` its others that are over the squares in `s.reached`.
    /// Gives the least way from a dynamic body that it left out to the edge of its region.
    fn find_near_in(
        &self,
        s: &mut SeamScratch,
        dt: f32,
        listed: Option<&[BodyHandle]>,
        further: bool,
    ) -> f64 {
        let mut gap = f64::INFINITY;
        let half = self.grid.size_m / 2.0;
        for (id, w) in &self.regions {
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
                let mut motion = w.motion_of(rb, meta, dt);
                let kinematic = meta.kind == BodyKind::Kinematic;
                // Far from every edge, whatever it does this tick.
                let inside = !kinematic
                    && over + radius.max(SEAM_MARGIN_M) < half
                    && over + radius + f64::from(motion) < half;
                if inside && !further {
                    gap = gap.min(half - over - radius - f64::from(motion));
                }
                if inside != further {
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
                let n = Near {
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
                    has_sensor: meta.has_sensor,
                    is_bullet: meta.ccd == Ccd::Swept
                        && rb.linvel().length() > w.desc.ccd_swept_speed_mps,
                    crosses,
                    active: w.is_active(*inner, meta.kind),
                    cell: (0, 0, 0),
                };
                if further
                    && !self
                        .squares(body, n.at, radius, motion)
                        .any(|c| s.reached.binary_search(&c).is_ok())
                {
                    continue;
                }
                if kinematic {
                    s.movers.push(n);
                }
                if !kinematic || crosses {
                    s.near.push(n);
                }
            }
        }
        gap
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

    /// Links between dynamic bodies of different regions that can meet in the coming tick, both
    /// ways round and sorted. A kinematic body links nothing by touch: its copies are solid.
    /// Two bodies each wholly inside its own region's core cannot, so one of each pair is a crosser.
    /// Two sleeping bodies are not linked: they were in one region when they last moved together, or
    /// are apart. A group cut at its edges can leave a pair asleep in two regions, and so can a restore of one of the two alone. Such a pair is
    /// linked the tick after one of them is struck by a third, or in the same tick when the caller wakes one.
    fn find_links(&self, s: &mut SeamScratch, matrix: &CollisionMatrix, subset: bool) {
        s.links.clear();
        s.crossers.clear();
        if !s.near.iter().any(|n| n.crosses) {
            return;
        }
        // By cell: two bodies that can meet are in the same cell or in cells side by side.
        let widest = s.near.iter().filter(|n| n.kind == BodyKind::Dynamic);
        let cell = widest.map(|n| 2.0 * n.reach).fold(0.01, f64::max);
        for n in &mut s.near {
            n.cell = (
                (n.at.0.x / cell).floor() as i64,
                (n.at.0.z / cell).floor() as i64,
                (n.at.0.y / cell).floor() as i64,
            );
        }
        s.near.sort_unstable_by_key(|n| (n.cell, n.body));
        s.crossers.extend(
            s.near
                .iter()
                .enumerate()
                .filter(|(_, n)| n.crosses)
                .map(|(i, _)| i as u32),
        );
        let [ours, theirs] = &mut s.boxes;
        // From the awake ones, so a sleeping pile costs its sort alone.
        let awake = |n: &Near| n.active && n.kind == BodyKind::Dynamic;
        let mut beside = Beside::default();
        for (i, a) in s.near.iter().enumerate().filter(|(_, n)| awake(n)) {
            let mut boxed = false;
            for range in beside.go(&s.near, a.cell) {
                for (j, b) in range.clone().zip(&s.near[range.clone()]) {
                    // Each pair of awake bodies once.
                    if a.route.region == b.route.region
                        || b.kind != BodyKind::Dynamic
                        || !(a.crosses || b.crosses)
                        || (b.active && j < i)
                        || a.at.distance(b.at) > a.reach + b.reach
                    {
                        continue;
                    }
                    if !boxed {
                        self.boxes(a, subset, ours);
                        boxed = true;
                    }
                    self.boxes(b, subset, theirs);
                    if any_meet(ours, theirs, matrix, subset) {
                        s.links.push((a.body, b.body));
                        s.links.push((b.body, a.body));
                    }
                }
            }
        }
        s.links.sort_unstable();
    }

    /// Links each body about to leave a region with those there that it can meet in the coming tick, if any of those does not go
    /// where it goes, and says whether any does not. Two bodies of one region that are
    /// not in contact yet are not linked by [`Grid::find_links`], since one step finds and
    /// solves their contact, unless one of them leaves.
    fn find_partings(&self, s: &mut SeamScratch, matrix: &CollisionMatrix, subset: bool) -> bool {
        if s.moves.is_empty() {
            return false;
        }
        let SeamScratch {
            near,
            links,
            moves,
            boxes: [found, _],
            asked,
            ..
        } = s;
        asked.begin_round(moves);
        let mut boxes_of = |asked: &mut Asked, i: usize| {
            let [from, to] = *asked.boxed[i].get_or_insert_with(|| {
                self.boxes(&near[i], subset, found);
                let from = asked.boxes.len() as u32;
                asked.boxes.append(found);
                [from, asked.boxes.len() as u32]
            });
            from as usize..to as usize
        };
        let mut beside = Beside::default();
        for (i, a) in near.iter().enumerate() {
            if a.kind != BodyKind::Dynamic || asked.has_met[i] || asked.goes(a.body).is_none() {
                continue;
            }
            asked.has_met[i] = true;
            let ours = boxes_of(asked, i);
            for range in beside.go(near, a.cell) {
                for (j, b) in range.clone().zip(&near[range.clone()]) {
                    // Two are found from the first of them, and the body itself is marked too.
                    if asked.has_met[j]
                        || a.route.region != b.route.region
                        || b.kind != BodyKind::Dynamic
                        || !(a.active || b.active)
                        || a.at.distance(b.at) > a.reach + b.reach
                    {
                        continue;
                    }
                    let theirs = boxes_of(asked, j);
                    let boxes = &asked.boxes;
                    if any_meet(&boxes[ours.clone()], &boxes[theirs], matrix, subset) {
                        asked.meets.push([i as u32, j as u32]);
                    }
                }
            }
        }
        let is_parted = asked.meets.iter().any(|pair| {
            let [a, b] = pair.map(|i| asked.goes(near[i as usize].body));
            a != b
        });
        if is_parted {
            // All of them, for a chain of such pairs would take a round for each. Linked bodies are in one group, which goes to one
            // region, or is cut and then linked already.
            for pair in asked.meets.drain(..) {
                let [a, b] = pair.map(|i| near[i as usize].body);
                links.push((a, b));
                links.push((b, a));
            }
            links.sort_unstable();
            links.dedup();
        }
        is_parted
    }

    fn known(&self, asked: &mut Asked, body: BodyHandle) -> Known {
        let i = body.index() as usize;
        if asked.bodies.len() <= i {
            asked.bodies.resize(i + 1, Known::default());
        }
        let known = &mut asked.bodies[i];
        if known.look != asked.look {
            *known = self.know(body).unwrap_or_default();
            known.look = asked.look;
        }
        *known
    }

    fn know(&self, body: BodyHandle) -> Option<Known> {
        let route = self.maps.bodies.get(body.index(), body.generation())?;
        let w = self.regions.get(&route.region)?;
        let rb = w.state.bodies.get(raw_body(route.inner))?;
        let at = w.world_pos(rb.translation());
        let kind = w.state.body_meta.get(&route.inner).map(|b| b.kind);
        Some(Known {
            look: 0,
            member: Some(Member {
                body,
                region: route.region,
                home: self.grid.region_of(at),
                at,
                cluster: u32::MAX,
            }),
            neighbours: None,
            is_dynamic: kind == Some(BodyKind::Dynamic),
            is_active: kind.is_some_and(|k| w.is_active(route.inner, k)),
        })
    }

    /// Calls `f` for every moving body of `route`'s region that `route`'s body is jointed to,
    /// and with `contacts` every dynamic one it was near, if it is dynamic.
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
            // A ghost is not in the metadata. A static body links nothing, and a kinematic one
            // only by a joint.
            let ok = st.body_meta.get(&h).is_some_and(|m| match m.kind {
                BodyKind::Dynamic => true,
                BodyKind::Kinematic => !contact,
                BodyKind::Static => false,
            });
            if ok && let Some(engine) = self.maps.handles.body(route.region, h) {
                f(engine);
            }
        };
        for (a, b, _, _) in st.impulse_joints.attached_joints(raw) {
            consider(if a == raw { b } else { a }, false);
        }
        let Some((matrix, any_layer)) = contacts.filter(|_| rb.is_enabled() && rb.is_dynamic())
        else {
            return;
        };
        let layer = |c: &rp::Collider| CollisionLayer::new(c.user_data as u8).unwrap_or_default();
        for own in rb.colliders() {
            let Some(c) = st.colliders.get(*own) else {
                continue;
            };
            st.each_near(*own, |other| {
                let Some(o) = st.colliders.get(other) else {
                    return;
                };
                if (any_layer || matrix.collides(layer(c), layer(o)))
                    && let Some(parent) = o.parent()
                {
                    consider(parent, true);
                }
            });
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
            let Near {
                body: seed, active, ..
            } = s.near[s.crossers[i] as usize];
            let first = s.links.partition_point(|l| l.0 < seed);
            let linked = s.links.get(first).is_some_and(|l| l.0 == seed);
            // A sleeping body that no awake one can meet stays where it is until it wakes, so
            // the pile it lies in is not searched every tick.
            if !active && !linked {
                continue;
            }
            let Some(m) = self.known(&mut s.asked, seed).member else {
                continue;
            };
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
            asked,
            ..
        } = s;
        group.clear();
        let mut reach = |asked: &mut Asked, group: &mut Vec<Member>, body: BodyHandle| {
            let i = body.index() as usize;
            if mark.len() <= i {
                mark.resize(i + 1, 0);
            }
            if mark[i] != *epoch
                && let Some(m) = self.known(asked, body).member
            {
                mark[i] = *epoch;
                group.push(m);
            }
        };
        reach(asked, group, seed);
        let (mut next, mut active, mut dynamic) = (0, false, false);
        while let Some(m) = group.get(next).copied() {
            next += 1;
            let known = self.known(asked, m.body);
            dynamic |= known.is_dynamic;
            active |= known.is_active;
            let [from, to] = known.neighbours.unwrap_or_else(|| {
                let from = asked.neighbours.len() as u32;
                if let Some(route) = self.maps.bodies.get(m.body.index(), m.body.generation()) {
                    let contacts = Some((matrix, subset));
                    self.neighbours(route, contacts, |b| asked.neighbours.push(b));
                }
                let range = [from, asked.neighbours.len() as u32];
                asked.bodies[m.body.index() as usize].neighbours = Some(range);
                range
            });
            for i in from..to {
                let other = asked.neighbours[i as usize];
                reach(asked, group, other);
            }
            let from = links.partition_point(|l| l.0 < m.body);
            for l in links[from..].iter().take_while(|l| l.0 == m.body) {
                reach(asked, group, l.1);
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
            // The lowest handle's region, its home, then each other member's home in handle order.
            let (mut owner, mut last) = (None, None);
            for r in std::iter::once(low.region).chain(group.iter().map(|m| m.home)) {
                if last != Some(r) && fits(r) {
                    owner = Some(r);
                    break;
                }
                last = Some(r);
            }
            if let Some(owner) = owner.or_else(|| self.stretched(group)) {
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

    /// The region for a group that no region's margin holds: the one with most of its bodies now, so
    /// few move, unless a home of one of them would have it a margin less far out. `None` if it
    /// reaches further than a region's frame does.
    fn stretched(&self, group: &[Member]) -> Option<RegionId> {
        let (mut lo, mut hi) = (flat(group[0].at), flat(group[0].at));
        let mut count: BTreeMap<RegionId, usize> = BTreeMap::new();
        let mut homes = BTreeSet::new();
        for m in group {
            for (k, v) in flat(m.at).into_iter().enumerate() {
                (lo[k], hi[k]) = (lo[k].min(v), hi[k].max(v));
            }
            *count.entry(m.region).or_default() += 1;
            homes.insert(m.home);
        }
        let out = |r: RegionId| {
            let (min, max) = self.grid.bounds(r);
            let (min, max) = (flat(min), flat(max));
            let side = |k: usize| (min[k] - lo[k]).max(hi[k] - max[k]);
            side(0).max(side(1))
        };
        // The first of equals, both times.
        let most = count
            .iter()
            .rev()
            .max_by_key(|(_, n)| **n)
            .map(|(r, _)| *r)?;
        let least = homes
            .into_iter()
            .min_by(|a, b| out(*a).total_cmp(&out(*b)))?;
        let region = if out(most) <= out(least) + SEAM_MARGIN_M {
            most
        } else {
            least
        };
        let o = flat(self.grid.origin(region));
        let far = [0, 1].map(|k| (hi[k] - o[k]).max(o[k] - lo[k]));
        (far[0] * far[0] + far[1] * far[1] <= FAR_LIMIT_M * FAR_LIMIT_M).then_some(region)
    }

    /// Notes where each region's dynamic bodies are past its margin, and brings its copies of
    /// what is static there up to date where that changed. A square stays for `keep` ticks after
    /// the last body has left it, so a restore finds the copies its contacts were with.
    fn sync_far(&mut self, s: &SeamScratch, tick: u64, keep: u64) {
        // The squares that came or went, by region.
        let mut changed: BTreeMap<RegionId, Far> = BTreeMap::new();
        for n in s.near.iter().filter(|n| n.kind == BodyKind::Dynamic) {
            let Some(region) = self.body_region(n.body) else {
                continue;
            };
            let reach = n.radius + f64::from(n.motion).min(SEAM_MARGIN_M);
            if self.outside(region, n.at) + reach <= SEAM_MARGIN_M {
                continue;
            }
            let squares = self.squares(n.body, n.at, n.radius, n.motion);
            let far = self.seams.far.entry(region).or_default();
            for cell in squares {
                if far.0.insert(cell, tick).is_none() {
                    changed.entry(region).or_default().0.insert(cell, tick);
                }
            }
        }
        self.seams.far.retain(|region, far| {
            far.0.retain(|cell, last| {
                let stays = last.saturating_add(keep) >= tick;
                if !stays {
                    changed.entry(*region).or_default().0.insert(*cell, tick);
                }
                stays
            });
            !far.0.is_empty()
        });
        for (region, squares) in changed {
            self.sync_far_statics(region, &squares);
        }
    }

    /// Copies into `region` what is static under its far bodies, and drops what no longer is: of what may touch the `squares` that
    /// came or went, for nothing else changed.
    fn sync_far_statics(&mut self, region: RegionId, squares: &Far) {
        let Some(world) = self.regions.get(&region) else {
            return;
        };
        let ghosts = &world.state.seam.ghosts;
        let mut stale: Vec<BodyHandle> = Vec::new();
        for (id, w) in self.regions.iter().filter(|(id, _)| **id != region) {
            let from = w.desc.origin.0;
            let of = &w.state.body_meta;
            for (inner, meta) in of.iter().filter(|(_, m)| m.kind == BodyKind::Static) {
                // By the farthest that it reaches: to work out its bounds takes many times as long.
                let Some(rb) = w.state.bodies.get(raw_body(*inner)) else {
                    continue;
                };
                let (t, r) = (rb.translation(), f64::from(meta.radius) + WIDER_M);
                let at = [from.x + f64::from(t.x), from.z + f64::from(t.z)];
                let is_aside = !squares.meets(at.map(|v| v - r), at.map(|v| v + r));
                #[cfg(feature = "test-faults")]
                let is_aside = is_aside && !crate::faults::all_pairs();
                if is_aside {
                    continue;
                }
                let Some(body) = self.maps.handles.body(*id, *inner) else {
                    continue;
                };
                let route = BodyRoute {
                    region: *id,
                    inner: *inner,
                };
                let wanted = self
                    .static_bounds(route)
                    .is_some_and(|(min, max)| self.copies_static(region, min, max));
                // A copy that a joint holds stays, and `sync_static` knows it.
                if wanted != ghosts.contains_key(&body) {
                    stale.push(body);
                }
            }
        }
        for body in stale {
            self.sync_static(body, Some(region));
        }
        self.sync_far_batches(region);
    }

    /// A static body's bounds in the world; `None` without colliders.
    fn static_bounds(&self, r: BodyRoute) -> Option<(WorldPos, WorldPos)> {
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
        out.map(|b| (w.world_pos(b.mins), w.world_pos(b.maxs)))
    }

    /// Whether region `id` has a copy of a static of another region with these bounds: one in
    /// its core and margin, or where its bodies are past that.
    fn copies_static(&self, id: RegionId, min: WorldPos, max: WorldPos) -> bool {
        self.grid.margin_touches(id, min, max)
            || self.seams.far.get(&id).is_some_and(|f| f.touches(min, max))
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

    /// Notes how far each region's dynamic bodies, where they are now, reach past its core.
    fn find_overhang(&self, s: &mut SeamScratch) {
        s.overhang.clear();
        for n in s.near.iter().filter(|n| n.kind == BodyKind::Dynamic) {
            let Some(region) = self.body_region(n.body) else {
                continue;
            };
            let over = self.outside(region, n.at) + n.reach;
            if over > 0.0 {
                let o = s.overhang.entry(region).or_insert(0.0);
                *o = o.max(over);
            }
        }
    }

    /// How far `p` is outside region `r`'s core on x or z, whichever is more; negative inside.
    fn outside(&self, r: RegionId, p: WorldPos) -> f64 {
        let (lo, hi) = self.grid.bounds(r);
        let x = (lo.0.x - p.0.x).max(p.0.x - hi.0.x);
        let z = (lo.0.z - p.0.z).max(p.0.z - hi.0.z);
        x.max(z)
    }

    /// Calls `f` with every other region in use that a kinematic body may be copied to: those
    /// with dynamic bodies it could touch, or whose margin it reaches. The second argument is
    /// whether it can touch one this tick.
    fn mover_regions(
        &self,
        s: &SeamScratch,
        widest: f64,
        n: &Near,
        mut f: impl FnMut(RegionId, bool),
    ) {
        let m = Vec3::new(1.0, 0.0, 1.0) * (widest + n.reach) as f32;
        let (from, to) = (
            self.grid.region_of(n.at.offset(-m)),
            self.grid.region_of(n.at.offset(m)),
        );
        let own = self.body_region(n.body);
        let mut look = |id: RegionId| {
            if own == Some(id) || !self.regions.contains_key(&id) {
                return;
            }
            let over = s.overhang.get(&id).copied().unwrap_or(0.0);
            let d = self.outside(id, n.at) - n.reach;
            if d < over.max(SEAM_MARGIN_M) {
                f(id, d < over);
            }
        };
        let [wide, deep] = [(from.x, to.x), (from.z, to.z)]
            .map(|(a, b)| i64::from(b).abs_diff(i64::from(a)).saturating_add(1));
        // With a body on its way out of the world at any speed, there are too many places to look in for a region.
        if wide.saturating_mul(deep) > self.regions.len() as u64 {
            let rows = from.z..=to.z;
            let here = self.regions.keys();
            here.filter(|id| (from.x..=to.x).contains(&id.x) && rows.contains(&id.z))
                .for_each(|id| look(*id));
            return;
        }
        for x in from.x..=to.x {
            for z in from.z..=to.z {
                look(RegionId { x, z });
            }
        }
    }

    /// Steps the regions that would sleep through a kinematic body of another: one that moves
    /// where it can touch their bodies, or whose copy there is out of date or no longer wanted.
    fn wake_regions(&mut self, s: &SeamScratch, widest: f64) {
        if self.regions.values().all(|w| w.stepping) {
            return;
        }
        let mut wake: BTreeSet<RegionId> = BTreeSet::new();
        let mut kept: BTreeSet<(RegionId, BodyHandle)> = BTreeSet::new();
        for n in &s.movers {
            let Some(source) = self
                .maps
                .bodies
                .get(n.body.index(), n.body.generation())
                .and_then(|r| {
                    let rb = self
                        .regions
                        .get(&r.region)?
                        .state
                        .bodies
                        .get(raw_body(r.inner))?;
                    has_colliders(rb).then_some((r.region, rb))
                })
            else {
                continue;
            };
            let (region, rb) = source;
            self.mover_regions(s, widest, n, |id, touches| {
                let w = &self.regions[&id];
                if w.stepping {
                    return;
                }
                let Some(g) = w.state.seam.ghosts.get(&n.body) else {
                    if touches {
                        wake.insert(id);
                    }
                    return;
                };
                kept.insert((id, n.body));
                let (a, b) = (self.grid.origin(region), self.grid.origin(id));
                let same = g.from == region
                    && g.source == rb.colliders()
                    && w.state.bodies.get(g.raw).is_some_and(|ghost| {
                        *ghost.position() == rebase_pose(a, b, rb.position())
                            && *ghost.next_position() == rebase_pose(a, b, rb.next_position())
                    });
                if !same {
                    wake.insert(id);
                }
            });
        }
        for (id, w) in &mut self.regions {
            if w.stepping {
                continue;
            }
            let mut ghosts = w.state.seam.ghosts.iter();
            let gone =
                ghosts.any(|(b, g)| g.of == BodyKind::Kinematic && !kept.contains(&(*id, *b)));
            let dynamic = |m: &BodyMeta| m.kind == BodyKind::Dynamic;
            w.stepping = (gone || wake.contains(id)) && w.state.body_meta.values().any(dynamic);
        }
    }

    /// Asks for a copy of each dynamic body in the regions of those it can come near in the coming tick. Bodies that can meet are
    /// in one region by now, but for those of a group cut at the edges, two that sleep, and those that only a sensor is to tell of.
    /// Called after the bodies went where they go, with `s.near` as [`Grid::find_links`] sorted it.
    fn find_seen(&self, s: &mut SeamScratch, listed: Option<&[BodyHandle]>) {
        // What the backend's step works out goes by which bodies are there, touched or not, so it keeps them all.
        let all = !self.regions.values().all(|w| w.desc.steps_in_house());
        #[cfg(feature = "test-faults")]
        let all = all || crate::faults::all_copies();
        if all {
            for n in s.near.iter().filter(|n| n.kind == BodyKind::Dynamic) {
                let others = self.regions.keys();
                let others = others.filter(|to| self.body_region(n.body) != Some(**to));
                s.wanted
                    .extend(others.filter_map(|to| self.seen_in(n, *to, listed)));
            }
            return;
        }
        s.bullets.clear();
        let bullets = (0u32..).zip(&s.near).filter(|(_, n)| n.is_bullet);
        s.bullets.extend(bullets.map(|(i, _)| i));
        if s.crossers.is_empty() && s.bullets.is_empty() {
            return;
        }
        let SeamScratch {
            near,
            gap,
            crossers,
            moves,
            now,
            bullets,
            sensors,
            wanted,
            ..
        } = s;
        now.clear();
        now.extend(near.iter().map(|n| {
            let region = match moves.is_empty() {
                true => Some(n.route.region),
                false => self.body_region(n.body),
            };
            Now {
                region: region.filter(|_| n.kind == BodyKind::Dynamic),
                until: 0,
            }
        }));
        // One that has just been put in another region may be far past the edge there, where what it can come near was not looked
        // for. In the next tick it is.
        if !moves.is_empty() {
            for (n, now) in near.iter().zip(&*now) {
                let Some(region) = now.region.filter(|r| *r != n.route.region) else {
                    continue;
                };
                if self.outside(region, n.at) + n.reach > *gap {
                    let others = self.regions.keys().filter(|to| **to != region);
                    wanted.extend(others.filter_map(|to| self.seen_in(n, *to, listed)));
                }
            }
        }
        let mut regions = now.iter().filter_map(|n| n.region);
        let first = regions.next();
        if regions.all(|r| Some(r) == first) {
            return;
        }
        let mut until = now.len();
        for i in (0..now.len()).rev() {
            if now.get(i + 1).is_some_and(|n| n.region != now[i].region) {
                until = i + 1;
            }
            now[i].until = until as u32;
        }
        // A bullet and a sensor tell of each other where one passes through the other within a tick, and a body that is struck goes
        // further in that tick than it was on its way to.
        sensors.clear();
        if !bullets.is_empty() {
            let theirs = (0u32..).zip(&*near).filter(|(_, n)| n.has_sensor);
            sensors.extend(theirs.map(|(i, _)| i));
        }
        for a in &*bullets {
            let (a, ours) = (&near[*a as usize], now[*a as usize].region);
            // With a sensor of its own it tells of whatever that passes over.
            let [all, some] = match a.has_sensor {
                true => [near.len(), 0],
                false => [0, sensors.len()],
            };
            for b in (0..all).chain(sensors[..some].iter().map(|b| *b as usize)) {
                let (b, theirs) = (&near[b], now[b].region);
                let (Some(ours), Some(theirs)) = (ours, theirs) else {
                    continue;
                };
                if ours != theirs && a.at.distance(b.at) <= a.reach + b.reach + SEAM_MARGIN_M {
                    let copies = [
                        self.seen_in(a, theirs, listed),
                        self.seen_in(b, ours, listed),
                    ];
                    wanted.extend(copies.into_iter().flatten());
                }
            }
        }
        // Two bodies each wholly inside its own region's core are apart. Without one that is not, the rest are in no order.
        if crossers.is_empty() {
            return;
        }
        // Whether it can be out of its region's core this tick.
        let is_out = |n: &Near, region| self.outside(region, n.at) + n.reach >= 0.0;
        let mut beside = Beside::default();
        for (i, a) in near.iter().enumerate() {
            let Some(ours) = now[i].region.filter(|r| is_out(a, *r)) else {
                continue;
            };
            let from = wanted.len();
            for range in beside.go(near, a.cell) {
                let mut next = range.start;
                while next < range.end {
                    let (b, there) = (&near[next], &now[next]);
                    let Some(theirs) = there.region.filter(|r| *r != ours) else {
                        next = there.until as usize;
                        continue;
                    };
                    next += 1;
                    let is_known = wanted[from..]
                        .iter()
                        .any(|w| w.to == theirs && w.body == a.body);
                    // By their boxes and not their distance, for the region's own detection keeps what it found of two as long as
                    // their boxes meet.
                    let is_far = || {
                        let [a_at, b_at] = [a.at.0, b.at.0];
                        let way = (a_at.x - b_at.x).abs().max((a_at.y - b_at.y).abs());
                        way.max((a_at.z - b_at.z).abs()) > a.reach + b.reach
                    };
                    // One that is out as well finds this one in its own turn.
                    if is_far() || (is_known && is_out(b, theirs)) {
                        continue;
                    }
                    if !is_known {
                        wanted.extend(self.seen_in(a, theirs, listed));
                    }
                    if !is_out(b, theirs) {
                        wanted.extend(self.seen_in(b, ours, listed));
                    }
                }
            }
        }
    }

    /// The copy of `n` in region `to`, if that steps and `n` is within the margin of it.
    fn seen_in(&self, n: &Near, to: RegionId, listed: Option<&[BodyHandle]>) -> Option<GhostPose> {
        let route = self.maps.bodies.get(n.body.index(), n.body.generation())?;
        let bodies = &self.regions.get(&route.region)?.state.bodies;
        let is_there = bodies.get(raw_body(route.inner)).is_some_and(has_colliders);
        let is_near = self.outside(to, n.at) <= n.radius.max(SEAM_MARGIN_M);
        let is_stepping = self.regions.get(&to).is_some_and(|w| w.stepping);
        (is_there && is_near && is_stepping).then(|| GhostPose {
            to,
            body: n.body,
            route,
            held_still: listed.is_some_and(|l| l.binary_search(&n.body).is_err()),
        })
    }

    /// Whether a dynamic body, as its copy `g` in region `to` was made from it, is within the margin of that and in another
    /// region: with all the copies it would have kept this one.
    fn is_beside(&self, body: BodyHandle, g: &Ghost, to: RegionId) -> bool {
        let Some((w, inner)) = self.body(body) else {
            return false;
        };
        let st = &w.state;
        let region = self.body_region(body).filter(|r| *r != to);
        let found = st.bodies.get(raw_body(inner)).zip(st.body_meta.get(&inner));
        found.is_some_and(|(rb, meta)| {
            let out = self.outside(to, w.world_pos(rb.translation()));
            let is_same = region.is_some_and(|r| has_colliders(rb) && self.is_copy_of(g, r, rb));
            is_same && rb.is_dynamic() && out <= f64::from(meta.radius).max(SEAM_MARGIN_M)
        })
    }

    /// Brings the ghosts of every region that will step up to date with their bodies, in region
    /// order and then handle order. A copy stays in place while its body stays near, and only
    /// its pose and velocity are written.
    fn sync_ghosts(&mut self, s: &mut SeamScratch, listed: Option<&[BodyHandle]>) {
        s.wanted.clear();
        self.seams.ghosts = 0;
        for w in self.regions.values_mut() {
            w.state.seam.parted.clear();
        }
        // A region alone has no copies but those of a region just dropped.
        if self.regions.len() < 2
            && self
                .regions
                .values()
                .all(|w| w.state.seam.ghosts.is_empty())
        {
            return;
        }
        self.find_overhang(s);
        let widest = s.overhang.values().copied().fold(SEAM_MARGIN_M, f64::max);
        self.wake_regions(s, widest);
        let mut wanted = std::mem::take(&mut s.wanted);
        for n in &s.movers {
            let route = self.maps.bodies.get(n.body.index(), n.body.generation());
            let body = route.and_then(|r| {
                let w = self.regions.get(&r.region)?;
                w.state.bodies.get(raw_body(r.inner))
            });
            let (Some(route), Some(true)) = (route, body.map(has_colliders)) else {
                continue;
            };
            self.mover_regions(s, widest, n, |to, _| {
                if self.regions[&to].stepping {
                    wanted.push(GhostPose {
                        to,
                        body: n.body,
                        route,
                        held_still: false,
                    });
                }
            });
        }
        s.wanted = wanted;
        self.find_seen(s, listed);
        s.wanted.sort_unstable_by_key(|w| (w.to, w.body));
        s.wanted.dedup_by_key(|w| (w.to, w.body));
        self.seams.ghosts = s.wanted.len() as u32;
        s.gone.clear();
        for (id, w) in self.regions.iter().filter(|(_, w)| w.stepping) {
            let is_wanted = |b: &BodyHandle| {
                s.wanted
                    .binary_search_by_key(&(*id, *b), |w| (w.to, w.body))
                    .is_ok()
            };
            let ghosts = w.state.seam.ghosts.iter();
            let gone = ghosts.filter(|(b, g)| g.of != BodyKind::Static && !is_wanted(b));
            s.gone
                .extend(gone.map(|(b, g)| (*id, *b, self.is_beside(*b, g, *id))));
        }
        for (id, b, is_beside) in s.gone.drain(..) {
            // The region has no more to tell of what the copy touched.
            let region = |c: ColliderHandle| {
                let route = self.maps.colliders.get(c.index(), c.generation());
                route.map(|r| r.region)
            };
            let Some(w) = self.regions.get_mut(&id) else {
                continue;
            };
            let seam = &mut w.state.seam;
            for (raw, c) in seam.ghosts.get(&b).iter().flat_map(|g| &g.colliders) {
                let touched = self.seams.touching.of(*c);
                let here = |p: &Pair| {
                    let of = [region(p.0), region(p.1)];
                    of[0] != of[1] && of.contains(&Some(id))
                };
                self.seams.check.extend(touched.filter(here));
                if is_beside {
                    seam.parted.push(*raw);
                }
            }
            w.remove_ghost(b);
        }
        for want in &s.wanted {
            self.sync_ghost(want);
        }
    }

    /// Whether a copy was made from the colliders that its body, now in `region`, has.
    fn is_copy_of(&self, g: &Ghost, region: RegionId, rb: &rp::RigidBody) -> bool {
        if g.from == region {
            return g.source == rb.colliders();
        }
        let handles = &self.maps.handles;
        let of = |c: &rp::ColliderHandle| handles.collider(region, collider_handle(*c));
        let copied = g.colliders.iter().map(|(_, engine)| Some(*engine));
        copied.eq(rb.colliders().iter().map(of))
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
        let sleeps = rb.is_dynamic() && rb.is_sleeping();
        let there = self.regions[&to].state.seam.ghosts.get(&body);
        let same = there.is_some_and(|g| self.is_copy_of(g, route.region, rb));
        // One that went to another region is still the same body, and so is what its copy touches.
        if same && there.is_some_and(|g| g.from != route.region) {
            let source = rb.colliders().to_vec();
            let ghosts = self.regions.get_mut(&to).map(|w| &mut w.state.seam.ghosts);
            if let Some(g) = ghosts.and_then(|g| g.get_mut(&body)) {
                (g.from, g.source) = (route.region, source);
            }
        }
        if !same {
            let copy = self.copy_of(route, to);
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
        let Some(g) = st.seam.ghosts.get_mut(&body) else {
            return;
        };
        g.new = !same;
        let Some(ghost) = st.bodies.get_mut(g.raw) else {
            return;
        };
        let flag = if sleeps { SLEEPS } else { 0 };
        ghost.user_data = ghost.user_data & !SLEEPS | flag;
        put_copy(ghost, [now, next], [lin, ang]);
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
            c2.is_some_and(|c2| w.state.is_touching(c1, c2))
        };
        in_region(a, b, pair.1) || in_region(b, a, pair.0)
    }

    /// Queues every reported pair of one of these colliders for a look after the next step.
    pub(super) fn check_pairs_of(&mut self, colliders: &[ColliderHandle]) {
        let touching = &self.seams.touching;
        let pairs = colliders.iter().flat_map(|c| touching.of(*c));
        self.seams.check.extend(pairs);
    }

    /// The pairs `body` is in name `to` where they named `from`.
    pub(super) fn rebind_pairs(&mut self, body: BodyHandle, from: Entity, to: Entity) {
        for sides in self.seams.touching.pairs.values_mut() {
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
        let mut impacts: Vec<Pair> = Vec::with_capacity(self.seams.impacts.len());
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
                let sides = [sa, sb];
                if self.seams.touching.insert(pair, sides) {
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
                let is_turned = a > b;
                let (a, b) = pair_of(a, b);
                let pair = (a, b);
                let known = self.seams.impacts.binary_search(&pair).is_ok();
                if known && only.is_none() {
                    // Most pairs: a contact that carries a weight, tick after tick.
                    impacts.push(pair);
                    continue;
                }
                let (Some(sa), Some(sb)) = (self.side(a), self.side(b)) else {
                    continue;
                };
                if !listed(&[sa, sb]) {
                    continue;
                }
                impacts.push(pair);
                if known {
                    continue;
                }
                let (Some(e1), Some(e2)) = (sa.entity, sb.entity) else {
                    continue;
                };
                let mut materials = f.materials;
                if is_turned {
                    materials.reverse();
                }
                out.push(CollisionEvent::Impact {
                    a: e1,
                    b: e2,
                    point: self.grid.origin(id).offset(m3(f.point)),
                    normal,
                    impulse: f.impulse,
                    material_a: materials[0].unwrap_or(sa.material),
                    material_b: materials[1].unwrap_or(sb.material),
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
        impacts.sort_unstable();
        impacts.dedup();
        self.seams.impacts = impacts;
        let mut check = std::mem::take(&mut self.seams.check);
        check.sort_unstable();
        check.dedup();
        for pair in check.drain(..) {
            if self.seams.touching.pairs.contains_key(&pair)
                && !self.touches(pair)
                && let Some(sides) = self.seams.touching.remove(pair)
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
    /// colliders and joints. Moving bodies joined together must be given together, and a static
    /// one never. Handles, velocities,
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
        let kept = desc.steps_in_house().then(|| g.take_kept(moves));
        let joints = g.take_joints(moves.iter().map(|m| m.0), |_| true);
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
        g.put_joints(joints);
        if let Some(kept) = kept {
            g.put_kept(moves, kept);
        }
        g.check_pairs_of(&colliders);
    }

    /// The start of a step: groups, transfers, which regions step, and ghosts (the module
    /// documentation's three parts). `listed` for a subset step.
    pub(super) fn settle_seams(&mut self, dt: f32, listed: Option<&[BodyHandle]>) {
        let matrix = self.desc.matrix.clone();
        let (tick, keep) = (self.state.tick, u64::from(self.desc.rewind_ticks).max(60));
        let g = self.grid.as_deref_mut().expect("grid world");
        let mut s = std::mem::take(&mut g.scratch);
        s.deep.clear();
        loop {
            g.find_near(&mut s, dt, listed);
            s.asked.begin(s.near.len());
            g.find_links(&mut s, &matrix, listed.is_some());
            g.find_moves(&mut s, &matrix, listed.is_some());
            // Every round adds a link, and there are only so many pairs.
            while g.find_partings(&mut s, &matrix, listed.is_some()) {
                g.find_moves(&mut s, &matrix, listed.is_some());
            }
            // Each is noted once, so this ends.
            if !g.finds_deep(&mut s) {
                break;
            }
        }
        self.transfer(&s.moves);
        let g = self.grid.as_deref_mut().expect("grid world");
        g.sync_statics();
        g.sync_far(&s, tick, keep);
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
            g.seams.far.remove(&id);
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
