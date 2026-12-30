//! Crowd bodies drawn from animation textures (CHAR-07), the module spec's LOD2.
//!
//! A crowd mesh is a skinned mesh bound to an [`AnimTexture`]: bone palettes for every frame of
//! its skeleton's clips. A crowd member is a hidden GPU-scene instance of that mesh with a clip
//! and a phase. It is never skinned by geometry's pass (it has no `SkinnedMesh`): `vs_crowd`
//! fetches its two frames' palettes from the atlas with `textureLoad`, mixes them as
//! [`AnimTexture::sample_rows`] does, and skins four influences itself. All drawn members of one
//! mesh are one instanced draw per view ([`CrowdRenderBatch`]), in the `char.crowd` pass after
//! `char.gbuffer`, into the G-buffer with `fs_character`.
//!
//! Members draw opaque, with one standard material a mesh part (CHAR-32: a mesh with submeshes
//! draws one instanced draw a part, and each member is a model of that many parts): appearance
//! from the agent seed is CHAR-26, and atlases in the cook CHAR-27.
//!
//! Far and over-cap members draw as impostors (CHAR-08, the table's LOD3). A crowd mesh may name
//! an impostor in geometry's [`Impostors`] table ([`Crowds::use_impostors`],
//! [`Crowds::set_impostor`]), baked by geometry's baker from [`crowd_posed_mesh`]. Each frame,
//! in `update_scene`, every member takes a [`CrowdForm`] from the LOD table (its
//! [`CharacterTier`] against its screen-size distance from the last prepared frame's main view)
//! and `r.char.lod2_cap`: past the cap, the farthest bodies become impostors. Impostor members
//! are written as placement groups of their crowd mesh, in [`CROWD_IMPOSTOR_SCOPE`]; `prepare`
//! draws only bodies. The decision is a frame late, and a member is drawn as one form in every
//! frame, whatever order the two features prepare in.
//!
//! Members cast shadows as characters do (CHAR-25; [`CrowdDesc::cast_shadow`], true by
//! default). A casting body is drawn depth-only by `vs_crowd_depth`: into each of the renderer's
//! shadow views its clip sphere touches, from its own list after the G-buffer list in the same
//! buffer ([`CROWD_SHADOW_PASS`]), and into lighting's maps through the character hook
//! (`crate::casters`). A casting impostor member is placed in its mesh's group with shadows on;
//! one that does not cast, in a second group whose key has [`CROWD_GROUP_NO_SHADOW`].
//!
//! A member fading out of a clip ([`Crowds::set_fade_from`], ANIM-27) draws the mix of its two
//! clips' palettes. Each atlas is [`CROWD_CLIP_FADE_ROWS`] rows a half taller; once a frame
//! `prepare` blends each drawn fader's palettes on the CPU into a row of this frame's half, and
//! its entry names that row as a one-frame clip, while last frame's words read the other half.
//! When more bodies fade than a half holds, the atlas grows to hold them all (CHAR-45), up to
//! [`MAX_ANIMTEX_DIM`] rows; only past that do faders draw their frame's clip.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};

use euc_geometry::{ImpostorId, ImpostorPlacement, ImpostorRange, Impostors};
use euc_math::{Quat, Vec3, WorldPos};
use euc_renderer::mesh::{SKINNED_STRIDE, SKINNED_TANGENT_OFFSET};
use euc_renderer::{
    GeometryId, GpuScene, InstanceDesc, InstanceId, InstanceOverrides, Mat4Ext, MaterialId,
    MeshData, RenderError, View, ViewId, ViewKind, FLAG_HIDDEN, FLAG_MOVES, FLAG_USER_ALL,
    MATERIAL_FLAG_TRANSLUCENT,
};
use euc_rhi::{
    Device, Format, RhiError, Texture, TextureDesc, TextureUsage, VertexAttribute,
    VertexBufferLayout, VertexFormat, VertexStepMode,
};

use crate::anim_texture::{MAX_ANIMTEX_DIM, SNAP_ULPS};
use crate::blob::{BlobShadow, BlobSource};
use crate::casters::{CrowdMapCut, CrowdMapMember, CrowdMapMesh};
use crate::feature::FADES;
use crate::lod::screen_distance;
use crate::lut::valid_path;
use crate::part_maps::PartMaps;
use crate::parts::{PartCoverage, PartDomain};
use crate::skin::{skin_param, vertex_curvature, SKIN_MODEL_ID};
use crate::{
    AnimTexture, CharacterError, CharacterLod, CharacterLodChain, CharacterTier, Characters,
    CrowdClip, SkinProfile,
};

/// The scope of geometry's impostor table that crowd groups live in ("CROW").
pub const CROWD_IMPOSTOR_SCOPE: u32 = 0x4352_4F57;

/// Most parts a crowd mesh has (CHAR-32): each is one instanced draw a view and one scene slot a
/// member.
pub const MAX_CROWD_PARTS: usize = 8;

/// `r.char.lod2_cap`'s default: most crowd bodies drawn a frame.
pub(crate) const DEFAULT_LOD2_CAP: u32 = 400;

/// `r.char.crowd_fade_pct`'s default: the cross-fade band past the impostor distance, as a
/// share of that distance in percent (CHAR-28).
pub(crate) const DEFAULT_CROWD_FADE_PCT: u32 = 10;

/// `r.char.lod2_cap_margin_pct`'s default: how much nearer, in percent, a member must be than a
/// body to take its place under the cap (CHAR-28).
pub(crate) const DEFAULT_LOD2_CAP_MARGIN_PCT: u32 = 10;

/// `r.char.crowd_switch_frames`'s default: the decisions a crowd member takes to dissolve
/// between its body and its impostor when the cap or its tier turns it (CHAR-31).
pub(crate) const DEFAULT_CROWD_SWITCH_FRAMES: u32 = 16;

/// How a crowd member is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CrowdForm {
    /// Skinned from its animation texture (CHAR-07).
    #[default]
    Body,
    /// One quad of its mesh's impostor (CHAR-08). Inside its cross-fade band (CHAR-28), or while
    /// its body dissolves at a cap or tier switch (CHAR-31), its body is drawn too, dithered:
    /// see [`Crowds::band_share`].
    Impostor,
}

/// How the last decision split the members (CHAR-08).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdImpostorStats {
    /// Members drawn as impostors, fading members included (CHAR-28): `CrowdStats::drawn +
    /// culled + impostors == members + CrowdBandStats::fading`.
    pub impostors: u32,
    /// Of those, members the table would draw as bodies but `r.char.lod2_cap` turned.
    pub over_cap: u32,
    /// Members that would be impostors but stayed bodies: their mesh has no impostor, or its
    /// group was refused.
    pub no_impostor: u32,
}

/// The pass crowd bodies draw in, timed under this name.
pub const CROWD_PASS: &str = "char.crowd";

/// The pass crowd bodies cast into the renderer's shadow views in (CHAR-25).
pub const CROWD_SHADOW_PASS: &str = "char.crowd_shadow";

/// Key bit of a crowd mesh's impostor group for members that cast no shadow (CHAR-25). A mesh's
/// casting impostor members are in the group keyed by its index alone.
pub const CROWD_GROUP_NO_SHADOW: u64 = 1 << 32;

/// Shift of a fading share's bits in a crowd mesh's impostor group key (CHAR-28): members whose
/// impostor takes `s` sixteenths of their pixels are in the group keyed
/// `mesh | s << CROWD_GROUP_FADE_SHIFT`, at opacity `s / 16`, casting no shadow.
pub const CROWD_GROUP_FADE_SHIFT: u32 = 33;

/// Shift of a variant's bits in a crowd impostor group key (CHAR-26): members wearing row `v` of
/// their mesh's variant table are in groups keyed as CHAR-28 keys them plus
/// `(v + 1) << CROWD_GROUP_VARIANT_SHIFT`, tinted with the row's colour. Members without a look
/// keep CHAR-28's keys.
pub const CROWD_GROUP_VARIANT_SHIFT: u32 = 40;

/// A variant table registered with [`Crowds::add_variants`] (CHAR-26).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CrowdVariantsId(pub u32);

/// What a seeded pedestrian wears (CHAR-26): its row of its mesh's variant table, the row's
/// outfit material and its tint (alpha 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdLook {
    pub variant: u16,
    pub material: MaterialId,
    pub tint: [f32; 4],
}

/// The crowd cross-fade and cap margin of the last decision (CHAR-28).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdBandStats {
    /// Members drawn as both forms, inside their cross-fade band or in a timed switch
    /// (CHAR-31).
    pub fading: u32,
    /// In view, bodies the margin kept under `r.char.lod2_cap` that are farther than the
    /// nearest member the cap turned.
    pub held: u32,
}

/// A crowd's cap and tier switches of the last decision (CHAR-31).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdSwitchStats {
    /// Members drawn as both forms by their switch timer rather than their band.
    pub switching: u32,
    /// In view, members with a place under `r.char.lod2_cap` drawn as their impostor alone
    /// until an outgoing body has faded.
    pub waiting: u32,
    /// Out-fades cut short for a player or a lowered cap.
    pub cut: u32,
}

/// Crowd shadows of the last prepared frame (CHAR-25).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdShadowStats {
    /// Members that are bodies and cast.
    pub casting: u32,
    /// Body instances in the renderer's shadow views' lists, summed over views.
    pub shadow_drawn: u32,
}

/// Words a drawn member has in the crowd list: its scene slot entry; its clip's first row and
/// frames and its phase (`f32` bits); last frame's clip's first row and frames and phase; and its
/// model word.
pub(crate) const CROWD_WORDS: usize = 8;

/// The palette fetch and skinning of `vs_crowd`, the GPU side of [`AnimTexture::sample_rows`]:
/// `crowd_pick` chooses the two frames and the mix, `crowd_row` fetches and mixes one texel row
/// of a joint, and `crowd_skin_point`, `crowd_skin_normal` and `crowd_skin_tangent` skin four
/// influences with the renderer's `affine_point`, `affine_normal` and `affine_vector` (from
/// `SCENE_WGSL`). Weights are taken over their sum, as geometry's skinning takes a character's,
/// so a crowd body and its character twin agree on a mesh whose weights do not sum to one; with
/// no weight the vertex stays as it is. The atlas is group 2 binding 2.
pub const CROWD_SKIN_WGSL: &str = r#"
@group(2) @binding(2) var crowd_atlas: texture_2d<f32>;

struct CrowdPick {
    a: u32,
    b: u32,
    t: f32,
};

// The rows to mix for a clip from `first_row` of `frames` frames at `phase` (finite), as
// `AnimTexture::sample_rows` picks them.
fn crowd_pick(first_row: u32, frames_in: u32, phase: f32) -> CrowdPick {
    let frames = max(frames_in, 1u);
    var p = phase - floor(phase);
    if (p >= 1.0) {
        p = 0.0;
    }
    var f = p * f32(frames);
    let r = round(f);
    if (abs(f - r) <= {SNAP_ULPS} * 1.1920929e-7 * max(r, 1.0)) {
        f = r % f32(frames);
    }
    let a = min(u32(floor(f)), frames - 1u);
    let b = (a + 1u) % frames;
    return CrowdPick(first_row + a, first_row + b, f - f32(a));
}

// Row `r` (0..3) of joint `joint`'s palette entry, mixed between the picked frames.
fn crowd_row(pick: CrowdPick, joint: u32, r: u32) -> vec4<f32> {
    let x = i32(joint * 3u + r);
    let ra = textureLoad(crowd_atlas, vec2<i32>(x, i32(pick.a)), 0);
    let rb = textureLoad(crowd_atlas, vec2<i32>(x, i32(pick.b)), 0);
    return ra + (rb - ra) * pick.t;
}

// The weights over their sum, as geometry's skinning takes them; all zero when the sum is not
// above `f32::EPSILON`, which leaves the vertex as it is.
fn crowd_weights(weights: vec4<f32>) -> vec4<f32> {
    let sum = weights.x + weights.y + weights.z + weights.w;
    if (sum <= 1.1920929e-7) {
        return vec4<f32>(0.0);
    }
    return weights / sum;
}

fn crowd_skin_point(pick: CrowdPick, joints: vec4<u32>, weights_in: vec4<f32>, p: vec3<f32>) -> vec3<f32> {
    let weights = crowd_weights(weights_in);
    if (all(weights == vec4<f32>(0.0))) {
        return p;
    }
    var out = vec3<f32>(0.0);
    for (var i = 0u; i < 4u; i = i + 1u) {
        let j = joints[i];
        out = out + weights[i] * affine_point(crowd_row(pick, j, 0u), crowd_row(pick, j, 1u), crowd_row(pick, j, 2u), p);
    }
    return out;
}

fn crowd_skin_normal(pick: CrowdPick, joints: vec4<u32>, weights_in: vec4<f32>, n: vec3<f32>) -> vec3<f32> {
    let weights = crowd_weights(weights_in);
    if (all(weights == vec4<f32>(0.0))) {
        return n;
    }
    var out = vec3<f32>(0.0);
    for (var i = 0u; i < 4u; i = i + 1u) {
        let j = joints[i];
        out = out + weights[i] * affine_normal(crowd_row(pick, j, 0u), crowd_row(pick, j, 1u), crowd_row(pick, j, 2u), n);
    }
    return out;
}

// A tangent (xyz, bitangent sign in w) skinned as a direction; the sign stays.
fn crowd_skin_tangent(pick: CrowdPick, joints: vec4<u32>, weights_in: vec4<f32>, t: vec4<f32>) -> vec4<f32> {
    let weights = crowd_weights(weights_in);
    if (all(weights == vec4<f32>(0.0))) {
        return t;
    }
    var out = vec3<f32>(0.0);
    for (var i = 0u; i < 4u; i = i + 1u) {
        let j = joints[i];
        out = out + weights[i] * affine_vector(crowd_row(pick, j, 0u), crowd_row(pick, j, 1u), crowd_row(pick, j, 2u), t.xyz);
    }
    return vec4<f32>(out, t.w);
}
"#;

/// `vs_crowd`: a member's vertex skinned at its clip and phase, and at last frame's for the
/// motion vector, then placed by its instance as `vs_deformed` places a character's. Needs
/// `DRAW_WGSL`'s `CharOut` and [`CROWD_SKIN_WGSL`].
const VS_CROWD_WGSL: &str = r#"
@vertex
fn vs_crowd(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
    @location(5) tangent: vec4<f32>,
) -> CharOut {
    let base = {CROWD_WORDS}u * instance;
    let entry = visible[base];
    // A fading member's entry carries its impostor's share (CHAR-28).
    let slot = draw_slot(entry);
    let cur = crowd_pick(visible[base + 1u], visible[base + 2u], bitcast<f32>(visible[base + 3u]));
    let prev = crowd_pick(visible[base + 4u], visible[base + 5u], bitcast<f32>(visible[base + 6u]));
    let word = visible[base + 7u];
    let p = crowd_skin_point(cur, joints, weights, position);
    let n = crowd_skin_normal(cur, joints, weights, normal);
    let t = crowd_skin_tangent(cur, joints, weights, tangent);
    let previous = crowd_skin_point(prev, joints, weights, position);
    let world = instance_point(slot, p);
    let v = finish(entry, world, prev_instance_point(slot, previous), instance_normal(slot, n), uv);
    return CharOut(v.clip, v.normal, v.uv, v.cur_clip, v.prev_clip, v.ids, 0.0, word, 0.0, world, vec2<u32>(0u, 0u), instance_tangent(slot, t), vec2<u32>(0u, 0u), 0.0);
}

// Depth only (CHAR-25): the position `vs_crowd` gives through `finish`, with no normal, tangent
// or previous frame.
@vertex
fn vs_crowd_depth(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
) -> @builtin(position) vec4<f32> {
    let base = {CROWD_WORDS}u * instance;
    let slot = draw_slot(visible[base]);
    let cur = crowd_pick(visible[base + 1u], visible[base + 2u], bitcast<f32>(visible[base + 3u]));
    let p = crowd_skin_point(cur, joints, weights, position);
    return u_view.view_proj * vec4<f32>(instance_point(slot, p), 1.0);
}
"#;

/// [`CROWD_SKIN_WGSL`] and `vs_crowd` with their constants filled in.
pub(crate) fn crowd_wgsl() -> String {
    format!(
        "{}{}",
        crowd_skin_wgsl(),
        VS_CROWD_WGSL.replace("{CROWD_WORDS}", &CROWD_WORDS.to_string())
    )
}

/// An alpha-cut crowd part's vertex stage (CHAR-35): `vs_crowd` with the part's cutoff, from
/// group 3's uniform record, as `CharOut`'s cutoff. A copy, so `vs_crowd`'s text and PSO stay
/// as they are; a unit test keeps the two in step.
const CROWD_CUT_WGSL: &str = r#"
@group(3) @binding(3) var<uniform> crowd_cut: vec4<u32>;

@vertex
fn vs_crowd_cut(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
    @location(5) tangent: vec4<f32>,
) -> CharOut {
    let base = {CROWD_WORDS}u * instance;
    let entry = visible[base];
    // A fading member's entry carries its impostor's share (CHAR-28).
    let slot = draw_slot(entry);
    let cur = crowd_pick(visible[base + 1u], visible[base + 2u], bitcast<f32>(visible[base + 3u]));
    let prev = crowd_pick(visible[base + 4u], visible[base + 5u], bitcast<f32>(visible[base + 6u]));
    let word = visible[base + 7u];
    let p = crowd_skin_point(cur, joints, weights, position);
    let n = crowd_skin_normal(cur, joints, weights, normal);
    let t = crowd_skin_tangent(cur, joints, weights, tangent);
    let previous = crowd_skin_point(prev, joints, weights, position);
    let world = instance_point(slot, p);
    let v = finish(entry, world, prev_instance_point(slot, previous), instance_normal(slot, n), uv);
    return CharOut(v.clip, v.normal, v.uv, v.cur_clip, v.prev_clip, v.ids, 0.0, word, 0.0, world, vec2<u32>(0u, 0u), instance_tangent(slot, t), vec2<u32>(0u, crowd_cut.y), bitcast<f32>(crowd_cut.x));
}
"#;

/// [`crowd_wgsl`] and `vs_crowd_cut` (CHAR-35), for the three cut pipelines only.
pub(crate) fn crowd_cut_wgsl() -> String {
    format!(
        "{}{}",
        crowd_wgsl(),
        CROWD_CUT_WGSL.replace("{CROWD_WORDS}", &CROWD_WORDS.to_string())
    )
}

/// A skin crowd part's vertex stage (CHAR-33): `vs_crowd` with the mesh's bind-pose curvature
/// from a second vertex buffer (`char.crowd_curvature`, location 6) as `CharOut`'s curvature.
/// "Skin model" because [`CROWD_SKIN_WGSL`] names the crowd's joint skinning. A copy, so
/// `vs_crowd`'s text and PSO stay as they are; a unit test keeps the two in step.
const CROWD_SKIN_MODEL_WGSL: &str = r#"
@vertex
fn vs_crowd_skin_model(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
    @location(5) tangent: vec4<f32>,
    @location(6) curvature: f32,
) -> CharOut {
    let base = {CROWD_WORDS}u * instance;
    let entry = visible[base];
    // A fading member's entry carries its impostor's share (CHAR-28).
    let slot = draw_slot(entry);
    let cur = crowd_pick(visible[base + 1u], visible[base + 2u], bitcast<f32>(visible[base + 3u]));
    let prev = crowd_pick(visible[base + 4u], visible[base + 5u], bitcast<f32>(visible[base + 6u]));
    let word = visible[base + 7u];
    let p = crowd_skin_point(cur, joints, weights, position);
    let n = crowd_skin_normal(cur, joints, weights, normal);
    let t = crowd_skin_tangent(cur, joints, weights, tangent);
    let previous = crowd_skin_point(prev, joints, weights, position);
    let world = instance_point(slot, p);
    let v = finish(entry, world, prev_instance_point(slot, previous), instance_normal(slot, n), uv);
    return CharOut(v.clip, v.normal, v.uv, v.cur_clip, v.prev_clip, v.ids, 0.0, word, curvature, world, vec2<u32>(0u, 0u), instance_tangent(slot, t), vec2<u32>(0u, 0u), 0.0);
}
"#;

