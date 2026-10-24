//! Ragdolls (PHYS-05): one capsule body per bone, joined to its parent bone with angle limits,
//! spawned from a pose with that pose's velocities.
//!
//! A [`RagdollDesc`] is a list of bones in parent-before-child order. Each bone has a rest
//! transform in model space, a capsule in its own space, a mass and the limits of the joint to
//! its parent. Physics knows nothing of skeletons: animation builds the description from a
//! skeleton and a profile, and turns the bodies back into a pose. Whether a ragdoll is
//! cosmetic or authoritative is the game's choice (which world it spawns in and what reads it);
//! the builder does not decide.

use euc_ecs::Entity;
use euc_math::{Quat, Transform, Vec3, WorldPos};

use crate::{
    BodyDesc, BodyHandle, ColliderDesc, CollisionLayer, JointDesc, JointHandle, JointKind,
    MassProps, PhysicsError, PhysicsMaterialId, PhysicsWorld, ShapeRef,
};

/// Most bones a ragdoll may have.
pub const MAX_RAGDOLL_BONES: usize = 64;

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

/// A ragdoll's bones, collision layer and material.
#[derive(Clone, Debug, PartialEq)]
pub struct RagdollDesc {
    pub bones: Vec<RagdollBone>,
    pub layer: CollisionLayer,
    pub material: PhysicsMaterialId,
    pub linear_damping: f32,
    pub angular_damping: f32,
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
            entity: None,
        }
    }

    /// Refuses no bones or too many, parents that do not come first, and non-finite or
    /// non-positive sizes and masses.
    pub fn validate(&self) -> Result<(), PhysicsError> {
        let bad = |msg: String| Err(PhysicsError::InvalidJoint(format!("ragdoll: {msg}")));
        if self.bones.is_empty() || self.bones.len() > MAX_RAGDOLL_BONES {
            return bad(format!(
                "has {} bones; a ragdoll has 1 to {MAX_RAGDOLL_BONES}",
                self.bones.len()
            ));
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
            let (r, h) = (bone.radius, length + 2.0 * bone.radius);
            // A solid cylinder's moment across its axis, used about all three axes: no worse
            // than the true capsule and stable whichever way the capsule points in the body.
            let across = bone.mass * (3.0 * r * r + h * h) / 12.0;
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
