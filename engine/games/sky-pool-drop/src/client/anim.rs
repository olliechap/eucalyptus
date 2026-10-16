//! Skeletal animation for the GPU-skinned figures: a [`Rig`] is a model's skeleton and clips
//! through `mer_animation`; an [`Animator`] samples one clip into a joint palette that
//! `mer_char_render` skins with.

use std::collections::HashMap;
use std::path::Path;

use mer_animation::{AnimClip, Placement, Pose, Skeleton, SkinningPalette};
use mer_asset_pipeline::{import_gltf_scene, AssetError};
use mer_math::{DVec3, Quat, WorldPos};

/// A model's skeleton and the clips the game plays on it.
pub struct Rig {
    pub skeleton: Skeleton,
    clips: HashMap<String, AnimClip>,
}

impl Rig {
    /// Reads the skeleton of the model's first skin and the clips named in `wanted`.
    pub fn load<'a>(
        path: &Path,
        wanted: impl IntoIterator<Item = &'a str>,
    ) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let scene = import_gltf_scene(&path.to_string_lossy(), &bytes, &mut |rel: &str| {
            Err(AssetError::Gltf(format!("no external file {rel}")))
        })
        .map_err(|e| e.to_string())?;
        let skeleton = Skeleton::from_scene(&scene, 0).map_err(|e| e.to_string())?;
        let mut clips = HashMap::new();
        for name in wanted {
            if clips.contains_key(name) {
                continue;
            }
            let ir = scene
                .animations
                .iter()
                .find(|a| a.name == name)
                .ok_or_else(|| format!("{} has no clip {name}", path.display()))?;
            let clip = AnimClip::from_ir(ir, &skeleton).map_err(|e| e.to_string())?;
            clips.insert(name.to_string(), clip);
        }
        Ok(Self { skeleton, clips })
    }
}

/// One figure's playback: the clip it is on, since when, and its palette.
pub struct Animator {
    pose: Pose,
    palette: SkinningPalette,
    clip: String,
    started_s: f64,
    /// The palette as rows for `Characters::set_pose_rows`.
    pub rows: Vec<[f32; 12]>,
}

impl Animator {
    pub fn new(rig: &Rig) -> Self {
        Self {
            pose: Pose::rest(&rig.skeleton),
            palette: SkinningPalette::default(),
            clip: String::new(),
            started_s: 0.0,
            rows: Vec::new(),
        }
    }

    /// Samples `clip` at game time `now_s` and refreshes [`Animator::rows`]. A new clip starts
    /// from its beginning; `looping` clips wrap, offset by `phase_s` so a crowd is not in step,
    /// and the rest hold their last frame. An unknown clip leaves the rest pose.
    pub fn play(&mut self, rig: &Rig, clip: &str, looping: bool, now_s: f64, phase_s: f32) {
        if self.clip != clip {
            self.clip = clip.to_string();
            self.started_s = now_s;
        }
        match rig.clips.get(clip) {
            Some(c) => {
                let mut t = (now_s - self.started_s) as f32;
                if looping && c.duration_s > 0.0 {
                    t = (t + phase_s).rem_euclid(c.duration_s);
                }
                if c.sample(&rig.skeleton, t, &mut self.pose).is_err() {
                    self.pose.set_rest(&rig.skeleton);
                }
            }
            None => self.pose.set_rest(&rig.skeleton),
        }
        // Model space: the character instance carries the placement.
        let origin = WorldPos(DVec3::new(0.0, 0.0, 0.0));
        self.pose.write_palette(
            &rig.skeleton,
            Placement::new(origin, Quat::IDENTITY),
            origin,
            &mut self.palette,
        );
        self.rows.clear();
        self.rows.extend(self.palette.current.iter().map(|m| {
            let r = m.rows;
            [
                r[0][0], r[0][1], r[0][2], r[0][3], r[1][0], r[1][1], r[1][2], r[1][3], r[2][0],
                r[2][1], r[2][2], r[2][3],
            ]
        }));
    }
}
