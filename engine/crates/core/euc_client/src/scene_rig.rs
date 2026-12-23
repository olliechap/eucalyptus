//! A spawned scene's own nodes and the clips that move them (KERN-54): the hierarchy
//! [`SceneInstance::pose`](crate::SceneInstance::pose) and
//! [`SceneInstance::set_node`](crate::SceneInstance::set_node) move parts through, for doors,
//! levers, machines, vehicles and tools whose parts are rigid nodes and not a skin.

use euc_animation::{AnimClip, Mat3x4, Pose, Skeleton};
use euc_asset_pipeline::ir::{AnimPath, SceneIr, Transform as IrTransform};
use euc_math::{Quat, Transform, Vec3};

/// A scene file's nodes and clips, shared by every spawn of it.
#[derive(Debug, Default)]
pub(crate) struct SceneRig {
    names: Vec<String>,
    parents: Vec<Option<usize>>,
    /// Each node's transform in its parent's space, as the file has it.
    rest: Vec<Transform>,
    /// Each node's matrix in the scene's space at rest.
    rest_world: Vec<Mat3x4>,
    /// Node indices, parents first.
    order: Vec<usize>,
    /// The joints the clips are sampled on, when a clip moves a node.
    skeleton: Option<Skeleton>,
    clips: Vec<RigClip>,
}

#[derive(Debug)]
struct RigClip {
    clip: AnimClip,
    /// The joints the clip has a track for, with their nodes.
    driven: Vec<(usize, usize)>,
}

/// One spawned scene's own pose over its [`SceneRig`].
#[derive(Clone, Debug, Default)]
pub(crate) struct RigPose {
    /// Per node, its transform in its parent's space when it is not the file's. Empty until a
    /// node moves.
    moved: Vec<Option<Transform>>,
    /// Per node, its matrix in the scene's space when it or a node above it has moved.
    world: Vec<Option<Mat3x4>>,
    sampled: Option<Pose>,
}

impl SceneRig {
    /// Reads `ir`'s nodes and clips. A clip that cannot be played is named in `skipped`.
    pub fn new(ir: &SceneIr, skipped: &mut Vec<String>) -> Self {
        let n = ir.nodes.len();
        let parent = |i: usize| {
            let p = ir.nodes[i].parent.map(|p| p as usize);
            p.filter(|p| *p < n)
        };
        let mut children = vec![Vec::new(); n];
        let mut stack = Vec::new();
        for i in 0..n {
            match parent(i) {
                Some(p) => children[p].push(i),
                None => stack.push(i),
            }
        }
        let mut order = Vec::with_capacity(n);
        while let Some(i) = stack.pop() {
            order.push(i);
            stack.extend(&children[i]);
        }
        let mut rig = Self {
            names: ir.nodes.iter().map(|n| n.name.clone()).collect(),
            parents: (0..n).map(parent).collect(),
            rest: ir.nodes.iter().map(|n| from_ir(&n.transform)).collect(),
            rest_world: (0..n)
                .map(|i| Mat3x4::from_cols(ir.world_matrix(i as u32)))
                .collect(),
            order,
            ..Self::default()
        };
        let moves = |a: &euc_asset_pipeline::ir::AnimationIr| {
            a.channels.iter().any(|c| c.path != AnimPath::Weights)
        };
        if !ir.animations.iter().any(moves) {
            return rig;
        }
        let skeleton = match Skeleton::from_nodes(ir) {
            Ok(skeleton) => skeleton,
            Err(e) => {
                skipped.push(format!("clips: {e}"));
                return rig;
            }
        };
        for animation in ir.animations.iter().filter(|a| moves(a)) {
            match AnimClip::from_ir(animation, &skeleton) {
                Ok(clip) => {
                    let mut driven: Vec<(usize, usize)> = animation
                        .channels
                        .iter()
                        .filter(|c| c.path != AnimPath::Weights)
                        .filter_map(|c| {
                            let joint = skeleton.joint_of_node(c.node)?;
                            Some((joint as usize, c.node as usize))
                        })
                        .collect();
                    driven.sort_unstable();
                    driven.dedup();
                    rig.clips.push(RigClip { clip, driven });
                }
                Err(e) => skipped.push(format!("clip {}: {e}", animation.name)),
            }
        }
        rig.skeleton = Some(skeleton);
        rig
    }