/// [`crowd_wgsl`] and `vs_crowd_skin_model` (CHAR-33), for `char.crowd_skin_model` only.
pub(crate) fn crowd_skin_model_wgsl() -> String {
    format!(
        "{}{}",
        crowd_wgsl(),
        CROWD_SKIN_MODEL_WGSL.replace("{CROWD_WORDS}", &CROWD_WORDS.to_string())
    )
}

/// A cut skin crowd part's vertex stage (CHAR-33): `vs_crowd_cut` (CHAR-35) with the curvature
/// as `vs_crowd_skin_model` takes it. A copy; a unit test keeps it in step.
const CROWD_SKIN_MODEL_CUT_WGSL: &str = r#"
@vertex
fn vs_crowd_skin_model_cut(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
    @location(5) tangent: vec4<f32>,
    @location(6) curvature: f32,
) -> CharOut {
    let base = {CROWD_WORDS}u * instance;
    let entry = visible[base];
    // A fading member's entry carries its impostor's share (CHAR-28).
    let slot = draw_slot(entry);
    let cur = crowd_pick(visible[base + 1u], visible[base + 2u], bitcast<f32>(visible[base + 3u]));
    let prev = crowd_pick(visible[base + 4u], visible[base + 5u], bitcast<f32>(visible[base + 6u]));
    let word = visible[base + 7u];
    let p = crowd_skin_point(cur, joints, weights, position);
    let n = crowd_skin_normal(cur, joints, weights, normal);
    let t = crowd_skin_tangent(cur, joints, weights, tangent);
    let previous = crowd_skin_point(prev, joints, weights, position);
    let world = instance_point(slot, p);
    let v = finish(entry, world, prev_instance_point(slot, previous), instance_normal(slot, n), uv);
    return CharOut(v.clip, v.normal, v.uv, v.cur_clip, v.prev_clip, v.ids, 0.0, word, curvature, world, vec2<u32>(0u, 0u), instance_tangent(slot, t), vec2<u32>(0u, crowd_cut.y), bitcast<f32>(crowd_cut.x));
}
"#;

/// [`crowd_cut_wgsl`] and `vs_crowd_skin_model_cut` (CHAR-33), for
/// `char.crowd_skin_model_cut` only.
pub(crate) fn crowd_skin_model_cut_wgsl() -> String {
    format!(
        "{}{}",
        crowd_cut_wgsl(),
        CROWD_SKIN_MODEL_CUT_WGSL.replace("{CROWD_WORDS}", &CROWD_WORDS.to_string())
    )
}

/// The crowd curvature vertex buffer's layout (CHAR-33): slot 1, one `f32` a vertex at
/// location 6.
pub(crate) fn crowd_curvature_layout() -> VertexBufferLayout {
    VertexBufferLayout {
        stride: 4,
        step: VertexStepMode::Vertex,
        attributes: vec![VertexAttribute {
            location: 6,
            format: VertexFormat::Float32,
            offset: 0,
        }],
    }
}

/// [`CROWD_SKIN_WGSL`] with its snap constant, for a test's compute pass too.
pub fn crowd_skin_wgsl() -> String {
    CROWD_SKIN_WGSL.replace("{SNAP_ULPS}", &format!("{SNAP_ULPS:?}"))
}

/// The mesh pool's skinned vertex (80 bytes), as `euc_renderer::deferred::vertex_layout(true)`
/// lays it out, with the tangent at location 5 instead of the second UV set: position (0),
/// normal (12), uv (24), four `u16` joints (32), four weights (40) and the tangent
/// (`SKINNED_TANGENT_OFFSET`, 64).
pub(crate) fn crowd_vertex_layout() -> VertexBufferLayout {
    let attribute = |location, format, offset| VertexAttribute {
        location,
        format,
        offset,
    };
    VertexBufferLayout {
        stride: SKINNED_STRIDE,
        step: VertexStepMode::Vertex,
        attributes: vec![
            attribute(0, VertexFormat::Float32x3, 0),
            attribute(1, VertexFormat::Float32x3, 12),
            attribute(2, VertexFormat::Float32x2, 24),
            attribute(3, VertexFormat::Uint16x4, 32),
            attribute(4, VertexFormat::Float32x4, 40),
            attribute(5, VertexFormat::Float32x4, SKINNED_TANGENT_OFFSET),
        ],
    }
}

/// An animation texture added with [`Crowds::add_atlas`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CrowdAtlasId(pub u32);

/// A crowd mesh added with [`Crowds::add_mesh`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CrowdMeshId(pub u32);

/// A crowd member spawned with [`Crowds::spawn`]. Stale ids are refused with
/// [`CharacterError::UnknownCrowd`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CrowdId(pub u32);

/// What to spawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdDesc {
    pub mesh: CrowdMeshId,
    /// A standard material from the GPU scene, drawn opaque whatever its domain (CHAR-26).
    pub material: MaterialId,
    pub position: WorldPos,
    pub rotation: Quat,
    pub scale: Vec3,
    /// Whether it casts shadows, as a body and as an impostor (CHAR-25).
    pub cast_shadow: bool,
    /// Its agent's `appearance_seed` (CHAR-26): with a variant table bound to its mesh, it
    /// wears the row the seed picks instead of `material`.
    pub seed: Option<u64>,
    /// The game's own flags ([`euc_renderer::FLAG_USER_0`] to `FLAG_USER_2`), or 0. Other bits
    /// are ignored.
    pub user_flags: u32,
}

impl CrowdDesc {
    /// An unrotated, unscaled member that casts shadows.
    pub fn new(mesh: CrowdMeshId, material: MaterialId, position: WorldPos) -> Self {
        Self {
            mesh,
            material,
            position,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            cast_shadow: true,
            seed: None,
            user_flags: 0,
        }
    }
}

/// Counters of the last prepared frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdStats {
    pub members: u32,
    /// Members some view saw, so drawn.
    pub drawn: u32,
    /// Members no view saw.
    pub culled: u32,
    /// Instanced draws a view makes: one a crowd mesh part with drawn members (CHAR-32).
    pub batches: u32,
    /// Members drawing the bind pose because their clip is not in their mesh's atlas.
    pub unbaked: u32,
    /// Every atlas's palette bytes.
    pub atlas_bytes: u64,
}

/// One instanced draw: one part of the drawn bodies of one crowd mesh, last prepared frame. Its
/// members are entries `first_instance..first_instance + instances` of the crowd list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrowdRenderBatch {
    pub mesh: CrowdMeshId,
    pub atlas: CrowdAtlasId,
    /// The mesh part this batch draws; 0 for a one-part mesh (CHAR-32).
    pub part: u32,
    pub first_instance: u32,
    pub instances: u32,
    /// The batch's part is alpha-cut (CHAR-35).
    pub cut: bool,
    /// The batch draws part 0 and at least one of its members has a skin profile (CHAR-33).
    pub skin: bool,
}

/// What a batch draws with, kept for `build`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BatchDraw {
    pub batch: CrowdRenderBatch,
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
    pub texture: Texture,
    /// An alpha-cut part's draw (CHAR-35): its coverage texture (`None`: alpha 1) and its
    /// cutoff record's offset in `char.crowd_cuts`.
    pub cut: Option<CutDraw>,
    /// The mesh's first vertex in `char.crowd_curvature`, for a skin batch (CHAR-33).
    pub curvature: u32,
}

/// What an alpha-cut crowd part's draw binds in group 3 (CHAR-35).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CutDraw {
    pub coverage: Option<Texture>,
    pub offset: u32,
    /// The part's colour, metal-rough and emissive maps (CHAR-40), bound in the G-buffer.
    pub maps: PartMaps,
}

/// The bytes of one cutoff record in `char.crowd_cuts`: WebGPU's largest uniform offset
/// alignment (CHAR-35).
pub(crate) const CROWD_CUT_RECORD: usize = 256;

/// The fading bodies one atlas has rows for when it is added (ANIM-27). An atlas reserves twice
/// as many rows below its own, one half written a frame so last frame's blends stay for motion
/// vectors. When more bodies fade at once the reserve grows to the next power of two that holds
/// them (CHAR-45), and stays that size: a crowd whose few pedestrians fade now and then never
/// pays for a horde's.
pub const CROWD_CLIP_FADE_ROWS: u32 = 32;

/// Rows a half of an atlas's clip-fade reserve holds for an atlas of `rows` rows: up to
/// [`CROWD_CLIP_FADE_ROWS`], as many as fit under [`MAX_ANIMTEX_DIM`] (ANIM-27).
pub(crate) fn fade_half_rows(rows: u32) -> u32 {
    max_fade_half_rows(rows).min(CROWD_CLIP_FADE_ROWS)
}

/// The most rows a half can grow to for an atlas of `rows` rows (CHAR-45).
fn max_fade_half_rows(rows: u32) -> u32 {
    MAX_ANIMTEX_DIM.saturating_sub(rows) / 2
}

/// The rows a half holds once `need` bodies fade in an atlas of `rows` rows whose halves hold
/// `now` (CHAR-45).
fn grown_fade_half_rows(rows: u32, now: u32, need: u32) -> u32 {
    if need <= now {
        return now;
    }
    need.next_power_of_two()
        .min(max_fade_half_rows(rows))
        .max(now)
}

/// The clip a crowd member fades out of (ANIM-27): drawn as the mix of its palette and its
/// frame's, `weight` of the way toward this one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdFadeFrom {
    /// `None`, or one past the atlas: no blend (the member draws its frame's clip and counts in
    /// [`CrowdClipFadeStats::unbaked`]).
    pub clip: Option<CrowdClip>,
    pub phase: f32,
    /// The outgoing clip's share: 1 draws it alone, 0 (or NaN) is no fade; above 1 is 1.
    pub weight: f32,
}

/// Clip fades in the last prepared frame (ANIM-27).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdClipFadeStats {
    /// Members with a fade whose form draws a body. Those counted nowhere below are out of every
    /// view, shadow view and shadow map, and take no row (CHAR-45).
    pub fading: u32,
    /// Those drawn blended.
    pub blended: u32,
    /// Those whose atlas could not grow a row for them: drawn with their frame's clip until
    /// their fade ends, even if a row comes free, so they do not jump again.
    pub over_rows: u32,
    /// Those with a clip not in their atlas: drawn with their frame's clip.
    pub unbaked: u32,
    /// Bytes of every atlas's reserved rows.
    pub reserve_bytes: u64,
}

struct AtlasEntry {
    atlas: Arc<AnimTexture>,
    texture: Texture,
    /// Rows a half of its clip-fade reserve holds (ANIM-27); the reserve's two halves follow
    /// the atlas's own rows.
    fade_half_rows: u32,
    /// This frame's blended rows in the half being written.
    fade_used: u32,
    /// The texels last written to each half: this frame's to upload, and last frame's to carry
    /// into a grown texture.
    fade_texels: [Vec<u8>; 2],
}

impl AtlasEntry {
    /// The texture row of slot `slot` in half `half` of the clip-fade reserve.
    fn fade_row(&self, half: u32, slot: u32) -> u32 {
        self.atlas.rows() + half * self.fade_half_rows + slot
    }

    /// Makes the reserve's halves `half_rows` rows (CHAR-45): a new texture with the atlas and
    /// the rows of half `kept`, which last frame's words read. The old one goes once the GPU has
    /// finished with it. On an error the atlas is as it was.
    fn grow_fades(&mut self, device: &Device, half_rows: u32, kept: u32) -> Result<(), RhiError> {
        let old = std::mem::replace(&mut self.fade_half_rows, half_rows);
        let row = self.fade_row(kept, 0) as usize;
        let mut bytes = atlas_bytes(&self.atlas, half_rows);
        let rows = &self.fade_texels[kept as usize];
        let start = row * self.atlas.extent().0 as usize * 16;
        bytes[start..start + rows.len()].copy_from_slice(rows);
        match atlas_texture(device, &self.atlas, half_rows, &bytes) {
            Ok(texture) => {
                device.destroy_texture(std::mem::replace(&mut self.texture, texture));
                Ok(())
            }
            Err(e) => {
                self.fade_half_rows = old;
                Err(e)
            }
        }
    }
}

/// `atlas`'s texels and, below them, a clip-fade reserve of two halves of `half_rows` identity
/// rows (ANIM-27), so a stray read draws the bind pose.
fn atlas_bytes(atlas: &AnimTexture, half_rows: u32) -> Vec<u8> {
    let mut texels = atlas.texels();
    let identity = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0f32,
    ];
    for _ in 0..2 * half_rows * u32::from(atlas.joints()) {
        texels.extend_from_slice(&identity);
    }
    texels.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// The texture of `atlas` with a clip-fade reserve of two halves of `half_rows` rows.
fn atlas_texture(
    device: &Device,
    atlas: &AnimTexture,
    half_rows: u32,
    bytes: &[u8],
) -> Result<Texture, RhiError> {
    let (width, height) = atlas.extent();
    device.create_texture_with_levels(
        &TextureDesc::d2(
            "char.crowd_atlas",
            width,
            height + 2 * half_rows,
            Format::Rgba32Float,
            TextureUsage::SAMPLED,
        ),
        &[bytes],
    )
}

struct MeshEntry {
    atlas: CrowdAtlasId,
    geometry: GeometryId,
    first_index: u32,
    index_count: u32,
    base_vertex: i32,
    /// Model-space spheres holding every skinned vertex: the bind row's, then each clip's.
    spheres: Vec<(Vec3, f32)>,
    /// The impostor its far members draw as (CHAR-08).
    impostor: Option<ImpostorId>,
    /// The keys of its impostor groups the table holds: casting members, members that cast no
    /// shadow (CHAR-25), each fading share 1..=15 (CHAR-28), each for every variant worn
    /// (CHAR-26).
    grouped: BTreeSet<u64>,
    /// Its variant table (CHAR-26).
    variants: Option<CrowdVariantsId>,
    /// Each part's index range in the mesh pool, `(first_index, index_count)`: the whole mesh
    /// for a one-part mesh (CHAR-32).
    parts: Vec<(u32, u32)>,
    /// The impostors baked in an outfit's part materials, by outfit of its table (CHAR-32).
    outfit_impostors: BTreeMap<u16, ImpostorId>,
    /// Each part's coverage (CHAR-35), one a part.
    coverage: Vec<Option<PartCoverage>>,
    /// Each part's colour, metal-rough and emissive maps (CHAR-40), one a part.
    maps: Vec<Option<PartMaps>>,
    /// Its first vertex's bind-pose curvature in [`CrowdState::curvature`] (CHAR-33).
    first_curvature: u32,
    /// The soft round shadow under every member (CHAR-37).
    blob: Option<BlobShadow>,
}

#[derive(Clone, Copy, Debug)]
struct Member {
    instance: InstanceId,
    mesh: CrowdMeshId,
    clip: Option<CrowdClip>,
    phase: f32,
    /// The clip and phase it was last prepared with; `None` before its first frame.
    last: Option<(Option<CrowdClip>, f32)>,
    /// A teleport since the last frame: draw with no motion.
    snap: bool,
    /// The transform it was given, for its impostor placement.
    position: WorldPos,
    rotation: Quat,
    scale: Vec3,
    tier: CharacterTier,
    form: CrowdForm,
    cast_shadow: bool,
    /// The impostor's share of its pixels in sixteenths inside its cross-fade band, or 0
    /// (CHAR-28).
    share: u32,
    /// Whether it held a place under `r.char.lod2_cap` at the last decision (CHAR-28).
    placed: bool,
    /// Its `CrowdDesc::material`, drawn without a look (CHAR-26).
    material: MaterialId,
    seed: Option<u64>,
    /// The row it wears, while it has a look.
    variant: Option<u16>,
    /// The impostor group it was placed in at the last decision.
    group: Option<u64>,
    /// The scene instances of its later parts, in part order (CHAR-32).
    parts: [Option<InstanceId>; MAX_CROWD_PARTS - 1],
    /// Its switch timer (CHAR-31): 0 at its body's end, `r.char.crowd_switch_frames` at its
    /// impostor's.
    switch_t: u32,
    /// Its timed share at the last decision, 0..=16.
    timed: u32,
    /// A decision with a table and a kept view has seen it since it spawned (CHAR-31).
    decided: bool,
    /// It was in a kept frustum at the last decision (CHAR-31).
    seen: bool,
    /// Its skin profile, drawn on its first part (CHAR-33).
    skin: Option<SkinProfile>,
    /// The clip it fades out of (ANIM-27).
    fade: Option<CrowdFadeFrom>,
    /// Its blend's slot in this frame's half of the reserve (ANIM-27), and in last frame's, for
    /// motion vectors.
    blend: Option<u32>,
    last_blend: Option<u32>,
    /// It fades with no slot because nothing draws its body (CHAR-45): this frame, and last frame.
    unseen_fade: bool,
    last_unseen_fade: bool,
    /// The clip and outgoing clip of a fade that found no row (CHAR-45): it draws its frame's
    /// clip until that fade ends.
    fade_cut: Option<(Option<CrowdClip>, Option<CrowdClip>)>,
    /// At the last decision: it held a body place in view, and the cap or its tier, not its
    /// distance, was turning it into its impostor (CHAR-31).
    holding: bool,
    out_fade: bool,
}

impl Member {
    /// True when its body is drawn: a body, or an impostor inside its cross-fade band (CHAR-28)
    /// or in a timed switch (CHAR-31).
    fn draws_body(&self) -> bool {
        self.form == CrowdForm::Body || self.share > 0
    }

    /// Back at its body's end, undecided: its next decision switches at once (CHAR-31).
    fn reset_switch(&mut self) {
        self.switch_t = 0;
        self.timed = 0;
        self.decided = false;
        self.seen = false;
        self.holding = false;
        self.out_fade = false;
    }
}

