//! Ragdolls (PHYS-05): one capsule body per bone, joined to its parent bone with angle limits,
//! spawned from a pose with that pose's velocities.
//!
//! A [`RagdollDesc`] is a list of bones in parent-before-child order. Each bone has a rest
//! transform in model space, a capsule in its own space, a mass and the limits of the joint to
//! its parent. Physics knows nothing of skeletons: animation builds the description from a
//! skeleton and a profile, and turns the bodies back into a pose. Whether a ragdoll is
//! cosmetic or authoritative is the game's choice (which world it spawns in and what reads it);
//! the builder does not decide.
//!
//! A ragdoll can be driven toward a pose (PHYS-12b):
//! [`PhysicsWorld::set_ragdoll_drive_targets`] gives each joint a spring toward a rotation, and
//! [`PhysicsWorld::ragdoll_local_pose`] reads the pose back in the same space, which is what
//! animation blends out of.

use euc_ecs::Entity;
use euc_math::{Quat, Transform, Vec3, WorldPos};

use crate::types::unit_quat;
use crate::{
    AxisDrive, BodyDesc, BodyHandle, ColliderDesc, CollisionLayer, JointDesc, JointDrive,
    JointHandle, JointKind, MassProps, PhysicsError, PhysicsMaterialId, PhysicsWorld, ShapeRef,
};

/// Most bones a ragdoll may have.
pub const MAX_RAGDOLL_BONES: usize = 64;

/// The stiffest a ragdoll's drive may be, in hertz.
pub const MAX_RAGDOLL_DRIVE_HZ: f32 = 120.0;

/// How a ragdoll's joints follow their targets at full strength: a damped spring on each joint,
/// scaled to the inertia of what hangs from it, so one drive suits fingers and thighs. Its torque
/// has no limit: a driven ragdoll pushes as hard as its springs ask, so lower the strength to let
/// something hold it back. Nothing drives the root; balance is the caller's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RagdollDrive {
    /// The spring's frequency. Higher follows a moving pose more closely and sags less under
    /// load; lower gives way more when something hits the ragdoll.
    pub frequency_hz: f32,
    /// 1 stops at the target without swinging past it.
    pub damping_ratio: f32,
}

impl Default for RagdollDrive {
    fn default() -> Self {
        Self {
            frequency_hz: 12.0,
            damping_ratio: 1.0,
        }
    }
}

/// The angle limits of a bone's joint to its parent, in radians, about the bone's twist axis
/// (`twist`) and the two axes across it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RagdollLimits {
    /// The axis the bone twists about, in the bone's space; usually along the capsule.
    pub axis: Vec3,
    pub twist: [f32; 2],
    pub swing_y: [f32; 2],
    pub swing_z: [f32; 2],
}

impl RagdollLimits {
    /// A cone of `swing` either way and `twist` either way about `axis`.
    pub fn cone(axis: Vec3, swing: f32, twist: f32) -> Self {
        Self {
            axis,
            twist: [-twist, twist],
            swing_y: [-swing, swing],
            swing_z: [-swing, swing],
        }
    }
}

/// One bone of a ragdoll.
#[derive(Clone, Debug, PartialEq)]
pub struct RagdollBone {
    pub name: String,
    /// The bone it hangs from, an index into [`RagdollDesc::bones`] before this one; `None`
    /// for the root.
    pub parent: Option<usize>,
    /// Rest transform in model space. Joint limits are measured from the rest pose.
    pub rest: Transform,
    /// The capsule's two end centres, in the bone's space.
    pub from: Vec3,
    pub to: Vec3,
    pub radius: f32,
    /// Kilograms.
    pub mass: f32,
    /// Ignored on the root.
    pub limits: RagdollLimits,
}

impl RagdollBone {
    /// A solid cylinder's moment across its axis, used about all three axes: no worse than the
    /// true capsule and stable whichever way the capsule points in the body.
    fn moment(&self) -> f32 {
        let (r, h) = (
            self.radius,
            (self.to - self.from).length() + 2.0 * self.radius,
        );
        self.mass * (3.0 * r * r + h * h) / 12.0
    }
}

/// A ragdoll's bones, collision layer and material.
#[derive(Clone, Debug, PartialEq)]
pub struct RagdollDesc {
    pub bones: Vec<RagdollBone>,
    pub layer: CollisionLayer,
    pub material: PhysicsMaterialId,
    pub linear_damping: f32,
    pub angular_damping: f32,
    /// Used once [`PhysicsWorld::set_ragdoll_drive_targets`] is called.
    pub drive: RagdollDrive,
    /// Reported in events and query hits for every body.
    pub entity: Option<Entity>,
}

