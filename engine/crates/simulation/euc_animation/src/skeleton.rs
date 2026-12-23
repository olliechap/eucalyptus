//! Skeletons built from the asset pipeline's imported skins, with sockets and a humanoid map
//! from a [`crate::SkeletonRig`].

use euc_asset_pipeline::ir::{AnimPath, JointIr, SceneIr, SkeletonIr, Transform as IrTransform};
use euc_math::Transform;

use crate::math::{qfrom, qnorm, vfinite, vfrom, Fnv, Mat3x4};
use crate::{AnimError, HumanoidMap, Socket};

/// Most joints a skeleton may have (joint indices are `u16`, parents `i16`).
pub const MAX_JOINTS: usize = i16::MAX as usize;

/// The [`Skeleton::nodes`] entry of a joint with no node in the scene it was matched to.
pub const NO_NODE: u32 = u32::MAX;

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
    ///
    /// A scene with no skins at all (a file that holds only joints and clips) gives skin 0 from
    /// the nodes its clips move ([`Skeleton::from_nodes`], ANIM-27).
    pub fn from_scene(scene: &SceneIr, skin: usize) -> Result<Self, AnimError> {
        if scene.skins.is_empty() && skin == 0 {
            return Self::from_nodes(scene);
        }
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

    /// Builds a skeleton from a scene's own nodes, whether or not it has a skin: the smallest
    /// subtree that holds every node a clip moves, each of its nodes a joint, with
    /// [`Skeleton::origin`] set from the nodes above it. When the moved nodes share no parent,
    /// their whole trees are the skeleton. The rest pose is the nodes' own, and the inverse
    /// binds make that pose the bind pose. Refuses a scene whose clips move no node.
    ///
    /// It poses parts that are rigid nodes (a door, a lever, a machine) and reads a file that
    /// holds only animation. To play such a file's clips on another file's skeleton, use
    /// [`AnimClip::from_scene`](crate::AnimClip::from_scene).
    pub fn from_nodes(scene: &SceneIr) -> Result<Self, AnimError> {
        let n = scene.nodes.len();
        let parent = |i: usize| {
            let p = scene.nodes[i].parent.map(|p| p as usize);
            p.filter(|p| *p < n)
        };
        let mut children = vec![Vec::new(); n];
        let mut stack = Vec::new();
        for i in (0..n).rev() {
            match parent(i) {
                Some(p) => children[p].push(i),
                None => stack.push(i),
            }
        }
        // Depth first, so parents come first and a subtree is one run.
        let mut order = Vec::with_capacity(n);
        while let Some(i) = stack.pop() {
            order.push(i);
            stack.extend(&children[i]);
        }
        // How many moved nodes each node's subtree holds.
        let mut moved = vec![0u32; n];
        for channel in scene.animations.iter().flat_map(|a| &a.channels) {
            if channel.path != AnimPath::Weights {
                if let Some(m) = moved.get_mut(channel.node as usize) {
                    *m = 1;
                }
            }
        }
        for &i in order.iter().rev() {
            if let Some(p) = parent(i) {
                moved[p] += moved[i];
            }
        }
        let roots = || order.iter().copied().filter(|i| parent(*i).is_none());
        let total: u32 = roots().map(|i| moved[i]).sum();
        if total == 0 {
            return Err(AnimError::Skeleton(format!(
                "scene {} has no skin, and no clip that moves a node",
                scene.name
            )));
        }
        // The nodes over every moved node are a chain; its last is the smallest subtree.
        let tops: Vec<usize> = match order.iter().rev().find(|i| moved[**i] == total) {
            Some(top) => vec![*top],
            None => roots().filter(|i| moved[*i] > 0).collect(),
        };
        let mut joint_of: Vec<Option<u32>> = vec![None; n];
        let mut ir = SkeletonIr {
            name: scene.name.clone(),
            joints: Vec::new(),
            inverse_bind: Vec::new(),
        };
        for &i in &order {
            let above = parent(i).and_then(|p| joint_of[p]);
            if above.is_none() && !tops.contains(&i) {
                continue;
            }
            joint_of[i] = Some(ir.joints.len() as u32);
            ir.joints.push(JointIr {
                name: scene.nodes[i].name.clone(),
                parent: above,
                rest: scene.nodes[i].transform,
                node: i as u32,
            });
            let world = Mat3x4::from_cols(scene.world_matrix(i as u32));
            // A node scaled to nothing has no inverse, and nothing to draw.
            let inverse = world.inverse().unwrap_or(Mat3x4::IDENTITY);
            ir.inverse_bind.push(inverse.to_cols());
        }
        let mut skeleton = Self::from_ir(&ir)?;
        if let Some(above) = parent(tops[0]) {
            skeleton.origin =
                transform_from_ir(&IrTransform::from_matrix(scene.world_matrix(above as u32)));
        }
        Ok(skeleton)
    }

    /// This skeleton with [`Skeleton::nodes`] pointing at another scene's nodes, matched by
    /// joint name (ANIM-27), so that scene's clips map onto it with
    /// [`AnimClip::from_ir`](crate::AnimClip::from_ir),
    /// [`AnimClip::from_compressed`](crate::AnimClip::from_compressed) or
    /// [`cook_clip`](crate::cook_clip). The hash is unchanged, so those clips play on this
    /// skeleton. A joint the scene has no node for gets [`NO_NODE`]; of several nodes with one
    /// name, one that a clip moves is taken first. Refuses a scene that matches no joint.
    pub fn matched_to(&self, scene: &SceneIr) -> Result<Self, AnimError> {
        let mut moved = vec![false; scene.nodes.len()];
        for channel in scene.animations.iter().flat_map(|a| &a.channels) {
            if let Some(m) = moved.get_mut(channel.node as usize) {
                *m |= channel.path != AnimPath::Weights;
            }
        }
        let mut by_name = std::collections::BTreeMap::new();
        for want_moved in [true, false] {
            for (i, node) in scene.nodes.iter().enumerate() {
                if moved[i] == want_moved {
                    by_name.entry(node.name.as_str()).or_insert(i as u32);
                }
            }
        }
        let mut out = self.clone();
        for (node, name) in out.nodes.iter_mut().zip(&self.names) {
            *node = by_name.get(name.as_str()).copied().unwrap_or(NO_NODE);
        }
        if out.nodes.iter().all(|n| *n == NO_NODE) {
            return Err(AnimError::Skeleton(format!(
                "{}: scene {} has no node named like any of its joints",
                self.name, scene.name
            )));
        }
        Ok(out)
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
        let found = self
            .nodes
            .iter()
            .position(|n| *n == node && node != NO_NODE);
        found.map(|i| i as u16)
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