pub(crate) struct CrowdState {
    atlases: Vec<AtlasEntry>,
    meshes: Vec<MeshEntry>,
    /// `r.char.crowd_cast_shadows` off (CHAR-38): no member casts into a shadow view or a map,
    /// whatever its own flag.
    pub(crate) cast_off: bool,
    members: BTreeMap<u32, Member>,
    next_id: u32,
    stats: CrowdStats,
    pub(crate) batches: Vec<CrowdRenderBatch>,
    /// Kept from frame to frame: the drawn members by (mesh, id), the list's bytes and the
    /// batches' draws.
    order: Vec<(u32, u32)>,
    pub(crate) words: Vec<u8>,
    pub(crate) draws: Vec<BatchDraw>,
    /// Geometry's impostor table, scoped to [`CROWD_IMPOSTOR_SCOPE`] (CHAR-08).
    impostors: Option<Impostors>,
    /// The last prepared frame's main view and its non-shadow views' frustums.
    kept_main: Option<View>,
    kept_frustums: Vec<[[f32; 4]; 6]>,
    /// `r.char.lod2_cap`.
    pub(crate) lod2_cap: u32,
    /// `r.char.crowd_fade_pct` and `r.char.lod2_cap_margin_pct` (CHAR-28).
    pub(crate) fade_pct: u32,
    pub(crate) cap_margin_pct: u32,
    /// `r.char.crowd_switch_frames` (CHAR-31), and the value the timers were last stepped with.
    pub(crate) switch_frames: u32,
    stepped_frames: u32,
    impostor_stats: CrowdImpostorStats,
    band_stats: CrowdBandStats,
    switch_stats: CrowdSwitchStats,
    /// Variant tables (CHAR-26): each row's outfit and tint, and each outfit's materials, one a
    /// part or one for every part (CHAR-32).
    variant_tables: Vec<VariantRows>,
    /// Kept between frames: every impostor group's placements by key.
    group_scratch: BTreeMap<u64, Vec<ImpostorPlacement>>,
    /// Kept between frames: body candidates, and each member's verdict and share in id order.
    candidates: Vec<Candidate>,
    verdicts: Vec<(u32, Verdict, u32)>,
    /// Kept between frames, in id order (CHAR-31): each member's distance share, whether it is
    /// in a kept frustum, whether its mesh has an impostor, and its distance.
    switch_rows: Vec<SwitchRow>,
    /// Kept from frame to frame (CHAR-25): one shadow view's members by (mesh, id), the shadow
    /// views' batch draws, and each shadow view's range of them.
    shadow_order: Vec<(u32, u32)>,
    pub(crate) shadow_draws: Vec<BatchDraw>,
    pub(crate) shadow_views: Vec<(ViewId, std::ops::Range<usize>)>,
    pub(crate) shadow_stats: CrowdShadowStats,
    /// Casting bodies in id order and every mesh's draw, for lighting's maps.
    pub(crate) map_members: Vec<CrowdMapMember>,
    pub(crate) map_meshes: Vec<Option<CrowdMapMesh>>,
    /// Bumped by every `set_part_coverage` (CHAR-35) and `set_part_maps` (CHAR-40), for the
    /// promoted characters.
    pub(crate) coverage_epoch: u64,
    /// The alpha-cut (mesh, part)s in that order, each with its coverage texture, and their
    /// cutoff records for `char.crowd_cuts` (CHAR-35).
    cuts: Vec<(u32, u32, Option<Texture>)>,
    /// The (mesh, part)s with maps and no cut (CHAR-40), whose records follow the cuts' in
    /// `cut_records`: drawn through the record-reading vertex stage in the G-buffer only.
    mapped: Vec<(u32, u32, PartMaps)>,
    pub(crate) cut_records: Vec<u8>,
    /// For lighting's maps (CHAR-35): each casting body's entry for each cut part (its `mesh` the
    /// cut's index in `map_cuts`), and each cut's draw.
    pub(crate) map_cut_members: Vec<CrowdMapMember>,
    pub(crate) map_cuts: Vec<Option<CrowdMapCut>>,
    /// Every mesh's bind-pose curvature per vertex, in mesh order (CHAR-33), and whether a mesh
    /// was added since `char.crowd_curvature` was last written.
    pub(crate) curvature: Vec<f32>,
    pub(crate) curvature_dirty: bool,
    /// The feature's characters, whose skin family register crowd profiles record into
    /// (CHAR-33). Set by the feature; taken out of the lock before it is used.
    characters: Option<Characters>,
    /// The reserve half written this frame, the last frame's clip-fade stats, and the rows
    /// sampled for a blend (ANIM-27).
    fade_half: u32,
    clip_fade_stats: CrowdClipFadeStats,
    fade_wants: Vec<(u32, bool, u32)>,
    fade_scratch: Vec<[f32; 12]>,
    fade_rows: Vec<[f32; 12]>,
}

/// A registered variant table (CHAR-26, CHAR-32).
struct VariantRows {
    /// Each row's outfit and tint.
    rows: Vec<(u16, [f32; 3])>,
    /// Each outfit's materials in part order: one, or one a part.
    outfits: Vec<Vec<MaterialId>>,
}

impl VariantRows {
    /// Row `v`'s outfit, its part 0 material and its tint.
    fn row(&self, v: usize) -> Option<(u16, MaterialId, [f32; 3])> {
        let &(outfit, tint) = self.rows.get(v)?;
        let material = *self.outfits.get(usize::from(outfit))?.first()?;
        Some((outfit, material, tint))
    }
}

/// What step 1 of a decision learnt of a member for its switch timer (CHAR-31).
#[derive(Clone, Copy, Debug)]
struct SwitchRow {
    /// The share an uncapped Active member would take at its distance: 0 before the impostor
    /// column, its band share inside the band, 16 past it.
    distance_share: u32,
    seen: bool,
    has: bool,
    distance: f32,
}

/// A body candidate for `r.char.lod2_cap` (CHAR-08, CHAR-28).
#[derive(Clone, Copy, Debug)]
struct Candidate {
    not_player: bool,
    /// [`cap_key`] of its distance.
    key: f32,
    id: u32,
    distance: f32,
    /// It held a place at the last decision.
    placed: bool,
}

/// The distance a body candidate sorts by under `r.char.lod2_cap` (CHAR-28): an incumbent's
/// distance less `margin_pct` percent of it, so a newcomer takes its place only when nearer by
/// more than the margin; a newcomer's distance as it is.
pub(crate) fn cap_key(distance: f32, placed: bool, margin_pct: u32) -> f32 {
    if placed {
        distance * (1.0 - margin_pct as f32 / 100.0)
    } else {
        distance
    }
}

/// What the decision made of a member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Body,
    /// The table puts it at LOD3 and its mesh has an impostor.
    Far,
    /// A body candidate past `r.char.lod2_cap` whose mesh has an impostor.
    OverCap,
}

impl Default for CrowdState {
    fn default() -> Self {
        Self {
            atlases: Vec::new(),
            meshes: Vec::new(),
            members: BTreeMap::new(),
            next_id: 0,
            stats: CrowdStats::default(),
            batches: Vec::new(),
            order: Vec::new(),
            words: Vec::new(),
            draws: Vec::new(),
            impostors: None,
            kept_main: None,
            kept_frustums: Vec::new(),
            lod2_cap: DEFAULT_LOD2_CAP,
            fade_pct: DEFAULT_CROWD_FADE_PCT,
            cap_margin_pct: DEFAULT_LOD2_CAP_MARGIN_PCT,
            switch_frames: DEFAULT_CROWD_SWITCH_FRAMES,
            cast_off: false,
            stepped_frames: DEFAULT_CROWD_SWITCH_FRAMES,
            impostor_stats: CrowdImpostorStats::default(),
            band_stats: CrowdBandStats::default(),
            switch_stats: CrowdSwitchStats::default(),
            variant_tables: Vec::new(),
            group_scratch: BTreeMap::new(),
            candidates: Vec::new(),
            verdicts: Vec::new(),
            switch_rows: Vec::new(),
            shadow_order: Vec::new(),
            shadow_draws: Vec::new(),
            shadow_views: Vec::new(),
            shadow_stats: CrowdShadowStats::default(),
            map_members: Vec::new(),
            map_meshes: Vec::new(),
            coverage_epoch: 0,
            cuts: Vec::new(),
            mapped: Vec::new(),
            cut_records: Vec::new(),
            map_cut_members: Vec::new(),
            map_cuts: Vec::new(),
            curvature: Vec::new(),
            curvature_dirty: false,
            characters: None,
            fade_half: 0,
            clip_fade_stats: CrowdClipFadeStats::default(),
            fade_wants: Vec::new(),
            fade_scratch: Vec::new(),
            fade_rows: Vec::new(),
        }
    }
}

/// The handle game code uses to make and move crowd bodies: atlases, meshes and members. Changes
/// go straight into the GPU scene. Get it from `CharacterFeature::crowds` before adding the
/// feature.
#[derive(Clone, Default)]
pub struct Crowds(Arc<Mutex<CrowdState>>);

impl Crowds {
    pub(crate) fn lock(&self) -> MutexGuard<'_, CrowdState> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Uploads an animation texture (`Rgba32Float`, three texels a joint, a row a frame) and
    /// keeps it for the meshes bound to it.
    pub fn add_atlas(
        &self,
        device: &Device,
        atlas: AnimTexture,
    ) -> Result<CrowdAtlasId, CharacterError> {
        let half = fade_half_rows(atlas.rows());
        let texture = atlas_texture(device, &atlas, half, &atlas_bytes(&atlas, half))?;
        let mut state = self.lock();
        state.atlases.push(AtlasEntry {
            atlas: Arc::new(atlas),
            texture,
            fade_half_rows: half,
            fade_used: 0,
            fade_texels: [Vec::new(), Vec::new()],
        });
        Ok(CrowdAtlasId(state.atlases.len() as u32 - 1))
    }

    /// An atlas added with [`Self::add_atlas`].
    pub fn atlas(&self, id: CrowdAtlasId) -> Option<Arc<AnimTexture>> {
        self.lock()
            .atlases
            .get(id.0 as usize)
            .map(|a| Arc::clone(&a.atlas))
    }

    /// The clip `key` names in `mesh`'s atlas.
    pub fn clip(&self, mesh: CrowdMeshId, key: u64) -> Option<CrowdClip> {
        let state = self.lock();
        let atlas = state.meshes.get(mesh.0 as usize)?.atlas;
        state.atlases.get(atlas.0 as usize)?.atlas.clip(key)
    }

    /// Uploads a skinned mesh into the scene's mesh pool and binds it to `atlas`. Refuses a mesh
    /// without joints and weights, an unknown atlas, and a joint index past the atlas's joints.
    /// Computes the model-space sphere holding every vertex at every frame of each clip, and in
    /// the bind pose, which culling uses.
    pub fn add_mesh(
        &self,
        device: &Device,
        scene: &mut GpuScene,
        mesh: &MeshData,
        atlas: CrowdAtlasId,
    ) -> Result<CrowdMeshId, CharacterError> {
        self.add_mesh_with_bounds(device, scene, mesh, atlas, None)
    }

    /// As [`Self::add_mesh`], with bounds the caller already has: one model-space sphere, centre
    /// and radius in metres, that holds the mesh at every frame of every clip and in the bind
    /// pose. It skips skinning every vertex at every frame, which is most of the time a large
    /// atlas takes to add. A sphere too small makes members vanish at the edge of the view.
    /// `None` works the spheres out, one a clip.
    pub fn add_mesh_with_bounds(
        &self,
        device: &Device,
        scene: &mut GpuScene,
        mesh: &MeshData,
        atlas: CrowdAtlasId,
        bounds: Option<(Vec3, f32)>,
    ) -> Result<CrowdMeshId, CharacterError> {
        if !mesh.is_skinned() {
            return Err(CharacterError::NotSkinned);
        }
        let texture = self
            .atlas(atlas)
            .ok_or(CharacterError::UnknownAtlas(atlas))?;
        let joints = texture.joints();
        if let Some(&bad) = mesh.joints.iter().flatten().find(|&&j| j >= joints) {
            return Err(CharacterError::CrowdJoints {
                mesh: u32::from(bad),
                atlas: joints,
            });
        }
        if mesh.parts().len() > MAX_CROWD_PARTS {
            return Err(CharacterError::Render(RenderError::BadMesh(format!(
                "a crowd mesh of {} parts: at most {MAX_CROWD_PARTS}",
                mesh.parts().len()
            ))));
        }
        let spheres = match bounds {
            Some((center, radius)) => {
                let finite = [center.x, center.y, center.z, radius]
                    .iter()
                    .all(|v| v.is_finite());
                if !finite || radius <= 0.0 {
                    return Err(CharacterError::Render(RenderError::BadMesh(
                        "a crowd mesh's bounds must be finite with a radius above 0".into(),
                    )));
                }
                vec![(center, radius); texture.clips().len() + 1]
            }
            None => clip_spheres(&texture, mesh),
        };
        let handle = scene.meshes_mut().upload(device, mesh)?;
        let geometry = scene.meshes_mut().single(handle)?;
        let range = scene
            .meshes()
            .range(handle)
            .ok_or_else(|| RenderError::UnknownHandle("crowd mesh".into()))?;
        let parts: Vec<(u32, u32)> = mesh
            .parts()
            .iter()
            .map(|r| (range.first_index + r.start, r.end - r.start))
            .collect();
        // Each vertex's bind-pose curvature, as `Characters::add_mesh` computes it (CHAR-33).
        let curvature = vertex_curvature(&mesh.positions, &mesh.normals, &mesh.indices);
        let mut state = self.lock();
        let first_curvature = state.curvature.len() as u32;
        state.meshes.push(MeshEntry {
            atlas,
            geometry,
            first_index: range.first_index,
            index_count: range.index_count,
            base_vertex: range.base_vertex,
            spheres,
            impostor: None,
            grouped: BTreeSet::new(),
            variants: None,
            coverage: vec![None; parts.len()],
            maps: vec![None; parts.len()],
            parts,
            outfit_impostors: BTreeMap::new(),
            first_curvature,
            blob: None,
        });
        state.curvature.extend_from_slice(&curvature);
        state.curvature_dirty = true;
        Ok(CrowdMeshId(state.meshes.len() as u32 - 1))
    }

    /// Gives every member of `mesh` a soft round shadow under its feet (CHAR-37), or takes it
    /// away with `None`. The member keeps it in every form it draws in: body, cross-fade band,
    /// switch, impostor, and as a promoted character through the ECS path. A blob is culled by
    /// its own box, so a body out of view whose blob is in view still draws it.
    pub fn set_blob_shadow(
        &self,
        mesh: CrowdMeshId,
        blob: Option<BlobShadow>,
    ) -> Result<(), CharacterError> {
        if let Some(b) = &blob {
            b.validate()?;
        }
        let mut state = self.lock();
        let entry = state
            .meshes
            .get_mut(mesh.0 as usize)
            .ok_or(CharacterError::UnknownCrowdMesh(mesh))?;
        entry.blob = blob;
        Ok(())
    }

    /// The blob [`Self::set_blob_shadow`] gave `mesh`.
    pub fn blob_shadow(&self, mesh: CrowdMeshId) -> Option<BlobShadow> {
        self.lock().meshes.get(mesh.0 as usize).and_then(|m| m.blob)
    }

    /// Appends a blob for every member whose mesh has one.
    pub(crate) fn gather_blobs(&self, out: &mut Vec<BlobSource>) {
        let state = self.lock();
        if state.meshes.iter().all(|m| m.blob.is_none()) {
            return;
        }
        out.extend(state.members.values().filter_map(|m| {
            let blob = state.meshes.get(m.mesh.0 as usize)?.blob?;
            Some(BlobSource {
                position: m.position,
                blob,
                scale: 1.0,
            })
        }));
    }

    /// Spawns a member in its bind pose: a hidden scene instance of the mesh that casts no
    /// shadow and is never skinned by geometry's pass.
    pub fn spawn(&self, scene: &mut GpuScene, desc: CrowdDesc) -> Result<CrowdId, CharacterError> {
        let mut state = self.lock();
        let geometry = state
            .meshes
            .get(desc.mesh.0 as usize)
            .ok_or(CharacterError::UnknownCrowdMesh(desc.mesh))?
            .geometry;
        let flags = FLAG_HIDDEN | FLAG_MOVES | (desc.user_flags & FLAG_USER_ALL);
        let instance = scene.spawn(InstanceDesc {
            position: desc.position,
            rotation: desc.rotation,
            scale: desc.scale,
            geometry,
            material: desc.material,
            flags,
        })?;
        let look = desc.seed.and_then(|seed| state.look_of(desc.mesh, seed));
        // A parted mesh's member is a model of its parts (CHAR-32), each on the mesh's geometry;
        // their materials are set with the look below.
        let n = state.meshes[desc.mesh.0 as usize].parts.len();
        let mut parts = [None; MAX_CROWD_PARTS - 1];
        for slot in parts.iter_mut().take(n.saturating_sub(1)) {
            match scene.spawn_part(instance, geometry, desc.material, flags) {
                Ok(part) => *slot = Some(part),
                Err(e) => {
                    for part in parts.iter().flatten() {
                        scene.despawn(*part);
                    }
                    scene.despawn(instance);
                    return Err(e.into());
                }
            }
        }
        let id = state.next_id;
        state.next_id += 1;
        state.members.insert(
            id,
            Member {
                instance,
                mesh: desc.mesh,
                clip: None,
                phase: 0.0,
                last: None,
                snap: false,
                position: desc.position,
                rotation: desc.rotation,
                scale: desc.scale,
                tier: CharacterTier::Active,
                form: CrowdForm::Body,
                cast_shadow: desc.cast_shadow,
                share: 0,
                placed: false,
                material: desc.material,
                seed: desc.seed,
                variant: None,
                group: None,
                parts,
                switch_t: 0,
                timed: 0,
                decided: false,
                seen: false,
                holding: false,
                out_fade: false,
                skin: None,
                fade: None,
                blend: None,
                last_blend: None,
                unseen_fade: false,
                last_unseen_fade: false,
                fade_cut: None,
            },
        );
        state.apply_look(scene, id, look);
        Ok(CrowdId(id))
    }

    /// Removes a member and its scene instance.
    pub fn despawn(&self, scene: &mut GpuScene, id: CrowdId) {
        if let Some(member) = self.lock().members.remove(&id.0) {
            for part in member.parts.iter().flatten() {
                scene.despawn(*part);
            }
            scene.despawn(member.instance);
        }
    }