impl RagdollDesc {
    pub fn new(bones: Vec<RagdollBone>) -> Self {
        Self {
            bones,
            layer: CollisionLayer::DEFAULT,
            material: PhysicsMaterialId::DEFAULT,
            linear_damping: 0.05,
            angular_damping: 0.5,
            drive: RagdollDrive::default(),
            entity: None,
        }
    }

    /// Refuses no bones or too many, parents that do not come first, non-finite or non-positive
    /// sizes and masses, and a drive above [`MAX_RAGDOLL_DRIVE_HZ`] or with a damping ratio
    /// outside 0 to 10.
    pub fn validate(&self) -> Result<(), PhysicsError> {
        let bad = |msg: String| Err(PhysicsError::InvalidJoint(format!("ragdoll: {msg}")));
        if self.bones.is_empty() || self.bones.len() > MAX_RAGDOLL_BONES {
            return bad(format!(
                "has {} bones; a ragdoll has 1 to {MAX_RAGDOLL_BONES}",
                self.bones.len()
            ));
        }
        let d = self.drive;
        if !(d.frequency_hz > 0.0 && d.frequency_hz <= MAX_RAGDOLL_DRIVE_HZ)
            || !(0.0..=10.0).contains(&d.damping_ratio)
        {
            return bad(format!("the drive is {d:?}"));
        }
        for (i, b) in self.bones.iter().enumerate() {
            if b.parent.is_some_and(|p| p >= i) {
                return bad(format!("bone {} hangs from a bone after it", b.name));
            }
            if i > 0 && b.parent.is_none() {
                return bad(format!("bone {} has no parent; only the first may", b.name));
            }
            let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
            if !(b.radius.is_finite() && b.radius > 0.0 && b.mass.is_finite() && b.mass > 0.0)
                || !finite(b.from)
                || !finite(b.to)
                || !finite(b.rest.translation)
                || !finite(b.limits.axis)
                || b.limits.axis.length() < 1e-6
            {
                return bad(format!("bone {} has a bad size, mass or axis", b.name));
            }
        }
        Ok(())
    }
}

/// A spawned ragdoll: one body per bone, in the description's order, and one joint per bone
/// after the first.
#[derive(Clone, Debug, PartialEq)]
pub struct Ragdoll {
    pub bodies: Vec<BodyHandle>,
    pub joints: Vec<JointHandle>,
    /// Each bone's parent, as in the description.
    pub parents: Vec<Option<usize>>,
    pub drive: RagdollDrive,
    /// What each joint's spring turns, in kg·m²: the inertia about the joint, at rest, of the
    /// bones on its lighter side.
    pub joint_inertias: Vec<f32>,
}

/// A ragdoll's pose in the space its drive targets are given in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RagdollPose {
    /// The first bone's world position.
    pub position: WorldPos,
    /// The first bone's world rotation, then each other bone's rotation in its parent bone's
    /// space.
    pub rotations: Vec<Quat>,
}

/// `a` then `b` applied first: `a * b`.
fn qmul(a: Quat, b: Quat) -> Quat {
    Quat {
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    }
}

/// The rotation that takes +X to `axis`.
fn x_to(axis: Vec3) -> Quat {
    let a = axis.normalize_or_zero();
    let x = Vec3::new(1.0, 0.0, 0.0);
    let d = x.dot(a);
    if d < -0.999_999 {
        return Quat::from_axis_angle(Vec3::UP, std::f32::consts::PI);
    }
    let c = x.cross(a);
    let q = Quat {
        x: c.x,
        y: c.y,
        z: c.z,
        w: 1.0 + d,
    };
    let n = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    Quat {
        x: q.x / n,
        y: q.y / n,
        z: q.z / n,
        w: q.w / n,
    }
}

/// The rotation that takes +Y to `dir`.
fn y_to(dir: Vec3) -> Quat {
    let z90 = Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), -std::f32::consts::FRAC_PI_2);
    // +Y to +X is a quarter turn about -Z; then +X to `dir`.
    qmul(x_to(dir), z90)
}

/// [`Ragdoll::joint_inertias`] for a valid description.
fn joint_inertias(desc: &RagdollDesc) -> Vec<f32> {
    let bones = &desc.bones;
    (1..bones.len())
        .map(|joint| {
            let anchor = bones[joint].rest.translation;
            let mut hangs = [false; MAX_RAGDOLL_BONES];
            let mut sides = [0.0f32; 2];
            for (i, b) in bones.iter().enumerate() {
                hangs[i] = i == joint || b.parent.is_some_and(|p| hangs[p]);
                let centre = b.rest.translation + b.rest.rotation.rotate((b.from + b.to) * 0.5);
                let arm = centre - anchor;
                sides[usize::from(hangs[i])] += b.moment() + b.mass * arm.dot(arm);
            }
            sides[0].min(sides[1])
        })
        .collect()
}

