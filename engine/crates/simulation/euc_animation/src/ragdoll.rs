//! Ragdolls from skeletons (PHYS-05): a [`RagdollProfile`] (RON) names the joints that get a
//! capsule, and [`RagdollRig`] turns it into physics' [`RagdollDesc`], spawns it from a pose with
//! that pose's velocities, and reads the bodies back into a pose.

use euc_math::{Quat, Transform, Vec3, WorldPos};
use euc_physics::{PhysicsError, PhysicsWorld, Ragdoll, RagdollBone, RagdollDesc, RagdollLimits};
use serde::{Deserialize, Serialize};

use crate::math::{compose, qmul, qnorm};
use crate::{AnimError, BoneFlag, Placement, Pose, Skeleton};

/// A bone's world position and rotation.
pub type BonePose = (WorldPos, Quat);
/// A bone's linear velocity (of its origin) and angular velocity.
pub type BoneVelocity = (Vec3, Vec3);

/// Where a ragdoll bone's capsule ends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CapsuleEnd {
    /// At another joint's rest position (usually the child).
    Joint(String),
    /// At an offset in the bone's own space (a head, a hand).
    Offset((f32, f32, f32)),
}

/// One bone of a profile: a joint, its capsule, its mass and its joint limits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RagdollBoneDecl {
    pub joint: String,
    pub end: CapsuleEnd,
    pub radius: f32,
    /// Kilograms.
    pub mass: f32,
    /// Radians either way across the bone, and about it.
    #[serde(default = "default_swing")]
    pub swing: f32,
    #[serde(default = "default_twist")]
    pub twist: f32,
}

fn default_swing() -> f32 {
    0.6
}

fn default_twist() -> f32 {
    0.3
}

/// Which joints of a skeleton become ragdoll bodies (`.mragdoll`, RON). Bones are listed parent
/// before child; each hangs from its nearest listed ancestor.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RagdollProfile {
    pub bones: Vec<RagdollBoneDecl>,
}

impl RagdollProfile {
    pub fn from_ron(text: &str) -> Result<Self, AnimError> {
        euc_reflect::from_ron(text).map_err(|e| AnimError::Skeleton(e.to_string()))
    }

    pub fn to_ron(&self) -> Result<String, AnimError> {
        euc_reflect::to_ron(self).map_err(|e| AnimError::Skeleton(e.to_string()))
    }
}

/// A profile bound to a skeleton: physics' description and the joint each body drives.
#[derive(Clone, Debug, PartialEq)]
pub struct RagdollRig {
    pub desc: RagdollDesc,
    /// Per ragdoll bone, its skeleton joint.
    pub joints: Vec<u16>,
    /// [`Skeleton::hash`].
    pub skeleton: u64,
}

fn physics(e: PhysicsError) -> AnimError {
    AnimError::Skeleton(format!("ragdoll: {e}"))
}

impl RagdollRig {
    /// Binds `profile` to `skeleton`. Refuses unknown joints, a joint listed twice, a bone
    /// listed before its ancestor, and anything physics refuses.
    pub fn new(profile: &RagdollProfile, skeleton: &Skeleton) -> Result<Self, AnimError> {
        let bad = |msg: String| Err(AnimError::Skeleton(format!("ragdoll: {msg}")));
        let mut model = vec![Transform::IDENTITY; skeleton.len()];
        Pose::rest(skeleton).model_transforms(skeleton, &mut model);
        let find = |name: &str| {
            skeleton
                .find(name)
                .ok_or_else(|| AnimError::Skeleton(format!("ragdoll: no joint named {name}")))
        };
        let mut joints: Vec<u16> = Vec::with_capacity(profile.bones.len());
        let mut bones = Vec::with_capacity(profile.bones.len());
        for decl in &profile.bones {
            let j = find(&decl.joint)?;
            if joints.contains(&j) {
                return bad(format!("joint {} is listed twice", decl.joint));
            }
            // The nearest listed ancestor.
            let mut parent = None;
            let mut up = skeleton.parent(j);
            while let Some(a) = up {
                if let Some(i) = joints.iter().position(|k| *k == a) {
                    parent = Some(i);
                    break;
                }
                up = skeleton.parent(a);
            }
            if parent.is_none() && !joints.is_empty() {
                return bad(format!(
                    "joint {} has no listed ancestor; list the root bone first",
                    decl.joint
                ));
            }
            let rest = Transform {
                scale: Vec3::ONE,
                ..model[j as usize]
            };
            let to = match &decl.end {
                CapsuleEnd::Joint(name) => {
                    let e = model[find(name)? as usize].translation;
                    rest.rotation.inverse().rotate(e - rest.translation)
                }
                CapsuleEnd::Offset((x, y, z)) => Vec3::new(*x, *y, *z),
            };
            let axis = if to.length() > 1e-5 {
                to.normalize_or_zero()
            } else {
                Vec3::UP
            };
            if [decl.swing, decl.twist]
                .iter()
                .any(|v| !(v.is_finite() && *v >= 0.0))
            {
                return bad(format!("joint {} has bad limits", decl.joint));
            }
            joints.push(j);
            bones.push(RagdollBone {
                name: decl.joint.clone(),
                parent,
                rest,
                from: Vec3::ZERO,
                to,
                radius: decl.radius,
                mass: decl.mass,
                limits: RagdollLimits::cone(axis, decl.swing, decl.twist),
            });
        }
        let desc = RagdollDesc::new(bones);
        desc.validate().map_err(physics)?;
        Ok(Self {
            desc,
            joints,
            skeleton: skeleton.hash,
        })
    }

