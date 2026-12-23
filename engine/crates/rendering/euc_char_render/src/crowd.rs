//! Crowd bodies (CHAR-07): characters at [`crate::CharacterLod::Crowd`] skinned in the vertex
//! shader from clips baked once and shared by everyone who plays them.
//!
//! - [`CrowdClips`] holds the clips: each a joint palette for every frame, sampled at even steps
//!   from its start to its end. This crate does not link `euc_animation` (CHAR-D5), so whoever
//!   has the animation makes the palettes: `euc_client::bake_crowd_clips` does from `AnimClip`s.
//! - [`crate::Characters::add_crowd_animation`] puts them in one `Rgba32Float` texture, three
//!   texels a joint (its affine rows) and [`CROWD_TEXTURE_WIDTH`] a row.
//! - A character says what it plays with a [`CrowdPlayback`]: a clip and a phase, and a second
//!   clip blended over it (a crossfade, a walk between two speeds). Phases fall between frames,
//!   so motion is smooth whatever rate the clips were baked at.
//!
//! A crowd body needs no palette of its own, no compute skinning and no room in the skinned
//! vertex buffer, and bodies that share a mesh part, its maps and a clip set are one instanced
//! draw a view. Motion vectors come from last frame's playback. Bodies are blended linearly, as
//! `SkinningMethod::Linear` does; a mesh's dual quaternions are for its finer LODs.

use euc_ecs::Component;
use euc_geometry::posed_sphere;
use euc_math::Vec3;
use euc_renderer::Mat4;

use crate::CharacterError;

/// Texels a row of a crowd animation's texture.
pub const CROWD_TEXTURE_WIDTH: u32 = 1024;
/// Words of one body's playback record: this frame's seven, then last frame's.
pub(crate) const CROWD_WORDS: usize = 14;

/// A clip set added with [`crate::Characters::add_crowd_animation`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CrowdAnimationId(pub u32);

/// One clip of a [`CrowdClips`].
#[derive(Clone, Debug, PartialEq)]
pub struct CrowdClip {
    pub name: String,
    /// Its first frame in the set.
    pub first_frame: u32,
    /// At least 1. The first is the clip's start and the last its end.
    pub frames: u32,
}

/// Clips baked to joint palettes, for one skeleton.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CrowdClips {
    joints: u32,
    clips: Vec<CrowdClip>,
    /// Per frame, per joint: three rows of four, as [`crate::CharacterPose`] holds them.
    rows: Vec<[f32; 12]>,
}

impl CrowdClips {
    /// An empty set for a skeleton of `joints` joints.
    pub fn new(joints: u32) -> Self {
        Self {
            joints,
            ..Self::default()
        }
    }

    /// Adds a clip from its frames' palettes, one after the other: model space, already
    /// multiplied by the inverse bind matrices, as [`crate::Characters::set_pose_rows`] takes.
    /// The frames are evenly spaced from the clip's start to its end, both included. Returns
    /// its index, for [`CrowdPlayback`].
    pub fn push(&mut self, name: &str, rows: &[[f32; 12]]) -> Result<u16, CharacterError> {
        let joints = self.joints as usize;
        let bad = |why: String| Err(CharacterError::InvalidCrowd(format!("clip {name}: {why}")));
        if joints == 0 || rows.is_empty() || !rows.len().is_multiple_of(joints) {
            return bad(format!(
                "{} matrices are not whole frames of {joints} joints",
                rows.len()
            ));
        }
        if rows.iter().flatten().any(|v| !v.is_finite()) {
            return bad("a matrix is not finite".into());
        }
        let Ok(index) = u16::try_from(self.clips.len()) else {
            return bad("the set is full".into());
        };
        self.clips.push(CrowdClip {
            name: name.into(),
            first_frame: self.frames(),
            frames: (rows.len() / joints) as u32,
        });
        self.rows.extend_from_slice(rows);
        Ok(index)
    }

    /// Joints a frame.
    pub fn joints(&self) -> u32 {
        self.joints
    }