impl PhysicsWorld {
    /// Spawns a ragdoll with each bone at `poses[i]` (world position and rotation of the bone)
    /// moving at `velocities[i]` (the linear velocity of the bone's origin, and the angular
    /// velocity); no velocities is at rest. Joints between neighbours keep no contacts.
    /// Nothing is left behind on an error.
    pub fn spawn_ragdoll(
        &mut self,
        desc: &RagdollDesc,
        poses: &[(WorldPos, Quat)],
        velocities: &[(Vec3, Vec3)],
    ) -> Result<Ragdoll, PhysicsError> {
        desc.validate()?;
        let n = desc.bones.len();
        if poses.len() != n || (velocities.len() != n && !velocities.is_empty()) {
            return Err(PhysicsError::InvalidJoint(format!(
                "ragdoll: {} poses and {} velocities for {n} bones",
                poses.len(),
                velocities.len()
            )));
        }
        let mut ragdoll = Ragdoll {
            bodies: Vec::with_capacity(n),
            joints: Vec::with_capacity(n.saturating_sub(1)),
            parents: desc.bones.iter().map(|b| b.parent).collect(),
            drive: desc.drive,
            joint_inertias: joint_inertias(desc),
        };
        let result = self.build_ragdoll(desc, poses, velocities, &mut ragdoll);
        if let Err(e) = result {
            self.destroy_ragdoll(&ragdoll);
            return Err(e);
        }
        Ok(ragdoll)
    }

    fn build_ragdoll(
        &mut self,
        desc: &RagdollDesc,
        poses: &[(WorldPos, Quat)],
        velocities: &[(Vec3, Vec3)],
        out: &mut Ragdoll,
    ) -> Result<(), PhysicsError> {
        for (i, bone) in desc.bones.iter().enumerate() {
            let (position, rotation) = poses[i];
            let (linear, angular) = velocities
                .get(i)
                .copied()
                .unwrap_or((Vec3::ZERO, Vec3::ZERO));
            let axis = bone.to - bone.from;
            let length = axis.length();
            let centre = (bone.from + bone.to) * 0.5;
            let r = bone.radius;
            let across = bone.moment();
            let body = self.create_body(&BodyDesc {
                rotation,
                // The velocity given is the bone's origin's; the body moves its centre of mass.
                linear_velocity: linear + angular.cross(rotation.rotate(centre)),
                angular_velocity: angular,
                mass: MassProps::Explicit {
                    mass: bone.mass,
                    center_of_mass: centre,
                    inertia: Vec3::new(across, across, across),
                },
                linear_damping: desc.linear_damping,
                angular_damping: desc.angular_damping,
                entity: desc.entity,
                ..BodyDesc::dynamic(position)
            })?;
            out.bodies.push(body);
            let shape = if length > 1e-5 {
                ShapeRef::capsule(length * 0.5, r)
            } else {
                ShapeRef::sphere(r)
            };
            self.attach_collider(
                body,
                &ColliderDesc {
                    local: Transform {
                        translation: centre,
                        rotation: if length > 1e-5 {
                            y_to(axis)
                        } else {
                            Quat::IDENTITY
                        },
                        scale: Vec3::ONE,
                    },
                    material: desc.material,
                    layer: desc.layer,
                    entity: desc.entity,
                    ..ColliderDesc::new(shape)
                },
            )?;
            let Some(p) = bone.parent else {
                continue;
            };
            // The child's rest in its parent's space, turned so the frame's X is the twist
            // axis; the child's frame is that axis in its own space.
            let parent = &desc.bones[p].rest;
            let inv = parent.rotation.inverse();
            let local_t = inv.rotate(bone.rest.translation - parent.translation);
            let local_r = qmul(inv, bone.rest.rotation);
            let twist = x_to(bone.limits.axis);
            let l = bone.limits;
            out.joints.push(self.create_joint(&JointDesc {
                frame_a: Transform {
                    translation: local_t,
                    rotation: qmul(local_r, twist),
                    scale: Vec3::ONE,
                },
                frame_b: Transform {
                    translation: Vec3::ZERO,
                    rotation: twist,
                    scale: Vec3::ONE,
                },
                entity: desc.entity,
                ..JointDesc::new(
                    out.bodies[p],
                    Some(body),
                    JointKind::SphericalLimited {
                        twist: l.twist,
                        swing_y: l.swing_y,
                        swing_z: l.swing_z,
                    },
                )
            })?);
        }
        Ok(())
    }

    /// Every bone's world position and rotation, in the description's order.
    pub fn ragdoll_pose(&self, ragdoll: &Ragdoll) -> Option<Vec<(WorldPos, Quat)>> {
        ragdoll.bodies.iter().map(|b| self.body_pose(*b)).collect()
    }

