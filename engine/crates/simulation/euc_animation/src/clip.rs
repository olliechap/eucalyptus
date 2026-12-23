//! Cooked clips: per-joint translation, rotation and scale tracks, sampled into a [`Pose`].
//!
//! A clip is built from the importer's keyed [`AnimationIr`] (step, linear and cubic keys as
//! glTF has them) or from the pipeline's compressed `MANI` clip ([`CompressedClip`]: uniform
//! frames, range-quantised). Sampling never allocates.
//!
//! Morph-target weight channels of a keyed clip are kept per mesh node and sampled apart from
//! the pose ([`AnimClip::sample_morph_weights`]), for character rendering's blendshapes
//! (CHAR-04). A compressed clip keeps them too, decoded to linear keys at its frame rate.

use euc_asset_pipeline::anim::QuantChannel;
use euc_asset_pipeline::ir::{AnimPath, AnimationIr, Interpolation, SceneIr};
use euc_asset_pipeline::{compress_clip, AnimSettings, CompressedClip};
use euc_ecs::Component;
use euc_math::{Quat, Transform, Vec3};
use serde::{Deserialize, Serialize};

use crate::math::{name_id, nlerp, qalign, qfrom, qnorm, slerp, wrap_angle, yaw_of};
use crate::{AnimError, BoneFlag, Pose, Retarget, Skeleton};

/// Longest clip the cook accepts, in seconds. Cinematics use a sequence of clips.
pub const MAX_CLIP_SECONDS: f32 = 60.0;
/// Most whole loops one tick may cross; more is clamped (and fires notifies at most this often).
pub const MAX_LOOPS_PER_TICK: u32 = 4;
/// Most `f32`s a compressed clip's morph weight tracks may decode into: a key time and one
/// value a weight for every frame, summed over the tracks (16 MiB). A 60 s clip at 30 Hz keeps
/// over 2,000 weights under it. Constant channels cost no bytes in the payload, so without it a
/// small `.mclip` could ask for gigabytes.
pub const MAX_MORPH_FLOATS: usize = 1 << 22;
const RAW_BITS: u8 = 32;

/// Root movement over one tick, in metres and radians, in the character's frame at the start
/// of the tick (Y up, the rig's forward). Gameplay turns it into world space and applies it
/// inside the movement step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RootMotionDelta {
    pub translation_m: [f32; 3],
    pub yaw_rad: f32,
}

impl Component for RootMotionDelta {}

impl RootMotionDelta {
    pub fn translation(&self) -> Vec3 {
        Vec3::new(
            self.translation_m[0],
            self.translation_m[1],
            self.translation_m[2],
        )
    }

    /// `self` followed by `next`, where `next` is in the frame `self` ends in.
    pub fn then(&self, next: &RootMotionDelta) -> RootMotionDelta {
        let turned = Quat::from_axis_angle(Vec3::UP, self.yaw_rad).rotate(next.translation());
        let t = self.translation() + turned;
        RootMotionDelta {
            translation_m: [t.x, t.y, t.z],
            yaw_rad: wrap_angle(self.yaw_rad + next.yaw_rad),
        }
    }

    pub(crate) fn add_scaled(&mut self, other: &RootMotionDelta, w: f32) {
        for i in 0..3 {
            self.translation_m[i] += other.translation_m[i] * w;
        }
        self.yaw_rad += other.yaw_rad * w;
    }
}

/// A behaviour or gameplay tag carried by [`AnimNotify::ActionFinished`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AnimTag(pub u32);

impl AnimTag {
    /// The tag for a name; the same name always gives the same tag.
    pub fn from_name(name: &str) -> Self {
        Self(name_id(name))
    }
}

/// An event a clip emits when its cursor crosses a marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimNotify {
    /// A foot came down; `bone` is the foot joint.
    Footstep { bone: u16 },
    /// An action reached its end marker.
    ActionFinished { tag: AnimTag },
    /// A named cue such as a landing; `id` is [`AnimNotify::cue_id`] of the name.
    Generic { id: u32 },
}

impl AnimNotify {
    /// The id a [`AnimNotify::Generic`] cue gets for `name`.
    pub fn cue_id(name: &str) -> u32 {
        name_id(name)
    }
}

/// A notify marker at a time in a clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipNotify {
    pub time_s: f32,
    pub notify: AnimNotify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Path {
    Translation,
    Rotation,
    Scale,
}

