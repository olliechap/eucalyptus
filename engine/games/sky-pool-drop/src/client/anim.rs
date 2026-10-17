//! Skeletal animation for the GPU-skinned figures: a [`Rig`] is a model's skeleton and clips
//! through `mer_animation`, and a [`Palette`] turns a pose into the joint rows
//! `mer_char_render` skins with.
//!
//! Troy's pose comes from his animation graph, which the session evaluates (see
//! `troy_anim`); [`troy_graph`] binds the graph to his model here, with the clips the game
//! builds in code ([`spread_pose`]). The crowd plays one clip each through [`Palette::play`].

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use mer_animation::{AnimClip, AnimGraph, BoundGraph, Placement, Pose, Skeleton, SkinningPalette};
use mer_asset_pipeline::ir::{AnimChannelIr, AnimPath, Interpolation};
use mer_asset_pipeline::{import_gltf_scene, AssetError, SceneIr};
use mer_gameplay::camera::quat_mul;
use mer_math::{DVec3, Quat, Transform, Vec3, WorldPos};

use crate::troy_anim::{graph_clips, SPREAD_POSE};

/// A model's skeleton and the clips the game plays on it.
pub struct Rig {
    pub skeleton: Arc<Skeleton>,
    clips: HashMap<String, Arc<AnimClip>>,
}

/// Reads a glTF model with its embedded clips.
fn import(path: &Path) -> Result<SceneIr, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    import_gltf_scene(&path.to_string_lossy(), &bytes, &mut |rel: &str| {
        Err(AssetError::Gltf(format!("no external file {rel}")))
    })
    .map_err(|e| e.to_string())
}

impl Rig {
    /// Reads the skeleton of the model's first skin and the clips named in `wanted`. A name in
    /// `troy_anim::BUILT_CLIPS` is built in code from the model's clips.
    pub fn load<'a>(
        path: &Path,
        wanted: impl IntoIterator<Item = &'a str>,
    ) -> Result<Self, String> {
        let scene = import(path)?;
        let skeleton = Skeleton::from_scene(&scene, 0).map_err(|e| e.to_string())?;
        let mut clips = HashMap::new();
        for name in wanted {
            if clips.contains_key(name) {
                continue;
            }
            let clip = if name == SPREAD_POSE {
                spread_pose(&scene, &skeleton)?
            } else {
                let ir = scene
                    .animations
                    .iter()
                    .find(|a| a.name == name)
                    .ok_or_else(|| format!("{} has no clip {name}", path.display()))?;
                AnimClip::from_ir(ir, &skeleton).map_err(|e| e.to_string())?
            };
            clips.insert(name.to_string(), Arc::new(clip));
        }
        Ok(Self {
            skeleton: Arc::new(skeleton),
            clips,
        })
    }

    pub fn clip(&self, name: &str) -> Option<&Arc<AnimClip>> {
        self.clips.get(name)
    }

    /// Binds `graph` to this rig's skeleton and clips.
    pub fn bind(&self, graph: &AnimGraph) -> Result<Arc<BoundGraph>, String> {
        graph
            .bind(Arc::clone(&self.skeleton), |name| {
                self.clips.get(name).cloned()
            })
            .map_err(|e| e.to_string())
    }
}

/// Troy's graph bound to his model at `path`, with every clip it plays.
pub fn troy_graph(path: &Path, graph: &AnimGraph) -> Result<(Rig, Arc<BoundGraph>), String> {
    let clips = graph_clips(graph);
    let rig = Rig::load(path, clips.iter().map(String::as_str))?;
    let bound = rig.bind(graph)?;
    Ok((rig, bound))
}