    /// Turns the ragdoll's joints toward a pose with springs: `targets[i]` is bone `i`'s rotation
    /// in its parent bone's space, one per bone in the description's order. The first bone has no
    /// joint, so its target is ignored: nothing here holds the ragdoll up or moves it about.
    ///
    /// `strength`, from 0 to 1, scales the springs of [`RagdollDesc::drive`] and their damping
    /// together, so a weaker drive sags and lags more but swings no more. At 0 the joints go
    /// limp, as when spawned. The targets hold until the next call. A pose that moves is given
    /// every tick; the ragdoll follows it about `damping_ratio / (π · frequency_hz)` seconds
    /// behind at full strength. A target outside a joint's limits is
    /// moved to them.
    ///
    /// Bodies wake only when a target or the strength changes, so a ragdoll held in one pose
    /// still falls asleep. A full snapshot keeps the drive. A body-state snapshot does not: give
    /// the targets again for each re-simulated tick, as with any input. Nothing changes on an
    /// error.
    pub fn set_ragdoll_drive_targets(
        &mut self,
        ragdoll: &Ragdoll,
        targets: &[Quat],
        strength: f32,
    ) -> Result<(), PhysicsError> {
        let n = ragdoll.bodies.len();
        if targets.len() != n {
            return Err(PhysicsError::InvalidValue(format!(
                "{} drive targets for {n} ragdoll bones",
                targets.len()
            )));
        }
        if !(0.0..=1.0).contains(&strength) {
            return Err(PhysicsError::InvalidValue(format!(
                "ragdoll drive strength is {strength}"
            )));
        }
        for q in targets {
            unit_quat("ragdoll drive target", *q)?;
        }
        for j in &ragdoll.joints {
            if !self.contains_joint(*j) {
                return Err(PhysicsError::StaleHandle(j.to_bits()));
            }
        }
        let omega = std::f32::consts::TAU * ragdoll.drive.frequency_hz;
        let stiffness = strength * omega * omega;
        let damping = 2.0 * ragdoll.drive.damping_ratio * strength.sqrt() * omega;
        let mut changed = false;
        for ((joint, target), inertia) in ragdoll
            .joints
            .iter()
            .zip(targets.iter().skip(1))
            .zip(&ragdoll.joint_inertias)
        {
            let spring = AxisDrive {
                stiffness: stiffness * inertia,
                damping: damping * inertia,
                max_force: None,
            };
            let drive = (stiffness > 0.0).then_some(JointDrive {
                rotation: unit_quat("ragdoll drive target", *target)?,
                angular: [spring; 3],
                ..JointDrive::default()
            });
            changed |= self.drive_joint(*joint, drive.as_ref(), true)?;
        }
        if changed {
            for b in &ragdoll.bodies {
                self.wake_up(*b)?;
            }
        }
        Ok(())
    }

    /// The ragdoll's pose in the space of its drive targets, into `out`, reusing its buffer:
    /// what animation blends out of, and as targets, the drive that holds the ragdoll as it is.
    /// On an error `out` is not a pose.
    pub fn ragdoll_local_pose(
        &self,
        ragdoll: &Ragdoll,
        out: &mut RagdollPose,
    ) -> Result<(), PhysicsError> {
        out.rotations.clear();
        for (i, b) in ragdoll.bodies.iter().enumerate() {
            let (position, rotation) = self
                .body_pose(*b)
                .ok_or(PhysicsError::StaleHandle(b.to_bits()))?;
            if i == 0 {
                out.position = position;
            }
            out.rotations.push(rotation);
        }
        // Children come after their parents, so going backwards every parent is still in world
        // space when it is read.
        for (i, parent) in ragdoll.parents.iter().enumerate().rev() {
            if let Some(p) = parent {
                out.rotations[i] = qmul(out.rotations[*p].inverse(), out.rotations[i]);
            }
        }
        Ok(())
    }

    /// Whether every body of the ragdoll is asleep.
    pub fn ragdoll_asleep(&self, ragdoll: &Ragdoll) -> bool {
        ragdoll
            .bodies
            .iter()
            .all(|b| self.is_sleeping(*b).unwrap_or(true))
    }

    /// Removes the ragdoll's joints and bodies. Handles already gone are skipped.
    pub fn destroy_ragdoll(&mut self, ragdoll: &Ragdoll) {
        for j in &ragdoll.joints {
            if self.contains_joint(*j) {
                let _ = self.destroy_joint(*j);
            }
        }
        for b in &ragdoll.bodies {
            if self.contains_body(*b) {
                let _ = self.destroy_body(*b);
            }
        }
    }
}
