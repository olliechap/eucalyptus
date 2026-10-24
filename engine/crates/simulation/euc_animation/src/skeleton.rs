//! Skeletons built from the asset pipeline's imported skins, with sockets and a humanoid map
//! from a [`crate::SkeletonRig`].

use euc_asset_pipeline::ir::{SceneIr, SkeletonIr, Transform as IrTransform};
use euc_math::Transform;

use crate::math::{qfrom, qnorm, vfinite, vfrom, Fnv, Mat3x4};
use crate::{AnimError, HumanoidMap, Socket};

/// Most joints a skeleton may have (joint indices are `u16`, parents `i16`).
pub const MAX_JOINTS: usize = i16::MAX as usize;

/// Joint names, parents, rest pose and inverse bind matrices.
///
/// Joints are in parent-before-child order, the order the importer writes. Every per-joint
/// array (and every [`crate::Pose`]) uses this order; nothing iterates joints by hash.
#[derive(Clone, Debug, PartialEq)]
pub struct Skeleton {
    pub name: String,
    pub names: Vec<String>,
    /// Parent joint, or `-1` for a root.
    pub parents: Vec<i16>,
    /// Local rest (bind) pose.
    pub bind_local: Vec<Transform>,
    /// Inverse bind matrix per joint: model space to the joint's bind space.
    pub inverse_bind: Vec<Mat3x4>,
    /// Model-space transform of whatever sits above the root joints (an armature node).
    /// Identity for most rigs.
    pub origin: Transform,
    /// The imported scene node each joint came from, for mapping clip tracks.
    pub nodes: Vec<u32>,
    /// The joint whose motion becomes root motion: the first root joint unless set.
    pub root_motion_joint: u16,
    /// Stable hash of names and parents. Clips and poses carry it to catch mismatches.
    pub hash: u64,
    /// Named attachment points ([`Skeleton::apply_rig`]). Not part of the hash.
    pub sockets: Vec<Socket>,
    /// Which joints fill the humanoid slots, for retargeting. Not part of the hash.
    pub humanoid: HumanoidMap,
}

impl Skeleton {
    /// Builds a skeleton from an imported skin. Rejects empty skins, children listed before
    /// their parents, and non-finite rest poses or inverse binds.
    pub fn from_ir(ir: &SkeletonIr) -> Result<Self, AnimError> {
        let n = ir.joints.len();
        let bad = |msg: String| Err(AnimError::Skeleton(format!("{}: {msg}", ir.name)));
        if n == 0 {
            return bad("has no joints".into());
        }
        if n > MAX_JOINTS {
            return bad(format!("has {n} joints, more than {MAX_JOINTS}"));
        }
        if ir.inverse_bind.len() != n {
            return bad(format!(
                "has {} inverse bind matrices for {n} joints",
                ir.inverse_bind.len()
            ));
        }
        let mut parents = Vec::with_capacity(n);
        let mut bind_local = Vec::with_capacity(n);
        for (i, joint) in ir.joints.iter().enumerate() {
            let parent = match joint.parent {
                None => -1,
                Some(p) if (p as usize) < i => p as i16,
                Some(p) => {
                    return bad(format!(
                        "joint {i} ({}) has parent {p}, which does not come before it",
                        joint.name
                    ))
                }
            };
            parents.push(parent);
            let rest = transform_from_ir(&joint.rest);
            if !(vfinite(rest.translation) && vfinite(rest.scale)) {
                return bad(format!("joint {} has a non-finite rest pose", joint.name));
            }
            bind_local.push(rest);
        }
        let inverse_bind: Vec<Mat3x4> = ir
            .inverse_bind
            .iter()
            .map(|m| Mat3x4::from_cols(*m))
            .collect();
        if inverse_bind.iter().any(|m| !m.is_finite()) {
            return bad("has a non-finite inverse bind matrix".into());
        }
        let names: Vec<String> = ir.joints.iter().map(|j| j.name.clone()).collect();
        let root_motion_joint = parents.iter().position(|p| *p < 0).unwrap_or(0) as u16;
        let mut skeleton = Self {
            name: ir.name.clone(),
            names,
            parents,
            bind_local,
            inverse_bind,
            origin: Transform::IDENTITY,
            nodes: ir.joints.iter().map(|j| j.node).collect(),
            root_motion_joint,
            hash: 0,
            sockets: Vec::new(),
            humanoid: HumanoidMap::default(),
        };
        skeleton.hash = skeleton.compute_hash();
        Ok(skeleton)
    }