    /// Sets the clip (`None`, or one past the atlas: the bind pose) and the phase in 0..1 (it
    /// wraps) a member draws from the next frame. A clip change draws with no motion, unless
    /// [`Self::set_fade_from`] fades from the clip it had (ANIM-27).
    pub fn set_frame(
        &self,
        id: CrowdId,
        clip: Option<CrowdClip>,
        phase: f32,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let member = state
            .members
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCrowd(id))?;
        member.clip = clip;
        member.phase = phase;
        Ok(())
    }

    /// Moves a member. Last frame's place is kept for motion vectors.
    pub fn set_transform(
        &self,
        scene: &mut GpuScene,
        id: CrowdId,
        position: WorldPos,
        rotation: Quat,
        scale: Vec3,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let member = state
            .members
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCrowd(id))?;
        scene.set_transform(member.instance, position, rotation, scale)?;
        (member.position, member.rotation, member.scale) = (position, rotation, scale);
        Ok(())
    }

    /// Moves a member with no motion: its place and its pose draw as last frame's too.
    pub fn teleport(
        &self,
        scene: &mut GpuScene,
        id: CrowdId,
        position: WorldPos,
        rotation: Quat,
        scale: Vec3,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let member = state
            .members
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCrowd(id))?;
        member.snap = true;
        scene.teleport(member.instance, position, rotation, scale)?;
        (member.position, member.rotation, member.scale) = (position, rotation, scale);
        Ok(())
    }

    /// Sets which of the view's fades ([`euc_renderer::View::fade`], REND-59) a member takes:
    /// [`euc_renderer::FLAG_NEAR_FADE`] near the camera, [`euc_renderer::FLAG_SIGHT_FADE`] where
    /// it hides a sight target, or 0 for none. Other bits are ignored.
    pub fn set_fade_flags(
        &self,
        scene: &mut GpuScene,
        id: CrowdId,
        flags: u32,
    ) -> Result<(), CharacterError> {
        let instance = self.instance(id).ok_or(CharacterError::UnknownCrowd(id))?;
        if let Some(was) = scene.flags(instance) {
            scene.set_flags(instance, (was & !FADES) | (flags & FADES))?;
        }
        Ok(())
    }

    /// Sets the game's own flags ([`euc_renderer::FLAG_USER_0`] to `FLAG_USER_2`) on every part of
    /// a member. Other bits are ignored.
    pub fn set_user_flags(
        &self,
        scene: &mut GpuScene,
        id: CrowdId,
        flags: u32,
    ) -> Result<(), CharacterError> {
        let state = self.lock();
        let member = state
            .members
            .get(&id.0)
            .ok_or(CharacterError::UnknownCrowd(id))?;
        for part in std::iter::once(&member.instance).chain(member.parts.iter().flatten()) {
            scene.set_user_flags(*part, flags)?;
        }
        Ok(())
    }

    /// World sphere (relative to the scene origin) of a member's current clip: every frame of
    /// it, placed at the instance and scaled by its largest scale axis, as culling uses it.
    pub fn bounds(&self, scene: &GpuScene, id: CrowdId) -> Option<(Vec3, f32)> {
        let state = self.lock();
        let member = state.members.get(&id.0)?;
        member_sphere(&state, scene, member)
    }

    /// The member's GPU scene instance, for materials and overrides.
    pub fn instance(&self, id: CrowdId) -> Option<InstanceId> {
        self.lock().members.get(&id.0).map(|m| m.instance)
    }

    pub fn len(&self) -> usize {
        self.lock().members.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// True once an animation texture was added.
    pub(crate) fn has_atlas(&self) -> bool {
        !self.lock().atlases.is_empty()
    }

    /// Counters of the last prepared frame.
    pub fn stats(&self) -> CrowdStats {
        self.lock().stats
    }

    /// The instanced draws of the last prepared frame, in mesh order and, within a mesh, part
    /// order (CHAR-32).
    pub fn batches(&self) -> Vec<CrowdRenderBatch> {
        self.lock().batches.clone()
    }

    /// Every member's id and instance, in id order, for the feature's debug views.
    pub(crate) fn instances(&self) -> Vec<(u32, InstanceId, CrowdMeshId)> {
        self.lock()
            .members
            .iter()
            .map(|(id, m)| (*id, m.instance, m.mesh))
            .collect()
    }

    /// Draws far and over-cap members through `impostors`, scoped to [`CROWD_IMPOSTOR_SCOPE`]
    /// (CHAR-08). Replaces an earlier table, whose crowd groups are removed. The app adds one
    /// `euc_geometry::ImpostorFeature` on the same table, as for HLOD and foliage:
    ///
    /// ```ignore
    /// let impostors = Impostors::new();
    /// feature.crowds().use_impostors(impostors.clone());
    /// renderer.add_feature(Box::new(ImpostorFeature::new(impostors)));
    /// ```
    ///
    /// Casting impostor members' shadows reach the renderer's shadow views through the impostor
    /// feature, and lighting's maps only if the app also gives lighting the same table
    /// (`LightingFeature::with_impostors`).
    pub fn use_impostors(&self, impostors: Impostors) {
        let mut state = self.lock();
        state.remove_groups();
        state.impostors = Some(impostors.scoped(CROWD_IMPOSTOR_SCOPE));
    }

    /// Draws `mesh`'s impostor members as `impostor`, baked from [`crowd_posed_mesh`] in the
    /// mesh's model space; `None` keeps them bodies. The id is not checked against the table: a
    /// group the table refuses leaves its members bodies, counted in
    /// [`CrowdImpostorStats::no_impostor`]. An outfit's own bake
    /// ([`Self::set_outfit_impostor`]) takes its place for the members wearing that outfit
    /// (CHAR-32).
    pub fn set_impostor(
        &self,
        mesh: CrowdMeshId,
        impostor: Option<ImpostorId>,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        if state.impostors.is_none() {
            return Err(CharacterError::NoImpostorTable);
        }
        let entry = state
            .meshes
            .get_mut(mesh.0 as usize)
            .ok_or(CharacterError::UnknownCrowdMesh(mesh))?;
        entry.impostor = impostor;
        Ok(())
    }

    /// The impostor `mesh` draws its far members as.
    pub fn impostor(&self, mesh: CrowdMeshId) -> Option<ImpostorId> {
        self.lock().meshes.get(mesh.0 as usize)?.impostor
    }

    /// Sets the row of the LOD table a member uses: `Active` at spawn, `Minimal` is an impostor
    /// at any distance, `Player` never is.
    /// On an ECS entity's member it holds until the entity's `CharacterTier` component changes
    /// or its form switches (CHAR-29).
    pub fn set_tier(&self, id: CrowdId, tier: CharacterTier) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let member = state
            .members
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCrowd(id))?;
        member.tier = tier;
        Ok(())
    }

    pub fn tier(&self, id: CrowdId) -> Option<CharacterTier> {
        self.lock().members.get(&id.0).map(|m| m.tier)
    }

    /// Sets whether a member casts shadows, as a body and as an impostor, from the next frame
    /// (CHAR-25).
    pub fn set_cast_shadow(&self, id: CrowdId, cast: bool) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let member = state
            .members
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCrowd(id))?;
        member.cast_shadow = cast;
        Ok(())
    }

    /// The member's own flag: with `r.char.crowd_cast_shadows` off it casts nothing whatever
    /// this says (CHAR-38).
    pub fn cast_shadow(&self, id: CrowdId) -> Option<bool> {
        self.lock().members.get(&id.0).map(|m| m.cast_shadow)
    }

    /// Draws member `id`'s first mesh part with the skin model and `profile` (CHAR-33), or with
    /// the standard model for `None`, as [`Characters::set_skin`] draws a character's first
    /// part. The family picks the skin table layer, made from the mean free path of the last
    /// profile set for that family through this or the feature's [`Characters`] handle, so
    /// [`Characters::wait_for_skin_lut`] covers it. Albedo and roughness come from the part's
    /// material (its outfit). Refuses a path that is not finite and positive (`InvalidSkin`),
    /// then an unknown member (`UnknownCrowd`). The profile stays through form changes, seeds,
    /// tiers and shadow changes; `despawn` drops it.
    ///
    /// On an ECS crowd body, its entity's `CharacterSkin` sets it, and its promoted character
    /// reads the same component, so a pedestrian keeps its family in both forms.
    pub fn set_skin(
        &self,
        id: CrowdId,
        profile: Option<SkinProfile>,
    ) -> Result<(), CharacterError> {
        if profile.is_some_and(|p| !valid_path(p.mean_free_path_mm)) {
            return Err(CharacterError::InvalidSkin);
        }
        let characters = {
            let mut state = self.lock();
            let member = state
                .members
                .get_mut(&id.0)
                .ok_or(CharacterError::UnknownCrowd(id))?;
            member.skin = profile;
            state.characters.clone()
        };
        // The crowd lock is released before the characters' is taken.
        if let (Some(characters), Some(profile)) = (characters, profile) {
            characters.record_skin_family(profile);
        }
        Ok(())
    }

    /// The member's skin profile (CHAR-33), from [`Self::set_skin`] or its entity's
    /// `CharacterSkin`.
    pub fn skin(&self, id: CrowdId) -> Option<SkinProfile> {
        self.lock().members.get(&id.0).and_then(|m| m.skin)
    }

    /// Fades member `id` out of `from` (ANIM-27) from the next frame, or stops a fade for
    /// `None`: it draws the mix of `from`'s palette and its frame's clip's, `from.weight` of the
    /// way toward `from`, in every list that draws or casts it, blended on the CPU into a row
    /// its atlas reserves. The atlas grows to hold every body fading in view or in a shadow
    /// (CHAR-45); where it cannot, and for a clip not in the atlas, the member draws its frame's
    /// clip and is counted in [`Self::clip_fade_stats`]. The fade stays through frames, moves, seeds, tiers, shadows,
    /// skins and form changes; `despawn` drops it. On an ECS crowd body its entity's
    /// `CrowdClipFade` sets it. Refuses an unknown member (`UnknownCrowd`).
    pub fn set_fade_from(
        &self,
        id: CrowdId,
        from: Option<CrowdFadeFrom>,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let member = state
            .members
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCrowd(id))?;
        member.fade = from;
        Ok(())
    }

    /// The clip member `id` fades out of (ANIM-27).
    pub fn fade_from(&self, id: CrowdId) -> Option<CrowdFadeFrom> {
        self.lock().members.get(&id.0).and_then(|m| m.fade)
    }

    /// Clip fades in the last prepared frame (ANIM-27).
    pub fn clip_fade_stats(&self) -> CrowdClipFadeStats {
        self.lock().clip_fade_stats
    }

    /// True once [`Self::link_characters`] has run.
    pub(crate) fn linked(&self) -> bool {
        self.lock().characters.is_some()
    }

    /// Links these crowds to the feature's characters, whose skin family register crowd
    /// profiles record into (CHAR-33). Profiles set before the link are recorded now. Neither
    /// lock is held while the other is taken.
    pub(crate) fn link_characters(&self, characters: &Characters) {
        let profiles: Vec<SkinProfile> = {
            let mut state = self.lock();
            state.characters = Some(characters.clone());
            state.members.values().filter_map(|m| m.skin).collect()
        };
        for profile in profiles {
            characters.record_skin_family(profile);
        }
    }

    /// The last prepared frame's casting bodies and their instances in the renderer's shadow
    /// views (CHAR-25).
    pub fn shadow_stats(&self) -> CrowdShadowStats {
        self.lock().shadow_stats
    }

    /// The form decided for the last frame (from the frame before's main view).
    pub fn form(&self, id: CrowdId) -> Option<CrowdForm> {
        self.lock().members.get(&id.0).map(|m| m.form)
    }

    /// How the last decision split the members.
    pub fn impostor_stats(&self) -> CrowdImpostorStats {
        self.lock().impostor_stats
    }

    /// The impostor's share of a member's pixels, in sixteenths, at the last decision: 1..=15
    /// while it is drawn as both forms, inside its cross-fade band (CHAR-28) or in a timed cap
    /// or tier switch (CHAR-31), otherwise 0.
    pub fn band_share(&self, id: CrowdId) -> Option<u32> {
        self.lock().members.get(&id.0).map(|m| m.share)
    }

    /// The last decision's fading members and the bodies the cap margin kept (CHAR-28).
    pub fn band_stats(&self) -> CrowdBandStats {
        self.lock().band_stats
    }

    /// The member's timed share, 0..=16, at the last decision (CHAR-31): how far its switch
    /// timer has dissolved it toward its impostor; `None` for an unknown id.
    pub fn switch_share(&self, id: CrowdId) -> Option<u32> {
        self.lock().members.get(&id.0).map(|m| m.timed)
    }

    /// The last decision's cap and tier switches (CHAR-31).
    pub fn switch_stats(&self) -> CrowdSwitchStats {
        self.lock().switch_stats
    }

    /// Registers a variant table (CHAR-26) with one material per outfit, in the table's order.
    /// Refused when the table does not validate, the count differs, an outfit is not a material
    /// of `scene`, or an outfit is translucent: a crowd body draws opaque, so its promoted
    /// character would differ.
    pub fn add_variants(
        &self,
        scene: &GpuScene,
        table: &crate::CrowdVariantTable,
        outfits: &[MaterialId],
    ) -> Result<CrowdVariantsId, CharacterError> {
        let lists: Vec<Vec<MaterialId>> = outfits.iter().map(|m| vec![*m]).collect();
        self.add_part_variants(scene, table, &lists)
    }

    /// [`Self::add_variants`] with a material per part for each outfit (CHAR-32): 1 to
    /// [`MAX_CROWD_PARTS`] materials in part order, one material covering every part. A mesh
    /// takes the table only when each list has one material or one a part
    /// ([`Self::set_variants`]).
    pub fn add_part_variants(
        &self,
        scene: &GpuScene,
        table: &crate::CrowdVariantTable,
        outfits: &[Vec<MaterialId>],
    ) -> Result<CrowdVariantsId, CharacterError> {
        table.validate()?;
        if outfits.len() != table.outfits.len() {
            return Err(CharacterError::Variants(format!(
                "{} materials for {} outfits",
                outfits.len(),
                table.outfits.len()
            )));
        }
        for (k, list) in outfits.iter().enumerate() {
            if list.is_empty() || list.len() > MAX_CROWD_PARTS {
                return Err(CharacterError::Variants(format!(
                    "outfit {k} has {} materials: 1 to {MAX_CROWD_PARTS}",
                    list.len()
                )));
            }
            for m in list {
                if scene.material(*m).is_none() {
                    return Err(CharacterError::Variants(format!(
                        "outfit {k}'s material {m:?} is not in the scene"
                    )));
                }
                if scene.material_flags(*m) & MATERIAL_FLAG_TRANSLUCENT != 0 {
                    return Err(CharacterError::Variants(format!(
                        "outfit {k}'s material {m:?} is translucent"
                    )));
                }
            }
        }
        let rows = table
            .variants
            .iter()
            .map(|r| (r.outfit, [r.tint.0, r.tint.1, r.tint.2]))
            .collect();
        let mut state = self.lock();
        state.variant_tables.push(VariantRows {
            rows,
            outfits: outfits.to_vec(),
        });
        Ok(CrowdVariantsId(state.variant_tables.len() as u32 - 1))
    }

    /// Binds a variant table to a crowd mesh, its archetype (CHAR-26); `None` unbinds it. Its
    /// seeded members wear their rows at once. Bake the mesh's impostor with a white base
    /// colour: its groups are tinted with each row's colour. Seed every member of such a mesh:
    /// an unseeded one draws its own material as a body and the white bake as an impostor.
    /// Refused for a table with an outfit of neither one material nor one a part of the mesh
    /// (CHAR-32). A change of table clears the mesh's outfit impostors.
    pub fn set_variants(
        &self,
        scene: &mut GpuScene,
        mesh: CrowdMeshId,
        variants: Option<CrowdVariantsId>,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let parts = state
            .meshes
            .get(mesh.0 as usize)
            .ok_or(CharacterError::UnknownCrowdMesh(mesh))?
            .parts
            .len();
        if let Some(v) = variants {
            let table = state
                .variant_tables
                .get(v.0 as usize)
                .ok_or(CharacterError::UnknownVariants(v))?;
            if let Some((k, list)) = table
                .outfits
                .iter()
                .enumerate()
                .find(|(_, l)| l.len() != 1 && l.len() != parts)
            {
                return Err(CharacterError::Variants(format!(
                    "outfit {k} has {} materials for a mesh of {parts} parts",
                    list.len()
                )));
            }
        }
        let entry = &mut state.meshes[mesh.0 as usize];
        if entry.variants != variants {
            entry.outfit_impostors.clear();
        }
        entry.variants = variants;
        state.apply_mesh_looks(scene, mesh);
        Ok(())
    }

    /// The variant table bound to `mesh`.
    pub fn variants(&self, mesh: CrowdMeshId) -> Option<CrowdVariantsId> {
        self.lock().meshes.get(mesh.0 as usize)?.variants
    }

    /// What a pedestrian seeded `seed` wears on `mesh`: `None` when the mesh is unknown or has no
    /// table. Every form resolves it here; a game that promotes a pedestrian to a character by
    /// hand sets this material and tint on `Characters::instance`, and on a parted mesh passes
    /// [`Self::look_parts`] to `Characters::set_part_materials` (CHAR-32). `material` is part
    /// 0's.
    pub fn look(&self, mesh: CrowdMeshId, seed: u64) -> Option<CrowdLook> {
        self.lock().look_of(mesh, seed)
    }

    /// One material a part of `mesh` for a pedestrian seeded `seed` (CHAR-32): its outfit's list,
    /// or its one material for every part; `None` when [`Self::look`] is. A game that promotes a
    /// pedestrian by hand passes it to `Characters::set_part_materials`.
    pub fn look_parts(&self, mesh: CrowdMeshId, seed: u64) -> Option<Vec<MaterialId>> {
        self.lock().look_parts_of(mesh, seed)
    }

    /// A crowd mesh's part count; `None` for an unknown mesh (CHAR-32).
    pub fn parts(&self, mesh: CrowdMeshId) -> Option<u32> {
        Some(self.lock().meshes.get(mesh.0 as usize)?.parts.len() as u32)
    }

    /// The scene instances of a member's later parts, after [`Self::instance`]'s, in part order;
    /// empty for a one-part mesh or an unknown id (CHAR-32). They are parts of the member's
    /// model: they move and tint with it.
    pub fn part_instances(&self, id: CrowdId) -> Vec<InstanceId> {
        self.lock()
            .members
            .get(&id.0)
            .map(|m| m.parts.iter().flatten().copied().collect())
            .unwrap_or_default()
    }

    /// Names the impostor, baked in outfit `outfit`'s part materials, for the members of `mesh`
    /// whose row wears that outfit of the mesh's table (CHAR-32); `None` goes back to the mesh's
    /// impostor ([`Self::set_impostor`]). Their groups are tinted with the row's tint alone. To
    /// bake one, pose the mesh with [`crowd_posed_mesh`], make one `BakeSection` a part of
    /// `posed.parts()` with the `BakeMaterial` of that part's outfit material (its base colour
    /// with alpha 1, its roughness and metallic), bake with geometry's baker and register it in
    /// the table. Refused with no impostor table, for an unknown mesh, and for a mesh with no
    /// table or an outfit past it.
    pub fn set_outfit_impostor(
        &self,
        mesh: CrowdMeshId,
        outfit: u16,
        impostor: Option<ImpostorId>,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        if state.impostors.is_none() {
            return Err(CharacterError::NoImpostorTable);
        }
        let entry = state
            .meshes
            .get(mesh.0 as usize)
            .ok_or(CharacterError::UnknownCrowdMesh(mesh))?;
        let outfits = entry
            .variants
            .and_then(|v| state.variant_tables.get(v.0 as usize))
            .map_or(0, |t| t.outfits.len());
        if usize::from(outfit) >= outfits {
            return Err(CharacterError::Variants(format!(
                "outfit {outfit} of a mesh whose table has {outfits} outfits"
            )));
        }
        let entry = &mut state.meshes[mesh.0 as usize];
        match impostor {
            Some(i) => entry.outfit_impostors.insert(outfit, i),
            None => entry.outfit_impostors.remove(&outfit),
        };
        Ok(())
    }

    /// The impostor named for `outfit` of `mesh`'s table (CHAR-32).
    pub fn outfit_impostor(&self, mesh: CrowdMeshId, outfit: u16) -> Option<ImpostorId> {
        self.lock()
            .meshes
            .get(mesh.0 as usize)?
            .outfit_impostors
            .get(&outfit)
            .copied()
    }

    /// Gives part `part` of crowd mesh `mesh` a coverage (CHAR-20's [`PartCoverage`]), for every
    /// member of the mesh (CHAR-35). With a cutoff above 0 the part is alpha-cut: pixels whose
    /// opacity (the part's material alpha times the texture's alpha at the part's uvs) is below
    /// it are dropped in the G-buffer, the renderer's shadow views and lighting's maps. A cutoff
    /// of 0 does nothing, since crowd parts are never translucent. `None` removes it. It takes
    /// effect at the next frame. The texture is the game's: the crowd neither frees nor reads
    /// it.
    ///
    /// A promoted pedestrian's character takes the mesh's coverage on its matching parts while
    /// it wears the look ([`Self::look_parts`]); the feature owns those parts' coverage then.
    ///
    /// To bake an impostor with the holes ([`Self::set_impostor`], [`Self::set_outfit_impostor`]),
    /// give the cut part's `BakeSection` a `BakeMaterial` with `alpha: BakeAlpha::Mask(cutoff)`,
    /// `base_color` the material's with its alpha, `base_color_texture` a `BakeTexture` of the
    /// same texels the coverage texture was uploaded from (red, green and blue 255, the
    /// coverage's alpha, not sRGB) and `double_sided: false`, and pass the posed mesh's uvs as
    /// the `BakeMesh`'s `uv0`.
    ///
    /// Refused, in order: an invalid cutoff ([`CharacterError::InvalidCoverage`]), an unknown
    /// mesh, and a part at or past the mesh's parts ([`CharacterError::UnknownPart`]).
    pub fn set_part_coverage(
        &self,
        mesh: CrowdMeshId,
        part: u32,
        coverage: Option<PartCoverage>,
    ) -> Result<(), CharacterError> {
        if coverage.is_some_and(|c| !c.is_valid()) {
            return Err(CharacterError::InvalidCoverage);
        }
        let mut state = self.lock();
        let entry = state
            .meshes
            .get_mut(mesh.0 as usize)
            .ok_or(CharacterError::UnknownCrowdMesh(mesh))?;
        let parts = entry.coverage.len();
        let slot = entry
            .coverage
            .get_mut(part as usize)
            .ok_or(CharacterError::UnknownPart { part, parts })?;
        *slot = coverage;
        state.coverage_epoch += 1;
        Ok(())
    }

    /// Gives part `part` of `mesh` colour, metal-rough and emissive maps (CHAR-40), shared by
    /// every outfit: the outfit's material factors and the look's tint multiply them, as
    /// [`crate::Characters::set_part_maps`]'s do. A promoted pedestrian's character takes the
    /// same maps on its parts while it wears the look. `None`, or an empty [`PartMaps`], removes
    /// them. For a crowd impostor, pass the same colour texels as the bake's
    /// `BakeMaterial::base_color_texture`. Refused: an unknown mesh, then a part at or past
    /// its parts.
    pub fn set_part_maps(
        &self,
        mesh: CrowdMeshId,
        part: u32,
        maps: Option<PartMaps>,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let entry = state
            .meshes
            .get_mut(mesh.0 as usize)
            .ok_or(CharacterError::UnknownCrowdMesh(mesh))?;
        let parts = entry.maps.len();
        let slot = entry
            .maps
            .get_mut(part as usize)
            .ok_or(CharacterError::UnknownPart { part, parts })?;
        *slot = maps.filter(|m| !m.is_empty());
        state.coverage_epoch += 1;
        Ok(())
    }

    /// Part `part`'s maps from [`Self::set_part_maps`] (CHAR-40).
    pub fn part_maps(&self, mesh: CrowdMeshId, part: u32) -> Option<PartMaps> {
        *self
            .lock()
            .meshes
            .get(mesh.0 as usize)?
            .maps
            .get(part as usize)?
    }

    /// Part `part`'s coverage from [`Self::set_part_coverage`] (CHAR-35).
    pub fn part_coverage(&self, mesh: CrowdMeshId, part: u32) -> Option<PartCoverage> {
        *self
            .lock()
            .meshes
            .get(mesh.0 as usize)?
            .coverage
            .get(part as usize)?
    }

    /// How part `part` of `mesh` draws (CHAR-35): `AlphaCut` with a coverage whose cutoff is
    /// above 0, else `Opaque`, never `Translucent` (crowd parts draw opaque whatever their
    /// material); `None` for an unknown mesh or part.
    pub fn part_domain(&self, mesh: CrowdMeshId, part: u32) -> Option<PartDomain> {
        let state = self.lock();
        let coverage = state
            .meshes
            .get(mesh.0 as usize)?
            .coverage
            .get(part as usize)?;
        Some(crate::parts::part_domain(0, *coverage))
    }

    /// The count `set_part_coverage` bumps (CHAR-35).
    pub(crate) fn coverage_epoch(&self) -> u64 {
        self.lock().coverage_epoch
    }

    /// Sets a member's seed, and so its look, at once (CHAR-26).
    pub fn set_seed(
        &self,
        scene: &mut GpuScene,
        id: CrowdId,
        seed: Option<u64>,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let member = state
            .members
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCrowd(id))?;
        member.seed = seed;
        let mesh = member.mesh;
        let look = seed.and_then(|s| state.look_of(mesh, s));
        state.apply_look(scene, id.0, look);
        Ok(())
    }

    pub fn seed(&self, id: CrowdId) -> Option<u64> {
        self.lock().members.get(&id.0)?.seed
    }

    /// The row a member wears, while it has a look.
    pub fn variant(&self, id: CrowdId) -> Option<u16> {
        self.lock().members.get(&id.0)?.variant
    }

    /// The key of the impostor group a member was placed in at the last decision.
    pub fn impostor_group(&self, id: CrowdId) -> Option<u64> {
        self.lock().members.get(&id.0)?.group
    }

    /// The members `mesh`'s impostor group holds, in id order, as last decided.
    pub fn impostor_members(&self, mesh: CrowdMeshId) -> Vec<CrowdId> {
        self.lock()
            .members
            .iter()
            .filter(|(_, m)| m.mesh == mesh && m.form == CrowdForm::Impostor)
            .map(|(id, _)| CrowdId(*id))
            .collect()
    }

    /// True once [`Self::use_impostors`] was called.
    pub(crate) fn has_impostors(&self) -> bool {
        self.lock().impostors.is_some()
    }

    /// Frees every atlas's texture (REND-55) and removes the crowd's impostor groups.
    pub(crate) fn destroy(&self, device: &Device) {
        let mut state = self.lock();
        state.remove_groups();
        for atlas in state.atlases.drain(..) {
            device.destroy_texture(atlas.texture);
        }
        state.meshes.clear();
        state.draws.clear();
        state.batches.clear();
        state.shadow_draws.clear();
        state.shadow_views.clear();
        state.map_members.clear();
        state.map_meshes.clear();
    }
}