impl Path {
    fn from_ir(path: AnimPath) -> Option<Self> {
        match path {
            AnimPath::Translation => Some(Self::Translation),
            AnimPath::Rotation => Some(Self::Rotation),
            AnimPath::Scale => Some(Self::Scale),
            AnimPath::Weights => None,
        }
    }

    fn components(self) -> usize {
        match self {
            Self::Rotation => 4,
            _ => 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct KeyedTrack {
    joint: u16,
    path: Path,
    interpolation: Interpolation,
    times: Vec<f32>,
    values: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
struct QuantTrack {
    joint: u16,
    path: Path,
    channels: Vec<QuantChannel>,
}

#[derive(Clone, Debug, PartialEq)]
enum Tracks {
    Keyed(Vec<KeyedTrack>),
    Quantized {
        frame_count: u32,
        tracks: Vec<QuantTrack>,
    },
}

/// A clip bound to one skeleton. Sample does not allocate; the caller provides the pose.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimClip {
    pub name: String,
    /// [`Skeleton::hash`] of the skeleton the tracks were mapped to.
    pub skeleton: u64,
    pub duration_s: f32,
    /// Frames per second of a compressed clip; 0 for a keyed one.
    pub sample_rate_hz: f32,
    /// Markers, sorted by time.
    pub notifies: Vec<ClipNotify>,
    /// Imported tracks that drive no joint of the skeleton (other nodes).
    pub skipped_tracks: u32,
    tracks: Tracks,
    /// Morph-target weight tracks by mesh node, sorted by node.
    morphs: Vec<MorphTrack>,
}

/// The weights of one mesh node's morph targets over time.
#[derive(Clone, Debug, PartialEq)]
struct MorphTrack {
    node: u32,
    interpolation: Interpolation,
    /// Weights per key.
    count: usize,
    times: Vec<f32>,
    values: Vec<f32>,
}

impl AnimClip {
    /// Maps an imported clip's channels onto `skeleton`'s joints and keeps its keys as they are.
    pub fn from_ir(ir: &AnimationIr, skeleton: &Skeleton) -> Result<Self, AnimError> {
        check_duration(&ir.name, ir.duration)?;
        let mut tracks = Vec::new();
        let mut morphs = Vec::new();
        let mut skipped = 0;
        for channel in &ir.channels {
            if channel.path == AnimPath::Weights {
                morphs.push(MorphTrack::from_ir(&ir.name, channel)?);
                continue;
            }
            let (Some(path), Some(joint)) = (
                Path::from_ir(channel.path),
                skeleton.joint_of_node(channel.node),
            ) else {
                skipped += 1;
                continue;
            };
            let c = path.components();
            let stride = if channel.interpolation == Interpolation::CubicSpline {
                3 * c
            } else {
                c
            };
            let n = channel.times.len();
            let bad = |msg: &str| Err(AnimError::Clip(format!("{}: {msg}", ir.name)));
            if channel.components as usize != c {
                return bad("a channel has the wrong number of components");
            }
            if n == 0 || channel.values.len() != n * stride {
                return bad("a channel's values do not match its key times");
            }
            if channel.times.windows(2).any(|w| w[1] < w[0])
                || channel.times.iter().any(|t| !t.is_finite())
                || channel.values.iter().any(|v| !v.is_finite())
            {
                return bad("a channel has non-finite or decreasing keys");
            }
            tracks.push(KeyedTrack {
                joint,
                path,
                interpolation: channel.interpolation,
                times: channel.times.clone(),
                values: channel.values.clone(),
            });
        }
        // Stable order: by joint, then path.
        tracks.sort_by_key(|t| (t.joint, t.path as u8));
        morphs.sort_by_key(|m| m.node);
        if morphs.windows(2).any(|w| w[0].node == w[1].node) {
            return Err(AnimError::Clip(format!(
                "{}: two morph weight channels drive one node",
                ir.name
            )));
        }
        Ok(Self {
            name: ir.name.clone(),
            skeleton: skeleton.hash,
            duration_s: ir.duration,
            sample_rate_hz: 0.0,
            notifies: Vec::new(),
            skipped_tracks: skipped,
            tracks: Tracks::Keyed(tracks),
            morphs,
        })
    }

    /// The clip called `name` of any scene, for `skeleton`, whichever file that came from: its
    /// tracks are matched to the joints by name ([`Skeleton::matched_to`], ANIM-27). This is
    /// how a file of only animations plays on a character from another file. Tracks of nodes
    /// the skeleton has no joint for are counted in [`AnimClip::skipped_tracks`]. Refuses a
    /// clip none of whose tracks finds a joint. The rigs should share their rest pose: this
    /// does not retarget ([`AnimClip::retarget`] does).
    pub fn from_scene(scene: &SceneIr, name: &str, skeleton: &Skeleton) -> Result<Self, AnimError> {
        let Some(ir) = scene.animations.iter().find(|a| a.name == name) else {
            let names: Vec<&str> = scene.animations.iter().map(|a| a.name.as_str()).collect();
            return Err(AnimError::Clip(format!(
                "scene {} has no clip {name}; it has: {}",
                scene.name,
                names.join(", ")
            )));
        };
        let clip = Self::from_ir(ir, &skeleton.matched_to(scene)?)?;
        if clip.track_count() == 0 && clip.skipped_tracks > 0 {
            return Err(AnimError::Clip(format!(
                "{name}: moves no joint of skeleton {}",
                skeleton.name
            )));
        }
        Ok(clip)
    }

    /// Maps the pipeline's compressed clip (cooked `MANI` bytes, decoded) onto `skeleton`.
    pub fn from_compressed(clip: &CompressedClip, skeleton: &Skeleton) -> Result<Self, AnimError> {
        check_duration(&clip.name, clip.duration)?;
        let bad = |msg: &str| Err(AnimError::Clip(format!("{}: {msg}", clip.name)));
        if clip.frame_count == 0 || !(clip.sample_rate > 0.0 && clip.sample_rate.is_finite()) {
            return bad("has no frames or a bad sample rate");
        }
        let frames = clip.frame_count as usize;
        let morph_floats = clip
            .tracks
            .iter()
            .filter(|t| t.path == AnimPath::Weights)
            .fold(0usize, |sum, t| {
                sum.saturating_add(frames.saturating_mul(t.channels.len() + 1))
            });
        if morph_floats > MAX_MORPH_FLOATS {
            return Err(AnimError::Clip(format!(
                "{}: its morph weights decode to {morph_floats} floats, over {MAX_MORPH_FLOATS}",
                clip.name
            )));
        }
        let mut tracks = Vec::new();
        let mut morphs = Vec::new();
        let mut skipped = 0;
        for (index, track) in clip.tracks.iter().enumerate() {
            for c in &track.channels {
                let need = match c.bits {
                    0 => 0,
                    RAW_BITS => frames * 4,
                    1..=24 => (frames * c.bits as usize).div_ceil(8),
                    _ => return bad("a channel has a bad bit width"),
                };
                if c.data.len() != need || !c.min.is_finite() || !c.step.is_finite() {
                    return bad("a channel's data does not match its frames");
                }
            }
            if track.path == AnimPath::Weights {
                morphs.push(MorphTrack::from_compressed(clip, index)?);
                continue;
            }
            let (Some(path), Some(joint)) = (
                Path::from_ir(track.path),
                skeleton.joint_of_node(track.node),
            ) else {
                skipped += 1;
                continue;
            };
            if track.channels.len() != path.components() {
                return bad("a track has the wrong number of channels");
            }
            tracks.push(QuantTrack {
                joint,
                path,
                channels: track.channels.clone(),
            });
        }
        tracks.sort_by_key(|t| (t.joint, t.path as u8));
        morphs.sort_by_key(|m| m.node);
        if morphs.windows(2).any(|w| w[0].node == w[1].node) {
            return bad("two morph weight tracks drive one node");
        }
        Ok(Self {
            name: clip.name.clone(),
            skeleton: skeleton.hash,
            duration_s: clip.duration,
            sample_rate_hz: clip.sample_rate,
            notifies: Vec::new(),
            skipped_tracks: skipped,
            tracks: Tracks::Quantized {
                frame_count: clip.frame_count,
                tracks,
            },
            morphs,
        })
    }

    /// Cooks an imported clip with the pipeline's compression and maps it onto `skeleton`.
    pub fn cook(
        ir: &AnimationIr,
        skeleton: &Skeleton,
        settings: &AnimSettings,
    ) -> Result<Self, AnimError> {
        check_duration(&ir.name, ir.duration)?;
        let packed = compress_clip(ir, settings).map_err(|e| AnimError::Clip(e.to_string()))?;
        Self::from_compressed(&packed, skeleton)
    }

    /// Bakes this clip (on `from`) for another skeleton (`to`) through `retarget`, sampled at
    /// `rate_hz` with linear keys: the cook-time half of retargeting. Notifies carry over.
    /// Destination joints the retarget leaves unmapped get no track and keep their rest pose.
    pub fn retarget(
        &self,
        retarget: &Retarget,
        from: &Skeleton,
        to: &Skeleton,
        rate_hz: f32,
    ) -> Result<Self, AnimError> {
        if self.skeleton != from.hash {
            return Err(AnimError::SkeletonMismatch {
                clip: self.skeleton,
                pose: from.hash,
            });
        }
        if !(rate_hz > 0.0 && rate_hz <= 1000.0) {
            return Err(AnimError::Clip(format!(
                "{}: a retarget rate of {rate_hz} Hz is outside 0 to 1000",
                self.name
            )));
        }
        let frames = ((self.duration_s * rate_hz).ceil() as usize).max(1);
        let times: Vec<f32> = (0..=frames)
            .map(|i| self.duration_s * i as f32 / frames as f32)
            .collect();
        let mapped: Vec<u16> = (0..to.len() as u16)
            .filter(|j| {
                retarget
                    .sources
                    .get(*j as usize)
                    .is_some_and(Option::is_some)
            })
            .collect();
        let mut values: Vec<[Vec<f32>; 3]> = vec![Default::default(); mapped.len()];
        let mut last: Vec<Quat> = mapped
            .iter()
            .map(|j| to.bind_local[*j as usize].rotation)
            .collect();
        let (mut src, mut dst) = (Pose::rest(from), Pose::rest(to));
        for t in &times {
            self.sample(from, *t, &mut src)?;
            retarget.apply(from, to, &src, &mut dst)?;
            for (k, j) in mapped.iter().enumerate() {
                let j = *j as usize;
                let r = qalign(last[k], dst.rotation[j]);
                last[k] = r;
                let [tv, rv, sv] = &mut values[k];
                let (tr, sc) = (dst.translation[j], dst.scale[j]);
                tv.extend([tr.x, tr.y, tr.z]);
                rv.extend([r.x, r.y, r.z, r.w]);
                sv.extend([sc.x, sc.y, sc.z]);
            }
        }
        let mut tracks = Vec::with_capacity(mapped.len() * 3);
        for (j, [tv, rv, sv]) in mapped.iter().zip(values) {
            for (path, values) in [
                (Path::Translation, tv),
                (Path::Rotation, rv),
                (Path::Scale, sv),
            ] {
                tracks.push(KeyedTrack {
                    joint: *j,
                    path,
                    interpolation: Interpolation::Linear,
                    times: times.clone(),
                    values,
                });
            }
        }
        Ok(Self {
            name: self.name.clone(),
            skeleton: to.hash,
            duration_s: self.duration_s,
            sample_rate_hz: 0.0,
            notifies: self.notifies.clone(),
            skipped_tracks: 0,
            tracks: Tracks::Keyed(tracks),
            // Weights belong to meshes, not joints, so they carry over as they are.
            morphs: self.morphs.clone(),
        })
    }

    /// The keyed clip as importer IR on `skeleton` (the one it was mapped to), so a clip baked at
    /// cook time ([`AnimClip::retarget`]) goes through the same compression as an imported one
    /// (ANIM-17). Each track becomes a channel on its joint's scene node; morph weights keep
    /// their nodes. A compressed clip, or one for another skeleton, is refused.
    pub fn to_ir(&self, skeleton: &Skeleton) -> Result<AnimationIr, AnimError> {
        if self.skeleton != skeleton.hash {
            return Err(AnimError::SkeletonMismatch {
                clip: self.skeleton,
                pose: skeleton.hash,
            });
        }
        let Tracks::Keyed(tracks) = &self.tracks else {
            return Err(AnimError::Clip(format!(
                "{}: a compressed clip has no keyed form",
                self.name
            )));
        };
        let mut channels = Vec::with_capacity(tracks.len() + self.morphs.len());
        for t in tracks {
            let node = *skeleton.nodes.get(t.joint as usize).ok_or_else(|| {
                AnimError::Clip(format!("{}: joint {} has no node", self.name, t.joint))
            })?;
            let path = match t.path {
                Path::Translation => AnimPath::Translation,
                Path::Rotation => AnimPath::Rotation,
                Path::Scale => AnimPath::Scale,
            };
            channels.push(euc_asset_pipeline::ir::AnimChannelIr {
                node,
                path,
                interpolation: t.interpolation,
                times: t.times.clone(),
                values: t.values.clone(),
                components: t.path.components() as u32,
            });
        }
        for m in &self.morphs {
            channels.push(euc_asset_pipeline::ir::AnimChannelIr {
                node: m.node,
                path: AnimPath::Weights,
                interpolation: m.interpolation,
                times: m.times.clone(),
                values: m.values.clone(),
                components: m.count as u32,
            });
        }
        Ok(AnimationIr {
            name: self.name.clone(),
            duration: self.duration_s,
            channels,
        })
    }

    /// Adds a notify marker. Times outside the clip are clamped into it.
    pub fn add_notify(&mut self, time_s: f32, notify: AnimNotify) {
        let time_s = if time_s.is_finite() {
            time_s.clamp(0.0, self.duration_s)
        } else {
            0.0
        };
        let at = self.notifies.partition_point(|n| n.time_s <= time_s);
        self.notifies.insert(at, ClipNotify { time_s, notify });
    }

    /// The mesh nodes this clip has morph weights for, each with its weight count.
    pub fn morph_nodes(&self) -> impl Iterator<Item = (u32, usize)> + '_ {
        self.morphs.iter().map(|m| (m.node, m.count))
    }

    /// Writes `node`'s morph-target weights at `time_s` (clamped to the clip) into `out`, as
    /// many as both hold; the rest of `out` is left as it is. False when the clip has no
    /// weights for `node`. Does not allocate.
    pub fn sample_morph_weights(&self, node: u32, time_s: f32, out: &mut [f32]) -> bool {
        let Ok(at) = self.morphs.binary_search_by_key(&node, |m| m.node) else {
            return false;
        };
        self.morphs[at].sample(clamp_time(time_s, self.duration_s), out);
        true
    }

    pub fn is_compressed(&self) -> bool {
        matches!(self.tracks, Tracks::Quantized { .. })
    }

    /// Number of joint tracks (translation, rotation and scale count separately).
    pub fn track_count(&self) -> usize {
        match &self.tracks {
            Tracks::Keyed(t) => t.len(),
            Tracks::Quantized { tracks, .. } => tracks.len(),
        }
    }

    /// Writes the pose at `time_s` (clamped to the clip) into `out`. Joints without a track
    /// take the rest pose. Deterministic for the same clip and time.
    pub fn sample(
        &self,
        skeleton: &Skeleton,
        time_s: f32,
        out: &mut Pose,
    ) -> Result<(), AnimError> {
        if self.skeleton != skeleton.hash {
            return Err(AnimError::SkeletonMismatch {
                clip: self.skeleton,
                pose: skeleton.hash,
            });
        }
        out.set_rest(skeleton);
        let t = clamp_time(time_s, self.duration_s);
        match &self.tracks {
            Tracks::Keyed(tracks) => {
                for track in tracks {
                    let v = sample_keyed(track, t);
                    write(out, track.joint, track.path, v);
                }
            }
            Tracks::Quantized {
                frame_count,
                tracks,
            } => {
                for track in tracks {
                    let v = sample_quant(track, *frame_count, self.sample_rate_hz, t);
                    write(out, track.joint, track.path, v);
                }
            }
        }
        Ok(())
    }

    /// The root-motion joint's local translation and rotation at `time_s`.
    fn root_at(&self, skeleton: &Skeleton, time_s: f32) -> (Vec3, Quat) {
        let joint = skeleton.root_motion_joint;
        let rest = skeleton
            .bind_local
            .get(joint as usize)
            .copied()
            .unwrap_or(Transform::IDENTITY);
        let (mut t, mut r) = (rest.translation, rest.rotation);
        let time = clamp_time(time_s, self.duration_s);
        let mut take = |path: Path, v: [f32; 4]| match path {
            Path::Translation => t = Vec3::new(v[0], v[1], v[2]),
            Path::Rotation => r = qnorm(qfrom(v)),
            Path::Scale => {}
        };
        match &self.tracks {
            Tracks::Keyed(tracks) => {
                for track in tracks.iter().filter(|tr| tr.joint == joint) {
                    take(track.path, sample_keyed(track, time));
                }
            }
            Tracks::Quantized {
                frame_count,
                tracks,
            } => {
                for track in tracks.iter().filter(|tr| tr.joint == joint) {
                    take(
                        track.path,
                        sample_quant(track, *frame_count, self.sample_rate_hz, time),
                    );
                }
            }
        }
        (t, r)
    }

    /// The root joint's model-space position and yaw at `time_s`.
    fn root_model(&self, skeleton: &Skeleton, time_s: f32) -> (Vec3, f32) {
        let (t, r) = self.root_at(skeleton, time_s);
        let o = &skeleton.origin;
        (o.transform_point(t), yaw_of(o.rotation * r))
    }

    /// Root motion between two times in one pass of the clip (`t0 <= t1`), in the character's
    /// frame at `t0`.
    pub fn root_delta(&self, skeleton: &Skeleton, t0_s: f32, t1_s: f32) -> RootMotionDelta {
        let (p0, yaw0) = self.root_model(skeleton, t0_s);
        let (p1, yaw1) = self.root_model(skeleton, t1_s);
        let (_, yaw_start) = self.root_model(skeleton, 0.0);
        let frame = Quat::from_axis_angle(Vec3::UP, -(yaw0 - yaw_start));
        let d = frame.rotate(p1 - p0);
        RootMotionDelta {
            translation_m: [d.x, d.y, d.z],
            yaw_rad: wrap_angle(yaw1 - yaw0),
        }
    }

    /// Root motion for a cursor that starts at `from_s` and moves `advance_s` forward,
    /// wrapping at the end when `looping` (at most [`MAX_LOOPS_PER_TICK`] whole loops).
    pub fn root_delta_span(
        &self,
        skeleton: &Skeleton,
        from_s: f32,
        advance_s: f32,
        looping: bool,
    ) -> RootMotionDelta {
        let dur = self.duration_s;
        let from = clamp_time(from_s, dur);
        if advance_s <= 0.0 || dur <= 0.0 {
            return RootMotionDelta::default();
        }
        if !looping || from + advance_s <= dur {
            return self.root_delta(skeleton, from, (from + advance_s).min(dur));
        }
        let mut total = self.root_delta(skeleton, from, dur);
        let mut left = advance_s - (dur - from);
        let full = self.root_delta(skeleton, 0.0, dur);
        let mut loops = 0;
        while left > dur && loops < MAX_LOOPS_PER_TICK {
            total = total.then(&full);
            left -= dur;
            loops += 1;
        }
        total.then(&self.root_delta(skeleton, 0.0, left.min(dur)))
    }

    /// Holds the root-motion joint where it is at time 0 and takes out its yaw since time 0,
    /// so the character stays on its capsule while the motion goes to gameplay.
    pub fn strip_root(&self, skeleton: &Skeleton, time_s: f32, pose: &mut Pose) {
        let joint = skeleton.root_motion_joint as usize;
        if joint >= pose.len() {
            return;
        }
        let (t0, r0) = self.root_at(skeleton, 0.0);
        let (_, r) = self.root_at(skeleton, time_s);
        let o = skeleton.origin.rotation;
        let yaw = wrap_angle(yaw_of(o * r) - yaw_of(o * r0));
        let unturn = Quat::from_axis_angle(Vec3::UP, -yaw);
        let local = o.inverse() * (unturn * (o * pose.rotation[joint]));
        pose.translation[joint] = t0;
        pose.rotation[joint] = qnorm(local);
    }

    /// Pushes the clip's own notifies a cursor crosses moving from `from_s` forward by
    /// `advance_s`. See [`notifies_crossed`].
    pub fn notifies_crossed(
        &self,
        from_s: f32,
        advance_s: f32,
        looping: bool,
        out: &mut Vec<AnimNotify>,
    ) {
        notifies_crossed(
            &self.notifies,
            self.duration_s,
            from_s,
            advance_s,
            looping,
            out,
        );
    }
}

/// Pushes the markers a cursor crosses moving from `from_s` forward by `advance_s` in a clip of
/// `duration_s`: markers in `(from, from + advance]`, in time order. A marker at 0 fires on the
/// first tick when `from_s` is negative. In a looping clip each marker fires once per loop it
/// crosses (at most [`MAX_LOOPS_PER_TICK`] + 1 times a tick).
pub fn notifies_crossed(
    markers: &[ClipNotify],
    duration_s: f32,
    from_s: f32,
    advance_s: f32,
    looping: bool,
    out: &mut Vec<AnimNotify>,
) {
    if markers.is_empty() || advance_s.is_nan() || advance_s < 0.0 || !from_s.is_finite() {
        return;
    }
    let dur = duration_s as f64;
    let from = from_s as f64;
    let to = from + advance_s as f64;
    if !looping || dur <= 0.0 {
        for n in markers {
            let m = n.time_s as f64;
            if from < m && m <= to.min(dur.max(0.0)) {
                out.push(n.notify);
            }
        }
        return;
    }
    // Whole loops first, then the markers in order within each pass.
    let passes = |m: f64| -> u32 {
        let k = ((to - m) / dur).floor() - ((from - m) / dur).floor();
        (k.max(0.0) as u32).min(MAX_LOOPS_PER_TICK + 1)
    };
    let most = markers
        .iter()
        .map(|n| passes(n.time_s as f64))
        .max()
        .unwrap_or(0);
    for round in 0..most {
        for n in markers {
            if passes(n.time_s as f64) > round {
                out.push(n.notify);
            }
        }
    }
}

fn check_duration(name: &str, duration: f32) -> Result<(), AnimError> {
    if !duration.is_finite() || duration < 0.0 {
        return Err(AnimError::Clip(format!(
            "{name}: duration {duration} is not valid"
        )));
    }
    if duration > MAX_CLIP_SECONDS {
        return Err(AnimError::Clip(format!(
            "{name}: {duration} s is longer than {MAX_CLIP_SECONDS} s"
        )));
    }
    Ok(())
}

fn clamp_time(t: f32, duration: f32) -> f32 {
    if t.is_finite() {
        t.clamp(0.0, duration.max(0.0))
    } else {
        0.0
    }
}

fn write(out: &mut Pose, joint: u16, path: Path, v: [f32; 4]) {
    let j = joint as usize;
    if j >= out.len() {
        return;
    }
    match path {
        Path::Translation => out.translation[j] = Vec3::new(v[0], v[1], v[2]),
        Path::Rotation => out.rotation[j] = qnorm(qfrom(v)),
        Path::Scale => out.scale[j] = Vec3::new(v[0], v[1], v[2]),
    }
    out.flags[j] = BoneFlag::Animated;
}

impl MorphTrack {
    fn from_ir(
        clip: &str,
        channel: &euc_asset_pipeline::ir::AnimChannelIr,
    ) -> Result<Self, AnimError> {
        let bad = |msg: &str| Err(AnimError::Clip(format!("{clip}: {msg}")));
        let count = channel.components as usize;
        let stride = if channel.interpolation == Interpolation::CubicSpline {
            3 * count
        } else {
            count
        };
        let n = channel.times.len();
        if count == 0 || n == 0 || channel.values.len() != n * stride {
            return bad("a morph weight channel's values do not match its key times");
        }
        if channel.times.windows(2).any(|w| w[1] < w[0])
            || channel.times.iter().any(|t| !t.is_finite())
            || channel.values.iter().any(|v| !v.is_finite())
        {
            return bad("a morph weight channel has non-finite or decreasing keys");
        }
        Ok(Self {
            node: channel.node,
            interpolation: channel.interpolation,
            count,
            times: channel.times.clone(),
            values: channel.values.clone(),
        })
    }

    /// Track `index` of a compressed clip (its data already checked, and its size against
    /// [`MAX_MORPH_FLOATS`]) as linear keys, one per frame, with the values the codec decodes.
    fn from_compressed(clip: &CompressedClip, index: usize) -> Result<Self, AnimError> {
        let track = &clip.tracks[index];
        let count = track.channels.len();
        if count == 0 {
            return Err(AnimError::Clip(format!(
                "{}: a morph weight track has no weights",
                clip.name
            )));
        }
        let times = (0..clip.frame_count)
            .map(|f| (f as f32 / clip.sample_rate).min(clip.duration))
            .collect();
        // Sized exactly, so the decode never asks for more than the budget it was checked on.
        let mut values = Vec::with_capacity(clip.frame_count as usize * count);
        for f in 0..clip.frame_count {
            values.extend(clip.frame(index, f));
        }
        Ok(Self {
            node: track.node,
            interpolation: Interpolation::Linear,
            count,
            times,
            values,
        })
    }

    /// glTF sampling of every weight: step, linear or cubic Hermite.
    fn sample(&self, t: f32, out: &mut [f32]) {
        let c = self.count;
        let cubic = self.interpolation == Interpolation::CubicSpline;
        let stride = if cubic { 3 * c } else { c };
        let value =
            |key: usize, i: usize| self.values[key * stride + if cubic { c } else { 0 } + i];
        let n = self.times.len();
        let width = c.min(out.len());
        let fixed = if n == 1 || t <= self.times[0] {
            Some(0)
        } else if t >= self.times[n - 1] {
            Some(n - 1)
        } else {
            None
        };
        if let Some(key) = fixed {
            for (i, w) in out[..width].iter_mut().enumerate() {
                *w = value(key, i);
            }
            return;
        }
        let next = self.times.partition_point(|k| *k <= t).clamp(1, n - 1);
        let prev = next - 1;
        let (t0, t1) = (self.times[prev], self.times[next]);
        let dt = t1 - t0;
        let s = if dt > 0.0 {
            ((t - t0) / dt).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (s2, s3) = (s * s, s * s * s);
        for (i, w) in out[..width].iter_mut().enumerate() {
            let (a, b) = (value(prev, i), value(next, i));
            *w = match self.interpolation {
                Interpolation::Step => a,
                Interpolation::Linear => a + (b - a) * s,
                Interpolation::CubicSpline => {
                    let out_tan = self.values[prev * stride + 2 * c + i];
                    let in_tan = self.values[next * stride + i];
                    (2.0 * s3 - 3.0 * s2 + 1.0) * a
                        + (s3 - 2.0 * s2 + s) * dt * out_tan
                        + (-2.0 * s3 + 3.0 * s2) * b
                        + (s3 - s2) * dt * in_tan
                }
            };
        }
    }
}

/// glTF sampling: step, linear (slerp for rotations) or cubic Hermite.
fn sample_keyed(track: &KeyedTrack, t: f32) -> [f32; 4] {
    let c = track.path.components();
    let cubic = track.interpolation == Interpolation::CubicSpline;
    let stride = if cubic { 3 * c } else { c };
    let value = |key: usize| -> [f32; 4] {
        let base = key * stride + if cubic { c } else { 0 };
        let mut v = [0.0; 4];
        v[..c].copy_from_slice(&track.values[base..base + c]);
        v
    };
    let n = track.times.len();
    if n == 1 || t <= track.times[0] {
        return value(0);
    }
    if t >= track.times[n - 1] {
        return value(n - 1);
    }
    let next = track.times.partition_point(|k| *k <= t).clamp(1, n - 1);
    let prev = next - 1;
    let (t0, t1) = (track.times[prev], track.times[next]);
    let dt = t1 - t0;
    let s = if dt > 0.0 {
        ((t - t0) / dt).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (a, b) = (value(prev), value(next));
    match track.interpolation {
        Interpolation::Step => a,
        Interpolation::Linear if track.path == Path::Rotation => {
            let q = slerp(qfrom(a), qfrom(b), s);
            [q.x, q.y, q.z, q.w]
        }
        Interpolation::Linear => std::array::from_fn(|i| a[i] + (b[i] - a[i]) * s),
        Interpolation::CubicSpline => {
            let out_tan = prev * stride + 2 * c;
            let in_tan = next * stride;
            let (s2, s3) = (s * s, s * s * s);
            let mut v = [0.0; 4];
            for (i, slot) in v.iter_mut().enumerate().take(c) {
                *slot = (2.0 * s3 - 3.0 * s2 + 1.0) * a[i]
                    + (s3 - 2.0 * s2 + s) * dt * track.values[out_tan + i]
                    + (-2.0 * s3 + 3.0 * s2) * b[i]
                    + (s3 - s2) * dt * track.values[in_tan + i];
            }
            v
        }
    }
}

/// Uniform frames: decode the two frames around `t` and blend (nlerp for rotations). Decoding
/// is the pipeline's: `min + code * step` in f32, so it is bit-stable everywhere.
fn sample_quant(track: &QuantTrack, frames: u32, rate: f32, t: f32) -> [f32; 4] {
    let last = frames.saturating_sub(1);
    let at = (t * rate).clamp(0.0, last as f32);
    let f0 = (at.floor() as u32).min(last);
    let f1 = (f0 + 1).min(last);
    let s = at - f0 as f32;
    let frame = |f: u32| -> [f32; 4] {
        let mut v = [0.0; 4];
        for (slot, c) in v.iter_mut().zip(&track.channels) {
            *slot = decode(c, f as usize);
        }
        v
    };
    let (a, b) = (frame(f0), frame(f1));
    if track.path == Path::Rotation {
        let q = nlerp(qnorm(qfrom(a)), qnorm(qfrom(b)), s);
        return [q.x, q.y, q.z, q.w];
    }
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * s)
}

fn decode(c: &QuantChannel, frame: usize) -> f32 {
    match c.bits {
        0 => c.min,
        RAW_BITS => {
            let at = frame * 4;
            match c.data.get(at..at + 4) {
                Some(b) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                None => c.min,
            }
        }
        bits => {
            let bit = frame * bits as usize;
            let byte = bit / 8;
            let mut word = 0u32;
            for k in 0..4 {
                if let Some(b) = c.data.get(byte + k) {
                    word |= (*b as u32) << (8 * k);
                }
            }
            let code = (word >> (bit % 8)) & ((1u32 << bits) - 1);
            c.min + code as f32 * c.step
        }
    }
}