    pub fn clips(&self) -> &[CrowdClip] {
        &self.clips
    }

    /// The index of the first clip named `name`.
    pub fn clip(&self, name: &str) -> Option<u16> {
        self.clips
            .iter()
            .position(|c| c.name == name)
            .map(|i| i as u16)
    }

    /// Frames over every clip.
    pub fn frames(&self) -> u32 {
        self.rows
            .len()
            .checked_div(self.joints as usize)
            .unwrap_or(0) as u32
    }

    /// Bytes the set takes in video memory, before its texture's last row is filled out.
    pub fn bytes(&self) -> u64 {
        self.rows.len() as u64 * 48
    }

    /// The palette a body playing `playback` is skinned with: the CPU twin of the vertex
    /// shader's. `None` when the set lacks one of its clips.
    pub fn palette(&self, playback: &CrowdPlayback) -> Option<Vec<[f32; 12]>> {
        let [a0, a1, fa, b0, b1, fb, w] = self.words(playback)?;
        let texel = |start: u32, joint: usize| self.rows[start as usize / 3 + joint];
        let mix =
            |a: [f32; 12], b: [f32; 12], t: f32| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
        Some(
            (0..self.joints as usize)
                .map(|j| {
                    let a = mix(texel(a0, j), texel(a1, j), f32::from_bits(fa));
                    let b = mix(texel(b0, j), texel(b1, j), f32::from_bits(fb));
                    mix(a, b, f32::from_bits(w))
                })
                .collect(),
        )
    }

    /// The first texels of the two frames around `phase` of clip `clip` and how far between
    /// them it is.
    fn between(&self, clip: u16, phase: f32) -> Option<(u32, u32, f32)> {
        let c = self.clips.get(usize::from(clip))?;
        let at = wrap_phase(phase) * (c.frames - 1) as f32;
        let first = (at as u32).min(c.frames - 1);
        let next = (first + 1).min(c.frames - 1);
        let texel = |frame: u32| (c.first_frame + frame) * self.joints * 3;
        Some((texel(first), texel(next), at - first as f32))
    }

    /// The seven words of a playback the shader reads: two frames and the step between them for
    /// each clip, and the second clip's weight.
    pub(crate) fn words(&self, playback: &CrowdPlayback) -> Option<[u32; 7]> {
        let a = self.between(playback.clip, playback.phase)?;
        let weight = playback.blend_weight();
        let b = if weight > 0.0 {
            self.between(playback.blend_clip, playback.blend_phase)?
        } else {
            a
        };
        Some([
            a.0,
            a.1,
            a.2.to_bits(),
            b.0,
            b.1,
            b.2.to_bits(),
            weight.to_bits(),
        ])
    }

    /// The texture's texels, its last row filled out with zeros, and its height.
    pub(crate) fn texels(&self) -> (Vec<u8>, u32) {
        let height = (self.rows.len() as u32 * 3)
            .div_ceil(CROWD_TEXTURE_WIDTH)
            .max(1);
        let mut bytes: Vec<u8> = self
            .rows
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        bytes.resize(CROWD_TEXTURE_WIDTH as usize * height as usize * 16, 0);
        (bytes, height)
    }

    /// For each clip, a sphere holding a mesh with bind sphere `bind` in every frame of it.
    pub(crate) fn spheres(
        &self,
        bind: (Vec3, f32),
        mesh_joints: u32,
        unweighted: bool,
    ) -> Vec<(Vec3, f32)> {
        self.clips
            .iter()
            .map(|c| {
                let joints = self.joints as usize;
                let first = c.first_frame as usize * joints;
                self.rows[first..first + c.frames as usize * joints]
                    .chunks_exact(joints)
                    .map(|frame| {
                        let palette: Vec<Mat4> = frame.iter().map(mat4_from_rows).collect();
                        posed_sphere(bind, &palette, mesh_joints, unweighted)
                    })
                    .reduce(around)
                    .unwrap_or(bind)
            })
            .collect()
    }
}