/// The model-space sphere of a member's clip: the clip's, or the bind row's when its clip is
/// not in the atlas.
fn member_sphere(state: &CrowdState, scene: &GpuScene, member: &Member) -> Option<(Vec3, f32)> {
    member_fade_sphere(state, scene, member, member.blend.is_some())
}

/// [`member_sphere`], holding the clip it fades out of too when it is `blending`.
fn member_fade_sphere(
    state: &CrowdState,
    scene: &GpuScene,
    member: &Member,
    blending: bool,
) -> Option<(Vec3, f32)> {
    let mesh = state.meshes.get(member.mesh.0 as usize)?;
    let index = member
        .clip
        .map_or(0, |c| usize::from(c.0) + 1)
        .min(mesh.spheres.len() - 1);
    let index = if baked(state, mesh, member.clip) {
        index
    } else {
        0
    };
    let (mut center, mut radius) = mesh.spheres[index];
    // A blending member (ANIM-27) lies between its two clips: the sphere holding both.
    if let Some(from) = member.fade.and_then(|f| f.clip).filter(|_| blending) {
        let other = (usize::from(from.0) + 1).min(mesh.spheres.len() - 1);
        (center, radius) = enclosing_sphere((center, radius), mesh.spheres[other]);
    }
    let rows = scene.transform(member.instance)?.to_affine_rows();
    let (_, _, scale) = scene.pose(member.instance)?;
    let largest = scale.x.abs().max(scale.y.abs()).max(scale.z.abs());
    Some((affine_point(&rows, center), radius * largest))
}

/// The smallest sphere holding spheres `a` and `b` (ANIM-27).
fn enclosing_sphere(a: (Vec3, f32), b: (Vec3, f32)) -> (Vec3, f32) {
    let d = (b.0 - a.0).length();
    if d + b.1 <= a.1 {
        return a;
    }
    if d + a.1 <= b.1 {
        return b;
    }
    let radius = (d + a.1 + b.1) * 0.5;
    let centre = a.0 + (b.0 - a.0) * ((radius - a.1) / d.max(1e-12));
    (centre, radius)
}

/// Mesh `k`'s impostor group: its casting members (`g` 0), those that cast none (1), or those
/// fading at share `g - 1` (2..=16, CHAR-28).
fn group_key(k: usize, g: usize) -> u64 {
    match g {
        0 => k as u64,
        1 => k as u64 | CROWD_GROUP_NO_SHADOW,
        _ => k as u64 | ((g - 1) as u64) << CROWD_GROUP_FADE_SHIFT,
    }
}

/// The impostor a member of mesh `mesh` wearing row `variant` draws as: its outfit's bake when
/// one is named (and true), otherwise the mesh's (CHAR-32).
fn impostor_in(
    meshes: &[MeshEntry],
    tables: &[VariantRows],
    mesh: usize,
    variant: Option<u16>,
) -> Option<(ImpostorId, bool)> {
    let entry = meshes.get(mesh)?;
    let outfit = variant.and_then(|v| {
        let rows = tables.get(entry.variants?.0 as usize)?;
        rows.row(usize::from(v)).map(|r| r.0)
    });
    if let Some(i) = outfit.and_then(|o| entry.outfit_impostors.get(&o)) {
        return Some((*i, true));
    }
    entry.impostor.map(|i| (i, false))
}

/// Mesh `k`'s impostor group `g` (as [`group_key`]) for members wearing `variant` of its table,
/// or CHAR-28's key without one (CHAR-26).
pub(crate) fn crowd_group_key(k: usize, g: usize, variant: Option<u16>) -> u64 {
    group_key(k, g) | variant.map_or(0, |v| (u64::from(v) + 1) << CROWD_GROUP_VARIANT_SHIFT)
}

/// The impostor's share in sixteenths of a member `distance` screen-size metres away, with its
/// impostor column at `column` and a band `fade_pct` percent of it (CHAR-28): geometry's
/// [`euc_geometry::band_share`] past the column, 0 before it.
pub(crate) fn crowd_band_share(distance: f32, column: f32, fade_pct: u32, slot: u32) -> u32 {
    if distance.is_nan() || distance < column || column <= 0.0 {
        return 0;
    }
    euc_geometry::band_share(distance - column, column * fade_pct as f32 / 100.0, slot)
}

/// True when `clip` is a clip of the mesh's atlas.
fn baked(state: &CrowdState, mesh: &MeshEntry, clip: Option<CrowdClip>) -> bool {
    match (clip, state.atlases.get(mesh.atlas.0 as usize)) {
        (Some(c), Some(a)) => a.atlas.clip_info(c).is_some(),
        _ => false,
    }
}

fn affine_point(rows: &[f32; 12], p: Vec3) -> Vec3 {
    Vec3::new(
        rows[0] * p.x + rows[1] * p.y + rows[2] * p.z + rows[3],
        rows[4] * p.x + rows[5] * p.y + rows[6] * p.z + rows[7],
        rows[8] * p.x + rows[9] * p.y + rows[10] * p.z + rows[11],
    )
}

/// A vertex skinned on the CPU with palette `rows`, as `crowd_skin_point` does.
pub(crate) fn skin_point(rows: &[[f32; 12]], joints: [u16; 4], weights: [f32; 4], p: Vec3) -> Vec3 {
    let sum = weights.iter().sum::<f32>();
    if sum <= f32::EPSILON {
        return p;
    }
    let mut out = Vec3::ZERO;
    for i in 0..4 {
        if let Some(m) = rows.get(usize::from(joints[i])) {
            out += affine_point(m, p) * (weights[i] / sum);
        }
    }
    out
}

/// The bind row's sphere, then each clip's: every vertex skinned at every frame of the clip. A
/// pose between two frames is a mix of their palettes, so each vertex lies on the segment
/// between its two skinned places, inside any sphere holding both.
fn clip_spheres(atlas: &AnimTexture, mesh: &MeshData) -> Vec<(Vec3, f32)> {
    let mut spheres = Vec::with_capacity(atlas.clips().len() + 1);
    let mut points = Vec::new();
    let mut ranges = vec![(0u32, 1u32)];
    ranges.extend(
        atlas
            .clips()
            .iter()
            .map(|c| (c.first_row, u32::from(c.frames))),
    );
    for (first, frames) in ranges {
        points.clear();
        for row in first..first + frames {
            let Some(rows) = atlas.row(row) else {
                continue;
            };
            for (v, p) in mesh.positions.iter().enumerate() {
                let joints = mesh.joints.get(v).copied().unwrap_or_default();
                let weights = mesh.weights.get(v).copied().unwrap_or_default();
                points.push(skin_point(
                    rows,
                    joints,
                    weights,
                    Vec3::new(p[0], p[1], p[2]),
                ));
            }
        }
        spheres.push(bounding_sphere(&points));
    }
    spheres
}