    /// Builds skin `skin` of an imported scene, with [`Skeleton::origin`] set from the nodes
    /// above its root joint (relative to the mesh node the skin is bound to, when there is one).
    pub fn from_scene(scene: &SceneIr, skin: usize) -> Result<Self, AnimError> {
        let ir = scene
            .skins
            .get(skin)
            .ok_or_else(|| AnimError::Skeleton(format!("scene has no skin {skin}")))?;
        let mut skeleton = Self::from_ir(ir)?;
        let root = skeleton.root_motion_joint as usize;
        let above = scene
            .nodes
            .get(skeleton.nodes[root] as usize)
            .and_then(|n| n.parent);
        let mut origin = match above {
            Some(parent) => Mat3x4::from_cols(scene.world_matrix(parent)),
            None => Mat3x4::IDENTITY,
        };
        let mesh_node = scene
            .nodes
            .iter()
            .position(|n| n.skin == Some(skin as u32) && n.mesh.is_some());
        if let Some(node) = mesh_node {
            let mesh_world = IrTransform::from_matrix(scene.world_matrix(node as u32));
            let inverse = transform_from_ir(&mesh_world).inverse();
            origin = Mat3x4::from_transform(&inverse).mul(&origin);
        }
        skeleton.origin = transform_from_ir(&IrTransform::from_matrix(origin.to_cols()));
        Ok(skeleton)
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// The joint with this name.
    pub fn find(&self, name: &str) -> Option<u16> {
        self.names.iter().position(|n| n == name).map(|i| i as u16)
    }

    /// The joint an imported scene node became.
    pub fn joint_of_node(&self, node: u32) -> Option<u16> {
        self.nodes.iter().position(|n| *n == node).map(|i| i as u16)
    }

    pub fn parent(&self, joint: u16) -> Option<u16> {
        match self.parents.get(joint as usize) {
            Some(p) if *p >= 0 => Some(*p as u16),
            _ => None,
        }
    }

    /// Picks the root-motion joint by name.
    pub fn set_root_motion_joint(&mut self, name: &str) -> Result<(), AnimError> {
        self.root_motion_joint = self
            .find(name)
            .ok_or_else(|| AnimError::Skeleton(format!("no joint named {name}")))?;
        Ok(())
    }

    /// `joint` and every joint below it.
    pub fn subtree(&self, joint: u16) -> Vec<u16> {
        let mut inside = vec![false; self.len()];
        let mut out = Vec::new();
        for i in 0..self.len() {
            let parent_in = self.parent(i as u16).is_some_and(|p| inside[p as usize]);
            if i == joint as usize || parent_in {
                inside[i] = true;
                out.push(i as u16);
            }
        }
        out
    }

    fn compute_hash(&self) -> u64 {
        let mut h = Fnv::new();
        h.bytes(&(self.len() as u32).to_le_bytes());
        for (name, parent) in self.names.iter().zip(&self.parents) {
            h.bytes(name.as_bytes());
            h.bytes(&[0]);
            h.bytes(&parent.to_le_bytes());
        }
        h.0
    }
}

pub(crate) fn transform_from_ir(t: &IrTransform) -> Transform {
    Transform {
        translation: vfrom(t.translation),
        rotation: qnorm(qfrom(t.rotation)),
        scale: vfrom(t.scale),
    }
}