    fn check(&self, skeleton: &Skeleton, pose: &Pose) -> Result<(), AnimError> {
        for hash in [skeleton.hash, pose.skeleton] {
            if hash != self.skeleton {
                return Err(AnimError::SkeletonMismatch {
                    clip: self.skeleton,
                    pose: hash,
                });
            }
        }
        Ok(())
    }

    /// Each bone's world transform for `pose` placed at `placement`, and its velocity from
    /// `previous` (the pose and placement `dt_s` earlier). No previous pose is no velocity.
    pub fn spawn_state(
        &self,
        skeleton: &Skeleton,
        pose: &Pose,
        placement: Placement,
        previous: Option<(&Pose, Placement)>,
        dt_s: f32,
    ) -> Result<(Vec<BonePose>, Vec<BoneVelocity>), AnimError> {
        self.check(skeleton, pose)?;
        let now = self.world(skeleton, pose, placement);
        let Some((prev_pose, prev_place)) = previous else {
            return Ok((now, Vec::new()));
        };
        self.check(skeleton, prev_pose)?;
        if !(dt_s.is_finite() && dt_s > 0.0) {
            return Err(AnimError::Skeleton(format!("ragdoll: dt is {dt_s}")));
        }
        let before = self.world(skeleton, prev_pose, prev_place);
        let velocities = now
            .iter()
            .zip(&before)
            .map(|((p1, q1), (p0, q0))| {
                let linear = p1.relative_to(*p0) * (1.0 / dt_s);
                let mut d = qnorm(qmul(*q1, q0.inverse()));
                if d.w < 0.0 {
                    d = Quat {
                        x: -d.x,
                        y: -d.y,
                        z: -d.z,
                        w: -d.w,
                    };
                }
                let s = Vec3::new(d.x, d.y, d.z);
                let sin = s.length();
                // Through `det`, so strict mode gives the same velocities on every OS (PHYS-40).
                let angle = 2.0 * euc_math::det::atan2(sin, d.w);
                let angular = if sin > 1e-7 {
                    s * (angle / sin / dt_s)
                } else {
                    s * (2.0 / dt_s)
                };
                (linear, angular)
            })
            .collect();
        Ok((now, velocities))
    }

    fn world(
        &self,
        skeleton: &Skeleton,
        pose: &Pose,
        placement: Placement,
    ) -> Vec<(WorldPos, Quat)> {
        let mut model = vec![Transform::IDENTITY; skeleton.len()];
        pose.model_transforms(skeleton, &mut model);
        self.joints
            .iter()
            .map(|j| {
                let m = model[*j as usize];
                (
                    placement.to_world(m.translation),
                    qnorm(qmul(placement.rotation, m.rotation)),
                )
            })
            .collect()
    }

    /// Spawns the ragdoll in `world` from [`RagdollRig::spawn_state`].
    pub fn spawn(
        &self,
        world: &mut PhysicsWorld,
        skeleton: &Skeleton,
        pose: &Pose,
        placement: Placement,
        previous: Option<(&Pose, Placement)>,
        dt_s: f32,
    ) -> Result<Ragdoll, AnimError> {
        let (poses, velocities) = self.spawn_state(skeleton, pose, placement, previous, dt_s)?;
        world
            .spawn_ragdoll(&self.desc, &poses, &velocities)
            .map_err(physics)
    }

    /// Writes the bodies' transforms (from [`PhysicsWorld::ragdoll_pose`]) into `pose`, seen
    /// from `placement`: each ragdoll joint takes the body's rotation (and the root body's
    /// position), flagged [`BoneFlag::Physics`]; other joints keep their local transforms and
    /// follow their parents.
    pub fn write_pose(
        &self,
        skeleton: &Skeleton,
        bodies: &[(WorldPos, Quat)],
        placement: Placement,
        pose: &mut Pose,
    ) -> Result<(), AnimError> {
        self.check(skeleton, pose)?;
        if bodies.len() != self.joints.len() {
            return Err(AnimError::Skeleton(format!(
                "ragdoll: {} bodies for {} bones",
                bodies.len(),
                self.joints.len()
            )));
        }
        let unplace = placement.rotation.inverse();
        let mut target: Vec<Option<(usize, Transform)>> = vec![None; skeleton.len()];
        for (i, (j, (p, q))) in self.joints.iter().zip(bodies).enumerate() {
            target[*j as usize] = Some((
                i,
                Transform {
                    translation: placement.to_model(*p),
                    rotation: qnorm(qmul(unplace, *q)),
                    scale: Vec3::ONE,
                },
            ));
        }
        let mut model = vec![Transform::IDENTITY; skeleton.len()];
        for j in 0..skeleton.len() {
            let parent = match skeleton.parent(j as u16) {
                Some(p) => model[p as usize],
                None => skeleton.origin,
            };
            let mut local = pose.local(j);
            if let Some((i, t)) = target[j] {
                local.rotation = qnorm(qmul(parent.rotation.inverse(), t.rotation));
                if self.desc.bones[i].parent.is_none() {
                    let d = t.translation - parent.translation;
                    let inv = parent.rotation.inverse().rotate(d);
                    local.translation = Vec3::new(
                        inv.x / parent.scale.x,
                        inv.y / parent.scale.y,
                        inv.z / parent.scale.z,
                    );
                }
                pose.set_local(j, local, BoneFlag::Physics);
            }
            model[j] = compose(&parent, &local);
        }
        Ok(())
    }
}
