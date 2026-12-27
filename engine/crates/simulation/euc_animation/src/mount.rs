//! Mounts (ANIM-09): a rider seated on a socket of its mount, and a pose layer that leans the
//! rider into the mount's acceleration.
//!
//! A rider carries a [`RiderSeat`] naming its mount and a socket or joint of the mount's
//! skeleton. `anim.mounts` runs after `anim.evaluate` and before `anim.sockets` on every side:
//! for each rider, in entity order, it puts the rider's model frame on the seat (the mount's
//! placement, then the seat in the mount's evaluated pose, then the seat's `offset`) and writes
//! the rider's `WorldTransform` from it, undoing the rider's own [`crate::ModelFacing`]. A seat
//! whose socket has an identity rotation faces the rider the way the mount's model faces. From
//! insertion the rider eases from where it stood onto the seat over `blend_s`, so a mount
//! montage that ends near the seat does not pop.
//!
//! A rider with a [`RiderLean`] then has its evaluated pose tilted toward the mount's
//! acceleration, eased and limited. The acceleration is measured from the mount's
//! `WorldTransform` over the last three ticks.
//!
//! Mounting and dismounting are a gameplay montage with a [`crate::MotionWarp`] to the seat
//! ([`seat_placement`]) or beside the mount, then inserting or removing the seat. The rider's
//! capsule and movement while seated are gameplay's (ANIM-25): `anim.mounts` only writes the
//! transform. `euc_gameplay_net` replicates the seat (`NetRiderSeat`, ANIM-26); the lean is
//! cosmetic and stays local.
//!
//! A seat on [`SocketAttach::Entity`] is on the mount's own frame (GAME-15): a vehicle has no
//! skeleton. Its frame is the mount's `WorldTransform` and the rider's *entity* goes there, so
//! neither one's [`crate::ModelFacing`] turns it. It eases on in the mount's frame, whatever the
//! mount's speed.
//!
//! A rider whose mount has no pose or graph, or no such socket or joint, keeps its last
//! transform and counts one error in [`AnimStats::mount_errors`]; the tick never panics.

use euc_ecs::{Component, Entity, QueryState, With, World};
use euc_math::{det, Quat, Transform, Vec3, WorldPos};
use euc_physics::{PhysicsWorld, WorldTransform};

use crate::ik::global;
use crate::math::{compose, nlerp, qnorm, vfinite};
use crate::pose::Placement;
use crate::{placement_of, AnimError, AnimGraphInstance, AnimStats, BoneFlag, ModelFacing, Pose};
use crate::{Skeleton, SocketAttach};

/// System name, after [`crate::EVALUATE`] and before [`crate::SOCKETS`].
pub const MOUNTS: &str = "anim.mounts";

/// Most joints a [`RiderLean`] tilts.
pub const MAX_LEAN_JOINTS: usize = 8;

/// Standard gravity, for leans per g.
const G: f32 = 9.806_65;

/// Seats this entity on a socket or joint of `mount`. See the module docs.
#[derive(Clone, Debug, PartialEq)]
pub struct RiderSeat {
    pub mount: Entity,
    pub seat: SocketAttach,
    /// Applied after the socket or joint, in its space.
    pub offset: Transform,
    /// Seconds to ease from where the rider stood onto the seat; 0 snaps.
    pub blend_s: f32,
    /// Where it stood; in the mount's frame for a seat on the entity.
    from: Option<WorldTransform>,
    elapsed_s: f32,
    /// The mount's last two positions, newest first, for its acceleration.
    track: [Option<WorldPos>; 2],
}

impl Component for RiderSeat {}

impl RiderSeat {
    /// Seats on `seat` with no offset, easing on over 0.2 s.
    pub fn new(mount: Entity, seat: SocketAttach) -> Self {
        Self {
            mount,
            seat,
            offset: Transform::IDENTITY,
            blend_s: 0.2,
            from: None,
            elapsed_s: 0.0,
            track: [None; 2],
        }
    }

    /// Eases on from `from`, in the mount's frame, for a seat on [`SocketAttach::Entity`]. Without
    /// it the rider eases on from where it is when the seat first places it.
    pub fn easing_from(mut self, from: Transform) -> Self {
        if self.seat == SocketAttach::Entity {
            self.from = Some(WorldTransform {
                position: WorldPos::ORIGIN.offset(from.translation),
                rotation: from.rotation,
            });
        }
        self
    }

    /// The ease onto the seat is over.
    pub fn seated(&self) -> bool {
        self.elapsed_s >= self.blend_s
    }