/// A sphere around two.
pub(crate) fn around(a: (Vec3, f32), b: (Vec3, f32)) -> (Vec3, f32) {
    let apart = (b.0 - a.0).length();
    if apart + b.1 <= a.1 {
        return a;
    }
    if apart + a.1 <= b.1 {
        return b;
    }
    let radius = (apart + a.1 + b.1) * 0.5;
    // `apart` is above 0 here: neither holds the other.
    (a.0 + (b.0 - a.0) * ((radius - a.1) / apart), radius)
}

pub(crate) fn mat4_from_rows(rows: &[f32; 12]) -> Mat4 {
    let mut cols = Mat4::IDENTITY.to_cols_array();
    for r in 0..3 {
        for (c, col) in cols.iter_mut().enumerate() {
            col[r] = rows[r * 4 + c];
        }
    }
    Mat4::from_cols_array(cols)
}

/// A phase in 0..=1 as it is; one outside it wrapped into it, so a game may let a looping
/// clip's phase run on. 0 when it is not finite.
fn wrap_phase(phase: f32) -> f32 {
    if (0.0..=1.0).contains(&phase) {
        phase
    } else if phase.is_finite() {
        phase.rem_euclid(1.0)
    } else {
        0.0
    }
}

/// What a crowd body plays from its mesh's [`CrowdClips`], given to
/// [`crate::Characters::set_crowd_playback`] or put on a [`crate::SkinnedCharacter`]'s entity.
/// An animated entity's is written by the game client (`euc_client::install_crowds`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CrowdPlayback {
    /// A clip's index in the set.
    pub clip: u16,
    /// 0 at the clip's start to 1 at its end; a phase outside that wraps.
    pub phase: f32,
    /// The clip blended over the first, read when [`Self::blend`] is above 0.
    pub blend_clip: u16,
    pub blend_phase: f32,
    /// The second clip's share, 0 to 1.
    pub blend: f32,
}

impl Component for CrowdPlayback {}

impl CrowdPlayback {
    /// One clip at `phase`.
    pub fn new(clip: u16, phase: f32) -> Self {
        Self {
            clip,
            phase,
            ..Self::default()
        }
    }

    /// With `clip` at `phase` blended over it by `share`, 0 to 1.
    pub fn blended(self, clip: u16, phase: f32, share: f32) -> Self {
        Self {
            blend_clip: clip,
            blend_phase: phase,
            blend: share,
            ..self
        }
    }

    fn blend_weight(&self) -> f32 {
        if self.blend.is_nan() {
            0.0
        } else {
            self.blend.clamp(0.0, 1.0)
        }
    }

    /// The clips it reads: the second only when it shows.
    pub(crate) fn clips(&self) -> impl Iterator<Item = u16> {
        let second = (self.blend_weight() > 0.0).then_some(self.blend_clip);
        std::iter::once(self.clip).chain(second)
    }
}

/// Skinning from a crowd animation's texture (group 3, binding 3), by the playback record at a
/// word of `visible`. It follows geometry's skinning pass: weights are normalised, and a vertex
/// with none stays where it was bound.
pub(crate) const CROWD_SKIN_WGSL: &str = r#"
@group(3) @binding(3) var crowd_rows: texture_2d<f32>;

struct CrowdRows {
    r0: vec4<f32>,
    r1: vec4<f32>,
    r2: vec4<f32>,
};

struct CrowdVertex {
    position: vec3<f32>,
    normal: vec3<f32>,
    tangent: vec3<f32>,
};

fn crowd_texel(i: u32) -> vec4<f32> {
    return textureLoad(crowd_rows, vec2<i32>(i32(i % {CROWD_TEXTURE_WIDTH}u), i32(i / {CROWD_TEXTURE_WIDTH}u)), 0);
}

