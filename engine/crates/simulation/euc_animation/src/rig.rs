//! Sockets and the humanoid retarget map (ANIM-05).
//!
//! A [`Socket`] is a named attachment point (a weapon grip, a hand, the top of the head): a joint
//! and an offset in that joint's space. A skeleton's [`HumanoidMap`] names which of its joints
//! fill the standard [`HUMANOID_SLOTS`]. Two skeletons with maps give a [`Retarget`], which
//! moves a pose from one to the other: each mapped joint keeps its rotation relative to its rest
//! pose, and translations relative to rest are scaled by the ratio of the two hip heights.
//! [`crate::AnimClip::retarget`] bakes a whole clip that way at cook time, so the runtime only
//! ever samples clips made for its own skeleton.
//!
//! Sockets and the map come from a [`SkeletonRig`], the RON half of a `.mskel` beside the
//! imported skin, applied with [`Skeleton::apply_rig`].

use std::collections::BTreeMap;

use euc_math::{Quat, Transform, Vec3, WorldPos};
use serde::{Deserialize, Serialize};

use crate::math::{compose, qfrom, qmul, qnorm, vfinite, vfrom, vmul};
use crate::{AnimError, Placement, Pose, Skeleton};

/// The humanoid slots a [`HumanoidMap`] may fill. `hips` sets the proportion scale.
pub const HUMANOID_SLOTS: &[&str] = &[
    "root",
    "hips",
    "spine",
    "chest",
    "upper_chest",
    "neck",
    "head",
    "shoulder_l",
    "upper_arm_l",
    "lower_arm_l",
    "hand_l",
    "shoulder_r",
    "upper_arm_r",
    "lower_arm_r",
    "hand_r",
    "upper_leg_l",
    "lower_leg_l",
    "foot_l",
    "toes_l",
    "upper_leg_r",
    "lower_leg_r",
    "foot_r",
    "toes_r",
];

/// A named attachment point: `offset` in `joint`'s space.
#[derive(Clone, Debug, PartialEq)]
pub struct Socket {
    pub name: String,
    pub joint: u16,
    pub offset: Transform,
}

/// Which joint fills each humanoid slot, by slot name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HumanoidMap {
    pub slots: BTreeMap<String, u16>,
}

impl HumanoidMap {
    pub fn joint(&self, slot: &str) -> Option<u16> {
        self.slots.get(slot).copied()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
}

/// A socket as data: the joint by name and an offset that defaults to none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SocketDecl {
    pub name: String,
    pub joint: String,
    #[serde(default)]
    pub translation: [f32; 3],
    #[serde(default = "identity")]
    pub rotation: [f32; 4],
    #[serde(default = "one")]
    pub scale: [f32; 3],
}

fn identity() -> [f32; 4] {
    [0.0, 0.0, 0.0, 1.0]
}

fn one() -> [f32; 3] {
    [1.0; 3]
}

/// The authored half of a skeleton (`.mskel`, RON): its sockets and its humanoid map from slot
/// to joint name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkeletonRig {
    #[serde(default)]
    pub sockets: Vec<SocketDecl>,
    #[serde(default)]
    pub humanoid: BTreeMap<String, String>,
}

impl SkeletonRig {
    pub fn from_ron(text: &str) -> Result<Self, AnimError> {
        euc_reflect::from_ron(text).map_err(|e| AnimError::Skeleton(e.to_string()))
    }

    pub fn to_ron(&self) -> Result<String, AnimError> {
        euc_reflect::to_ron(self).map_err(|e| AnimError::Skeleton(e.to_string()))
    }
}

/// The extension of the authored half of a skeleton, beside its imported skin.
pub const MSKEL_EXTENSION: &str = "mskel";

/// Where the `.mskel` for an imported skin at `source` sits: beside it, with the same stem.
pub fn mskel_path(source: &std::path::Path) -> std::path::PathBuf {
    source.with_extension(MSKEL_EXTENSION)
}