    /// How far the rider has eased onto the seat, 0 to 1.
    pub fn blend(&self) -> f32 {
        if self.blend_s > 0.0 {
            (self.elapsed_s / self.blend_s).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
}

/// Where a rider's model frame sits on `mount`'s `seat` (plus `offset`) this tick: the mount's
/// placement, then the seat in the mount's pose. `None` when the mount has no pose or graph, or
/// no such socket or joint. A mount montage warps to its position, and to its yaw less the
/// rider's [`ModelFacing`]. On [`SocketAttach::Entity`] it is where the rider's *entity* goes, and
/// needs only the mount's `WorldTransform`.
pub fn seat_placement(
    world: &World,
    mount: Entity,
    seat: &SocketAttach,
    offset: &Transform,
) -> Option<Placement> {
    if *seat == SocketAttach::Entity {
        let on = on_entity(world, mount, offset)?;
        return Some(Placement::new(on.position, on.rotation));
    }
    let instance = world.get::<AnimGraphInstance>(mount)?;
    let pose = world.get::<Pose>(mount)?;
    let skeleton = &instance.graph().skeleton;
    let mut model = vec![Transform::IDENTITY; skeleton.len()];
    pose.model_transforms(skeleton, &mut model);
    seat_in(world, mount, seat, offset, skeleton, &model)
}

fn on_entity(world: &World, mount: Entity, offset: &Transform) -> Option<WorldTransform> {
    let frame = world.get::<WorldTransform>(mount)?;
    Some(within(frame, offset.translation, offset.rotation))
}

fn within(frame: &WorldTransform, at: Vec3, turned: Quat) -> WorldTransform {
    WorldTransform {
        position: frame.position.offset(frame.rotation.rotate(at)),
        rotation: qnorm(frame.rotation * turned),
    }
}

fn seat_in(
    world: &World,
    mount: Entity,
    seat: &SocketAttach,
    offset: &Transform,
    skeleton: &Skeleton,
    model: &[Transform],
) -> Option<Placement> {
    let local = match seat {
        SocketAttach::SocketName(name) => skeleton.socket_model(name, model)?,
        SocketAttach::Joint(j) => *model.get(usize::from(*j))?,
        SocketAttach::Entity => return None,
    };
    let local = compose(&local, offset);
    let placement = placement_of(world, mount);
    Some(Placement::new(
        placement.to_world(local.translation),
        qnorm(placement.rotation * local.rotation),
    ))
}

/// Tilts a rider's spine into its mount's acceleration: into a turn, forward as it speeds up,
/// back as it slows. The tilt eases toward its target and is shared out over up to
/// [`MAX_LEAN_JOINTS`] joints, parent first, so the body bends rather than pivoting at one
/// joint. Applied by `anim.mounts` to a seated rider's evaluated pose.
#[derive(Clone, Debug, PartialEq)]
pub struct RiderLean {
    /// The rider model's facing axis, in model space (+Z for a glTF rig).
    pub forward: Vec3,
    /// Radians of side tilt per g of sideways acceleration; positive leans into turns.
    pub roll_per_g: f32,
    /// Radians of forward tilt per g of forward acceleration; positive leans forward as the
    /// mount speeds up.
    pub pitch_per_g: f32,
    /// Most the tilt goes, radians.
    pub max_angle: f32,
    /// Seconds for the tilt to close 1 - 1/e of the gap to its target; 0 snaps.
    pub ease_s: f32,
    /// 0 leaves the pose alone, 1 tilts fully.
    pub weight: f32,
    joints: [(u16, f32); MAX_LEAN_JOINTS],
    len: u8,
    /// The eased tilt: a level vector in model space toward which the top leans, its length
    /// the angle in radians.
    tilt: Vec3,
}

impl Component for RiderLean {}

impl RiderLean {
    /// Leans `joints` (name and share of the tilt; shares are normalised to sum to 1), with
    /// gains of 0.35 rad of roll and 0.15 rad of pitch per g, at most 0.35 rad, easing over
    /// 0.15 s.
    pub fn new(skeleton: &Skeleton, joints: &[(&str, f32)]) -> Result<Self, AnimError> {
        if joints.is_empty() || joints.len() > MAX_LEAN_JOINTS {
            return Err(AnimError::Ik(format!(
                "a rider lean takes 1 to {MAX_LEAN_JOINTS} joints, not {}",
                joints.len()
            )));
        }
        let mut list = [(0u16, 0.0f32); MAX_LEAN_JOINTS];
        let mut sum = 0.0f32;
        for (slot, (name, share)) in list.iter_mut().zip(joints) {
            let j = skeleton
                .find(name)
                .ok_or_else(|| AnimError::Ik(format!("no joint named {name}")))?;
            if !(share.is_finite() && *share >= 0.0) {
                return Err(AnimError::Ik(format!("lean share of {name} is not >= 0")));
            }
            *slot = (j, *share);
            sum += share;
        }
        if sum <= 0.0 {
            return Err(AnimError::Ik("lean shares sum to 0".into()));
        }
        let n = joints.len();
        list[..n].sort_by_key(|(j, _)| *j);
        if list[..n].windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(AnimError::Ik("a lean joint is listed twice".into()));
        }
        for (_, share) in &mut list[..n] {
            *share /= sum;
        }
        Ok(Self {
            forward: Vec3::new(0.0, 0.0, 1.0),
            roll_per_g: 0.35,
            pitch_per_g: 0.15,
            max_angle: 0.35,
            ease_s: 0.15,
            weight: 1.0,
            joints: list,
            len: n as u8,
            tilt: Vec3::ZERO,
        })
    }

    /// The joints and their shares, parent first.
    pub fn joints(&self) -> &[(u16, f32)] {
        &self.joints[..self.len as usize]
    }

    /// The eased tilt: a level model-space vector toward which the top leans, its length the
    /// angle in radians.
    pub fn tilt(&self) -> Vec3 {
        self.tilt
    }

    /// The tilt the acceleration `accel_model` (model space, m/s²) asks for, before easing.
    pub fn target(&self, accel_model: Vec3) -> Vec3 {
        if !vfinite(accel_model) {
            return Vec3::ZERO;
        }
        let level = Vec3::new(accel_model.x, 0.0, accel_model.z);
        let f = Vec3::new(self.forward.x, 0.0, self.forward.z).normalize_or_zero();
        let along = f * level.dot(f);
        let side = level - along;
        let t = (along * self.pitch_per_g + side * self.roll_per_g) * (1.0 / G);
        let max = if self.max_angle.is_finite() {
            self.max_angle.max(0.0)
        } else {
            0.0
        };
        let len = t.length();
        if len > max && len > 0.0 {
            t * (max / len)
        } else if vfinite(t) {
            t
        } else {
            Vec3::ZERO
        }
    }

    /// Eases the tilt toward [`Self::target`] over `dt_s`.
    pub fn step(&mut self, accel_model: Vec3, dt_s: f32) {
        let target = self.target(accel_model);
        let k = if self.ease_s > 0.0 && dt_s.is_finite() {
            1.0 - det::exp(-dt_s.max(0.0) / self.ease_s)
        } else {
            1.0
        };
        self.tilt = self.tilt + (target - self.tilt) * k;
        if !vfinite(self.tilt) {
            self.tilt = Vec3::ZERO;
        }
    }

    /// Tilts the pose by the eased tilt, joint by joint, parent first.
    pub fn apply(&self, pose: &mut Pose, skeleton: &Skeleton) -> Result<(), AnimError> {
        let n = pose.len().min(skeleton.len());
        if self.joints().iter().any(|(j, _)| *j as usize >= n) {
            return Err(AnimError::Ik("lean joint out of range".into()));
        }
        let w = if self.weight.is_finite() {
            self.weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let angle = self.tilt.length() * w;
        if angle <= 0.0 {
            return Ok(());
        }
        // Turning +Y about up × tilt moves the top toward the tilt.
        let axis = Vec3::new(0.0, 1.0, 0.0).cross(self.tilt * (1.0 / self.tilt.length()));
        for &(j, share) in self.joints() {
            let half = 0.5 * angle * share;
            let (s, c) = (det::sin(half), det::cos(half));
            let turn = Quat {
                x: axis.x * s,
                y: axis.y * s,
                z: axis.z * s,
                w: c,
            };
            let g = global(pose, skeleton, j);
            let parent = skeleton
                .parent(j)
                .map_or(skeleton.origin, |p| global(pose, skeleton, p));
            let local = qnorm(parent.rotation.inverse() * (turn * g.rotation));
            if !(local.x.is_finite() && local.w.is_finite()) {
                return Err(AnimError::IkDiverged);
            }
            pose.rotation[j as usize] = local;
            pose.flags[j as usize] = BoneFlag::Ik;
        }
        Ok(())
    }
}

/// `anim.mounts`: seats every rider and leans it. Keeps its query and scratch lists between
/// ticks.
#[derive(Default)]
pub(crate) struct Mounts {
    riders: Option<QueryState<Entity, With<RiderSeat>>>,
    list: Vec<Entity>,
    model: Vec<Transform>,
}

impl Mounts {
    /// Where the rider's entity goes, from its model's frame on the seat.
    fn on_skeleton(
        &mut self,
        world: &World,
        rider: Entity,
        spec: &RiderSeat,
    ) -> Option<WorldTransform> {
        let mount = spec.mount;
        let instance = world.get::<AnimGraphInstance>(mount)?;
        let pose = world.get::<Pose>(mount)?;
        let skeleton = &instance.graph().skeleton;
        self.model.clear();
        self.model.resize(skeleton.len(), Transform::IDENTITY);
        pose.model_transforms(skeleton, &mut self.model);
        let model = &self.model;
        let on_seat = seat_in(world, mount, &spec.seat, &spec.offset, skeleton, model)?;
        let facing = world.get::<ModelFacing>(rider).map_or(0.0, |f| f.0);
        let unturn = Quat::from_axis_angle(Vec3::UP, -facing);
        Some(WorldTransform {
            position: on_seat.position,
            rotation: qnorm(on_seat.rotation * unturn),
        })
    }

    pub(crate) fn run(&mut self, world: &mut World) {
        let riders = self.riders.get_or_insert_with(|| QueryState::new(world));
        self.list.clear();
        self.list.extend(riders.iter(world));
        if self.list.is_empty() {
            return;
        }
        self.list.sort_unstable_by_key(|e| e.to_bits());
        let dt = world
            .resource::<PhysicsWorld>()
            .map_or(1.0 / 60.0, |p| p.desc().tick_dt());
        let mut errors = 0u32;
        let mut last_error = None;
        for i in 0..self.list.len() {
            let rider = self.list[i];
            let Some(spec) = world.get::<RiderSeat>(rider) else {
                continue;
            };
            let mount = spec.mount;
            let entity_seat = spec.seat == SocketAttach::Entity;
            // The seat is read in place: nothing is cloned.
            let found = if entity_seat {
                on_entity(world, mount, &spec.offset)
            } else {
                self.on_skeleton(world, rider, spec)
            };
            let Some(want) = found else {
                errors += 1;
                last_error = Some(format!(
                    "rider {rider:?} on {mount:?}: no pose, graph or {:?}",
                    spec.seat
                ));
                continue;
            };
            let (mut from, mut elapsed_s, blend_s, track) =
                (spec.from, spec.elapsed_s, spec.blend_s, spec.track);
            let frame = world.get::<WorldTransform>(mount).copied();
            let frame = frame.filter(|_| entity_seat);
            let from = *from.get_or_insert_with(|| {
                let stood = world.get::<WorldTransform>(rider).copied().unwrap_or(want);
                frame.map_or(stood, |frame| {
                    let back = frame.rotation.inverse();
                    let at = back.rotate(stood.position.relative_to(frame.position));
                    WorldTransform {
                        position: WorldPos::ORIGIN.offset(at),
                        rotation: qnorm(back * stood.rotation),
                    }
                })
            });
            elapsed_s += dt;
            let b = if blend_s > 0.0 {
                (elapsed_s / blend_s).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let placed = if b >= 1.0 {
                want
            } else {
                let from = frame.map_or(from, |frame| {
                    let at = from.position.relative_to(WorldPos::ORIGIN);
                    within(&frame, at, from.rotation)
                });
                WorldTransform {
                    position: from
                        .position
                        .offset(want.position.relative_to(from.position) * b),
                    rotation: nlerp(from.rotation, want.rotation, b),
                }
            };
            let _ = world.insert(rider, placed);
            // The mount's acceleration, by finite differences of its last three positions.
            let now = world.get::<WorldTransform>(mount).map(|t| t.position);
            let accel = match (now, track) {
                (Some(p0), [Some(p1), Some(p2)]) if dt > 0.0 => {
                    let v0 = p0.relative_to(p1) * (1.0 / dt);
                    let v1 = p1.relative_to(p2) * (1.0 / dt);
                    (v0 - v1) * (1.0 / dt)
                }
                _ => Vec3::ZERO,
            };
            if let Some(seat) = world.get_mut::<RiderSeat>(rider) {
                seat.from = Some(from);
                seat.elapsed_s = elapsed_s;
                seat.track = [now, track[0]];
            }
            let Some(mut lean) = world.get::<RiderLean>(rider).cloned() else {
                continue;
            };
            let model_accel = placement_of(world, rider).rotation.inverse().rotate(accel);
            lean.step(model_accel, dt);
            let result = (|| {
                let skeleton = world
                    .get::<AnimGraphInstance>(rider)
                    .map(|i| std::sync::Arc::clone(&i.graph().skeleton))?;
                let pose = world.get_mut::<Pose>(rider)?;
                Some(lean.apply(pose, &skeleton))
            })();
            if let Some(Err(err)) = result {
                errors += 1;
                last_error = Some(format!("rider {rider:?} lean: {err}"));
            }
            let _ = world.insert(rider, lean);
        }
        if errors > 0 {
            if world.resource::<AnimStats>().is_none() {
                world.insert_resource(AnimStats::default());
            }
            if let Some(stats) = world.resource_mut::<AnimStats>() {
                stats.mount_errors += errors;
                stats.last_error = last_error;
            }
        }
    }
}