fn bounding_sphere(points: &[Vec3]) -> (Vec3, f32) {
    let Some(&first) = points.first() else {
        return (Vec3::ZERO, 0.0);
    };
    let (mut lo, mut hi) = (first, first);
    for p in points {
        lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    let center = (lo + hi) * 0.5;
    let radius = points
        .iter()
        .map(|p| (*p - center).length())
        .fold(0.0, f32::max);
    // A little slack for the GPU's rounding of the same arithmetic.
    (center, radius * (1.0 + 1e-5) + 1e-6)
}

/// True unless the sphere is wholly outside one of the planes; a sphere that is not finite is
/// always drawn.
pub(crate) fn sphere_in_frustum(planes: &[[f32; 4]; 6], (center, radius): (Vec3, f32)) -> bool {
    if !(center.x.is_finite() && center.y.is_finite() && center.z.is_finite())
        || !radius.is_finite()
    {
        return true;
    }
    planes
        .iter()
        .all(|p| p[0] * center.x + p[1] * center.y + p[2] * center.z + p[3] >= -radius)
}

/// A finite phase, wrapped into 0..1, as the twin reads NaN or infinite as 0.
fn word_phase(phase: f32) -> f32 {
    if phase.is_finite() {
        phase.rem_euclid(1.0)
    } else {
        0.0
    }
}

impl CrowdState {
    /// Culls every member against the views that are not shadow views (every member is drawn
    /// with no views), sorts the drawn ones by (mesh, id), writes the crowd list into
    /// [`Self::words`] and the batches into [`Self::draws`]. `model_word` is the word each
    /// member draws with (the profile view's bit, or 0). `maps` are the planes lighting's shadow
    /// maps were culled against last frame, as characters are marked seen by.
    pub(crate) fn prepare(
        &mut self,
        device: &Device,
        scene: &GpuScene,
        views: &[View],
        maps: &[[[f32; 4]; 6]],
        model_word: u32,
    ) {
        // Members whose instance was despawned behind the handle's back are dropped.
        self.members.retain(|_, m| scene.slot(m.instance).is_some());
        let origin = scene.origin();
        let frustums: Vec<[[f32; 4]; 6]> = views
            .iter()
            .filter(|v| v.kind != ViewKind::Shadow)
            .map(|v| v.view_proj(origin).frustum_planes())
            .collect();
        let any_view = views.iter().any(|v| v.kind != ViewKind::Shadow);
        self.blend_clip_fades(device, scene, views, &frustums, maps);
        // Kept for the next frame's decision (CHAR-08): the main view as `classify` finds it.
        self.kept_main = views
            .iter()
            .find(|v| v.kind == ViewKind::Main)
            .or_else(|| views.iter().find(|v| v.kind != ViewKind::Shadow))
            .cloned();
        self.kept_frustums.clear();
        self.kept_frustums.extend_from_slice(&frustums);
        // The alpha-cut parts and their cutoff records (CHAR-35), in (mesh, part) order.
        // A record's `.x` is the cutoff's bits and `.y` the part's map bits (CHAR-40); the parts
        // with maps and no cut follow, with a cutoff of 0.
        self.cuts.clear();
        self.mapped.clear();
        self.cut_records.clear();
        let mut record = |cutoff: f32, maps: PartMaps| {
            let start = self.cut_records.len();
            self.cut_records.resize(start + CROWD_CUT_RECORD, 0);
            self.cut_records[start..start + 4].copy_from_slice(&cutoff.to_le_bytes());
            self.cut_records[start + 4..start + 8].copy_from_slice(&maps.draw_bits().to_le_bytes());
        };
        for (k, mesh) in self.meshes.iter().enumerate() {
            for (part, coverage) in mesh.coverage.iter().enumerate() {
                if let Some(c) = coverage.filter(|c| c.cutoff > 0.0) {
                    self.cuts.push((k as u32, part as u32, c.texture));
                    record(c.cutoff, mesh.maps[part].unwrap_or_default());
                }
            }
        }
        for (k, mesh) in self.meshes.iter().enumerate() {
            for (part, maps) in mesh.maps.iter().enumerate() {
                let cut = mesh.coverage[part].is_some_and(|c| c.cutoff > 0.0);
                if let Some(m) = maps.filter(|_| !cut) {
                    self.mapped.push((k as u32, part as u32, m));
                    record(0.0, m);
                }
            }
        }
        let mut order = std::mem::take(&mut self.order);
        order.clear();
        let (mut unbaked, mut culled) = (0u32, 0u32);
        for (id, member) in &self.members {
            let Some(mesh) = self.meshes.get(member.mesh.0 as usize) else {
                continue;
            };
            // An impostor member is geometry's to draw; it still remembers its phase below. One in
            // its cross-fade band draws its body too (CHAR-28).
            if !member.draws_body() {
                continue;
            }
            if !baked(self, mesh, member.clip) {
                unbaked += 1;
            }
            let seen = !any_view
                || member_sphere(self, scene, member)
                    .is_none_or(|s| frustums.iter().any(|f| sphere_in_frustum(f, s)));
            if seen {
                order.push((member.mesh.0, *id));
            } else {
                culled += 1;
            }
        }
        order.sort_unstable();
        self.words.clear();
        self.draws.clear();
        self.batches.clear();
        let mut words = std::mem::take(&mut self.words);
        let mut draws = std::mem::take(&mut self.draws);
        // Mesh by mesh, and within a parted mesh part by part (CHAR-32): one batch a part, each
        // member's entry in the same order with that part's slot.
        let mut run = 0;
        while run < order.len() {
            let mesh_id = order[run].0;
            let end = run + order[run..].iter().take_while(|o| o.0 == mesh_id).count();
            let parts = self
                .meshes
                .get(mesh_id as usize)
                .map_or(1, |m| m.parts.len());
            for part in 0..parts {
                for &(_, id) in &order[run..end] {
                    self.push_entry(
                        scene,
                        mesh_id,
                        id,
                        model_word,
                        Some(part),
                        true,
                        &mut words,
                        &mut draws,
                    );
                }
            }
            run = end;
        }
        self.batches.extend(draws.iter().map(|d| d.batch));
        // Casting bodies in the renderer's shadow views (CHAR-25): one list a shadow view, after
        // the G-buffer list in the same buffer.
        let mut shadow_order = std::mem::take(&mut self.shadow_order);
        let mut shadow_draws = std::mem::take(&mut self.shadow_draws);
        shadow_draws.clear();
        self.shadow_views.clear();
        let mut shadow_drawn = 0u32;
        for view in views.iter().filter(|v| v.kind == ViewKind::Shadow) {
            let planes = view.view_proj(origin).frustum_planes();
            shadow_order.clear();
            for (id, member) in &self.members {
                if !member.draws_body()
                    || !member.cast_shadow
                    || self.cast_off
                    || self.meshes.get(member.mesh.0 as usize).is_none()
                {
                    continue;
                }
                if member_sphere(self, scene, member).is_none_or(|s| sphere_in_frustum(&planes, s))
                {
                    shadow_order.push((member.mesh.0, *id));
                }
            }
            shadow_order.sort_unstable();
            let start = shadow_draws.len();
            let mut run = 0;
            while run < shadow_order.len() {
                let mesh_id = shadow_order[run].0;
                let end = run
                    + shadow_order[run..]
                        .iter()
                        .take_while(|o| o.0 == mesh_id)
                        .count();
                let first_draw = shadow_draws.len();
                for &(_, id) in &shadow_order[run..end] {
                    if self.push_entry(
                        scene,
                        mesh_id,
                        id,
                        model_word,
                        None,
                        false,
                        &mut words,
                        &mut shadow_draws,
                    ) {
                        shadow_drawn += 1;
                    }
                }
                // A mesh with an alpha-cut part (CHAR-35): its members' part-0 entries draw each
                // uncut part, and each cut part draws its own entries with its own slot.
                if shadow_draws.len() == first_draw + 1 && self.cuts.iter().any(|c| c.0 == mesh_id)
                {
                    let whole = shadow_draws[first_draw];
                    shadow_draws.truncate(first_draw);
                    let mesh = &self.meshes[mesh_id as usize];
                    for (part, &(first_index, index_count)) in mesh.parts.iter().enumerate() {
                        if self.cut_of(mesh_id, part as u32).is_none() {
                            shadow_draws.push(BatchDraw {
                                batch: CrowdRenderBatch {
                                    part: part as u32,
                                    ..whole.batch
                                },
                                first_index,
                                index_count,
                                ..whole
                            });
                        }
                    }
                    for part in 0..mesh.parts.len() {
                        if self.cut_of(mesh_id, part as u32).is_none() {
                            continue;
                        }
                        for &(_, id) in &shadow_order[run..end] {
                            self.push_entry(
                                scene,
                                mesh_id,
                                id,
                                model_word,
                                Some(part),
                                false,
                                &mut words,
                                &mut shadow_draws,
                            );
                        }
                    }
                }
                run = end;
            }
            if shadow_draws.len() > start {
                self.shadow_views.push((view.id, start..shadow_draws.len()));
            }
        }
        // Casting bodies for lighting's maps, culled per map by the hook.
        self.map_members.clear();
        let mut casting = 0u32;
        for (id, member) in &self.members {
            if !member.draws_body() || !member.cast_shadow || self.cast_off {
                continue;
            }
            casting += 1;
            let slot = scene.slot(member.instance).unwrap_or(0);
            if let Some(words) = self.entry_words(member, slot, model_word, 0) {
                self.map_members.push(CrowdMapMember {
                    mesh: member.mesh.0,
                    id: *id,
                    sphere: member_sphere(self, scene, member),
                    words,
                });
            }
        }
        // Each casting body's entry for each cut part, with that part's slot (CHAR-35).
        self.map_cut_members.clear();
        if !self.cuts.is_empty() {
            for (id, member) in &self.members {
                if !member.draws_body() || !member.cast_shadow || self.cast_off {
                    continue;
                }
                let mut sphere = None;
                for (r, &(mesh, part, _)) in self.cuts.iter().enumerate() {
                    if mesh != member.mesh.0 {
                        continue;
                    }
                    let instance = match part {
                        0 => Some(member.instance),
                        k => member.parts.get(k as usize - 1).copied().flatten(),
                    };
                    let Some(slot) = instance.and_then(|i| scene.slot(i)) else {
                        continue;
                    };
                    if let Some(words) = self.entry_words(member, slot, model_word, 0) {
                        let sphere =
                            *sphere.get_or_insert_with(|| member_sphere(self, scene, member));
                        self.map_cut_members.push(CrowdMapMember {
                            mesh: r as u32,
                            id: *id,
                            sphere,
                            words,
                        });
                    }
                }
            }
        }
        self.map_meshes.clear();
        for (k, mesh) in self.meshes.iter().enumerate() {
            let entry = self.atlases.get(mesh.atlas.0 as usize).map(|a| {
                let mut uncut = [(0u32, 0u32); MAX_CROWD_PARTS];
                let mut uncut_count = 0u8;
                let split = self.cuts.iter().any(|c| c.0 == k as u32);
                if split {
                    for (part, range) in mesh.parts.iter().enumerate() {
                        if self.cut_of(k as u32, part as u32).is_none() {
                            uncut[usize::from(uncut_count)] = *range;
                            uncut_count += 1;
                        }
                    }
                }
                CrowdMapMesh {
                    first_index: mesh.first_index,
                    index_count: mesh.index_count,
                    base_vertex: mesh.base_vertex,
                    texture: a.texture,
                    split,
                    uncut,
                    uncut_count,
                }
            });
            self.map_meshes.push(entry);
        }
        self.map_cuts.clear();
        for (r, &(mesh, part, coverage)) in self.cuts.iter().enumerate() {
            let m = &self.meshes[mesh as usize];
            let cut = self.atlases.get(m.atlas.0 as usize).map(|a| {
                let (first_index, index_count) = m.parts[part as usize];
                CrowdMapCut {
                    first_index,
                    index_count,
                    base_vertex: m.base_vertex,
                    texture: a.texture,
                    cut: CutDraw {
                        coverage,
                        offset: (r * CROWD_CUT_RECORD) as u32,
                        maps: m.maps[part as usize].unwrap_or_default(),
                    },
                }
            });
            self.map_cuts.push(cut);
        }
        self.shadow_stats = CrowdShadowStats {
            casting,
            shadow_drawn,
        };
        self.words = words;
        self.draws = draws;
        self.shadow_order = shadow_order;
        self.shadow_draws = shadow_draws;
        // Every member, drawn or not, remembers this frame's clip and phase for the next.
        let atlases = &self.atlases;
        let meshes = &self.meshes;
        for member in self.members.values_mut() {
            let clip = member.clip.filter(|c| {
                meshes
                    .get(member.mesh.0 as usize)
                    .and_then(|m| atlases.get(m.atlas.0 as usize))
                    .is_some_and(|a| a.atlas.clip_info(*c).is_some())
            });
            member.last = Some((clip, member.phase));
            member.last_blend = member.blend;
            member.last_unseen_fade = member.unseen_fade;
            member.snap = false;
        }
        self.stats = CrowdStats {
            members: self.members.len() as u32,
            drawn: order.len() as u32,
            culled,
            batches: self.draws.len() as u32,
            unbaked,
            atlas_bytes: self.atlases.iter().map(|a| a.atlas.resident_bytes()).sum(),
        };
        self.order = order;
    }

    /// The rows each atlas blended this frame (ANIM-27): its texture, its width, the first row
    /// written, the rows and their texels, for the feature to upload.
    pub(crate) fn fade_uploads(&self) -> impl Iterator<Item = (Texture, u32, u32, u32, &[u8])> {
        let half = self.fade_half;
        self.atlases
            .iter()
            .filter(|a| a.fade_used > 0)
            .map(move |a| {
                (
                    a.texture,
                    a.atlas.extent().0,
                    a.fade_row(half, 0),
                    a.fade_used,
                    &a.fade_texels[half as usize][..],
                )
            })
    }

    /// Blends this frame's clip fades (ANIM-27): every member with a fade whose body a view, a
    /// shadow view or a shadow map draws gets a row of its atlas's half for this frame, holding
    /// the mix of its two clips' palettes. Its entries then name that row as a one-frame clip.
    /// An atlas with more of them than rows grows first (CHAR-45). Where it cannot, members that
    /// had a row last frame keep one, and one left out stays out until its fade ends: a body
    /// never jumps in the middle of a fade it is seen in.
    fn blend_clip_fades(
        &mut self,
        device: &Device,
        scene: &GpuScene,
        views: &[View],
        frustums: &[[[f32; 4]; 6]],
        maps: &[[[f32; 4]; 6]],
    ) {
        let any = self
            .members
            .values()
            .any(|m| m.fade.is_some() || m.blend.is_some() || m.fade_cut.is_some());
        let mut stats = CrowdClipFadeStats::default();
        // Nothing to upload again once the last fade has gone, despawned bodies' included.
        for atlas in &mut self.atlases {
            atlas.fade_used = 0;
        }
        if any {
            self.fade_half ^= 1;
            let mut wants = std::mem::take(&mut self.fade_wants);
            self.want_fades(scene, views, frustums, maps, &mut wants, &mut stats);
            self.write_fades(device, &wants, &mut stats);
            self.fade_wants = wants;
        }
        stats.reserve_bytes = self
            .atlases
            .iter()
            .map(|a| u64::from(2 * a.fade_half_rows) * u64::from(a.atlas.joints()) * 48)
            .sum();
        self.clip_fade_stats = stats;
    }

    /// The members to blend this frame into `wants`, as (atlas, had no row last frame, id), in
    /// that order.
    fn want_fades(
        &mut self,
        scene: &GpuScene,
        views: &[View],
        frustums: &[[[f32; 4]; 6]],
        maps: &[[[f32; 4]; 6]],
        wants: &mut Vec<(u32, bool, u32)>,
        stats: &mut CrowdClipFadeStats,
    ) {
        wants.clear();
        let origin = scene.origin();
        let any_view = views.iter().any(|v| v.kind != ViewKind::Shadow);
        let mut shadows: Vec<[[f32; 4]; 6]> = views
            .iter()
            .filter(|v| v.kind == ViewKind::Shadow)
            .map(|v| v.view_proj(origin).frustum_planes())
            .collect();
        shadows.extend_from_slice(maps);
        let mut members = std::mem::take(&mut self.members);
        for (id, member) in &mut members {
            member.blend = None;
            member.unseen_fade = false;
            let Some(fade) = member.fade.filter(|f| f.weight > 0.0) else {
                member.fade_cut = None;
                continue;
            };
            if !member.draws_body() {
                member.unseen_fade = true;
                member.fade_cut = None;
                continue;
            }
            stats.fading += 1;
            let pair = (member.clip, fade.clip);
            if member.fade_cut.is_some_and(|cut| cut != pair) {
                member.fade_cut = None;
            }
            let Some((atlas, entry)) = self
                .meshes
                .get(member.mesh.0 as usize)
                .and_then(|m| Some((m.atlas.0, self.atlases.get(m.atlas.0 as usize)?)))
            else {
                continue;
            };
            let known =
                |c: Option<CrowdClip>| c.is_some_and(|c| entry.atlas.clip_info(c).is_some());
            if !(known(member.clip) && known(fade.clip)) {
                stats.unbaked += 1;
                continue;
            }
            // Where `prepare` and the shadow map hook will draw it, by the sphere of both clips.
            let sphere = member_fade_sphere(self, scene, member, true);
            let inside = |planes: &[[[f32; 4]; 6]]| {
                sphere.is_none_or(|s| planes.iter().any(|p| sphere_in_frustum(p, s)))
            };
            let drawn = !any_view
                || inside(frustums)
                || (member.cast_shadow && !self.cast_off && inside(&shadows));
            if !drawn {
                member.unseen_fade = true;
            } else if member.fade_cut.is_some() {
                stats.over_rows += 1;
            } else {
                wants.push((atlas, member.last_blend.is_none(), *id));
            }
        }
        self.members = members;
        wants.sort_unstable();
    }

    /// Grows the atlases that need it, then gives each member of `wants` its row and blends it.
    fn write_fades(
        &mut self,
        device: &Device,
        wants: &[(u32, bool, u32)],
        stats: &mut CrowdClipFadeStats,
    ) {
        let half = self.fade_half;
        for (k, atlas) in self.atlases.iter_mut().enumerate() {
            atlas.fade_texels[half as usize].clear();
            let need = wants.iter().filter(|w| w.0 == k as u32).count() as u32;
            let rows = grown_fade_half_rows(atlas.atlas.rows(), atlas.fade_half_rows, need);
            if rows > atlas.fade_half_rows {
                // A texture the device refuses leaves the smaller reserve, and the members past
                // it are counted.
                let _ = atlas.grow_fades(device, rows, half ^ 1);
            }
        }
        let (mut scratch, mut rows) = (
            std::mem::take(&mut self.fade_scratch),
            std::mem::take(&mut self.fade_rows),
        );
        for &(atlas, _, id) in wants {
            let (Some(member), Some(atlas)) = (
                self.members.get_mut(&id),
                self.atlases.get_mut(atlas as usize),
            ) else {
                continue;
            };
            let Some(fade) = member.fade else { continue };
            if atlas.fade_used >= atlas.fade_half_rows {
                member.fade_cut = Some((member.clip, fade.clip));
                stats.over_rows += 1;
                continue;
            }
            atlas.atlas.sample_clip_fade(
                member.clip,
                member.phase,
                fade.clip,
                fade.phase,
                fade.weight.min(1.0),
                &mut scratch,
                &mut rows,
            );
            let texels = &mut atlas.fade_texels[half as usize];
            for entry in &rows {
                for v in entry {
                    texels.extend(v.to_le_bytes());
                }
            }
            member.blend = Some(atlas.fade_used);
            atlas.fade_used += 1;
            stats.blended += 1;
        }
        self.fade_scratch = scratch;
        self.fade_rows = rows;
    }

    /// A member's eight words in the crowd list: `slot`, one of its parts' (a fading draw entry
    /// when `share` is above 0, CHAR-28), this frame's clip rows and phase, last frame's (this
    /// frame's after a snap or a clip change) and `model_word`.
    fn entry_words(
        &self,
        member: &Member,
        slot: u32,
        model_word: u32,
        share: u32,
    ) -> Option<[u32; CROWD_WORDS]> {
        let mesh = self.meshes.get(member.mesh.0 as usize)?;
        let atlas = self.atlases.get(mesh.atlas.0 as usize)?;
        let clip = member.clip.filter(|_| baked(self, mesh, member.clip));
        // A blending member (ANIM-27) names its blend row as a one-frame clip.
        let (first, frames, phase) = match member.blend {
            Some(slot) => (atlas.fade_row(self.fade_half, slot), 1, 0.0),
            None => {
                let (first, frames) = atlas.atlas.clip_rows(clip);
                (first, frames, word_phase(member.phase))
            }
        };
        // Last frame's pose continues into this one when the clip is the same or, while it
        // blends, the clip it fades out of; a last-frame blend is read from the half this frame
        // does not write. A blend nothing drew last frame has no pose to continue from
        // (CHAR-45).
        let from = member
            .fade
            .and_then(|f| f.clip)
            .filter(|_| member.blend.is_some());
        let (prev_first, prev_frames, prev_phase) = match member.last {
            Some((last_clip, last_phase))
                if !member.snap
                    && !(member.last_unseen_fade && member.blend.is_some())
                    && (last_clip == clip || (from.is_some() && last_clip == from)) =>
            {
                match member.last_blend {
                    Some(slot) => (atlas.fade_row(self.fade_half ^ 1, slot), 1, 0.0),
                    None => {
                        let (f, n) = atlas.atlas.clip_rows(last_clip);
                        (f, n, word_phase(last_phase))
                    }
                }
            }
            _ => (first, frames, phase),
        };
        let entry = match share {
            0 => slot,
            s => euc_renderer::shaders::draw_entry(slot, 0, s).unwrap_or(slot),
        };
        Some([
            entry,
            first,
            frames,
            phase.to_bits(),
            prev_first,
            prev_frames,
            prev_phase.to_bits(),
            model_word,
        ])
    }

    /// Appends member `id`'s entry to `words` and counts it into `draws`' last batch, or a new
    /// one for its mesh and part. `Some(part)` is that part's slot and index range, cut when the
    /// part is alpha-cut (CHAR-35); `None` is the whole mesh from part 0's slot (CHAR-32).
    /// `share` gives the entry the member's cross-fade share (the G-buffer list); shadow lists
    /// are whole. False when it has no mesh or atlas.
    #[allow(clippy::too_many_arguments)]
    fn push_entry(
        &self,
        scene: &GpuScene,
        mesh_id: u32,
        id: u32,
        model_word: u32,
        part: Option<usize>,
        share: bool,
        words: &mut Vec<u8>,
        draws: &mut Vec<BatchDraw>,
    ) -> bool {
        let (Some(member), Some(mesh)) = (self.members.get(&id), self.meshes.get(mesh_id as usize))
        else {
            return false;
        };
        let instance = match part {
            Some(k) if k > 0 => match member.parts.get(k - 1).copied().flatten() {
                Some(i) => i,
                None => return false,
            },
            _ => member.instance,
        };
        let slot = scene.slot(instance).unwrap_or(0);
        let share_list = share;
        let share = if share { member.share } else { 0 };
        // The G-buffer list also draws a part with maps through its record (CHAR-40); shadow
        // lists cut only alpha-cut parts.
        let cut = part.and_then(|k| {
            if share_list {
                self.gbuffer_cut_of(mesh_id, k as u32)
            } else {
                self.cut_of(mesh_id, k as u32)
            }
        });
        let (first_index, index_count) = match part {
            Some(k) => mesh
                .parts
                .get(k)
                .copied()
                .unwrap_or((mesh.first_index, mesh.index_count)),
            None => (mesh.first_index, mesh.index_count),
        };
        // A G-buffer entry of a member's first part carries its skin word (CHAR-33); shadow
        // lists keep the frame's word.
        let skin = member
            .skin
            .filter(|_| share_list && part == Some(0))
            .map(|p| euc_renderer::deferred::model_word(SKIN_MODEL_ID, skin_param(p.family)));
        let has_skin = skin.is_some();
        let model_word = model_word | skin.unwrap_or(0);
        let part = part.unwrap_or(0) as u32;
        let (Some(atlas), Some(entry)) = (
            self.atlases.get(mesh.atlas.0 as usize),
            self.entry_words(member, slot, model_word, share),
        ) else {
            return false;
        };
        let k = (words.len() / (CROWD_WORDS * 4)) as u32;
        for word in entry {
            words.extend(word.to_le_bytes());
        }
        match draws.last_mut() {
            Some(draw) if draw.batch.mesh.0 == mesh_id && draw.batch.part == part => {
                draw.batch.instances += 1;
                draw.batch.skin |= has_skin;
            }
            _ => draws.push(BatchDraw {
                batch: CrowdRenderBatch {
                    mesh: CrowdMeshId(mesh_id),
                    atlas: mesh.atlas,
                    part,
                    first_instance: k,
                    instances: 1,
                    cut: cut.is_some(),
                    skin: has_skin,
                },
                first_index,
                index_count,
                base_vertex: mesh.base_vertex,
                texture: atlas.texture,
                cut,
                curvature: mesh.first_curvature,
            }),
        }
        true
    }

    /// Part `part` of mesh `mesh`'s cut draw, when it is alpha-cut this frame (CHAR-35).
    fn cut_of(&self, mesh: u32, part: u32) -> Option<CutDraw> {
        let maps = |m: &MeshEntry| m.maps.get(part as usize).copied().flatten();
        self.cuts
            .iter()
            .position(|c| c.0 == mesh && c.1 == part)
            .map(|r| CutDraw {
                coverage: self.cuts[r].2,
                offset: (r * CROWD_CUT_RECORD) as u32,
                maps: self
                    .meshes
                    .get(mesh as usize)
                    .and_then(maps)
                    .unwrap_or_default(),
            })
    }

    /// Part `part` of mesh `mesh`'s record draw in the G-buffer: its cut, or its maps' record
    /// when it has maps and no cut (CHAR-40).
    fn gbuffer_cut_of(&self, mesh: u32, part: u32) -> Option<CutDraw> {
        self.cut_of(mesh, part).or_else(|| {
            self.mapped
                .iter()
                .position(|m| m.0 == mesh && m.1 == part)
                .map(|r| CutDraw {
                    coverage: None,
                    offset: ((self.cuts.len() + r) * CROWD_CUT_RECORD) as u32,
                    maps: self.mapped[r].2,
                })
        })
    }

    /// The batch draws of shadow view `view`, last prepared frame (CHAR-25).
    pub(crate) fn shadow_draws_of(&self, view: ViewId) -> &[BatchDraw] {
        self.shadow_views
            .iter()
            .find(|(v, _)| *v == view)
            .map_or(&[][..], |(_, r)| &self.shadow_draws[r.clone()])
    }

    /// The batch index each crowd mesh drew in last frame, for the `batch` debug view.
    pub(crate) fn batch_of(&self, mesh: CrowdMeshId) -> Option<usize> {
        self.batches.iter().position(|b| b.mesh == mesh)
    }
}

impl CrowdState {
    /// Removes every crowd group from the impostor table.
    fn remove_groups(&mut self) {
        if let Some(table) = &self.impostors {
            for mesh in &mut self.meshes {
                for key in std::mem::take(&mut mesh.grouped) {
                    table.remove_group(key);
                }
            }
        }
        for member in self.members.values_mut() {
            member.form = CrowdForm::Body;
            member.share = 0;
            member.placed = false;
            member.group = None;
            member.reset_switch();
        }
        self.band_stats = CrowdBandStats::default();
        self.switch_stats = CrowdSwitchStats::default();
    }

    /// Removes every one of mesh `k`'s groups.
    fn remove_mesh_groups(&mut self, table: &Impostors, k: usize) {
        for key in std::mem::take(&mut self.meshes[k].grouped) {
            table.remove_group(key);
        }
    }

    /// What a member of `mesh` seeded `seed` wears: its row of the mesh's table (CHAR-26).
    pub(crate) fn look_of(&self, mesh: CrowdMeshId, seed: u64) -> Option<CrowdLook> {
        let table = self.meshes.get(mesh.0 as usize)?.variants?;
        let rows = self.variant_tables.get(table.0 as usize)?;
        let variant = crate::appearance_variant(seed, u16::try_from(rows.rows.len()).ok()?)?;
        let (_, material, tint) = rows.row(usize::from(variant))?;
        Some(CrowdLook {
            variant,
            material,
            tint: [tint[0], tint[1], tint[2], 1.0],
        })
    }

    /// One material a part of `mesh` for seed `seed` (CHAR-32).
    pub(crate) fn look_parts_of(&self, mesh: CrowdMeshId, seed: u64) -> Option<Vec<MaterialId>> {
        let entry = self.meshes.get(mesh.0 as usize)?;
        let rows = self.variant_tables.get(entry.variants?.0 as usize)?;
        let variant = crate::appearance_variant(seed, u16::try_from(rows.rows.len()).ok()?)?;
        let (outfit, _, _) = rows.row(usize::from(variant))?;
        let list = &rows.outfits[usize::from(outfit)];
        let n = entry.parts.len();
        Some(match list.len() {
            1 => vec![list[0]; n],
            _ => list.iter().copied().take(n).collect(),
        })
    }

    /// The impostor a member of `mesh` wearing row `variant` draws as: its outfit's bake when one
    /// is named (and whether it is that), otherwise the mesh's (CHAR-32).
    fn impostor_for(&self, mesh: usize, variant: Option<u16>) -> Option<(ImpostorId, bool)> {
        impostor_in(&self.meshes, &self.variant_tables, mesh, variant)
    }

    /// The largest of a member's part slots (CHAR-32): a fading draw entry must hold every part.
    fn max_slot(scene: &GpuScene, member: &Member) -> u32 {
        let first = scene.slot(member.instance).unwrap_or(u32::MAX);
        member
            .parts
            .iter()
            .flatten()
            .map(|p| scene.slot(*p).unwrap_or(u32::MAX))
            .fold(first, u32::max)
    }

    /// Puts member `id` in `look`, or back in its own material with a tint of 1 without one,
    /// at once: its instance's material and tint, keeping its other overrides, and each later
    /// part's material (CHAR-32).
    fn apply_look(&mut self, scene: &mut GpuScene, id: u32, look: Option<CrowdLook>) {
        let parts = self.members.get(&id).and_then(|m| {
            let seed = m.seed?;
            look?;
            self.look_parts_of(m.mesh, seed)
        });
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        let (material, tint) = look.map_or((member.material, [1.0; 4]), |l| (l.material, l.tint));
        member.variant = look.map(|l| l.variant);
        if scene.material_of(member.instance) != Some(material) {
            let _ = scene.set_material(member.instance, material);
        }
        for (k, part) in member.parts.iter().flatten().enumerate() {
            let want = parts
                .as_ref()
                .and_then(|p| p.get(k + 1).copied())
                .unwrap_or(member.material);
            if scene.material_of(*part) != Some(want) {
                let _ = scene.set_material(*part, want);
            }
        }
        if let Some(own) = scene.overrides(member.instance)
            && own.tint != tint
        {
            let _ = scene.set_overrides(member.instance, InstanceOverrides { tint, ..own });
        }
    }

    /// Applies every member of `mesh`'s look again, after its table changed.
    fn apply_mesh_looks(&mut self, scene: &mut GpuScene, mesh: CrowdMeshId) {
        let ids: Vec<(u32, Option<u64>)> = self
            .members
            .iter()
            .filter(|(_, m)| m.mesh == mesh)
            .map(|(id, m)| (*id, m.seed))
            .collect();
        for (id, seed) in ids {
            let look = seed.and_then(|s| self.look_of(mesh, s));
            self.apply_look(scene, id, look);
        }
    }

    /// The colour of row `v` of mesh `k`'s table: its outfit's base colour times its tint, the
    /// tint of its impostor groups (CHAR-26).
    fn variant_colour(&self, scene: &GpuScene, k: usize, v: usize) -> [f32; 3] {
        let row = self.meshes[k]
            .variants
            .and_then(|t| self.variant_tables.get(t.0 as usize))
            .and_then(|rows| rows.row(v));
        let Some((outfit, material, tint)) = row else {
            return [1.0; 3];
        };
        // An outfit with its own bake carries its part colours: the row's tint alone (CHAR-32).
        if self.meshes[k].outfit_impostors.contains_key(&outfit) {
            return tint;
        }
        let base = scene.material(material).unwrap_or_default().base_color;
        [base[0] * tint[0], base[1] * tint[1], base[2] * tint[2]]
    }

    /// The tint a member's look gives it (CHAR-26), for the debug views to put back.
    pub(crate) fn look_tint(&self, id: u32) -> Option<[f32; 4]> {
        let m = self.members.get(&id)?;
        self.look_of(m.mesh, m.seed?).map(|l| l.tint)
    }

    /// Decides every member's form for the coming frame from the last prepared frame's main
    /// view, the LOD table and `r.char.lod2_cap`, and writes the impostor groups (CHAR-08):
    /// with each member's cross-fade share past the impostor distance and the cap's margin
    /// (CHAR-28). With no table or no prepared frame yet, every member is a body.
    pub(crate) fn decide(&mut self, scene: &GpuScene, chain: &CharacterLodChain) {
        self.members.retain(|_, m| scene.slot(m.instance).is_some());
        let (Some(table), Some(main)) = (self.impostors.clone(), self.kept_main.clone()) else {
            for member in self.members.values_mut() {
                member.form = CrowdForm::Body;
                member.share = 0;
                member.placed = false;
                member.group = None;
                member.reset_switch();
            }
            self.impostor_stats = CrowdImpostorStats::default();
            self.band_stats = CrowdBandStats::default();
            self.switch_stats = CrowdSwitchStats::default();
            return;
        };
        let origin = scene.origin();
        let camera = main.position.relative_to(origin);
        let column = chain.distances_m[2];
        let mut stats = CrowdImpostorStats::default();
        let mut candidates = std::mem::take(&mut self.candidates);
        candidates.clear();
        let mut verdicts = std::mem::take(&mut self.verdicts);
        verdicts.clear();
        let mut rows = std::mem::take(&mut self.switch_rows);
        rows.clear();
        // 1. The table: LOD3 members are impostors where their mesh has one, Active and Reduced
        //    ones inside the band past the column fading (CHAR-28); the others, and fading ones,
        //    in a kept frustum are body candidates for the cap.
        for (id, member) in &self.members {
            // Its outfit's impostor or its mesh's (CHAR-32).
            let has = self
                .impostor_for(member.mesh.0 as usize, member.variant)
                .is_some();
            // The largest of its part slots: a fading entry must hold every part (CHAR-32).
            let slot = Self::max_slot(scene, member);
            let sphere = member_sphere(self, scene, member);
            let d = sphere.map_or(0.0, |(c, _)| screen_distance(&main, (c - camera).length()));
            let seen = self.kept_frustums.is_empty()
                || sphere
                    .is_none_or(|s| self.kept_frustums.iter().any(|f| sphere_in_frustum(f, s)));
            let candidate = Candidate {
                not_player: member.tier != CharacterTier::Player,
                key: cap_key(d, member.placed, self.cap_margin_pct),
                id: *id,
                distance: d,
                placed: member.placed,
            };
            let (verdict, share) = if chain.classify(member.tier, d) == CharacterLod::Impostor {
                if has {
                    let share = match member.tier {
                        CharacterTier::Active | CharacterTier::Reduced => {
                            crowd_band_share(d, column, self.fade_pct, slot)
                        }
                        _ => 0,
                    };
                    if share > 0 && seen {
                        candidates.push(candidate);
                    }
                    (Verdict::Far, share)
                } else {
                    stats.no_impostor += 1;
                    (Verdict::Body, 0)
                }
            } else {
                if seen {
                    candidates.push(candidate);
                }
                (Verdict::Body, 0)
            };
            verdicts.push((*id, verdict, share));
            let distance_share =
                if chain.classify(CharacterTier::Active, d) == CharacterLod::Impostor {
                    match crowd_band_share(d, column, self.fade_pct, slot) {
                        0 => 16,
                        s => s,
                    }
                } else {
                    0
                };
            rows.push(SwitchRow {
                distance_share,
                seen,
                has: has && slot <= euc_renderer::shaders::DRAW_FADE_MAX_SLOT,
                distance: d,
            });
        }
        // 2. The cap: players first, then by key (an incumbent's distance less the margin),
        //    then by id; the rest turn where they can, and fading ones lose their bodies.
        candidates.sort_unstable_by(|a, b| {
            a.not_player
                .cmp(&b.not_player)
                .then(a.key.total_cmp(&b.key))
                .then(a.id.cmp(&b.id))
        });
        let cap = (self.lod2_cap as usize).min(candidates.len());
        for c in &candidates[cap..] {
            let Ok(k) = verdicts.binary_search_by_key(&c.id, |v| v.0) else {
                continue;
            };
            if verdicts[k].1 == Verdict::Far {
                verdicts[k].2 = 0;
                continue;
            }
            let has = self
                .members
                .get(&c.id)
                .and_then(|m| self.impostor_for(m.mesh.0 as usize, m.variant))
                .is_some();
            if has {
                verdicts[k].1 = Verdict::OverCap;
            } else {
                stats.no_impostor += 1;
            }
        }
        // The bodies the margin kept: placed non-players under the cap farther than the nearest
        // non-player the cap turned.
        let nearest_turned = candidates[cap..]
            .iter()
            .filter(|c| c.not_player)
            .map(|c| c.distance)
            .min_by(f32::total_cmp);
        let held = nearest_turned.map_or(0, |near| {
            candidates[..cap]
                .iter()
                .filter(|c| c.not_player && c.placed && c.distance > near)
                .count() as u32
        });
        for member in self.members.values_mut() {
            member.placed = false;
        }
        for c in &candidates[..cap] {
            if let Some(member) = self.members.get_mut(&c.id) {
                member.placed = true;
            }
        }
        // 3. The switch timers (CHAR-31): each member's drawn share, in sixteenths of its
        //    impostor (16 alone), from its untimed share, its distance share and its timer; then
        //    the cap kept hard over the bodies drawn, incoming bodies waiting as impostors.
        let switch_stats = self.settle_switches(&candidates, &mut verdicts, &rows);
        for (member, (_, _, drawn)) in self.members.values_mut().zip(&verdicts) {
            (member.form, member.share) = match *drawn {
                0 => (CrowdForm::Body, 0),
                16 => (CrowdForm::Impostor, 0),
                s => (CrowdForm::Impostor, s),
            };
        }
        self.candidates = candidates;
        self.switch_rows = rows;
        // A crowd mesh's impostor members are placed in groups, placements in id order: its
        // casting members alone with shadows on, those that cast none with shadows off
        // (CHAR-25), and its fading members by share at their share's opacity, casting none
        // (CHAR-28); each again per variant worn, tinted with the variant's colour (CHAR-26).
        let mut groups = std::mem::take(&mut self.group_scratch);
        groups.clear();
        // With `r.char.crowd_cast_shadows` off every impostor member casts none (CHAR-38).
        let cast_off = self.cast_off;
        for member in self.members.values_mut() {
            member.group = None;
            let k = member.mesh.0 as usize;
            let Some((impostor, _)) =
                impostor_in(&self.meshes, &self.variant_tables, k, member.variant)
            else {
                continue;
            };
            if member.form != CrowdForm::Impostor {
                continue;
            }
            let g = match (member.share, member.cast_shadow && !cast_off) {
                (0, true) => 0,
                (0, false) => 1,
                (s, _) => s as usize + 1,
            };
            let key = crowd_group_key(k, g, member.variant);
            member.group = Some(key);
            groups.entry(key).or_default().push(ImpostorPlacement {
                impostor,
                position: member.position,
                rotation: member.rotation,
                scale: member.scale,
            });
        }
        let mut refused = vec![false; self.meshes.len()];
        let mut written: Vec<BTreeSet<u64>> = vec![BTreeSet::new(); self.meshes.len()];
        let mut counts = vec![0u32; self.meshes.len()];
        for (&key, placements) in &mut groups {
            let k = (key & 0xffff_ffff) as usize;
            if refused[k] {
                continue;
            }
            let share = (key >> CROWD_GROUP_FADE_SHIFT) & 15;
            let casting = share == 0 && key & CROWD_GROUP_NO_SHADOW == 0;
            let variant = (key >> CROWD_GROUP_VARIANT_SHIFT) as usize;
            let n = placements.len() as u32;
            let ok = table
                .set_group(key, std::mem::take(placements))
                .and_then(|()| {
                    table.set_range(
                        key,
                        ImpostorRange {
                            min_distance: 0.0,
                            max_distance: 0.0,
                            shadows: casting,
                        },
                    )
                })
                .and_then(|()| match variant {
                    0 => Ok(()),
                    v => table.set_tint(key, self.variant_colour(scene, k, v - 1)),
                });
            match ok {
                Ok(()) => {
                    if share > 0 {
                        table.set_opacity(key, share as f32 / 16.0);
                    }
                    written[k].insert(key);
                    counts[k] += n;
                }
                Err(_) => refused[k] = true,
            }
        }
        self.group_scratch = groups;
        for k in 0..self.meshes.len() {
            if refused[k] {
                // The impostor was removed from the table: these members stay bodies.
                for key in &written[k] {
                    table.remove_group(*key);
                }
                self.remove_mesh_groups(&table, k);
                let mut turned = 0u32;
                for member in self.members.values_mut() {
                    if member.mesh.0 as usize == k && member.form == CrowdForm::Impostor {
                        member.form = CrowdForm::Body;
                        member.share = 0;
                        member.group = None;
                        member.reset_switch();
                        turned += 1;
                    }
                }
                stats.no_impostor += turned;
                continue;
            }
            let old = std::mem::take(&mut self.meshes[k].grouped);
            for key in old.difference(&written[k]) {
                table.remove_group(*key);
            }
            self.meshes[k].grouped = std::mem::take(&mut written[k]);
            stats.impostors += counts[k];
        }
        // Over-cap members still drawn as impostors (a refused group turned its members back).
        stats.over_cap = self
            .members
            .values()
            .zip(&verdicts)
            .filter(|(m, (_, v, _))| *v == Verdict::OverCap && m.form == CrowdForm::Impostor)
            .count() as u32;
        let fading = self
            .members
            .values()
            .filter(|m| m.form == CrowdForm::Impostor && m.share > 0)
            .count() as u32;
        self.verdicts = verdicts;
        self.impostor_stats = stats;
        self.band_stats = CrowdBandStats { fading, held };
        self.switch_stats = switch_stats;
    }

    /// Step 3 of [`Self::decide`] (CHAR-31). On entry each verdict's share is the member's
    /// untimed share as CHAR-28 decides it, as sixteenths (0 a body, 16 its impostor alone); on
    /// return it is the drawn share. Timers step one decision toward their target; members
    /// that are not timed take theirs at once. Bodies in view are then admitted in the cap's
    /// order (`candidates`) while the holding and admitted bodies are fewer than
    /// `r.char.lod2_cap`: a non-player that is not admitted waits as its impostor, and a player
    /// cuts an out-fade, the farthest first, as a lowered cap does.
    fn settle_switches(
        &mut self,
        candidates: &[Candidate],
        verdicts: &mut [(u32, Verdict, u32)],
        rows: &[SwitchRow],
    ) -> CrowdSwitchStats {
        let f = self.switch_frames;
        let old = self.stepped_frames;
        self.stepped_frames = f;
        let mut out = CrowdSwitchStats::default();
        let mut holding = 0usize;
        // Timers, and the bodies that hold a place.
        for ((member, v), row) in self.members.values_mut().zip(verdicts.iter_mut()).zip(rows) {
            // A timer at its impostor's end stays there when the length changes.
            member.switch_t = if member.switch_t == old && old > 0 {
                f
            } else {
                member.switch_t.min(f)
            };
            let untimed = match (v.1, v.2) {
                (Verdict::Body, _) => 0,
                (_, 0) => 16,
                (_, s) => s,
            };
            let d = row.distance_share;
            let to_impostor = untimed == 16 && d < 16;
            let target = if to_impostor { f } else { 0 };
            let timed = f > 0
                && row.has
                && member.tier != CharacterTier::Player
                && member.decided
                && member.seen
                && row.seen;
            let drew_body = member.seen && member.draws_body();
            let drawn = if timed {
                if member.switch_t < target {
                    member.switch_t += 1;
                } else if member.switch_t > target {
                    member.switch_t -= 1;
                }
                let t = switch_share(member.switch_t, f);
                let base = if to_impostor { d } else { untimed };
                let drawn = base.max(t);
                if (1..=15).contains(&drawn) && drawn == t && drawn > base {
                    out.switching += 1;
                }
                drawn
            } else {
                member.switch_t = target;
                untimed
            };
            member.timed = switch_share(member.switch_t, f);
            member.decided = true;
            member.seen = row.seen;
            member.out_fade = to_impostor;
            v.2 = drawn;
            if row.seen && row.has && drew_body && drawn < 16 {
                holding += 1;
                member.holding = true;
            } else {
                member.holding = false;
            }
        }
        let cap = self.lod2_cap as usize;
        // Admission in the cap's order: players first, then by key.
        let mut admitted = 0usize;
        for c in candidates {
            let Ok(k) = verdicts.binary_search_by_key(&c.id, |v| v.0) else {
                continue;
            };
            let row = rows[k];
            let Some(member) = self.members.get_mut(&c.id) else {
                continue;
            };
            if !row.has || verdicts[k].2 >= 16 || member.holding {
                continue;
            }
            if holding + admitted < cap {
                admitted += 1;
                member.holding = true;
                continue;
            }
            if c.not_player {
                member.switch_t = f;
                member.timed = 16;
                verdicts[k].2 = 16;
                out.waiting += 1;
                continue;
            }
            // A player: cut the farthest out-fade to make room.
            if self.cut_out_fade(verdicts, rows) {
                holding -= 1;
                out.cut += 1;
                admitted += 1;
            }
            if let Some(member) = self.members.get_mut(&c.id) {
                member.holding = true;
            }
        }
        // A member that starts drawing a body without being a body candidate (one the cap or
        // its tier is turning, whose distance brought it back into its band before its timer
        // reached its impostor's end) is admitted the same way, after the candidates.
        for ((member, v), row) in self.members.values_mut().zip(verdicts.iter_mut()).zip(rows) {
            if !row.seen || !row.has || v.2 >= 16 || member.holding {
                continue;
            }
            if holding + admitted < cap {
                admitted += 1;
                member.holding = true;
            } else {
                member.switch_t = f;
                member.timed = 16;
                v.2 = 16;
                out.waiting += 1;
            }
        }
        // A lowered cap: holding bodies alone over it lose their out-fades, the farthest first.
        while holding + admitted > cap && self.cut_out_fade(verdicts, rows) {
            holding -= 1;
            out.cut += 1;
        }
        out
    }

    /// Cuts the out-fade of the holding non-player farthest by its cap key to its impostor
    /// alone; false when no member is fading out.
    fn cut_out_fade(&mut self, verdicts: &mut [(u32, Verdict, u32)], rows: &[SwitchRow]) -> bool {
        let f = self.switch_frames;
        let margin = self.cap_margin_pct;
        let farthest = self
            .members
            .values()
            .zip(verdicts.iter())
            .zip(rows)
            .enumerate()
            .filter(|(_, ((m, v), _))| {
                m.holding && m.out_fade && m.tier != CharacterTier::Player && v.2 < 16
            })
            .max_by(|(_, ((ma, _), ra)), (_, ((mb, _), rb))| {
                cap_key(ra.distance, ma.placed, margin).total_cmp(&cap_key(
                    rb.distance,
                    mb.placed,
                    margin,
                ))
            })
            .map(|(k, ((_, v), _))| (k, v.0));
        let Some((k, id)) = farthest else {
            return false;
        };
        verdicts[k].2 = 16;
        if let Some(m) = self.members.get_mut(&id) {
            m.switch_t = f;
            m.timed = 16;
            m.holding = false;
        }
        true
    }
}

/// The impostor's share in sixteenths `t` decisions into a switch of `frames` (CHAR-31): 0 at
/// 0, 16 at `frames`, otherwise `clamp(t * 16 / frames, 1, 15)`.
pub(crate) fn switch_share(t: u32, frames: u32) -> u32 {
    if t == 0 || frames == 0 {
        0
    } else if t >= frames {
        16
    } else {
        (t * 16 / frames).clamp(1, 15)
    }
}

/// The renderer's `affine_vector` (`normal` false) or `affine_normal` (true: the cofactor of
/// the 3 × 3 part, signed by its determinant), as `crowd_skin_tangent` and `crowd_skin_normal`
/// use them.
fn affine_direction(m: &[f32; 12], d: Vec3, normal: bool) -> Vec3 {
    if !normal {
        return Vec3::new(
            m[0] * d.x + m[1] * d.y + m[2] * d.z,
            m[4] * d.x + m[5] * d.y + m[6] * d.z,
            m[8] * d.x + m[9] * d.y + m[10] * d.z,
        );
    }
    let c0 = Vec3::new(m[0], m[4], m[8]);
    let c1 = Vec3::new(m[1], m[5], m[9]);
    let c2 = Vec3::new(m[2], m[6], m[10]);
    let out = c1.cross(c2) * d.x + c2.cross(c0) * d.y + c0.cross(c1) * d.z;
    out * c0.dot(c1.cross(c2)).signum()
}

/// A direction skinned with the rows, weights over their sum, then normalised; a vertex with no
/// weight or a zero result keeps its own direction.
fn skin_direction(
    rows: &[[f32; 12]],
    joints: [u16; 4],
    weights: [f32; 4],
    d: Vec3,
    normal: bool,
) -> Vec3 {
    let sum = weights.iter().sum::<f32>();
    if sum <= f32::EPSILON {
        return d;
    }
    let mut out = Vec3::ZERO;
    for i in 0..4 {
        if let Some(m) = rows.get(usize::from(joints[i])) {
            out += affine_direction(m, d, normal) * (weights[i] / sum);
        }
    }
    let length = out.length();
    if length > f32::EPSILON && length.is_finite() {
        out * (1.0 / length)
    } else {
        d
    }
}

/// `mesh` posed at `clip` and `phase` by the CPU twin of `vs_crowd`, unskinned: what to bake a
/// crowd mesh's impostor from with geometry's baker (CHAR-08). Positions, normals and tangents
/// are skinned with [`AnimTexture::sample_rows`]' palette, weights over their sum; joints and
/// weights are emptied; uvs, colours, indices and parts are copied. Refuses an unskinned mesh
/// and a joint past the atlas; never panics. For an outfit's bake (CHAR-32), make one
/// `BakeSection` a part of `posed.parts()`, each with the `BakeMaterial` of that part's outfit
/// material (its base colour with alpha 1, its roughness and metallic), and name the registered
/// result with [`Crowds::set_outfit_impostor`].
pub fn crowd_posed_mesh(
    mesh: &MeshData,
    atlas: &AnimTexture,
    clip: Option<CrowdClip>,
    phase: f32,
) -> Result<MeshData, CharacterError> {
    if !mesh.is_skinned() {
        return Err(CharacterError::NotSkinned);
    }
    let joints = atlas.joints();
    if let Some(&bad) = mesh.joints.iter().flatten().find(|&&j| j >= joints) {
        return Err(CharacterError::CrowdJoints {
            mesh: u32::from(bad),
            atlas: joints,
        });
    }
    let mut rows = Vec::new();
    atlas.sample_rows(clip, word_phase(phase), &mut rows);
    let influence = |v: usize| {
        (
            mesh.joints.get(v).copied().unwrap_or_default(),
            mesh.weights.get(v).copied().unwrap_or_default(),
        )
    };
    let mut posed = mesh.clone();
    for (v, p) in posed.positions.iter_mut().enumerate() {
        let (j, w) = influence(v);
        let q = skin_point(&rows, j, w, Vec3::new(p[0], p[1], p[2]));
        *p = [q.x, q.y, q.z];
    }
    for (v, n) in posed.normals.iter_mut().enumerate() {
        let (j, w) = influence(v);
        let q = skin_direction(&rows, j, w, Vec3::new(n[0], n[1], n[2]), true);
        *n = [q.x, q.y, q.z];
    }
    for (v, t) in posed.tangents.iter_mut().enumerate() {
        let (j, w) = influence(v);
        let q = skin_direction(&rows, j, w, Vec3::new(t[0], t[1], t[2]), false);
        *t = [q.x, q.y, q.z, t[3]];
    }
    posed.joints.clear();
    posed.weights.clear();
    Ok(posed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_group_keys_are_distinct_and_keep_char_28_keys() {
        // Casting, not casting, and a fading share 1..=15 (CHAR-28): 17 groups a mesh.
        let mut keys = std::collections::BTreeSet::new();
        for k in 0..4 {
            for g in 0..17 {
                assert_eq!(crowd_group_key(k, g, None), group_key(k, g));
                assert!(keys.insert(crowd_group_key(k, g, None)));
                for v in 0..=255u16 {
                    assert!(keys.insert(crowd_group_key(k, g, Some(v))), "{k} {g} {v}");
                }
            }
        }
        assert_eq!(keys.len(), 4 * 17 * 257);
    }

    #[test]
    fn cap_keys_favour_incumbents_by_the_margin() {
        let incumbent = cap_key(50.0, true, 10);
        assert!((incumbent - 45.0).abs() < 1e-4);
        assert_eq!(
            cap_key(44.9, false, 10).total_cmp(&incumbent),
            std::cmp::Ordering::Less
        );
        assert_eq!(
            cap_key(45.1, false, 10).total_cmp(&incumbent),
            std::cmp::Ordering::Greater
        );
        assert_eq!(cap_key(50.0, true, 0), 50.0);
        assert_eq!(cap_key(50.0, false, 0), 50.0);
        let nan = cap_key(f32::NAN, true, 10);
        assert_eq!(nan.total_cmp(&1.0e30), std::cmp::Ordering::Greater);
        assert_eq!(nan.total_cmp(&f32::INFINITY), std::cmp::Ordering::Greater);
    }

    #[test]
    fn crowd_cut_vertex_is_vs_crowd_but_its_cutoff() {
        let start = VS_CROWD_WGSL.find("@vertex\nfn vs_crowd(").unwrap();
        let end = VS_CROWD_WGSL.find("// Depth only").unwrap();
        let vs_crowd = VS_CROWD_WGSL[start..end].trim_end();
        let cut_start = CROWD_CUT_WGSL.find("@vertex").unwrap();
        let vs_crowd_cut = CROWD_CUT_WGSL[cut_start..].trim_end();
        assert_eq!(
            vs_crowd_cut,
            vs_crowd
                .replace("fn vs_crowd(", "fn vs_crowd_cut(")
                .replace(
                    "vec2<u32>(0u, 0u), 0.0);\n}",
                    "vec2<u32>(0u, crowd_cut.y), bitcast<f32>(crowd_cut.x));\n}"
                )
        );
        assert_ne!(vs_crowd_cut, vs_crowd);
        assert!(CROWD_CUT_WGSL.contains("@group(3) @binding(3) var<uniform> crowd_cut: vec4<u32>;"));
        assert!(crowd_cut_wgsl().starts_with(&crowd_wgsl()));
    }

    #[test]
    fn crowd_skin_model_vertex_is_vs_crowd_but_its_curvature() {
        let skin = |text: &str, from: &str, to: &str| {
            text.replace(&format!("fn {from}("), &format!("fn {to}("))
                .replace(
                    "    @location(5) tangent: vec4<f32>,\n",
                    "    @location(5) tangent: vec4<f32>,\n    @location(6) curvature: f32,\n",
                )
                .replace("word, 0.0, world", "word, curvature, world")
        };
        let start = VS_CROWD_WGSL.find("@vertex\nfn vs_crowd(").unwrap();
        let end = VS_CROWD_WGSL.find("// Depth only").unwrap();
        let vs_crowd = VS_CROWD_WGSL[start..end].trim_end();
        let vs_crowd_cut = CROWD_CUT_WGSL[CROWD_CUT_WGSL.find("@vertex").unwrap()..].trim_end();
        let vs_skin = CROWD_SKIN_MODEL_WGSL.trim();
        let vs_skin_cut = CROWD_SKIN_MODEL_CUT_WGSL.trim();
        assert_eq!(vs_skin, skin(vs_crowd, "vs_crowd", "vs_crowd_skin_model"));
        assert_eq!(
            vs_skin_cut,
            skin(vs_crowd_cut, "vs_crowd_cut", "vs_crowd_skin_model_cut")
        );
        assert_ne!(vs_skin, vs_crowd);
        assert_ne!(vs_skin_cut, vs_crowd_cut);
        assert!(crowd_skin_model_wgsl().starts_with(&crowd_wgsl()));
        assert!(crowd_skin_model_cut_wgsl().starts_with(&crowd_cut_wgsl()));
    }

    #[test]
    fn switch_shares_step_at_most_a_share_a_frame() {
        for t in 0..=16 {
            assert_eq!(switch_share(t, 16), t);
        }
        let at = |f: u32| (0..=f).map(|t| switch_share(t, f)).collect::<Vec<_>>();
        assert_eq!(at(8), [0, 2, 4, 6, 8, 10, 12, 14, 16]);
        assert_eq!(at(4), [0, 4, 8, 12, 16]);
        for f in 1..=60u32 {
            let shares = at(f);
            assert_eq!(shares[0], 0);
            assert_eq!(shares[f as usize], 16);
            for (t, share) in shares.iter().enumerate().take(f as usize).skip(1) {
                assert!((1..=15).contains(share), "F {f}, t {t}: {share}");
            }
            for w in shares.windows(2) {
                assert!(w[1] >= w[0], "F {f}: not monotone");
                assert!(
                    w[1] - w[0] <= 16u32.div_ceil(f),
                    "F {f}: {} to {}",
                    w[0],
                    w[1]
                );
            }
        }
    }

    #[test]
    fn crowd_band_shares_follow_geometry() {
        assert_eq!(crowd_band_share(79.9, 80.0, 10, 3), 0);
        assert_eq!(crowd_band_share(80.0, 80.0, 10, 3), 1);
        assert_eq!(crowd_band_share(84.0, 80.0, 10, 3), 8);
        assert_eq!(crowd_band_share(87.9, 80.0, 10, 3), 15);
        assert_eq!(crowd_band_share(88.0, 80.0, 10, 3), 0);
        for d in [0.0, 40.0, 80.0, 84.0, 100.0] {
            assert_eq!(crowd_band_share(d, 80.0, 0, 3), 0);
            assert_eq!(crowd_band_share(d, 0.0, 10, 3), 0);
        }
        let big = euc_renderer::shaders::DRAW_FADE_MAX_SLOT + 1;
        assert_eq!(crowd_band_share(84.0, 80.0, 10, big), 0);
        assert_eq!(crowd_band_share(f32::NAN, 80.0, 10, 3), 0);
    }

    /// Joint rows: joint 0 lifted by `lift`, joint 1 turned by `angle` about Z at 1 m.
    fn rows(angle: f32, lift: f32) -> [[f32; 12]; 2] {
        let (s, c) = (angle.sin(), angle.cos());
        // Rotation about Z through (0, 1, 0): p' = R (p - pivot) + pivot.
        [
            [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, lift, 0.0, 0.0, 1.0, 0.0],
            [c, -s, 0.0, s, s, c, 0.0, 1.0 - c + lift, 0.0, 0.0, 1.0, 0.0],
        ]
    }

    /// CHAR-45: once the last fading body is despawned nothing is uploaded, and an impostor that
    /// becomes a body in the middle of a fade has no motion from its plain clip.
    #[test]
    fn fades_leave_nothing_behind() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let mut r =
            euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default()).unwrap();
        let crowds = crate::CharacterFeature::new().crowds();
        let atlas = crowds.add_atlas(&device, atlas()).unwrap();
        let mesh = crowds
            .add_mesh(&device, r.scene_mut(), &tube(), atlas)
            .unwrap();
        let material = r
            .scene_mut()
            .add_material(euc_renderer::MaterialParams::default());
        let id = crowds
            .spawn(
                r.scene_mut(),
                CrowdDesc::new(mesh, material, WorldPos::ORIGIN),
            )
            .unwrap();
        let (swing, lift) = (crowds.clip(mesh, 11), crowds.clip(mesh, 22));
        crowds.set_frame(id, lift, 0.6).unwrap();
        let fade = CrowdFadeFrom {
            clip: swing,
            phase: 0.2,
            weight: 0.5,
        };
        crowds.set_fade_from(id, Some(fade)).unwrap();
        // The first and frame-count words of this frame and last frame, and the uploads.
        let prepare = |form: CrowdForm, scene: &GpuScene| {
            let mut state = crowds.lock();
            if let Some(m) = state.members.get_mut(&id.0) {
                m.form = form;
            }
            state.prepare(&device, scene, &[], &[], 0);
            let word = |k: usize| -> Option<[u8; 4]> {
                state.words.get(k * 4..k * 4 + 4)?.try_into().ok()
            };
            let clips = [word(1), word(4)].map(|w| w.map(u32::from_le_bytes));
            let uploads = state.fade_uploads().count();
            (clips, uploads)
        };
        assert_eq!(
            prepare(CrowdForm::Impostor, r.scene()),
            ([None, None], 0),
            "an impostor's fade takes no row"
        );
        let ([now, last], uploads) = prepare(CrowdForm::Body, r.scene());
        assert_eq!((last, uploads), (now, 1), "no motion on its first frame");
        let ([now, last], uploads) = prepare(CrowdForm::Body, r.scene());
        assert_ne!(last, now, "then it reads the other half");
        assert_eq!(uploads, 1);
        crowds.despawn(r.scene_mut(), id);
        for _ in 0..2 {
            assert_eq!(prepare(CrowdForm::Body, r.scene()), ([None, None], 0));
        }
    }

    /// A 2 m tube of eight sides: the lower half on joint 0, the upper on joint 1, the middle
    /// ring shared, one ring whose weights do not sum to one.
    fn tube() -> MeshData {
        let mut mesh = MeshData::default();
        let rings: [(f32, [u16; 4], [f32; 4]); 5] = [
            (0.0, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
            (0.5, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
            (1.0, [0, 1, 0, 0], [0.5, 0.5, 0.0, 0.0]),
            (1.4, [0, 1, 0, 0], [0.1, 0.3, 0.0, 0.0]),
            (2.0, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        ];
        for (y, joints, weights) in rings {
            for k in 0..8 {
                let a = std::f32::consts::TAU * k as f32 / 8.0;
                mesh.positions.push([0.2 * a.cos(), y, 0.2 * a.sin()]);
                mesh.uvs.push([k as f32 / 8.0, y * 0.5]);
                mesh.joints.push(joints);
                mesh.weights.push(weights);
            }
        }
        for ring in 0..rings.len() as u32 - 1 {
            for k in 0..8 {
                let a = ring * 8 + k;
                let b = ring * 8 + (k + 1) % 8;
                mesh.indices.extend([a, a + 8, b, b, a + 8, b + 8]);
            }
        }
        mesh.normals = mesh.computed_normals();
        mesh.tangents = vec![[1.0, 0.0, 0.0, -1.0]; mesh.positions.len()];
        // One submesh over every index.
        #[allow(clippy::single_range_in_vec_init)]
        {
            mesh.submeshes = vec![0..mesh.indices.len() as u32];
        }
        mesh
    }

    fn atlas() -> AnimTexture {
        let mut atlas = AnimTexture::new(2, 30.0).unwrap();
        let swing: Vec<[f32; 12]> = (0..8)
            .flat_map(|f| rows(0.7 * (std::f32::consts::TAU * f as f32 / 8.0).sin(), 0.0))
            .collect();
        atlas.add_clip(11, 8.0 / 30.0, 8, &swing).unwrap();
        let lift: Vec<[f32; 12]> = (0..5)
            .flat_map(|f| rows(0.2, 0.3 * (std::f32::consts::TAU * f as f32 / 5.0).sin()))
            .collect();
        atlas.add_clip(22, 5.0 / 30.0, 5, &lift).unwrap();
        atlas
    }

    #[test]
    fn posed_meshes_follow_the_twin() {
        let mesh = tube();
        let atlas = atlas();
        let spheres = clip_spheres(&atlas, &mesh);
        let swing = atlas.clip(11);
        let lift = atlas.clip(22);
        for (clip, phase) in [(swing, 0.3), (lift, 0.75), (swing, 0.9)] {
            let posed = crowd_posed_mesh(&mesh, &atlas, clip, phase).unwrap();
            let mut palette = Vec::new();
            atlas.sample_rows(clip, phase, &mut palette);
            let (center, radius) = spheres[clip.map_or(0, |c| usize::from(c.0) + 1)];
            for v in 0..mesh.positions.len() {
                let p = mesh.positions[v];
                let want = skin_point(
                    &palette,
                    mesh.joints[v],
                    mesh.weights[v],
                    Vec3::new(p[0], p[1], p[2]),
                );
                let got = posed.positions[v];
                assert_eq!(got, [want.x, want.y, want.z], "vertex {v}");
                let q = Vec3::new(got[0], got[1], got[2]);
                assert!(
                    (q - center).length() <= radius,
                    "vertex {v} leaves its clip sphere"
                );
                let n = posed.normals[v];
                let t = posed.tangents[v];
                assert!((Vec3::new(n[0], n[1], n[2]).length() - 1.0).abs() < 1e-5);
                assert!((Vec3::new(t[0], t[1], t[2]).length() - 1.0).abs() < 1e-5);
                assert_eq!(t[3], -1.0);
            }
            assert!(posed.joints.is_empty() && posed.weights.is_empty());
            assert_eq!(posed.uvs, mesh.uvs);
            assert_eq!(posed.indices, mesh.indices);
            assert_eq!(posed.submeshes, mesh.submeshes);
        }
        // The upper end swings: the posed mesh is not the bind pose.
        let posed = crowd_posed_mesh(&mesh, &atlas, swing, 0.25).unwrap();
        assert_ne!(posed.positions, mesh.positions);

        let mut unskinned = mesh.clone();
        unskinned.joints.clear();
        unskinned.weights.clear();
        assert!(matches!(
            crowd_posed_mesh(&unskinned, &atlas, swing, 0.0),
            Err(CharacterError::NotSkinned)
        ));
        let mut past = mesh.clone();
        past.joints[3] = [2, 0, 0, 0];
        assert!(matches!(
            crowd_posed_mesh(&past, &atlas, swing, 0.0),
            Err(CharacterError::CrowdJoints { mesh: 2, atlas: 2 })
        ));
        // A phase that is not a number reads as 0, and a clip past the atlas as the bind row.
        assert!(crowd_posed_mesh(&mesh, &atlas, swing, f32::NAN).is_ok());
        assert!(crowd_posed_mesh(&mesh, &atlas, Some(CrowdClip(9)), 0.5).is_ok());
    }

    #[test]
    fn fade_reserve_fits_the_texture_limit() {
        assert_eq!(MAX_ANIMTEX_DIM, 8192);
        assert_eq!(2 * fade_half_rows(100), 64);
        assert_eq!(fade_half_rows(100), CROWD_CLIP_FADE_ROWS);
        assert_eq!(2 * fade_half_rows(8186), 6);
        assert_eq!(fade_half_rows(8192), 0);
        assert_eq!(fade_half_rows(9000), 0);
        // Growing (CHAR-45): the next power of two that holds them all, never past the texture
        // limit and never smaller.
        assert_eq!(grown_fade_half_rows(100, 32, 32), 32);
        assert_eq!(grown_fade_half_rows(100, 32, 33), 64);
        assert_eq!(grown_fade_half_rows(100, 32, 200), 256);
        assert_eq!(grown_fade_half_rows(100, 256, 5), 256);
        assert_eq!(grown_fade_half_rows(7892, 32, 200), 150);
        assert_eq!(grown_fade_half_rows(8186, 3, 4), 3);
        assert_eq!(grown_fade_half_rows(8192, 0, 4), 0);
    }

    #[test]
    fn fade_spheres_hold_both_clips() {
        let spheres = clip_spheres(&atlas(), &tube());
        let mut pairs: Vec<((Vec3, f32), (Vec3, f32))> = Vec::new();
        for &a in &spheres {
            for &b in &spheres {
                pairs.push((a, b));
            }
        }
        // And apart, nested and equal.
        let far = (Vec3::new(3.0, 1.0, -2.0), 0.4);
        let inside = (spheres[0].0, spheres[0].1 * 0.25);
        pairs.extend([(spheres[0], far), (far, spheres[0]), (spheres[0], inside)]);
        pairs.push((inside, spheres[0]));
        for (a, b) in pairs {
            let (c, r) = enclosing_sphere(a, b);
            for s in [a, b] {
                assert!(
                    (s.0 - c).length() + s.1 <= r + 1e-5,
                    "{s:?} leaves {c:?} r {r} (pair {a:?} {b:?})"
                );
            }
            assert!(r <= ((b.0 - a.0).length() + a.1 + b.1) * 0.5 + 1e-5 || r == a.1.max(b.1));
        }
    }
}