// Joint `joint` between the two frames of the clip words at `at`.
fn crowd_clip_joint(at: u32, joint: u32) -> CrowdRows {
    let a = visible[at] + joint * 3u;
    var m = CrowdRows(crowd_texel(a), crowd_texel(a + 1u), crowd_texel(a + 2u));
    let f = bitcast<f32>(visible[at + 2u]);
    if (f > 0.0) {
        let b = visible[at + 1u] + joint * 3u;
        m.r0 = mix(m.r0, crowd_texel(b), f);
        m.r1 = mix(m.r1, crowd_texel(b + 1u), f);
        m.r2 = mix(m.r2, crowd_texel(b + 2u), f);
    }
    return m;
}

// Joint `joint` of the playback whose seven words start at `at`.
fn crowd_joint(at: u32, joint: u32) -> CrowdRows {
    var m = crowd_clip_joint(at, joint);
    let w = bitcast<f32>(visible[at + 6u]);
    if (w > 0.0) {
        let b = crowd_clip_joint(at + 3u, joint);
        m.r0 = mix(m.r0, b.r0, w);
        m.r1 = mix(m.r1, b.r1, w);
        m.r2 = mix(m.r2, b.r2, w);
    }
    return m;
}

fn crowd_point(at: u32, joints: vec4<u32>, weights: vec4<f32>, p: vec3<f32>) -> vec3<f32> {
    let sum = weights.x + weights.y + weights.z + weights.w;
    if (sum <= 1e-6) {
        return p;
    }
    var out = vec3<f32>(0.0);
    for (var k = 0u; k < 4u; k = k + 1u) {
        if (weights[k] == 0.0) {
            continue;
        }
        let m = crowd_joint(at, joints[k]);
        out = out + (weights[k] / sum) * affine_point(m.r0, m.r1, m.r2, p);
    }
    return out;
}

fn crowd_vertex(at: u32, joints: vec4<u32>, weights: vec4<f32>, p: vec3<f32>, n: vec3<f32>, t: vec3<f32>) -> CrowdVertex {
    let sum = weights.x + weights.y + weights.z + weights.w;
    if (sum <= 1e-6) {
        return CrowdVertex(p, n, t);
    }
    var out = CrowdVertex(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0));
    for (var k = 0u; k < 4u; k = k + 1u) {
        if (weights[k] == 0.0) {
            continue;
        }
        let w = weights[k] / sum;
        let m = crowd_joint(at, joints[k]);
        out.position = out.position + w * affine_point(m.r0, m.r1, m.r2, p);
        out.normal = out.normal + w * affine_normal(m.r0, m.r1, m.r2, n);
        out.tangent = out.tangent + w * affine_vector(m.r0, m.r1, m.r2, t);
    }
    let len = length(out.normal);
    out.normal = select(n, out.normal / max(len, 1e-12), len > 1e-12);
    let along = length(out.tangent);
    out.tangent = select(t, out.tangent / max(along, 1e-12), along > 1e-12);
    return out;
}
"#;

/// The vertex stages of the G-buffer and depth pipelines. An instance is an entry of this view's
/// (or this map's) list, which names the draw's record in `visible`; its last word is where its
/// playback record starts.
pub(crate) const CROWD_DRAW_WGSL: &str = r#"
@group(2) @binding(2) var<storage, read> crowd_list: array<u32>;

@vertex
fn vs_crowd(
    @builtin(instance_index) instance: u32,
    @builtin(vertex_index) vertex: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
    @location(5) tangent: vec4<f32>,
) -> CharOut {
    let draw = crowd_list[instance];
    let at = visible[{DRAW_WORDS}u * draw + 9u];
    let v = crowd_vertex(at, joints, weights, position, normal, tangent.xyz);
    let previous = crowd_point(at + 7u, joints, weights, position);
    return char_out(draw, vertex, v.position, v.normal, uv, previous, vec4<f32>(v.tangent, tangent.w));
}

@vertex
fn vs_crowd_depth(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
) -> @builtin(position) vec4<f32> {
    let base = {DRAW_WORDS}u * crowd_list[instance];
    let p = crowd_point(visible[base + 9u], joints, weights, position);
    return u_view.view_proj * vec4<f32>(instance_point(visible[base] & SLOT_MASK, p), 1.0);
}
"#;