impl SkeletonRig {
    /// Reads a `.mskel` file's bytes: UTF-8 RON of a [`SkeletonRig`].
    pub fn read_mskel(bytes: &[u8]) -> Result<Self, AnimError> {
        let text = std::str::from_utf8(bytes)
            .map_err(|e| AnimError::Skeleton(format!(".mskel is not UTF-8: {e}")))?;
        Self::from_ron(text)
    }
}

impl Skeleton {
    /// Builds skin `skin` of an imported scene ([`Skeleton::from_scene`]) and applies the
    /// `.mskel` beside it when there is one: the cook's skeleton reader (ANIM-17). A `.mskel`
    /// that does not parse or names a joint the skin lacks is refused. The rig adds sockets and
    /// the humanoid map only, so the skeleton's hash, and the clips cooked for it, are the
    /// same with or without one.
    pub fn from_scene_with_mskel(
        scene: &euc_asset_pipeline::ir::SceneIr,
        skin: usize,
        mskel: Option<&[u8]>,
    ) -> Result<Self, AnimError> {
        let mut skeleton = Self::from_scene(scene, skin)?;
        if let Some(bytes) = mskel {
            skeleton.apply_rig(&SkeletonRig::read_mskel(bytes)?)?;
        }
        Ok(skeleton)
    }

    /// Replaces the sockets and the humanoid map with the rig's. Refuses a joint the skeleton
    /// does not have, a slot that is not in [`HUMANOID_SLOTS`], one joint in two slots, two
    /// sockets with one name, and a non-finite offset. Nothing changes on an error.
    pub fn apply_rig(&mut self, rig: &SkeletonRig) -> Result<(), AnimError> {
        let bad = |msg: String| Err(AnimError::Skeleton(format!("{}: {msg}", self.name)));
        let joint = |name: &str| {
            self.find(name)
                .ok_or_else(|| AnimError::Skeleton(format!("{}: no joint named {name}", self.name)))
        };
        let mut sockets: Vec<Socket> = Vec::with_capacity(rig.sockets.len());
        for s in &rig.sockets {
            if sockets.iter().any(|o| o.name == s.name) {
                return bad(format!("two sockets are named {}", s.name));
            }
            let offset = Transform {
                translation: vfrom(s.translation),
                rotation: qnorm(qfrom(s.rotation)),
                scale: vfrom(s.scale),
            };
            if !(vfinite(offset.translation) && vfinite(offset.scale))
                || s.rotation.iter().any(|v| !v.is_finite())
            {
                return bad(format!("socket {} has a non-finite offset", s.name));
            }
            sockets.push(Socket {
                name: s.name.clone(),
                joint: joint(&s.joint)?,
                offset,
            });
        }
        let mut humanoid = HumanoidMap::default();
        for (slot, name) in &rig.humanoid {
            if !HUMANOID_SLOTS.contains(&slot.as_str()) {
                return bad(format!("{slot} is not a humanoid slot"));
            }
            let j = joint(name)?;
            if let Some((other, _)) = humanoid.slots.iter().find(|(_, v)| **v == j) {
                return bad(format!("joint {name} fills both {other} and {slot}"));
            }
            humanoid.slots.insert(slot.clone(), j);
        }
        self.sockets = sockets;
        self.humanoid = humanoid;
        Ok(())
    }

    /// The socket with this name.
    pub fn socket(&self, name: &str) -> Option<&Socket> {
        self.sockets.iter().find(|s| s.name == name)
    }

    /// A socket's model-space transform, from the pose's model transforms
    /// ([`Pose::model_transforms`]).
    pub fn socket_model(&self, name: &str, model: &[Transform]) -> Option<Transform> {
        let s = self.socket(name)?;
        model
            .get(s.joint as usize)
            .map(|joint| compose(joint, &s.offset))
    }