    /// Each clip's name and length in seconds.
    pub fn clips(&self) -> impl Iterator<Item = (&str, f32)> + '_ {
        let clips = self.clips.iter();
        clips.map(|c| (c.clip.name.as_str(), c.clip.duration_s))
    }

    /// The first node of this name.
    pub fn find(&self, name: &str) -> Result<usize, String> {
        let found = self.names.iter().position(|n| n == name);
        found.ok_or_else(|| format!("the scene has no node {name}"))
    }

    /// Puts the nodes `clip` has tracks for where it has them at `time_s`, held to the clip's
    /// ends. The other nodes stay as they are.
    pub fn sample(&self, pose: &mut RigPose, clip: &str, time_s: f32) -> Result<(), String> {
        let found = self.clips.iter().find(|c| c.clip.name == clip);
        let (Some(found), Some(skeleton)) = (found, &self.skeleton) else {
            let names: Vec<&str> = self.clips().map(|(name, _)| name).collect();
            return Err(format!(
                "no clip {clip} moves this scene's nodes; those that do: {}",
                names.join(", ")
            ));
        };
        let sampled = pose.sampled.get_or_insert_with(|| Pose::rest(skeleton));
        found
            .clip
            .sample(skeleton, time_s, sampled)
            .map_err(|e| format!("clip {clip}: {e}"))?;
        pose.moved.resize(self.rest.len(), None);
        for &(joint, node) in &found.driven {
            pose.moved[node] = Some(sampled.local(joint));
        }
        self.update(pose);
        Ok(())
    }

    /// Puts one node at `local` in its parent's space.
    pub fn set(&self, pose: &mut RigPose, node: usize, local: Transform) {
        pose.moved.resize(self.rest.len(), None);
        pose.moved[node] = Some(local);
        self.update(pose);
    }

    /// A node's transform in its parent's space, now.
    pub fn local(&self, pose: &RigPose, node: usize) -> Transform {
        let moved = pose.moved.get(node).copied().flatten();
        moved.unwrap_or(self.rest[node])
    }

    /// A node's place in the scene's space, now.
    pub fn place(&self, pose: &RigPose, node: usize) -> Transform {
        pose.place(node)
            .unwrap_or_else(|| from_ir(&IrTransform::from_matrix(self.rest_world[node].to_cols())))
    }

    /// Works out where the moved nodes, and the nodes below them, are.
    fn update(&self, pose: &mut RigPose) {
        pose.world.clear();
        pose.world.resize(self.rest.len(), None);
        for &i in &self.order {
            let parent = self.parents[i];
            let above = parent.and_then(|p| pose.world[p]);
            if above.is_none() && pose.moved[i].is_none() {
                continue;
            }
            let local = Mat3x4::from_transform(&self.local(pose, i));
            let above = above.or(parent.map(|p| self.rest_world[p]));
            pose.world[i] = Some(above.map_or(local, |a| a.mul(&local)));
        }
    }
}

impl RigPose {
    /// A node's place in the scene's space, when it or a node above it has moved.
    pub fn place(&self, node: usize) -> Option<Transform> {
        let world = self.world.get(node).copied().flatten()?;
        Some(from_ir(&IrTransform::from_matrix(world.to_cols())))
    }
}

fn from_ir(t: &IrTransform) -> Transform {
    let [x, y, z, w] = t.rotation;
    Transform {
        translation: Vec3::new(t.translation[0], t.translation[1], t.translation[2]),
        rotation: Quat { x, y, z, w },
        scale: Vec3::new(t.scale[0], t.scale[1], t.scale[2]),
    }
}