/// The drop's spread until the model has a clip for it: the model's `Jump_Loop` with the arms
/// raised 25 degrees over the shoulders and swept 20 degrees back, and the legs 22 degrees
/// apart with the knees bent 35 degrees. The spine, head and neck keep `Jump_Loop`'s motion;
/// the arms and legs below the joints it turns keep the rest pose.
pub fn spread_pose(scene: &SceneIr, skeleton: &Skeleton) -> Result<AnimClip, String> {
    let base = scene
        .animations
        .iter()
        .find(|a| a.name == "Jump_Loop")
        .ok_or("the model has no Jump_Loop to build the spread from")?;
    let joint = |name: &str| {
        skeleton
            .find(name)
            .ok_or_else(|| format!("the model has no joint {name}"))
    };
    let node_of = |j: u16| -> Result<u32, String> {
        skeleton
            .nodes
            .get(j as usize)
            .copied()
            .ok_or_else(|| format!("joint {j} has no node"))
    };
    let mut rest = vec![Transform::default(); skeleton.len()];
    Pose::rest(skeleton).model_transforms(skeleton, &mut rest);
    let parent_model = |j: u16| {
        skeleton
            .parent(j)
            .map_or(skeleton.origin.rotation, |p| rest[p as usize].rotation)
    };
    // A model-space turn `d` of joint `j` from the rest pose, as its local rotation under its
    // parent's rest rotation. A child keeps its rest local rotation and so turns with it.
    let turned = |j: u16, d: Quat| {
        quat_mul(
            parent_model(j).inverse(),
            quat_mul(d, rest[j as usize].rotation),
        )
    };
    let about = |axis: Vec3, deg: f32| Quat::from_axis_angle(axis, deg.to_radians());
    let (raise, back, apart, knee) = (25.0, 20.0, 22.0, 35.0);
    let mut set: Vec<(u16, Quat)> = Vec::new();
    for (side, s) in [("l", 1.0f32), ("r", -1.0f32)] {
        // Model space: +X is the rig's left, +Y up, +Z forward.
        let arm = joint(&format!("upperarm_{side}"))?;
        let d = quat_mul(about(Vec3::Y, s * back), about(Vec3::Z, s * raise));
        set.push((arm, turned(arm, d)));
        let thigh = joint(&format!("thigh_{side}"))?;
        set.push((thigh, turned(thigh, about(Vec3::Z, s * apart))));
        // The knee bends back in the thigh's rest frame; the turned thigh carries it apart.
        let calf = joint(&format!("calf_{side}"))?;
        set.push((calf, turned(calf, about(Vec3::X, knee))));
    }
    // The arms and legs drop Jump_Loop's keys from the turned joints down.
    let mut cleared = Vec::new();
    for &(j, _) in &set {
        for k in skeleton.subtree(j) {
            cleared.push(node_of(k)?);
        }
    }
    let mut ir = base.clone();
    ir.name = SPREAD_POSE.to_string();
    ir.channels.retain(|c| !cleared.contains(&c.node));
    let end = ir.duration.max(1.0 / 30.0);
    for (j, q) in set {
        let values = [q.x, q.y, q.z, q.w];
        ir.channels.push(AnimChannelIr {
            node: node_of(j)?,
            path: AnimPath::Rotation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, end],
            values: values.iter().chain(values.iter()).copied().collect(),
            components: 4,
        });
    }
    AnimClip::from_ir(&ir, skeleton).map_err(|e| e.to_string())
}

/// A figure's joint palette in model space, as rows for `Characters::set_pose_rows`.
pub struct Palette {
    pose: Pose,
    palette: SkinningPalette,
    clip: String,
    started_s: f64,
    pub rows: Vec<[f32; 12]>,
}

impl Palette {
    pub fn new(rig: &Rig) -> Self {
        Self {
            pose: Pose::rest(&rig.skeleton),
            palette: SkinningPalette::default(),
            clip: String::new(),
            started_s: 0.0,
            rows: Vec::new(),
        }
    }

    /// Samples `clip` at game time `now_s` and refreshes [`Palette::rows`]. A new clip starts
    /// from its beginning and wraps, offset by `phase_s` so a crowd is not in step. An unknown
    /// clip leaves the rest pose.
    pub fn play(&mut self, rig: &Rig, clip: &str, now_s: f64, phase_s: f32) {
        if self.clip != clip {
            self.clip = clip.to_string();
            self.started_s = now_s;
        }
        match rig.clips.get(clip) {
            Some(c) => {
                let mut t = (now_s - self.started_s) as f32;
                if c.duration_s > 0.0 {
                    t = (t + phase_s).rem_euclid(c.duration_s);
                }
                if c.sample(&rig.skeleton, t, &mut self.pose).is_err() {
                    self.pose.set_rest(&rig.skeleton);
                }
            }
            None => self.pose.set_rest(&rig.skeleton),
        }
        write_rows(rig, &self.pose, &mut self.palette, &mut self.rows);
    }

    /// Refreshes [`Palette::rows`] from a pose evaluated elsewhere, such as Troy's graph.
    pub fn show(&mut self, rig: &Rig, pose: &Pose) {
        write_rows(rig, pose, &mut self.palette, &mut self.rows);
    }
}

fn write_rows(rig: &Rig, pose: &Pose, palette: &mut SkinningPalette, rows: &mut Vec<[f32; 12]>) {
    // Model space: the character instance carries the placement.
    let origin = WorldPos(DVec3::new(0.0, 0.0, 0.0));
    pose.write_palette(
        &rig.skeleton,
        Placement::new(origin, Quat::IDENTITY),
        origin,
        palette,
    );
    rows.clear();
    rows.extend(palette.current.iter().map(|m| {
        let r = m.rows;
        [
            r[0][0], r[0][1], r[0][2], r[0][3], r[1][0], r[1][1], r[1][2], r[1][3], r[2][0],
            r[2][1], r[2][2], r[2][3],
        ]
    }));
}