    /// A socket's world position and rotation for a pose placed at `placement`.
    pub fn socket_world(
        &self,
        name: &str,
        pose: &Pose,
        placement: Placement,
    ) -> Option<(WorldPos, Quat)> {
        let mut model = vec![Transform::IDENTITY; self.len()];
        pose.model_transforms(self, &mut model);
        let t = self.socket_model(name, &model)?;
        Some((
            placement.to_world(t.translation),
            qnorm(qmul(placement.rotation, t.rotation)),
        ))
    }

    /// The model-space rest height of the `hips` slot, if it is mapped.
    fn hip_height(&self) -> Option<f32> {
        let hips = self.humanoid.joint("hips")?;
        let mut model = vec![Transform::IDENTITY; self.len()];
        Pose::rest(self).model_transforms(self, &mut model);
        Some(model[hips as usize].translation.y)
    }
}

/// How a pose on one humanoid becomes a pose on another: for each destination joint, the
/// source joint filling the same slot.
#[derive(Clone, Debug, PartialEq)]
pub struct Retarget {
    /// [`Skeleton::hash`] of the source and destination.
    pub from: u64,
    pub to: u64,
    /// Per destination joint, the source joint it copies; `None` keeps the rest pose.
    pub sources: Vec<Option<u16>>,
    /// Destination hip height over source hip height; translations from rest scale by it.
    pub scale: f32,
}

impl Retarget {
    /// Pairs the two skeletons' humanoid maps by slot. Refuses skeletons that share no slot.
    pub fn new(from: &Skeleton, to: &Skeleton) -> Result<Self, AnimError> {
        let mut sources = vec![None; to.len()];
        for (slot, dst) in &to.humanoid.slots {
            if let Some(src) = from.humanoid.joint(slot) {
                sources[*dst as usize] = Some(src);
            }
        }
        if sources.iter().all(Option::is_none) {
            return Err(AnimError::Skeleton(format!(
                "{} and {} share no humanoid slot",
                from.name, to.name
            )));
        }
        let scale = match (from.hip_height(), to.hip_height()) {
            (Some(a), Some(b)) if a.abs() > 1e-4 && (b / a).is_finite() => b / a,
            _ => 1.0,
        };
        Ok(Self {
            from: from.hash,
            to: to.hash,
            sources,
            scale,
        })
    }

    /// Moves `pose` (on `from`) onto `out` (on `to`). Each mapped joint takes the source's
    /// rotation relative to its rest, its translation from rest times [`Retarget::scale`] and
    /// its scale relative to rest; the rest keep the destination's rest pose.
    pub fn apply(
        &self,
        from: &Skeleton,
        to: &Skeleton,
        pose: &Pose,
        out: &mut Pose,
    ) -> Result<(), AnimError> {
        if from.hash != self.from || pose.skeleton != self.from {
            return Err(AnimError::SkeletonMismatch {
                clip: self.from,
                pose: pose.skeleton,
            });
        }
        if to.hash != self.to {
            return Err(AnimError::SkeletonMismatch {
                clip: self.to,
                pose: to.hash,
            });
        }
        out.set_rest(to);
        for (j, src) in self.sources.iter().enumerate() {
            let Some(s) = src.map(usize::from) else {
                continue;
            };
            if s >= pose.len() {
                continue;
            }
            let (src_rest, dst_rest) = (&from.bind_local[s], &to.bind_local[j]);
            let delta = qmul(src_rest.rotation.inverse(), pose.rotation[s]);
            let rotation = qnorm(qmul(dst_rest.rotation, delta));
            let moved = (pose.translation[s] - src_rest.translation) * self.scale;
            let ratio = |v: f32, rest: f32| if rest.abs() > 1e-6 { v / rest } else { 1.0 };
            let grow = Vec3::new(
                ratio(pose.scale[s].x, src_rest.scale.x),
                ratio(pose.scale[s].y, src_rest.scale.y),
                ratio(pose.scale[s].z, src_rest.scale.z),
            );
            out.set_local(
                j,
                Transform {
                    translation: dst_rest.translation + moved,
                    rotation,
                    scale: vmul(dst_rest.scale, grow),
                },
                pose.flags[s],
            );
        }
        Ok(())
    }
}