/// The vertex stage of translucent crowd parts, drawn one at a time in the queue's order: the
/// instance is the draw itself.
pub(crate) const CROWD_TRANSLUCENT_WGSL: &str = r#"
@vertex
fn vs_crowd_translucent(
    @builtin(instance_index) draw: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
    @location(5) tangent: vec4<f32>,
) -> CharTlOut {
    let at = visible[{DRAW_WORDS}u * draw + 9u];
    let v = crowd_vertex(at, joints, weights, position, normal, tangent.xyz);
    return char_tl_out(draw, v.position, v.normal, uv, vec4<f32>(v.tangent, tangent.w));
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-joint palette that moves by `x`.
    fn moved(x: f32) -> [f32; 12] {
        [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]
    }

    fn set() -> CrowdClips {
        let mut clips = CrowdClips::new(1);
        let walk = [moved(0.0), moved(1.0), moved(2.0)];
        assert_eq!(clips.push("walk", &walk).unwrap(), 0);
        assert_eq!(clips.push("stand", &[moved(10.0)]).unwrap(), 1);
        clips
    }

    #[test]
    fn a_phase_falls_between_the_frames_around_it() {
        let clips = set();
        let x = |p: CrowdPlayback| clips.palette(&p).unwrap()[0][3];
        assert_eq!(x(CrowdPlayback::new(0, 0.0)), 0.0);
        assert_eq!(x(CrowdPlayback::new(0, 0.25)), 0.5);
        assert_eq!(x(CrowdPlayback::new(0, 1.0)), 2.0, "1 is the clip's end");
        assert_eq!(x(CrowdPlayback::new(0, 1.25)), 0.5, "past it wraps");
        assert_eq!(x(CrowdPlayback::new(0, -0.75)), 0.5);
        assert_eq!(x(CrowdPlayback::new(0, f32::NAN)), 0.0);
        // A clip of one frame is a held pose.
        assert_eq!(x(CrowdPlayback::new(1, 0.7)), 10.0);
        let blend = CrowdPlayback::new(0, 0.5).blended(1, 0.0, 0.5);
        assert_eq!(x(blend), 5.5);
        assert_eq!(x(blend.blended(1, 0.0, 9.0)), 10.0);
        assert_eq!(x(blend.blended(1, 0.0, f32::NAN)), 1.0);
    }

    #[test]
    fn a_clip_the_set_lacks_plays_nothing() {
        let clips = set();
        assert_eq!(clips.palette(&CrowdPlayback::new(2, 0.0)), None);
        let hidden = CrowdPlayback::new(0, 0.0).blended(7, 0.0, 0.0);
        assert!(
            clips.palette(&hidden).is_some(),
            "a weightless one is not read"
        );
        assert_eq!(clips.palette(&hidden.blended(7, 0.0, 0.1)), None);
        assert_eq!((clips.clip("stand"), clips.clip("run")), (Some(1), None));
    }

    #[test]
    fn bad_clips_are_refused() {
        let mut clips = CrowdClips::new(2);
        assert!(clips.push("empty", &[]).is_err());
        assert!(clips.push("odd", &[moved(0.0); 3]).is_err());
        assert!(clips.push("nan", &[moved(f32::NAN); 2]).is_err());
        assert_eq!(clips.frames(), 0);
        clips.push("ok", &[moved(0.0); 4]).unwrap();
        assert_eq!((clips.frames(), clips.bytes()), (2, 192));
        assert!(CrowdClips::new(0).push("none", &[moved(0.0)]).is_err());
    }

    #[test]
    fn a_clips_sphere_holds_every_frame() {
        let clips = set();
        let spheres = clips.spheres((Vec3::ZERO, 0.5), 1, false);
        for x in [0.0f32, 1.0, 2.0] {
            let (c, r) = spheres[0];
            assert!((c - Vec3::new(x, 0.0, 0.0)).length() + 0.5 <= r + 1e-5);
        }
        assert!(spheres[0].1 < 1.6, "and no larger than it needs");
        assert_eq!(spheres[1], (Vec3::new(10.0, 0.0, 0.0), 0.5));
    }
}
