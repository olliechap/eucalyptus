//! [`CharacterFeature`]: compute skinning of characters into a deformed vertex buffer, and their
//! draw into the renderer's G-buffer with the standard material.
//!
//! A character is a GPU scene instance whose geometry is a skinned mesh and whose joint palette
//! is the scene's ([`euc_renderer::GpuScene::set_skin`]). The instance carries
//! [`FLAG_HIDDEN`], so the renderer's own vertex-skinned bin skips it and this feature draws it
//! instead:
//!
//! 1. Geometry's `geo.skin` (compute, once per frame, at [`InsertionPoint::PreDepth`]): every
//!    character's vertices skinned from the mesh pool by the current and last frame's palettes
//!    into geometry's shared buffer ([`DEFORMED`], [`euc_geometry::SKINNED`]): position, normal,
//!    uv and the previous position, [`DEFORMED_STRIDE`] bytes per vertex, by linear blending or
//!    dual quaternions (`geo.skinning_method`). Character rendering has no skinning of its own.
//! 2. `char.gbuffer` (raster, every main, capture and editor view, at
//!    [`InsertionPoint::VisibilityBuffer`]): draws the deformed vertices into the G-buffer the
//!    deferred feature cleared, with the renderer's `fs_gbuffer`, so the instance's material,
//!    motion vectors and debug ids work as for any other mesh. A part whose material is two-sided
//!    is drawn by `char.gbuffer.two_sided`, the same without culling. A character with a skin
//!    profile ([`Characters::set_skin`]) also writes the skin model's word (id
//!    [`crate::SKIN_MODEL_ID`], its family) and its mesh's per-vertex curvature into the
//!    metallic slot ([`crate::skin`]); the feature puts the skin table in the graph as
//!    [`crate::SKIN_LUT`] for lighting. A character with a normal map
//!    ([`Characters::set_normal_map`], [`crate::normal_map`]) has its normal turned by the map
//!    through the skinned tangent frame. A character faded with
//!    [`Characters::set_fade`] loses that share of its pixels to a screen-door dither that moves
//!    every frame, which temporal anti-aliasing blends into a fade.
//! 3. `char.shadow_depth` (raster, shadow views): depth of characters that cast shadows. A fade
//!    does not reach the shadow.
//! 4. Lighting's own shadow maps (CHAR-21): [`CharacterFeature::casters`] is a geometry
//!    `MapCasters` hook lighting records the same casters with, in every cascade and local map
//!    (see the `casters` module).
//!
//! Each view draws only the characters whose posed bounding sphere touches its frustum (see
//! [`Characters::drawn`]). Before the skinning pass, a character whose sphere touches no view's
//! frustum (a shadow view's counts when it casts shadows) is left out of `geo.skin` that frame
//! ([`Skinning::set_skipped`]); a view draws only characters skinned that frame. Each frame
//! also picks every character's LOD from the main view ([`CharacterLodChain`]). Geometry keeps the sphere ([`euc_geometry::posed_sphere`]): every
//! joint moves the mesh's bind sphere, and the skinned mesh lies inside the sphere around all of
//! the moved ones.
//!
//! The feature's declared uses put its draws after the deferred feature's G-buffer clear in
//! any add order.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_ecs::{Entity, QueryState, Without, World};
use euc_geometry::{MapCasters, MorphTargets, SkinSource, Skinning, SkinningMethod};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{drawn_snaps, drawn_transform, WorldTransform};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::{create_pipeline, gbuffer_uses, model_word, GBUFFER_MODEL_WGSL};
use euc_renderer::shaders::{
    FORWARD_FOG_WGSL, FORWARD_LIGHT_WGSL, GBUFFER_WGSL, SCENE_WGSL, TRANSLUCENT_WGSL, VIEW_WGSL,
};
use euc_renderer::{
    translucent_layout_desc, BufferRead, BuildContext, ForwardFogReads, ForwardLightReads,
    GpuScene, InsertionPoint, InstanceDesc, InstanceId, InstanceOverrides, Mat4, Mat4Ext,
    MaterialId, MeshData, PassBuilder, PassContext, PassKind, PrepareContext, RenderError,
    RenderFeature, RenderGraph, RenderWorld, ResourceUse, SortView, TextureRead, TranslucentItem,
    TranslucentLayer, TranslucentRecorder, TranslucentSetup, UseKind, View, ViewId, ViewKind,
    FLAG_CAST_SHADOW, FLAG_HIDDEN, FLAG_NEAR_FADE, FLAG_SIGHT_FADE, FLAG_USER_ALL, GBUFFER_ALBEDO,
    GBUFFER_DEPTH, GBUFFER_EMISSIVE, GBUFFER_IDS, GBUFFER_MOTION, GBUFFER_NORMAL,
    MATERIAL_FLAG_TWO_SIDED, SCENE_HDR, SHADOW_CONSTANT_BIAS, SHADOW_DEPTH, SHADOW_SLOPE_BIAS,
    TRANSLUCENT_QUEUE,
};
use euc_rhi::{
    AddressMode, BindGroupEntry, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, BlendMode, Buffer, BufferDesc, BufferUsage, ColorTarget,
    CullMode, DepthState, Device, Format, GraphicsPipelineDesc, IndexFormat, LoadOp, PipelineDesc,
    PipelineHandle, RasterState, Sampler, SamplerDesc, SamplerKind, ShaderStages, StoreOp, Texture,
    TextureAspect, TextureDesc, TextureRegion, TextureState, TextureUsage, VertexAttribute,
    VertexBufferLayout, VertexFormat, VertexStepMode,
};

use crate::blob::{
    self, BlobShadow, BlobShadowStats, BlobShadows, BlobSource, BLOB_APPLY_PASS, BLOB_APPLY_WGSL,
    BLOB_MASK, BLOB_MASK_PASS, BLOB_RECORD_BYTES, BLOB_WGSL, DEFAULT_BLOB_DISTANCE_M,
};
use crate::casters::{
    self, CharacterCasters, CrowdMapFrame, MapDraw, MapFrame, MapPipelines, MapShared, Planes,
};
use crate::components::{
    CharacterBlobShadow, CharacterMorphWeights, CharacterParts, CharacterPose, CharacterSkin,
    CrowdCharacter, CrowdClipFade, CrowdFrame, SkinnedCharacter,
};
use crate::crowd::{
    crowd_curvature_layout, crowd_cut_wgsl, crowd_skin_model_cut_wgsl, crowd_skin_model_wgsl,
    crowd_vertex_layout, crowd_wgsl, CrowdDesc, CrowdFadeFrom, CrowdId, CrowdLook, CrowdMeshId,
    Crowds, CROWD_CUT_RECORD, CROWD_PASS, CROWD_SHADOW_PASS, CROWD_WORDS,
};
use crate::eye::{EyeProfile, EYE_MODEL_ID, EYE_SURFACE_WGSL, IRIS_DEPTH_MAX_MM};
use crate::lod::{screen_distance, CharacterLod, CharacterLodChain, CharacterTier};
use crate::lut::{valid_path, LutJobs, DEFAULT_SLOT};
use crate::normal_map::{CharacterNormalMap, NORMAL_MAP_WGSL};
use crate::part_maps::{group3_entries, part_map_layout_entries, part_maps_wgsl, PartMaps};
use crate::parts::{part_domain, PartCoverage, PartDomain, COVERAGE_WGSL, TRANSLUCENT_PART_WGSL};
use crate::sheen::{ClothSheen, CLOTH_MODEL_ID};
use crate::skin::{
    skin_param, vertex_curvature, SKIN_CURVATURE_MAX_INV_M, SKIN_LUT, SKIN_LUT_FAMILIES,
    SKIN_LUT_SIZE, SKIN_MODEL_ID,
};
use crate::teeth::{TeethProfile, TEETH_MODEL_ID};
use crate::CharacterError;
use crate::SkinProfile;
use euc_geometry::PassTimings;

// Garments (CHAR-11): a child module, so it reads the state below.
#[path = "cloth.rs"]
pub(crate) mod cloth;

/// The deformed vertex buffer's graph name: geometry's skinned buffer.
pub const DEFORMED: &str = euc_geometry::SKINNED;
/// Bytes per deformed vertex: position, normal, uv, previous position, padding, tangent.
pub const DEFORMED_STRIDE: u64 = euc_geometry::SKINNED_STRIDE;
const GBUFFER_PASS: &str = "char.gbuffer";
/// The translucency queue's name for translucent parts (CHAR-20).
const TRANSLUCENT_SOURCE: &str = "char.translucent";

/// Words per draw in the visible list.
const DRAW_WORDS: usize = 9;
/// The instance flags [`Characters::set_fade_flags`] and [`Crowds::set_fade_flags`] set.
pub(crate) const FADES: u32 = FLAG_NEAR_FADE | FLAG_SIGHT_FADE;
/// Bit of a draw's model word that turns on the profile debug view's colours.
const PROFILE_DEBUG_BIT: u32 = 1 << 16;

/// Draws deformed vertices with the renderer's G-buffer output. Each draw has
/// [`DRAW_WORDS`] words in the visible list: the character's scene slot, as for the renderer's
/// own draws; its fade as `f32` bits; its model word (0 for the standard model) with
/// [`PROFILE_DEBUG_BIT`]; the offset from its vertex index to its mesh's curvature in
/// `char_curvature`, as `i32` bits (skin); an eye's two words
/// ([`EyeProfile::draw_words`]), or a fabric's sheen amount as `f32` bits in the first
/// ([`crate::sheen`]), 0 otherwise; and its normal map's two words
/// ([`CharacterNormalMap::draw_words`]), 0 without one; and an alpha-cut part's cutoff as `f32`
/// bits ([`crate::parts`]), 0 for every other draw.
const DRAW_WGSL: &str = r#"
@group(2) @binding(1) var<storage, read> char_curvature: array<f32>;

const SKIN_CURVATURE_MAX_INV_M: f32 = {SKIN_CURVATURE_MAX_INV_M};
const PROFILE_DEBUG_BIT: u32 = {PROFILE_DEBUG_BIT}u;
const EYE_IOR: f32 = {EYE_IOR};
const EYE_DEPTH_MAX_M: f32 = {EYE_DEPTH_MAX_M};

struct CharOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) cur_clip: vec4<f32>,
    @location(3) prev_clip: vec4<f32>,
    @location(4) @interpolate(flat) ids: vec2<u32>,
    @location(5) @interpolate(flat) fade: f32,
    @location(6) @interpolate(flat) word: u32,
    @location(7) curvature: f32,
    @location(8) world: vec3<f32>,
    @location(9) @interpolate(flat) eye: vec2<u32>,
    @location(10) tangent: vec4<f32>,
    @location(11) @interpolate(flat) normal_map: vec2<u32>,
    @location(12) @interpolate(flat) cutoff: f32,
};

@vertex
fn vs_deformed(
    @builtin(instance_index) instance: u32,
    @builtin(vertex_index) vertex: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) previous: vec3<f32>,
    @location(4) tangent: vec4<f32>,
) -> CharOut {
    let base = {DRAW_WORDS}u * instance;
    let entry = visible[base];
    let slot = entry & SLOT_MASK;
    let word = visible[base + 2u];
    var curvature = 0.0;
    if ((word & 15u) == {SKIN_MODEL_ID}u) {
        let k = i32(vertex) + bitcast<i32>(visible[base + 3u]);
        curvature = char_curvature[min(u32(max(k, 0)), arrayLength(&char_curvature) - 1u)];
    }
    let world = instance_point(slot, position);
    let v = finish(entry, world, prev_instance_point(slot, previous), instance_normal(slot, normal), uv);
    let eye = vec2<u32>(visible[base + 4u], visible[base + 5u]);
    let normal_map = vec2<u32>(visible[base + 6u], visible[base + 7u]);
    let cutoff = bitcast<f32>(visible[base + 8u]);
    return CharOut(v.clip, v.normal, v.uv, v.cur_clip, v.prev_clip, v.ids, bitcast<f32>(visible[base + 1u]), word, curvature, world, eye, instance_tangent(slot, tangent), normal_map, cutoff);
}

// An alpha-cut part's shadow depth (CHAR-20): pixels below the cutoff cast nothing.
@fragment
fn fs_char_cut_depth(in: CharOut) {
    let coverage = textureSample(char_coverage_tex, char_normal_sampler, in.uv).a;
    if (char_opacity(in.ids.x, coverage, 0.0) < in.cutoff) {
        discard;
    }
}

// Unit vector from `world` to the camera; the view's forward axis for orthographic views.
fn eye_v(world: vec3<f32>) -> vec3<f32> {
    if (u_view.camera_pos.w == 0.0) {
        return normalize(vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z));
    }
    return normalize(u_view.camera_pos.xyz - world);
}


// The profile debug view's colour of a skin family: `PROFILE_PALETTE`.
fn family_color(family: u32) -> vec3<f32> {
    var palette = array<vec3<f32>, 16>({PROFILE_PALETTE});
    return palette[min(family, 15u)];
}

// Interleaved gradient noise in [0, 1) at a pixel, moved every frame.
fn fade_noise(pixel: vec2<f32>) -> f32 {
    let p = floor(pixel) + 5.588238 * (u_view.params.w % 64.0);
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_character(in: CharOut, @builtin(front_facing) front: bool) -> GBufferOut {
    // The eye's iris parallax needs the surface's derivatives, taken before any branch.
    let dp1 = dpdx(in.world);
    let dp2 = dpdy(in.world);
    let duv1 = dpdx(in.uv);
    let duv2 = dpdy(in.uv);
    // The normal map is sampled before any branch too: its mip comes from the UV derivatives.
    let map_texel = textureSample(char_normal_tex, char_normal_sampler, in.uv).rgb;
    let coverage = textureSample(char_coverage_tex, char_normal_sampler, in.uv).a;
    // The part's colour, metal-rough and emissive maps (CHAR-39), before any branch too.
    let part_texels = char_part_texels(in.uv);
    let map_strength = bitcast<f32>(in.normal_map.x);
    if (in.fade > 0.0 && fade_noise(in.clip.xy) < in.fade) {
        discard;
    }
    // A crowd body in its cross-fade band (CHAR-28) keeps the pixels its impostor drops; every
    // other draw has a share of 0.
    if (mesh_faded_out(in.clip.xy, in.ids.y >> 8u)) {
        discard;
    }
    // Close to the camera, or in the way of what it follows (REND-59).
    if (view_fades() && view_faded_out(in.clip, instance_flags(in.ids.x))) {
        discard;
    }
    // An alpha-cut part (CHAR-20) drops what is below its cutoff; every other draw has 0.
    if (in.cutoff > 0.0 && char_opacity(in.ids.x, coverage, 0.0) < in.cutoff) {
        discard;
    }
    // A strength of 0 is no map: the interpolated normal goes on exactly as without one.
    var normal = in.normal;
    if (map_strength > 0.0) {
        let tn = char_unpack_normal(map_texel, map_strength, (in.normal_map.y & 1u) != 0u);
        normal = char_perturb_normal(normalize(in.normal), in.tangent, tn, dp1, dp2, duv1, duv2);
    }
    var out = gbuffer_out(VsOut(in.clip, normal, in.uv, in.cur_clip, in.prev_clip, in.ids), front);
    // A part without maps keeps the exact texel: each map applies only when its bit is set.
    out = char_part_maps_gbuffer(out, part_texels, in.normal_map.y, in.ids.x);
    let id = in.word & 15u;
    if (id != 0u) {
        out.emissive.a = gb_model_word(id, (in.word >> 4u) & 127u);
    }
    if (id == {SKIN_MODEL_ID}u) {
        out.normal_material.w = clamp(in.curvature / SKIN_CURVATURE_MAX_INV_M, 0.0, 1.0);
    } else if (id == {EYE_MODEL_ID}u) {
        var n = normalize(normal);
        if (!front) {
            n = -n;
        }
        let eye = eye_surface(in.uv, n, eye_v(in.world), dp1, dp2, duv1, duv2, out.albedo.rgb, in.eye.x, in.eye.y);
        out.albedo = vec4<f32>(eye.albedo, out.albedo.a);
        out.normal_material.w = eye.mask;
    } else if (id == {CLOTH_MODEL_ID}u) {
        // After the part maps, so a metal map cannot reach a fabric.
        out.normal_material.w = bitcast<f32>(in.eye.x);
    }
    // r.char.debug_view profile: the family decoded from the word written above.
    if ((in.word & PROFILE_DEBUG_BIT) != 0u) {
        var c = vec3<f32>(0.5);
        if (gb_model_id(out.emissive) == {SKIN_MODEL_ID}u) {
            c = family_color(gb_model_param(out.emissive) & 15u);
        }
        out.albedo = vec4<f32>(c, out.albedo.a);
    }
    return out;
}
"#;

/// [`DRAW_WGSL`] with its constants filled in.
fn draw_wgsl() -> String {
    DRAW_WGSL
        .replace(
            "{SKIN_CURVATURE_MAX_INV_M}",
            &format!("{SKIN_CURVATURE_MAX_INV_M:?}"),
        )
        .replace("{PROFILE_DEBUG_BIT}", &PROFILE_DEBUG_BIT.to_string())
        .replace("{DRAW_WORDS}", &DRAW_WORDS.to_string())
        .replace("{SKIN_MODEL_ID}", &SKIN_MODEL_ID.to_string())
        .replace("{EYE_MODEL_ID}", &EYE_MODEL_ID.to_string())
        .replace("{CLOTH_MODEL_ID}", &CLOTH_MODEL_ID.to_string())
        .replace("{EYE_IOR}", &format!("{:?}", crate::eye::CORNEA_IOR))
        .replace(
            "{EYE_DEPTH_MAX_M}",
            &format!("{:?}", IRIS_DEPTH_MAX_MM * 1e-3),
        )
        .replace(
            "{PROFILE_PALETTE}",
            &PROFILE_PALETTE
                .iter()
                .map(|[r, g, b]| format!("vec3<f32>({r:?}, {g:?}, {b:?})"))
                .collect::<Vec<_>>()
                .join(", "),
        )
}

/// The linear albedo `r.char.debug_view` `profile` gives each skin family: sixteen colours far
/// apart from each other and from the neutral grey (0.5) of characters without skin.
/// Trubetskoy's distinct colours, converted from sRGB to linear so they look as he chose them
/// once lit and encoded; read as linear, the pale ones washed out to near white.
pub const PROFILE_PALETTE: [[f32; 3]; 16] = [
    [0.7914, 0.0097, 0.0703],
    [0.0451, 0.4566, 0.0703],
    [1.0, 0.7523, 0.0097],
    [0.0562, 0.1246, 0.6866],
    [0.9136, 0.2234, 0.0307],
    [0.2836, 0.013, 0.4566],
    [0.0615, 0.871, 0.871],
    [0.871, 0.0319, 0.7914],
    [0.5025, 0.9222, 0.0037],
    [0.9551, 0.5148, 0.6577],
    [0.0, 0.2159, 0.2159],
    [0.7162, 0.5148, 1.0],
    [0.3232, 0.1246, 0.0176],
    [1.0, 0.9551, 0.5771],
    [0.2159, 0.0, 0.0],
    [0.0, 0.0, 0.2159],
];

/// A mesh characters are made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CharacterMeshId(pub u32);

/// A character. Stale ids are refused with [`CharacterError::UnknownCharacter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CharacterId(pub u32);

/// What to spawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterDesc {
    pub mesh: CharacterMeshId,
    /// A standard material from the GPU scene, such as one made from
    /// [`crate::SkinProfile::standard_material`].
    pub material: MaterialId,
    pub position: WorldPos,
    pub rotation: Quat,
    pub scale: Vec3,
    pub cast_shadow: bool,
    /// The game's own flags ([`euc_renderer::FLAG_USER_0`] to `FLAG_USER_2`), or 0. Other bits
    /// are ignored.
    pub user_flags: u32,
}

impl CharacterDesc {
    /// An unrotated, unscaled character that casts shadows.
    pub fn new(mesh: CharacterMeshId, material: MaterialId, position: WorldPos) -> Self {
        Self {
            mesh,
            material,
            position,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            cast_shadow: true,
            user_flags: 0,
        }
    }
}

pub use euc_geometry::SkinnedVertex;

/// Counters of the last prepared frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CharacterStats {
    /// Characters skinned and drawn.
    pub characters: u32,
    pub skinned_vertices: u32,
    /// Characters no view saw, so not skinned.
    pub unseen: u32,
    /// Seen characters at each LOD, by [`CharacterLod::index`].
    pub lods: [u32; 4],
}

#[derive(Clone, Debug)]
struct MeshEntry {
    source: SkinSource,
    /// Blendshapes every character of the mesh gets (CHAR-04).
    morphs: Option<Arc<MorphTargets>>,
    /// Each part's `(first_index, index_count)` in the pool ([`MeshData::submeshes`]); one
    /// part, the whole mesh, without submeshes.
    parts: Vec<(u32, u32)>,
    geometry: euc_renderer::GeometryId,
    /// The mesh's skinning method; `None` follows `geo.skinning_method`.
    method: Option<SkinningMethod>,
    /// Each vertex's bind-pose curvature in 1/m, for skin ([`vertex_curvature`]).
    curvature: Arc<Vec<f32>>,
    /// What its characters draw at the coarser LODs ([`Characters::set_mesh_lods`]).
    lods: Option<Arc<CharacterLods>>,
}

/// A lighter mesh for a character's coarser LODs. It is skinned by the same skeleton: its joint
/// numbers mean the same joints as the character's own mesh's.
#[derive(Clone, Debug, PartialEq)]
pub struct CharacterLodMesh {
    pub mesh: CharacterMeshId,
    /// For each of its submeshes, the part of the character's own mesh whose material, coverage
    /// and profiles it draws with. Empty when they are in the same order, which a mesh with
    /// fewer submeshes (its last parts dropped) may be.
    pub parts: Vec<u32>,
}

impl From<CharacterMeshId> for CharacterLodMesh {
    fn from(mesh: CharacterMeshId) -> Self {
        Self {
            mesh,
            parts: Vec::new(),
        }
    }
}

/// What a mesh's characters draw at the LODs below hero ([`Characters::set_mesh_lods`]). A
/// missing mesh is the next finer one, so either may be left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharacterLods {
    /// At [`CharacterLod::Near`].
    pub near: Option<CharacterLodMesh>,
    /// At [`CharacterLod::Crowd`], and at [`CharacterLod::Impostor`].
    pub crowd: Option<CharacterLodMesh>,
}

#[derive(Clone, Copy, Debug)]
struct CharacterEntry {
    instance: InstanceId,
    mesh: CharacterMeshId,
    cast_shadow: bool,
    /// 0 solid to 1 gone.
    fade: f32,
    tier: CharacterTier,
    /// From the last prepared frame.
    lod: CharacterLod,
    /// Whether a view saw it in the last prepared frame.
    seen: bool,
    /// Its skin profile; `None` draws it with the standard model.
    skin: Option<SkinProfile>,
    /// Its eye profile, when it is an eye (and has no skin).
    eye: Option<EyeProfile>,
    /// Its teeth profile, when it is teeth (and has no skin or eye).
    teeth: Option<TeethProfile>,
    /// Its normal map (CHAR-16).
    normal_map: Option<CharacterNormalMap>,
    /// Its soft round shadow (CHAR-37).
    blob: Option<BlobShadow>,
    /// What the last frame picked at [`Self::lod`]; `None` before its first.
    last_lod: Option<CharacterLod>,
    /// How much of its garment is the simulation's this frame ([`CharacterLodChain::cloth_share`]).
    cloth_share: f32,
    /// Index of the mesh it is drawn from; `None` until a frame that sees it picks a LOD, when
    /// its mesh has more than one to pick from.
    drawn: Option<usize>,
}

/// A skin family whose live characters disagree on the mean free path
/// ([`Characters::skin_family_conflicts`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SkinFamilyConflict {
    pub family: u8,
    /// The path the family's table layer is made from: the last one set.
    pub layer_path_mm: [f32; 3],
    /// Every path its live characters have.
    pub paths_mm: Vec<[f32; 3]>,
}

/// The mean free path of families no profile set.
fn default_mean_free_path() -> [f32; 3] {
    SkinProfile::with_albedo([1.0; 3]).mean_free_path_mm
}

#[derive(Default)]
struct State {
    meshes: Vec<MeshEntry>,
    characters: BTreeMap<u32, CharacterEntry>,
    next_id: u32,
    skinning: Skinning,
    stats: CharacterStats,
    /// Characters each view drew last frame, after culling.
    drawn: BTreeMap<ViewId, u32>,
    chain: CharacterLodChain,
    /// The mean free path each skin family's table layer is made from: the last profile set
    /// for the family. Unset families use [`SkinProfile::with_albedo`]'s.
    families: [Option<[f32; 3]>; SKIN_LUT_FAMILIES as usize],
    /// The table's layers, made off the render thread.
    lut: LutJobs,
    /// A mesh was added since the curvature buffer was last written.
    curvature_dirty: bool,
    /// The hidden scene instances that carry the materials of a character's parts after the
    /// first ([`Characters::set_part_materials`]), by character.
    parts: BTreeMap<u32, Vec<InstanceId>>,
    /// Each part's coverage ([`Characters::set_part_coverage`]), by character and part index.
    coverage: BTreeMap<(u32, u32), PartCoverage>,
    /// Each part's colour, metal-rough and emissive maps ([`Characters::set_part_maps`]).
    part_maps: BTreeMap<(u32, u32), PartMaps>,
    /// Each part's fabric ([`Characters::set_part_sheen`]); no entry has an amount of 0.
    sheen: BTreeMap<(u32, u32), ClothSheen>,
    /// Morph weights as set, one a target of the character's own mesh, by character.
    morph_weights: BTreeMap<u32, Vec<f32>>,
    /// Simulated garments (CHAR-11).
    cloth: cloth::ClothStore,
}

/// An ECS character's blob (CHAR-37): its `CharacterBlobShadow`, else its crowd mesh's, so a
/// promoted pedestrian keeps the blob it had as a crowd member.
fn ecs_blob(crowds: &Crowds, x: &ExtractedCharacter) -> Option<BlobShadow> {
    x.blob
        .or_else(|| x.crowd_mesh.and_then(|mesh| crowds.blob_shadow(mesh)))
}

impl State {
    fn mesh_at(&self, id: CharacterMeshId) -> Result<&MeshEntry, CharacterError> {
        self.meshes
            .get(id.0 as usize)
            .ok_or(CharacterError::UnknownMesh(id))
    }

    /// The mesh a character of mesh `own` draws at `lod`: its LOD's, else the next finer one.
    fn lod_mesh(&self, own: usize, lod: CharacterLod) -> usize {
        let Some(l) = &self.meshes[own].lods else {
            return own;
        };
        let near = l.near.as_ref();
        let mesh = match lod {
            CharacterLod::Hero => None,
            CharacterLod::Near => near,
            CharacterLod::Crowd | CharacterLod::Impostor => l.crowd.as_ref().or(near),
        };
        mesh.map_or(own, |m| m.mesh.0 as usize)
    }

    /// The part of mesh `own` that submesh `part` of `drawn`, one of its LODs, stands for.
    fn own_part(&self, own: usize, drawn: usize, part: usize) -> u32 {
        if own == drawn {
            return part as u32;
        }
        self.meshes[own]
            .lods
            .iter()
            .flat_map(|l| [&l.near, &l.crowd])
            .flatten()
            .find(|m| m.mesh.0 as usize == drawn)
            .and_then(|m| m.parts.get(part).copied())
            .unwrap_or(part as u32)
    }

    /// Character `id`'s weights for the targets of `mesh`, one of the LODs of its mesh `own`,
    /// matched by name. Empty for a mesh without targets.
    fn mapped_weights(&self, id: u32, own: usize, mesh: usize) -> Vec<f32> {
        let (Some(weights), Some(to)) = (
            self.morph_weights.get(&id),
            self.meshes[mesh].morphs.as_ref(),
        ) else {
            return Vec::new();
        };
        if own == mesh {
            return weights.clone();
        }
        let Some(from) = &self.meshes[own].morphs else {
            return Vec::new();
        };
        to.targets
            .iter()
            .map(|t| {
                let k = from.targets.iter().position(|f| f.name == t.name);
                k.and_then(|k| weights.get(k)).copied().unwrap_or(0.0)
            })
            .collect()
    }

    /// Points the skinning pass at `mesh`, which `entry` is drawn from now on.
    fn place(&self, id: u32, entry: &CharacterEntry, mesh: usize) -> Result<(), RenderError> {
        let drawn = &self.meshes[mesh];
        self.skinning.set_source(entry.instance, drawn.source);
        if let Some(morphs) = &drawn.morphs {
            self.skinning.set_shared_morphs(entry.instance, morphs)?;
            let weights = self.mapped_weights(id, entry.mesh.0 as usize, mesh);
            self.skinning.set_morph_weights(entry.instance, &weights)?;
            self.skinning.still_morphs(entry.instance);
        }
        Ok(())
    }
}

/// A `CrowdClipFade`'s fade for a member of `mesh`, its key found as the frame's is (ANIM-27).
fn fade_from(
    crowds: &Crowds,
    mesh: CrowdMeshId,
    fade: Option<CrowdClipFade>,
) -> Option<CrowdFadeFrom> {
    fade.map(|f| CrowdFadeFrom {
        clip: crowds.clip(mesh, f.clip_key),
        phase: f.phase,
        weight: f.weight,
    })
}

/// Sets `profile`'s family's mean free path and asks for its table layer and the default
/// slot's.
fn record_family(state: &mut State, profile: SkinProfile) {
    let family = usize::from(profile.family & 15);
    state.families[family] = Some(profile.mean_free_path_mm);
    state.lut.request(family, profile.mean_free_path_mm);
    state.lut.request(DEFAULT_SLOT, default_mean_free_path());
}

/// The handle game code uses to make and pose characters. Changes go straight into the GPU
/// scene, so they show in the next rendered frame. Clone it before adding the feature.
#[derive(Clone, Default)]
pub struct Characters(Arc<Mutex<State>>);

impl Characters {
    /// Characters skinned by `skinning`'s pass, so a [`euc_geometry::SkinningFeature`] and
    /// this crate's feature can share one dispatch. Add the [`CharacterFeature`] to the renderer
    /// first: when the other feature prepares the pass before it, garments are skinned.
    pub fn with_skinning(skinning: Skinning) -> Self {
        Self(Arc::new(Mutex::new(State {
            skinning,
            ..State::default()
        })))
    }

    /// The skinning pass these characters are skinned by.
    pub fn skinning(&self) -> Skinning {
        self.lock().skinning.clone()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Uploads a skinned mesh into the scene's mesh pool, where geometry's skinning pass reads
    /// its vertices, joints and weights.
    pub fn add_mesh(
        &self,
        device: &Device,
        scene: &mut GpuScene,
        mesh: &MeshData,
    ) -> Result<CharacterMeshId, CharacterError> {
        if !mesh.is_skinned() {
            return Err(CharacterError::NotSkinned);
        }
        let handle = scene.meshes_mut().upload(device, mesh)?;
        let geometry = scene.meshes_mut().single(handle)?;
        let range = scene
            .meshes()
            .range(handle)
            .ok_or_else(|| RenderError::UnknownHandle("character mesh".into()))?;
        let source = SkinSource::new(scene, handle, mesh)?;
        let mut state = self.lock();
        let parts = mesh
            .parts()
            .into_iter()
            .map(|p| (range.first_index + p.start, p.end - p.start))
            .collect();
        state.meshes.push(MeshEntry {
            source,
            parts,
            geometry,
            method: None,
            morphs: None,
            curvature: Arc::new(vertex_curvature(
                &mesh.positions,
                &mesh.normals,
                &mesh.indices,
            )),
            lods: None,
        });
        state.curvature_dirty = true;
        Ok(CharacterMeshId(state.meshes.len() as u32 - 1))
    }

    /// Gives `mesh` its morph targets (blendshapes, from the cook's `MorphTargetIr`), for its
    /// characters now and later; each starts at weight 0. An empty set takes them away. A mesh
    /// without morph targets costs nothing in the skinning pass.
    pub fn set_mesh_morphs(
        &self,
        mesh: CharacterMeshId,
        targets: MorphTargets,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let entry = state
            .meshes
            .get_mut(mesh.0 as usize)
            .ok_or(CharacterError::UnknownMesh(mesh))?;
        targets.check(entry.source.vertex_count)?;
        entry.morphs = (!targets.targets.is_empty()).then(|| Arc::new(targets));
        let morphs = entry.morphs.clone();
        let state = &mut *state;
        for (id, _) in state.characters.iter().filter(|(_, c)| c.mesh == mesh) {
            match &morphs {
                Some(m) => state.morph_weights.insert(*id, vec![0.0; m.targets.len()]),
                None => state.morph_weights.remove(id),
            };
        }
        let at = mesh.0 as usize;
        let shared = morphs.unwrap_or_default();
        let drawing = |c: &CharacterEntry| match c.drawn {
            Some(drawn) => drawn == at,
            None => c.mesh == mesh,
        };
        for (id, c) in state.characters.iter().filter(|(_, c)| drawing(c)) {
            state.skinning.set_shared_morphs(c.instance, &shared)?;
            if c.mesh != mesh && !shared.targets.is_empty() {
                let weights = state.mapped_weights(*id, c.mesh.0 as usize, at);
                state.skinning.set_morph_weights(c.instance, &weights)?;
            }
        }
        Ok(())
    }

    /// Sets a character's morph weights, one a target of its mesh in order (what animation's
    /// `AnimClip::sample_morph_weights` writes); the targets past the end
    /// go to 0. Fails for a mesh without morph targets or more weights than targets.
    pub fn set_morph_weights(
        &self,
        id: CharacterId,
        weights: &[f32],
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let entry = *state
            .characters
            .get(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        let Some(own) = state.morph_weights.get_mut(&id.0) else {
            return Err(
                RenderError::BadMesh("the character's mesh has no morph targets".into()).into(),
            );
        };
        if weights.len() > own.len() || weights.iter().any(|w| !w.is_finite()) {
            return Err(RenderError::BadMesh(format!(
                "{} morph weights for {} targets, or one not finite",
                weights.len(),
                own.len()
            ))
            .into());
        }
        own.fill(0.0);
        own[..weights.len()].copy_from_slice(weights);
        // The mesh it is drawn from has targets of its own, by the same names. One not placed
        // yet takes them when a frame places it.
        if let Some(drawn) = entry.drawn
            && state.meshes[drawn].morphs.is_some()
        {
            let mapped = state.mapped_weights(id.0, entry.mesh.0 as usize, drawn);
            state.skinning.set_morph_weights(entry.instance, &mapped)?;
        }
        Ok(())
    }

    /// A character's morph weights; `None` when its mesh has no morph targets.
    pub fn morph_weights(&self, id: CharacterId) -> Option<Vec<f32>> {
        self.lock().morph_weights.get(&id.0).cloned()
    }

    /// Gives `mesh`'s characters, now and later, a lighter mesh on the same skeleton for each LOD
    /// below hero ([`CharacterLodChain`] picks the LOD). The character keeps its instance,
    /// materials, tint, fade, pose and profiles through every LOD, and the change is no motion.
    /// Morph weights reach the targets of a LOD's mesh that have the same names.
    /// `CharacterLods::default()` goes back to one mesh.
    ///
    /// Call it before the characters spawn: one of a mesh with LODs takes room in the skinned
    /// vertex buffer only for the mesh it is drawn from.
    ///
    /// Refuses an unknown mesh, `mesh` as its own LOD, and a parts list that does not fit the
    /// LOD's submeshes or names a part `mesh` lacks.
    pub fn set_mesh_lods(
        &self,
        mesh: CharacterMeshId,
        lods: CharacterLods,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let own_parts = state.mesh_at(mesh)?.parts.len();
        let bad = |why: String| Err(CharacterError::InvalidLods(why));
        for lod in [&lods.near, &lods.crowd].into_iter().flatten() {
            let parts = state.mesh_at(lod.mesh)?.parts.len();
            if lod.mesh == mesh {
                return bad("a mesh is not its own LOD; leave it out".into());
            }
            let fits = if lod.parts.is_empty() {
                parts <= own_parts
            } else {
                lod.parts.len() == parts && lod.parts.iter().all(|p| (*p as usize) < own_parts)
            };
            if !fits {
                return bad(format!(
                    "mesh {} has {parts} submeshes and a list of {} parts for a character of \
                     {own_parts}",
                    lod.mesh.0,
                    lod.parts.len()
                ));
            }
        }
        // One mesh drawn at two LODs has one parts list.
        if let (Some(near), Some(crowd)) = (&lods.near, &lods.crowd)
            && near.mesh == crowd.mesh
            && near.parts != crowd.parts
        {
            return bad("one mesh is given two parts lists".into());
        }
        let any = lods != CharacterLods::default();
        let state = &mut *state;
        state.meshes[mesh.0 as usize].lods = any.then(|| Arc::new(lods));
        // The next frame places them again.
        for c in state.characters.values_mut().filter(|c| c.mesh == mesh) {
            c.drawn = None;
            state.skinning.release(c.instance);
        }
        Ok(())
    }

    /// What `mesh`'s characters draw at the coarser LODs, from [`Self::set_mesh_lods`].
    pub fn mesh_lods(&self, mesh: CharacterMeshId) -> Option<CharacterLods> {
        let state = self.lock();
        let lods = state.meshes.get(mesh.0 as usize)?.lods.as_ref()?;
        Some((**lods).clone())
    }

    /// The mesh the last prepared frame drew the character from. `None` before a frame has seen
    /// it, when its mesh has LODs.
    pub fn drawn_mesh(&self, id: CharacterId) -> Option<CharacterMeshId> {
        let drawn = self.lock().characters.get(&id.0)?.drawn?;
        Some(CharacterMeshId(drawn as u32))
    }

    /// Skins every character of `mesh`, now and later, with `method`: dual quaternions for a
    /// mesh whose wrists or forearms twist (no candy-wrapper collapse). `None`, the default,
    /// follows `geo.skinning_method`, which is linear blending unless changed.
    pub fn set_mesh_skinning(
        &self,
        mesh: CharacterMeshId,
        method: Option<SkinningMethod>,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        state
            .meshes
            .get_mut(mesh.0 as usize)
            .ok_or(CharacterError::UnknownMesh(mesh))?
            .method = method;
        let state = &*state;
        for entry in state.characters.values().filter(|c| c.mesh == mesh) {
            state.skinning.set_instance_method(entry.instance, method);
        }
        Ok(())
    }

    /// The method a mesh's characters are skinned with when set, else `None`.
    pub fn mesh_skinning(&self, mesh: CharacterMeshId) -> Option<SkinningMethod> {
        self.lock().meshes.get(mesh.0 as usize)?.method
    }

    /// The method a character is skinned with: its mesh's, else `geo.skinning_method`'s.
    pub fn skinning_method(&self, id: CharacterId) -> Option<SkinningMethod> {
        let state = self.lock();
        let entry = state.characters.get(&id.0)?;
        state.skinning.instance_method(entry.instance)
    }

    /// Spawns a character in its bind pose (identity joints).
    pub fn spawn(
        &self,
        scene: &mut GpuScene,
        desc: CharacterDesc,
    ) -> Result<CharacterId, CharacterError> {
        let mut state = self.lock();
        let mesh = state
            .meshes
            .get(desc.mesh.0 as usize)
            .ok_or(CharacterError::UnknownMesh(desc.mesh))?
            .clone();
        let flags = FLAG_HIDDEN
            | (desc.user_flags & FLAG_USER_ALL)
            | if desc.cast_shadow {
                FLAG_CAST_SHADOW
            } else {
                0
            };
        let instance = scene.spawn(InstanceDesc {
            position: desc.position,
            rotation: desc.rotation,
            scale: desc.scale,
            geometry: mesh.geometry,
            material: desc.material,
            flags,
        })?;
        // Joints for whichever of its LODs names the most.
        let joints = mesh
            .lods
            .iter()
            .flat_map(|l| [&l.near, &l.crowd])
            .flatten()
            .map(|m| state.meshes[m.mesh.0 as usize].source.joints)
            .fold(mesh.source.joints, u32::max);
        scene.set_skin(instance, &vec![Mat4::IDENTITY; joints as usize])?;
        // One with LODs takes its room when the next frame has picked one, so a horde that
        // spawns far away never holds room for its hero mesh.
        let drawn = if mesh.lods.is_some() {
            state.skinning.add_released(instance, mesh.source);
            None
        } else {
            state.skinning.add(instance, mesh.source);
            Some(desc.mesh.0 as usize)
        };
        state.skinning.set_instance_method(instance, mesh.method);
        if let (Some(morphs), Some(_)) = (&mesh.morphs, drawn) {
            state.skinning.set_shared_morphs(instance, morphs)?;
        }
        let id = state.next_id;
        state.next_id += 1;
        if let Some(morphs) = &mesh.morphs {
            let zeros = vec![0.0; morphs.targets.len()];
            state.morph_weights.insert(id, zeros);
        }
        state.characters.insert(
            id,
            CharacterEntry {
                instance,
                mesh: desc.mesh,
                cast_shadow: desc.cast_shadow,
                fade: 0.0,
                tier: CharacterTier::default(),
                lod: CharacterLod::default(),
                seen: true,
                skin: None,
                eye: None,
                teeth: None,
                normal_map: None,
                blob: None,
                last_lod: None,
                cloth_share: 1.0,
                drawn,
            },
        );
        Ok(CharacterId(id))
    }

    /// Removes a character and its scene instance.
    pub fn despawn(&self, scene: &mut GpuScene, id: CharacterId) {
        let mut state = self.lock();
        if let Some(entry) = state.characters.remove(&id.0) {
            scene.despawn(entry.instance);
            state.skinning.remove(entry.instance);
        }
        for part in state.parts.remove(&id.0).unwrap_or_default() {
            scene.despawn(part);
        }
        state.morph_weights.remove(&id.0);
        drop_coverage(&mut state, id.0);
    }

    /// Gives a character's parts ([`MeshData::submeshes`] of its mesh) their materials, in
    /// part order: the first is the character's own ([`CharacterDesc::material`]); each later
    /// part draws with its own, from the same skinned vertices, so the character is still
    /// posed and skinned once. A part past the list keeps the first part's material. Skin, eye,
    /// teeth and normal-map profiles apply to the first part only; later parts draw with the
    /// standard shading model (clothes, hair, gear). Fails for an unknown character or a list
    /// longer than its mesh's parts. Each part draws by its material's domain
    /// ([`crate::parts`]): a translucent material's part in the translucency pass, an alpha-cut
    /// part ([`Self::set_part_coverage`]) with its holes in the G-buffer and the shadows.
    pub fn set_part_materials(
        &self,
        scene: &mut GpuScene,
        id: CharacterId,
        materials: &[MaterialId],
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let entry = *state
            .characters
            .get(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        let count = state.meshes[entry.mesh.0 as usize].parts.len();
        if materials.len() > count {
            return Err(CharacterError::Render(RenderError::BadMesh(format!(
                "{} materials for a mesh of {count} parts",
                materials.len()
            ))));
        }
        let Some((&first, rest)) = materials.split_first() else {
            return Ok(());
        };
        scene.set_material(entry.instance, first)?;
        let geometry = state.meshes[entry.mesh.0 as usize].geometry;
        // A new part fades as the character does (REND-59) and has the game's flags (REND-69).
        let kept = FADES | FLAG_USER_ALL;
        let flags = FLAG_HIDDEN | (scene.flags(entry.instance).unwrap_or(0) & kept);
        let parts = state.parts.entry(id.0).or_default();
        for (k, &material) in rest.iter().enumerate() {
            match parts.get(k) {
                Some(&part) => scene.set_material(part, material)?,
                // A part of the character's model (REND-38): it shares the character's
                // transform, previous transform, overrides and joint palette, so the character
                // moves, snaps and tints with one call and uploads one transform (CHAR-22).
                None => parts.push(scene.spawn_part(entry.instance, geometry, material, flags)?),
            }
        }
        Ok(())
    }

    /// [`Self::spawn`], then [`Self::set_part_materials`].
    pub fn spawn_parts(
        &self,
        scene: &mut GpuScene,
        desc: CharacterDesc,
        materials: &[MaterialId],
    ) -> Result<CharacterId, CharacterError> {
        let id = self.spawn(scene, desc)?;
        if let Err(e) = self.set_part_materials(scene, id, materials) {
            self.despawn(scene, id);
            return Err(e);
        }
        Ok(id)
    }

    /// The scene instances of a character's later parts, after [`Self::instance`]'s. They are
    /// parts of the character instance's model ([`GpuScene::model_parts`]): moving, teleporting
    /// or overriding one of them does it to the whole character (CHAR-22).
    pub fn part_instances(&self, id: CharacterId) -> Vec<InstanceId> {
        self.lock().parts.get(&id.0).cloned().unwrap_or_default()
    }

    /// The part count of a character's mesh (CHAR-32).
    pub(crate) fn part_count(&self, id: CharacterId) -> usize {
        let state = self.lock();
        state
            .characters
            .get(&id.0)
            .and_then(|c| state.meshes.get(c.mesh.0 as usize))
            .map_or(0, |m| m.parts.len())
    }

    /// Gives part `part` (0 is the character's own) a coverage ([`PartCoverage`]): a texture
    /// whose alpha multiplies the part's opacity, and a cutoff that makes an opaque part
    /// alpha-cut. `None` removes it. Refuses an unknown character, a part past its mesh's parts
    /// and a cutoff that is not finite or outside 0..=1.
    pub fn set_part_coverage(
        &self,
        id: CharacterId,
        part: u32,
        coverage: Option<PartCoverage>,
    ) -> Result<(), CharacterError> {
        if coverage.is_some_and(|c| !c.is_valid()) {
            return Err(CharacterError::InvalidCoverage);
        }
        let mut state = self.lock();
        let entry = state
            .characters
            .get(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        let count = state.meshes[entry.mesh.0 as usize].parts.len();
        if part as usize >= count {
            return Err(CharacterError::UnknownPart { part, parts: count });
        }
        match coverage {
            Some(c) => state.coverage.insert((id.0, part), c),
            None => state.coverage.remove(&(id.0, part)),
        };
        Ok(())
    }

    /// Gives part `part` (0 is the character's own) its colour, metal-rough and emissive maps
    /// (CHAR-39): each texel multiplies its factor of the part's material as `euc_materials`'
    /// standard material's maps do. `None`, or an empty [`PartMaps`], removes them. Refuses an
    /// unknown character and a part past its mesh's parts.
    pub fn set_part_maps(
        &self,
        id: CharacterId,
        part: u32,
        maps: Option<PartMaps>,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let entry = state
            .characters
            .get(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        let count = state.meshes[entry.mesh.0 as usize].parts.len();
        if part as usize >= count {
            return Err(CharacterError::UnknownPart { part, parts: count });
        }
        match maps.filter(|m| !m.is_empty()) {
            Some(m) => state.part_maps.insert((id.0, part), m),
            None => state.part_maps.remove(&(id.0, part)),
        };
        Ok(())
    }

    /// Part `part`'s maps, from [`Self::set_part_maps`].
    pub fn part_maps(&self, id: CharacterId, part: u32) -> Option<PartMaps> {
        self.lock().part_maps.get(&(id.0, part)).copied()
    }

    /// Gives part `part` (0 is the character's own) a fabric's sheen: it draws as cloth
    /// ([`crate::sheen`], CHAR-44), which is never metal. `None`, or an amount of 0, goes back to
    /// the standard model. A part 0 with a skin, eye or teeth profile keeps that, and a
    /// translucent part has no sheen. Refuses an unknown character, a part past its mesh's
    /// parts, and a sheen that is not valid ([`ClothSheen::is_valid`]).
    pub fn set_part_sheen(
        &self,
        id: CharacterId,
        part: u32,
        sheen: Option<ClothSheen>,
    ) -> Result<(), CharacterError> {
        if sheen.is_some_and(|s| !s.is_valid()) {
            return Err(CharacterError::InvalidSheen);
        }
        let mut state = self.lock();
        let entry = state
            .characters
            .get(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        let count = state.meshes[entry.mesh.0 as usize].parts.len();
        if part as usize >= count {
            return Err(CharacterError::UnknownPart { part, parts: count });
        }
        match sheen.filter(|s| s.amount > 0.0) {
            Some(s) => state.sheen.insert((id.0, part), s),
            None => state.sheen.remove(&(id.0, part)),
        };
        Ok(())
    }

    /// Part `part`'s sheen, from [`Self::set_part_sheen`].
    pub fn part_sheen(&self, id: CharacterId, part: u32) -> Option<ClothSheen> {
        self.lock().sheen.get(&(id.0, part)).copied()
    }

    /// Part `part`'s coverage, from [`Self::set_part_coverage`].
    pub fn part_coverage(&self, id: CharacterId, part: u32) -> Option<PartCoverage> {
        self.lock().coverage.get(&(id.0, part)).copied()
    }

    /// How part `part` draws now: from its material's flags as the scene last uploaded them and
    /// its coverage ([`part_domain`]). `None` for an unknown character or part.
    pub fn part_domain(&self, scene: &GpuScene, id: CharacterId, part: u32) -> Option<PartDomain> {
        let state = self.lock();
        let entry = state.characters.get(&id.0)?;
        if part as usize >= state.meshes[entry.mesh.0 as usize].parts.len() {
            return None;
        }
        let instance = match part {
            0 => entry.instance,
            k => state
                .parts
                .get(&id.0)
                .and_then(|p| p.get(k as usize - 1))
                .copied()
                .filter(|&p| scene.slot(p).is_some())
                .unwrap_or(entry.instance),
        };
        let material = scene.slot(instance).and_then(|s| scene.slot_material(s))?;
        Some(part_domain(
            scene.uploaded_material_flags(material),
            state.coverage.get(&(id.0, part)).copied(),
        ))
    }

    /// Sets the joint matrices: model space, already multiplied by the inverse bind matrices,
    /// one per joint the mesh's vertices name. Last frame's palette is kept for motion vectors.
    pub fn set_pose(
        &self,
        scene: &mut GpuScene,
        id: CharacterId,
        joints: &[Mat4],
    ) -> Result<(), CharacterError> {
        let state = self.lock();
        let entry = state
            .characters
            .get(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        state.skinning.set_pose(scene, entry.instance, joints)?;
        Ok(())
    }

    /// [`Self::set_pose`] from affine rows: three rows of four per joint, row-major, as a
    /// `Mat3x4` palette stores them.
    pub fn set_pose_rows(
        &self,
        scene: &mut GpuScene,
        id: CharacterId,
        rows: &[[f32; 12]],
    ) -> Result<(), CharacterError> {
        let joints: Vec<Mat4> = rows.iter().map(mat4_from_rows).collect();
        self.set_pose(scene, id, &joints)
    }

    /// Moves a character. Last frame's place is kept for motion vectors.
    pub fn set_transform(
        &self,
        scene: &mut GpuScene,
        id: CharacterId,
        position: WorldPos,
        rotation: Quat,
        scale: Vec3,
    ) -> Result<(), CharacterError> {
        let instance = self
            .instance(id)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        // The parts share the instance's transform (CHAR-22): one call moves them all.
        scene.set_transform(instance, position, rotation, scale)?;
        Ok(())
    }

    /// Moves a character with no motion: last frame's place, and its joints' last palette,
    /// become this frame's, so motion vectors do not smear a teleport. Call it after the
    /// frame's pose ([`set_pose`](Self::set_pose)).
    pub fn teleport(
        &self,
        scene: &mut GpuScene,
        id: CharacterId,
        position: WorldPos,
        rotation: Quat,
        scale: Vec3,
    ) -> Result<(), CharacterError> {
        let instance = self
            .instance(id)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        // Every part shares the instance's transforms and palette (CHAR-22).
        scene.teleport(instance, position, rotation, scale)?;
        self.lock().cloth.still(id.0);
        Ok(())
    }

    /// Gives a character a soft round shadow under its feet (CHAR-37), or takes it away with
    /// `None`. A faded character's blob is drawn at its opacity ([`Self::set_fade`]).
    pub fn set_blob_shadow(
        &self,
        id: CharacterId,
        blob: Option<BlobShadow>,
    ) -> Result<(), CharacterError> {
        if let Some(b) = &blob {
            b.validate()?;
        }
        let mut state = self.lock();
        let entry = state
            .characters
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        entry.blob = blob;
        Ok(())
    }

    /// The blob [`Self::set_blob_shadow`] gave a character.
    pub fn blob_shadow(&self, id: CharacterId) -> Option<BlobShadow> {
        self.lock().characters.get(&id.0).and_then(|e| e.blob)
    }

    /// Appends a blob for every character with one, at its instance's place.
    fn gather_blobs(&self, scene: &GpuScene, out: &mut Vec<BlobSource>) {
        let state = self.lock();
        out.extend(state.characters.values().filter_map(|e| {
            let blob = e.blob?;
            let (position, _, _) = scene.pose(e.instance)?;
            Some(BlobSource {
                position,
                blob,
                scale: 1.0 - e.fade,
            })
        }));
    }

    /// Fades a character out: `fade` runs from 0, solid, to 1, gone, and is clamped to that.
    /// The G-buffer draw drops that share of the character's pixels with a dither that moves
    /// every frame, so temporal anti-aliasing blends it into a fade. Its shadow stays whole.
    pub fn set_fade(&self, id: CharacterId, fade: f32) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let entry = state
            .characters
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        entry.fade = if fade.is_nan() {
            0.0
        } else {
            fade.clamp(0.0, 1.0)
        };
        Ok(())
    }

    /// Sets which of the view's fades ([`euc_renderer::View::fade`], REND-59) a character takes:
    /// [`FLAG_NEAR_FADE`] near the camera, [`FLAG_SIGHT_FADE`] where it hides a sight target, or
    /// 0 for none. Other bits are ignored. They act on every part, beside [`Self::set_fade`], and
    /// its shadow stays whole.
    pub fn set_fade_flags(
        &self,
        scene: &mut GpuScene,
        id: CharacterId,
        flags: u32,
    ) -> Result<(), CharacterError> {
        let instance = self
            .instance(id)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        for part in std::iter::once(instance).chain(self.part_instances(id)) {
            if let Some(was) = scene.flags(part) {
                scene.set_flags(part, (was & !FADES) | (flags & FADES))?;
            }
        }
        Ok(())
    }

    /// Sets the game's own flags ([`euc_renderer::FLAG_USER_0`] to `FLAG_USER_2`) on every part of
    /// a character. Other bits are ignored.
    pub fn set_user_flags(
        &self,
        scene: &mut GpuScene,
        id: CharacterId,
        flags: u32,
    ) -> Result<(), CharacterError> {
        let instance = self
            .instance(id)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        for part in std::iter::once(instance).chain(self.part_instances(id)) {
            scene.set_user_flags(part, flags)?;
        }
        Ok(())
    }

    /// Draws a character with the skin model and `profile` (one shading model per character:
    /// a profile replaces an eye or teeth profile), or with the standard model for `None`. The profile's family picks its layer of the skin table,
    /// which is made from the mean free path of the last profile set for that family. Its
    /// albedo and roughness are not read here: they come from the character's material, such as
    /// one made with [`SkinProfile::standard_material`]. A profile whose mean free path is not
    /// finite and positive in every channel is refused with [`CharacterError::InvalidSkin`].
    pub fn set_skin(
        &self,
        id: CharacterId,
        profile: Option<SkinProfile>,
    ) -> Result<(), CharacterError> {
        if profile.is_some_and(|p| !valid_path(p.mean_free_path_mm)) {
            return Err(CharacterError::InvalidSkin);
        }
        let mut state = self.lock();
        let entry = state
            .characters
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        entry.skin = profile;
        if profile.is_some() {
            entry.eye = None;
            entry.teeth = None;
        }
        if let Some(profile) = profile {
            record_family(&mut state, profile);
        }
        Ok(())
    }

    /// Records `profile`'s family for the skin table: its layer is made from this mean free
    /// path, and the default slot's too. `Characters::set_skin` and `Crowds::set_skin` (CHAR-33)
    /// both come here.
    pub(crate) fn record_skin_family(&self, profile: SkinProfile) {
        record_family(&mut self.lock(), profile);
    }

    /// Blocks until every skin table layer asked for so far is made, so the next frame draws
    /// with them. Layers are made off the render thread; until then lighting shades skin with
    /// the plain clamped cosine. For tests, tools and loading screens.
    pub fn wait_for_skin_lut(&self) {
        let jobs = self.lock().lut.clone();
        jobs.wait();
    }

    /// Skin table layers still being made.
    pub fn skin_lut_pending(&self) -> usize {
        self.lock().lut.pending()
    }

    /// Families that live characters give different mean free paths. A family has one table
    /// layer, made from the last profile set for it, so every other character of the family
    /// is lit with a path that is not its own. Empty when each family agrees.
    pub fn skin_family_conflicts(&self) -> Vec<SkinFamilyConflict> {
        let state = self.lock();
        let mut by_family: BTreeMap<u8, Vec<[f32; 3]>> = BTreeMap::new();
        for profile in state.characters.values().filter_map(|e| e.skin) {
            let paths = by_family.entry(profile.family & 15).or_default();
            if !paths.contains(&profile.mean_free_path_mm) {
                paths.push(profile.mean_free_path_mm);
            }
        }
        by_family
            .into_iter()
            .filter(|(_, paths)| paths.len() > 1)
            .map(|(family, paths)| SkinFamilyConflict {
                family,
                layer_path_mm: state.families[usize::from(family)]
                    .unwrap_or_else(default_mean_free_path),
                paths_mm: paths,
            })
            .collect()
    }

    /// The character's skin profile, from [`Self::set_skin`].
    pub fn skin(&self, id: CharacterId) -> Option<SkinProfile> {
        self.lock().characters.get(&id.0).and_then(|e| e.skin)
    }

    /// Draws a character as an eye with `profile` ([`crate::eye`]), replacing a skin or teeth
    /// profile, or with the standard model for `None`. Its sclera and wet highlight come from
    /// its material, such as one made with [`EyeProfile::standard_material`]; the iris comes
    /// from the profile.
    pub fn set_eye(
        &self,
        id: CharacterId,
        profile: Option<EyeProfile>,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let entry = state
            .characters
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        entry.eye = profile;
        if profile.is_some() {
            entry.skin = None;
            entry.teeth = None;
        }
        Ok(())
    }

    /// The character's eye profile, from [`Self::set_eye`].
    pub fn eye(&self, id: CharacterId) -> Option<EyeProfile> {
        self.lock().characters.get(&id.0).and_then(|e| e.eye)
    }

    /// Draws a character as teeth with `profile` ([`crate::teeth`]), replacing a skin or eye
    /// profile, or with the standard model for `None`. Albedo and roughness come from its
    /// material, such as one made with [`TeethProfile::standard_material`].
    pub fn set_teeth(
        &self,
        id: CharacterId,
        profile: Option<TeethProfile>,
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let entry = state
            .characters
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        entry.teeth = profile;
        if profile.is_some() {
            entry.skin = None;
            entry.eye = None;
        }
        Ok(())
    }

    /// The character's teeth profile, from [`Self::set_teeth`].
    pub fn teeth(&self, id: CharacterId) -> Option<TeethProfile> {
        self.lock().characters.get(&id.0).and_then(|e| e.teeth)
    }

    /// Draws a character with `map`, a tangent-space normal map turned by its skinned tangents
    /// ([`crate::normal_map`]), or without one for `None`. A map of strength 0 draws as none.
    /// Refuses a strength that is not finite or is negative.
    pub fn set_normal_map(
        &self,
        id: CharacterId,
        map: Option<CharacterNormalMap>,
    ) -> Result<(), CharacterError> {
        if map.is_some_and(|m| !m.is_valid()) {
            return Err(CharacterError::InvalidNormalMap);
        }
        let mut state = self.lock();
        let entry = state
            .characters
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        entry.normal_map = map;
        Ok(())
    }

    /// The character's normal map, from [`Self::set_normal_map`].
    pub fn normal_map(&self, id: CharacterId) -> Option<CharacterNormalMap> {
        self.lock().characters.get(&id.0).and_then(|e| e.normal_map)
    }

    /// The character's fade, from [`Self::set_fade`].
    pub fn fade(&self, id: CharacterId) -> Option<f32> {
        self.lock().characters.get(&id.0).map(|e| e.fade)
    }

    /// Sets which row of the LOD table the character uses. Characters start
    /// [`CharacterTier::Active`]. On an ECS entity's character it holds until the entity's
    /// `CharacterTier` component changes or its form switches (CHAR-29).
    pub fn set_tier(&self, id: CharacterId, tier: CharacterTier) -> Result<(), CharacterError> {
        self.lock()
            .characters
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?
            .tier = tier;
        Ok(())
    }

    pub fn tier(&self, id: CharacterId) -> Option<CharacterTier> {
        self.lock().characters.get(&id.0).map(|e| e.tier)
    }

    /// The LOD the last prepared frame picked for the character.
    pub fn lod(&self, id: CharacterId) -> Option<CharacterLod> {
        self.lock().characters.get(&id.0).map(|e| e.lod)
    }

    /// The LOD distances and caps, from `r.char.lod_distances_m`, `r.char.hero_cap` and
    /// `r.char.near_cap`.
    pub fn lod_chain(&self) -> CharacterLodChain {
        self.lock().chain
    }

    pub fn set_lod_chain(&self, chain: CharacterLodChain) {
        self.lock().chain = chain;
    }

    /// The character's GPU scene instance, for materials and bounds.
    pub fn instance(&self, id: CharacterId) -> Option<InstanceId> {
        self.lock().characters.get(&id.0).map(|e| e.instance)
    }

    pub fn len(&self) -> usize {
        self.lock().characters.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Counters of the last prepared frame.
    pub fn stats(&self) -> CharacterStats {
        self.lock().stats
    }

    /// Characters `view` drew last frame after culling to its frustum; 0 for a view that drew
    /// none or was not rendered.
    pub fn drawn(&self, view: ViewId) -> u32 {
        self.lock().drawn.get(&view).copied().unwrap_or(0)
    }

    /// World bounding sphere of a character's current pose, relative to the scene origin: what
    /// views cull it with.
    pub fn bounds(&self, scene: &GpuScene, id: CharacterId) -> Option<(Vec3, f32)> {
        let state = self.lock();
        let entry = state.characters.get(&id.0)?;
        state.skinning.bounds(scene, entry.instance)
    }

    /// Reads a character's skinned vertices back from the last frame. Blocks until the GPU is
    /// done, so it is for tests and tools.
    pub fn read_skinned(
        &self,
        device: &Device,
        id: CharacterId,
    ) -> Result<Vec<SkinnedVertex>, CharacterError> {
        let state = self.lock();
        let entry = state
            .characters
            .get(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        if state.skinning.buffer().is_none() {
            return Err(CharacterError::NotReady);
        }
        Ok(state.skinning.read(device, entry.instance)?)
    }
}

/// Marks each character seen when its sphere touches a view's frustum (a shadow view's only
/// when it casts shadows), leaves the unseen out of the skinning pass, and picks the seen ones'
/// LODs from the main view (else the first view that is not a shadow view). With no views, every
/// character is seen. Returns how many were unseen.
/// Drops the coverage, maps and sheen of every part of character `id`.
fn drop_coverage(state: &mut State, id: u32) {
    let keys: Vec<(u32, u32)> = state
        .coverage
        .range((id, 0)..=(id, u32::MAX))
        .map(|(k, _)| *k)
        .collect();
    for key in keys {
        state.coverage.remove(&key);
    }
    let keys: Vec<(u32, u32)> = state
        .part_maps
        .range((id, 0)..=(id, u32::MAX))
        .map(|(k, _)| *k)
        .collect();
    for key in keys {
        state.part_maps.remove(&key);
    }
    state.sheen.retain(|&(character, _), _| character != id);
}

/// Marks which characters some view sees and picks every character's LOD. `maps` are lighting's
/// shadow maps of the last frame (CHAR-21): a casting character in one is seen too.
fn classify(
    state: &mut State,
    skinning: &Skinning,
    scene: &GpuScene,
    views: &[View],
    maps: &[Planes],
) -> u32 {
    let origin = scene.origin();
    let frustums: Vec<(bool, [[f32; 4]; 6])> = views
        .iter()
        .map(|v| {
            (
                v.kind == ViewKind::Shadow,
                v.view_proj(origin).frustum_planes(),
            )
        })
        .collect();
    let main = views
        .iter()
        .find(|v| v.kind == ViewKind::Main)
        .or_else(|| views.iter().find(|v| v.kind != ViewKind::Shadow));
    let mut unseen = 0;
    let mut seen = Vec::new();
    for entry in state.characters.values_mut() {
        let bounds = skinning.bounds(scene, entry.instance);
        entry.seen = views.is_empty()
            || bounds.is_none_or(|sphere| {
                frustums.iter().any(|(shadow, planes)| {
                    (!shadow || entry.cast_shadow) && sphere_in_frustum(planes, sphere)
                }) || (entry.cast_shadow
                    && maps.iter().any(|planes| sphere_in_frustum(planes, sphere)))
            });
        skinning.set_skipped(entry.instance, !entry.seen);
        let distance = match (main, bounds) {
            (Some(view), Some((center, _))) => {
                screen_distance(view, (center - view.position.relative_to(origin)).length())
            }
            _ => 0.0,
        };
        entry.cloth_share = state.chain.cloth_share(entry.tier, distance);
        if entry.seen {
            seen.push((entry.tier, distance, entry.last_lod));
        } else {
            unseen += 1;
            entry.lod = state
                .chain
                .classify_from(entry.tier, distance, entry.last_lod);
        }
    }
    let lods = state.chain.assign_from(&seen);
    for (entry, lod) in state.characters.values_mut().filter(|e| e.seen).zip(lods) {
        entry.lod = lod;
    }
    for entry in state.characters.values_mut() {
        entry.last_lod = Some(entry.lod);
    }
    unseen
}

/// Points every character a view sees at the mesh its LOD draws ([`Characters::set_mesh_lods`]).
fn place_all(state: &mut State) -> Result<(), RenderError> {
    let mut changes = Vec::new();
    for (id, entry) in state.characters.iter().filter(|(_, e)| e.seen) {
        let want = state.lod_mesh(entry.mesh.0 as usize, entry.lod);
        if entry.drawn != Some(want) {
            state.place(*id, entry, want)?;
            changes.push((*id, want));
        }
    }
    for (id, want) in changes {
        if let Some(entry) = state.characters.get_mut(&id) {
            entry.drawn = Some(want);
        }
    }
    Ok(())
}

/// True unless the sphere is wholly outside one of the planes. A sphere that is not finite,
/// such as from a broken pose, is always drawn.
fn sphere_in_frustum(planes: &[[f32; 4]; 6], (center, radius): (Vec3, f32)) -> bool {
    if !(center.x.is_finite() && center.y.is_finite() && center.z.is_finite())
        || !radius.is_finite()
    {
        return true;
    }
    planes
        .iter()
        .all(|p| p[0] * center.x + p[1] * center.y + p[2] * center.z + p[3] >= -radius)
}

fn mat4_from_rows(rows: &[f32; 12]) -> Mat4 {
    let mut cols = Mat4::IDENTITY.to_cols_array();
    for r in 0..3 {
        for (c, col) in cols.iter_mut().enumerate() {
            col[r] = rows[r * 4 + c];
        }
    }
    Mat4::from_cols_array(cols)
}

#[derive(Clone, Copy, Debug)]
struct Draw {
    first_index: u32,
    index_count: u32,
    base_vertex: i32,
    cast_shadow: bool,
    /// The character's own instance, which skinning and bounds know it by.
    owner: InstanceId,
    /// Its normal map's texture, when it has one at a strength above 0.
    normal_map: Option<Texture>,
    /// How it draws (CHAR-20).
    domain: PartDomain,
    /// Its coverage texture, when it has one.
    coverage: Option<Texture>,
    /// Its material is two-sided: the G-buffer draws both faces at once (CHAR-51), the
    /// translucency queue the back faces and then the front ones. Shadows always draw both.
    two_sided: bool,
    /// The scene instance whose material it draws with: the queue's tie-break.
    instance: InstanceId,
    /// Its colour, metal-rough and emissive maps (CHAR-39).
    part_maps: PartMaps,
}

/// A draw's group 3 textures: the normal map, the coverage and the three part maps.
type Group3 = (Texture, Texture, [Texture; 3]);

impl Draw {
    /// Its group 3 maps: the normal map, the coverage and the part maps, or the stand-ins.
    fn maps(&self, flat_normal: Texture, white: Texture) -> Group3 {
        (
            self.normal_map.unwrap_or(flat_normal),
            self.coverage.unwrap_or(white),
            self.part_maps.bound(white),
        )
    }
}

struct Gpu {
    /// One-sided parts, then two-sided ones (CHAR-51).
    gbuffer: [PipelineHandle; 2],
    depth: PipelineHandle,
    /// Alpha-cut parts' shadow depth (CHAR-20).
    depth_cut: PipelineHandle,
    /// Translucent parts: back faces (front culled), then front faces (back culled).
    translucent: [PipelineHandle; 2],
    visible_layout: BindGroupLayout,
    /// Group 2 of the translucent pipelines ([`translucent_layout_desc`]).
    translucent_layout: BindGroupLayout,
    /// Group 3 of every pipeline with a fragment stage: a normal map, its sampler and the
    /// coverage texture.
    normal_layout: BindGroupLayout,
    normal_sampler: Sampler,
    /// The texture characters without a normal map bind.
    flat_normal: Texture,
    /// The coverage texture parts without one bind: alpha 1.
    white: Texture,
    visible: Option<(Buffer, u32)>,
    /// Crowd bodies (CHAR-07): `vs_crowd` into the G-buffer, its group 2 (the crowd list and the
    /// atlas) and the crowd list.
    crowd: PipelineHandle,
    crowd_layout: BindGroupLayout,
    crowd_words: Option<(Buffer, u32)>,
    /// Crowd bodies into the renderer's shadow views, depth only (CHAR-25).
    crowd_depth: PipelineHandle,
    /// Alpha-cut crowd parts (CHAR-35): `char.crowd_cut` and `char.crowd_depth_cut`, their
    /// group 3 (`char.crowd_cut`: the normal map's three bindings and the cutoff record), the
    /// cutoff records (`char.crowd_cuts`) and the bytes last written there.
    crowd_cut: PipelineHandle,
    crowd_depth_cut: PipelineHandle,
    crowd_cut_layout: BindGroupLayout,
    crowd_cuts: Option<(Buffer, u32)>,
    crowd_cut_bytes: Vec<u8>,
    /// Skin on crowd bodies (CHAR-33): `char.crowd_skin_model` and `char.crowd_skin_model_cut`,
    /// and every crowd mesh's bind-pose curvature (`char.crowd_curvature`, a vertex buffer).
    crowd_skin_model: PipelineHandle,
    crowd_skin_model_cut: PipelineHandle,
    crowd_curvature: Option<(Buffer, u32)>,
    /// Every mesh's vertex curvature, in mesh order.
    curvature: Option<(Buffer, u32)>,
    /// Blob shadows (CHAR-37): the mask pipeline and its group 1, the apply pipeline and its
    /// group 0, and the records.
    blob_mask: PipelineHandle,
    blob_layout: BindGroupLayout,
    blob_apply: PipelineHandle,
    blob_apply_layout: BindGroupLayout,
    blob_records: Option<(Buffer, u32)>,
    /// The skin table, made when the first skinned character is drawn.
    lut: Option<Texture>,
    /// The mean free path each layer was last written from.
    lut_layers: [Option<[f32; 3]>; SKIN_LUT_FAMILIES as usize],
}

/// Skins characters on the GPU and draws them into the G-buffer. See the module docs.
#[derive(Default)]
pub struct CharacterFeature {
    shared: Characters,
    gpu: Option<Gpu>,
    timings: PassTimings,
    draws: Vec<Draw>,
    total_vertices: u32,
    timed_frame: Option<u64>,
    /// Characters spawned for ECS entities, by entity bits.
    ecs: BTreeMap<u64, EcsCharacter>,
    debug_view: CharacterDebugView,
    /// Each character's own overrides while a debug view colours it.
    saved_overrides: BTreeMap<u32, (InstanceId, InstanceOverrides)>,
    /// What the shadow map caster hook draws from (CHAR-21).
    map: Arc<Mutex<MapShared>>,
    /// Crowd bodies (CHAR-07).
    crowds: Crowds,
    /// The crowd's coverage count promoted characters last took (CHAR-35).
    crowd_coverage_epoch: u64,
    crowd_timings: PassTimings,
    crowd_timed_frame: Option<u64>,
    /// Set once a crowd body cast into a shadow view or a map: the crowd shadow counters then
    /// stay (CHAR-25).
    crowd_shadow_latch: std::sync::atomic::AtomicBool,
    /// Set once a crowd member faded or the cap margin kept a body: the cross-fade counters
    /// then stay (CHAR-28).
    crowd_band_latch: std::sync::atomic::AtomicBool,
    /// Set once a crowd member switched on its timer, waited or had its out-fade cut: the
    /// switch counters then stay (CHAR-31).
    crowd_switch_latch: std::sync::atomic::AtomicBool,
    /// The last prepared frame, for the map counter.
    prepared_frame: u64,
    /// Crowd members spawned for ECS entities, by entity bits.
    ecs_crowds: BTreeMap<u64, EcsCrowd>,
    /// Each crowd member's own overrides while a debug view colours it.
    saved_crowd_overrides: BTreeMap<u32, (InstanceId, InstanceOverrides)>,
    /// Blobs a game placed (CHAR-37).
    blobs: BlobShadows,
    /// This frame's blobs and the blob settings (CHAR-37).
    blob: BlobFrame,
}

/// This frame's blob shadows (CHAR-37): every view's records, one after another, and where each
/// view's are; and the two settings.
struct BlobFrame {
    /// `r.char.blob_shadows` off.
    off: bool,
    /// `r.char.blob_shadow_distance_m`.
    distance_m: u32,
    sources: Vec<BlobSource>,
    records: Vec<u8>,
    /// Set once a frame listed a blob: the blob counters then stay.
    latch: bool,
    /// `(view, first record, records)`.
    views: Vec<(ViewId, u32, u32)>,
    stats: BlobShadowStats,
}

impl Default for BlobFrame {
    fn default() -> Self {
        Self {
            off: false,
            distance_m: DEFAULT_BLOB_DISTANCE_M,
            sources: Vec::new(),
            records: Vec::new(),
            latch: false,
            views: Vec::new(),
            stats: BlobShadowStats::default(),
        }
    }
}

/// `r.char.debug_view`: colours characters by one of their render properties.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CharacterDebugView {
    #[default]
    Off,
    /// By LOD: green hero, yellow near, orange crowd, red impostor (drawn as crowd for now).
    Lod,
    /// By skin profile: one colour per family, decoded from the model word the character
    /// wrote; grey for characters without skin.
    Profile,
    /// Crowd bodies by the batch they draw in ([`PROFILE_PALETTE`] by batch index), and
    /// characters grey (CHAR-07).
    Batch,
}

impl CharacterDebugView {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "off" => Self::Off,
            "lod" => Self::Lod,
            "profile" => Self::Profile,
            "batch" => Self::Batch,
            _ => return None,
        })
    }
}

/// The colour a debug view tints a character's albedo with.
fn debug_tint(view: CharacterDebugView, lod: CharacterLod) -> [f32; 4] {
    match view {
        CharacterDebugView::Off => [1.0; 4],
        CharacterDebugView::Lod => match lod {
            CharacterLod::Hero => [0.1, 1.0, 0.1, 1.0],
            CharacterLod::Near => [1.0, 0.9, 0.1, 1.0],
            CharacterLod::Crowd => [1.0, 0.5, 0.1, 1.0],
            CharacterLod::Impostor => [1.0, 0.1, 0.1, 1.0],
        },
        // The draw colours by the family in the model word.
        CharacterDebugView::Profile => [1.0; 4],
        // Characters grey; crowd bodies take their batch's colour (`crowd_tint`).
        CharacterDebugView::Batch => [0.5, 0.5, 0.5, 1.0],
    }
}

/// The colour a debug view tints a crowd body with: the `Crowd` LOD's under `lod`, its batch's
/// [`PROFILE_PALETTE`] entry under `batch`.
fn crowd_tint(view: CharacterDebugView, batch: usize) -> [f32; 4] {
    match view {
        CharacterDebugView::Batch => {
            let [r, g, b] = PROFILE_PALETTE[batch % PROFILE_PALETTE.len()];
            [r, g, b, 1.0]
        }
        CharacterDebugView::Off | CharacterDebugView::Profile => [1.0; 4],
        CharacterDebugView::Lod => debug_tint(view, CharacterLod::Crowd),
    }
}

const KEYS: &[&str] = &[
    "r.char.debug_view",
    "r.char.lod_distances_m",
    "r.char.hero_cap",
    "r.char.lod2_cap",
    "r.char.crowd_fade_pct",
    "r.char.lod2_cap_margin_pct",
    "r.char.crowd_switch_frames",
    "r.char.blob_shadows",
    "r.char.blob_shadow_distance_m",
    "r.char.crowd_cast_shadows",
    "r.char.near_cap",
    "geo.skinning_method",
];

/// One ECS character as extract copied it.
#[derive(Clone, Debug, PartialEq)]
struct ExtractedCharacter {
    entity: u64,
    character: SkinnedCharacter,
    position: WorldPos,
    rotation: Quat,
    rows: Option<Vec<[f32; 12]>>,
    morph_weights: Option<Vec<f32>>,
    skin: Option<SkinProfile>,
    /// `euc_physics::drawn_snaps`: a change since the last extract draws the new pose with
    /// no motion (REND-28).
    snaps: u32,
    /// Its `CharacterTier` component, `Active` without one (CHAR-29).
    tier: CharacterTier,
    /// The crowd mesh and seed of its `CrowdCharacter`, when it has one with a seed: its
    /// character form wears the same look (CHAR-26).
    appearance: Option<(CrowdMeshId, u64)>,
    /// Its `CharacterBlobShadow` (CHAR-37).
    blob: Option<BlobShadow>,
    /// Its `CrowdCharacter`'s mesh, whose blob it takes without a `CharacterBlobShadow`.
    crowd_mesh: Option<CrowdMeshId>,
    /// Its `CharacterParts` (CHAR-47).
    parts: Option<CharacterParts>,
}

/// One ECS crowd body as extract copied it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ExtractedCrowd {
    entity: u64,
    crowd: CrowdCharacter,
    position: WorldPos,
    /// The drawn rotation turned by the frame's facing about +Y.
    rotation: Quat,
    frame: CrowdFrame,
    snaps: u32,
    /// Its `CharacterTier` component, `Active` without one (CHAR-29).
    tier: CharacterTier,
    /// Its `CharacterSkin` component, the one its promoted character reads (CHAR-33).
    skin: Option<SkinProfile>,
    /// Its `CrowdClipFade` component (ANIM-27).
    fade: Option<CrowdClipFade>,
}

/// The feature's slot of the render world.
#[derive(Clone, Debug, Default)]
struct CharacterExtract {
    characters: Vec<ExtractedCharacter>,
    crowds: Vec<ExtractedCrowd>,
}

/// A crowd member the feature spawned for an entity, and what it was last set to.
struct EcsCrowd {
    id: CrowdId,
    last: ExtractedCrowd,
}

/// A character the feature spawned for an entity, and what it was last set to.
struct EcsCharacter {
    id: CharacterId,
    last: ExtractedCharacter,
    /// The look last applied (CHAR-26).
    look: Option<CrowdLook>,
    /// The crowd mesh whose part coverage it took with that look (CHAR-35).
    coverage: Option<CrowdMeshId>,
    /// The part looks last applied; `None` while it wears a crowd look (CHAR-47).
    parts: Option<CharacterParts>,
}

impl CharacterFeature {
    pub const NAME: &'static str = "char.characters";

    pub fn new() -> Self {
        let feature = Self::default();
        feature.crowds.link_characters(&feature.shared);
        feature
    }

    /// A feature over `characters`, such as ones made with [`Characters::with_skinning`].
    pub fn with_characters(characters: Characters) -> Self {
        let feature = Self {
            shared: characters,
            ..Self::default()
        };
        feature.crowds.link_characters(&feature.shared);
        feature
    }

    /// The handle to make and pose characters with after the feature is added.
    pub fn characters(&self) -> Characters {
        self.shared.clone()
    }

    /// The handle to make and move crowd bodies with after the feature is added (CHAR-07).
    pub fn crowds(&self) -> Crowds {
        // A feature made by `Default` links here, before game code can set a skin (CHAR-33).
        if !self.crowds.linked() {
            self.crowds.link_characters(&self.shared);
        }
        self.crowds.clone()
    }

    /// GPU time of the first view's `char.crowd` pass (CHAR-07).
    pub fn crowd_timings(&self) -> PassTimings {
        self.crowd_timings.clone()
    }

    /// The handle to place blob shadows under anything with (CHAR-37): props, vehicles,
    /// pickups. Crowd meshes and characters take theirs through [`Crowds::set_blob_shadow`]
    /// and [`Characters::set_blob_shadow`].
    pub fn blob_shadows(&self) -> BlobShadows {
        self.blobs.clone()
    }

    /// What the last prepared frame's blobs were (CHAR-37).
    pub fn blob_stats(&self) -> BlobShadowStats {
        self.blob.stats
    }

    /// Gathers this frame's blobs (CHAR-37): crowd members whose mesh has one, characters with
    /// one and the game's, culled and written per view that is not a shadow view. With none, or
    /// `r.char.blob_shadows` off, no view has a record and no pass is added.
    fn prepare_blobs(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let frame = &mut self.blob;
        frame.sources.clear();
        frame.records.clear();
        frame.views.clear();
        frame.stats = BlobShadowStats::default();
        let Some(gpu) = &mut self.gpu else {
            return Ok(());
        };
        if frame.off {
            return Ok(());
        }
        self.crowds.gather_blobs(&mut frame.sources);
        self.shared.gather_blobs(ctx.scene, &mut frame.sources);
        self.blobs.gather(&mut frame.sources);
        frame.stats.listed = blob::listed(&frame.sources);
        if frame.stats.listed == 0 {
            return Ok(());
        }
        frame.latch = true;
        let origin = ctx.scene.origin();
        let limit = frame.distance_m as f32;
        for view in ctx.views.iter().filter(|v| v.kind != ViewKind::Shadow) {
            let first = (frame.records.len() / BLOB_RECORD_BYTES) as u32;
            let count = blob::view_records(&frame.sources, origin, view, limit, &mut frame.records);
            if count > 0 {
                frame.views.push((view.id, first, count));
            }
        }
        let total = (frame.records.len() / BLOB_RECORD_BYTES) as u32;
        frame.stats.drawn = total;
        if total == 0 {
            return Ok(());
        }
        let buffer = grow(
            ctx.device,
            &mut gpu.blob_records,
            "char.blob_records",
            total,
            BLOB_RECORD_BYTES as u64,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        )?;
        ctx.device.write_buffer(buffer, 0, &frame.records)?;
        Ok(())
    }

    /// `char.blob_mask` then `char.blob_apply` at `MaterialResolve`, for a view with blobs
    /// (CHAR-37).
    fn build_blobs(&self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some(gpu) = &self.gpu else { return };
        let Some(&(_, first, count)) = self.blob.views.iter().find(|(id, _, _)| *id == view.id)
        else {
            return;
        };
        let Some((records, _)) = gpu.blob_records else {
            return;
        };
        if graph.texture(GBUFFER_ALBEDO).is_none() || graph.texture(GBUFFER_DEPTH).is_none() {
            return;
        }
        let (mask_pipeline, layout) = (gpu.blob_mask, gpu.blob_layout);
        let (apply_pipeline, apply_layout) = (gpu.blob_apply, gpu.blob_apply_layout);
        let view_layout = ctx.view_layout;
        graph.create_texture(BLOB_MASK, view.render_desc(Format::R8Unorm));
        let offset = u64::from(first) * BLOB_RECORD_BYTES as u64;
        let size = u64::from(count) * BLOB_RECORD_BYTES as u64;
        graph.add_pass(
            BLOB_MASK_PASS,
            InsertionPoint::MaterialResolve,
            PassKind::Raster,
            move |pass| {
                if let Some(t) = pass.texture(BLOB_MASK) {
                    pass.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                }
                let reads = [GBUFFER_DEPTH, GBUFFER_NORMAL].map(|name| {
                    pass.texture(name)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled))
                });
                Box::new(move |ctx| {
                    let [Some(depth), Some(normal)] = reads.map(|t| t.and_then(|t| ctx.texture(t)))
                    else {
                        return;
                    };
                    let Some(view) = ctx.view_uniforms() else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(mask_pipeline);
                    ctx.bind_sequential(
                        0,
                        "renderer.view",
                        view_layout,
                        [BindingResource::buffer(view)],
                    );
                    ctx.bind_sequential(
                        1,
                        "char.blob_mask",
                        layout,
                        [
                            BindingResource::Buffer {
                                buffer: records,
                                offset,
                                size: Some(size),
                            },
                            BindingResource::Texture(depth),
                            BindingResource::Texture(normal),
                        ],
                    );
                    ctx.encoder.draw(36, count, 0, 0);
                    ctx.end_render_pass();
                })
            },
        );
        graph.add_pass(
            BLOB_APPLY_PASS,
            InsertionPoint::MaterialResolve,
            PassKind::Raster,
            move |pass| {
                if let Some(t) = pass.texture(GBUFFER_ALBEDO) {
                    pass.color_target(0, t, LoadOp::Load, StoreOp::Store);
                }
                let mask = pass
                    .texture(BLOB_MASK)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                Box::new(move |ctx| {
                    let Some(mask) = mask.and_then(|t| ctx.texture(t)) else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(apply_pipeline);
                    ctx.bind_sequential(
                        0,
                        "char.blob_apply",
                        apply_layout,
                        [BindingResource::Texture(mask)],
                    );
                    ctx.encoder.draw(3, 1, 0, 0);
                    ctx.end_render_pass();
                })
            },
        );
    }

    /// Spawns, moves, sets the frames of and despawns the crowd members of ECS entities to match
    /// the last extract. An entity whose mesh is unknown is skipped.
    fn sync_crowds(&mut self, scene: &mut GpuScene, extracted: &[ExtractedCrowd]) {
        let crowds = self.crowds.clone();
        for x in extracted {
            let c = &x.crowd;
            let clip = crowds.clip(c.mesh, x.frame.clip_key);
            if let Some(entry) = self.ecs_crowds.get_mut(&x.entity) {
                let was = &entry.last;
                if was.crowd.mesh == c.mesh {
                    let id = entry.id;
                    let Some(instance) = crowds.instance(id) else {
                        continue;
                    };
                    if was.crowd.material != c.material {
                        let _ = scene.set_material(instance, c.material);
                    }
                    if was.crowd.fade_flags != c.fade_flags {
                        let _ = crowds.set_fade_flags(scene, id, c.fade_flags);
                    }
                    if was.crowd.user_flags != c.user_flags {
                        let _ = crowds.set_user_flags(scene, id, c.user_flags);
                    }
                    let _ = crowds.set_frame(id, clip, x.frame.phase);
                    if was.crowd.cast_shadow != c.cast_shadow {
                        let _ = crowds.set_cast_shadow(id, c.cast_shadow);
                    }
                    if was.crowd.seed != c.seed {
                        let _ = crowds.set_seed(scene, id, c.seed);
                    }
                    if was.tier != x.tier {
                        let _ = crowds.set_tier(id, x.tier);
                    }
                    if was.skin != x.skin {
                        let _ = crowds.set_skin(id, x.skin);
                    }
                    if was.fade != x.fade || was.crowd.mesh != c.mesh {
                        let _ = crowds.set_fade_from(id, fade_from(&crowds, c.mesh, x.fade));
                    }
                    // A snap (a teleport, a respawn) is no motion on the frame that draws it.
                    if was.snaps != x.snaps {
                        let _ = crowds.teleport(scene, id, x.position, x.rotation, c.scale);
                    } else if (was.position, was.rotation, was.crowd.scale)
                        != (x.position, x.rotation, c.scale)
                    {
                        let _ = crowds.set_transform(scene, id, x.position, x.rotation, c.scale);
                    }
                    entry.last = *x;
                    continue;
                }
                crowds.despawn(scene, entry.id);
                self.ecs_crowds.remove(&x.entity);
            }
            let desc = CrowdDesc {
                mesh: c.mesh,
                material: c.material,
                position: x.position,
                rotation: x.rotation,
                scale: c.scale,
                cast_shadow: c.cast_shadow,
                seed: c.seed,
                user_flags: c.user_flags,
            };
            let Ok(id) = crowds.spawn(scene, desc) else {
                continue;
            };
            let _ = crowds.set_fade_flags(scene, id, c.fade_flags);
            let _ = crowds.set_frame(id, clip, x.frame.phase);
            let _ = crowds.set_tier(id, x.tier);
            if x.skin.is_some() {
                let _ = crowds.set_skin(id, x.skin);
            }
            if x.fade.is_some() {
                let _ = crowds.set_fade_from(id, fade_from(&crowds, c.mesh, x.fade));
            }
            self.ecs_crowds.insert(x.entity, EcsCrowd { id, last: *x });
        }
        // `extracted` is sorted by entity.
        let gone: Vec<u64> = self
            .ecs_crowds
            .keys()
            .filter(|e| extracted.binary_search_by_key(*e, |x| x.entity).is_err())
            .copied()
            .collect();
        for entity in gone {
            if let Some(entry) = self.ecs_crowds.remove(&entity) {
                crowds.despawn(scene, entry.id);
            }
        }
    }

    /// Tints every crowd member for `r.char.debug_view`, as [`Self::apply_debug_view`] tints
    /// characters, keeping its own overrides to put back.
    fn apply_crowd_debug_view(&mut self, scene: &mut GpuScene) {
        if matches!(
            self.debug_view,
            CharacterDebugView::Off | CharacterDebugView::Profile
        ) {
            let state = self.crowds.lock();
            for (id, (instance, overrides)) in std::mem::take(&mut self.saved_crowd_overrides) {
                // A look's tint is its current one, even if the seed changed under the view
                // (CHAR-26).
                let tint = state.look_tint(id).unwrap_or(overrides.tint);
                let _ = scene.set_overrides(instance, InstanceOverrides { tint, ..overrides });
            }
            return;
        }
        let members = self.crowds.instances();
        self.saved_crowd_overrides
            .retain(|id, _| members.binary_search_by_key(id, |m| m.0).is_ok());
        let state = self.crowds.lock();
        for (id, instance, mesh) in members {
            let Some(own) = scene.overrides(instance) else {
                continue;
            };
            let saved = *self
                .saved_crowd_overrides
                .entry(id)
                .or_insert((instance, own));
            let batch = state.batch_of(mesh).unwrap_or(mesh.0 as usize);
            let tinted = InstanceOverrides {
                tint: crowd_tint(self.debug_view, batch),
                ..saved.1
            };
            if own != tinted {
                let _ = scene.set_overrides(instance, tinted);
            }
        }
    }

    /// Publishes this frame's casting draws for the shadow map hook (CHAR-21): every part that
    /// is not translucent of a character that casts and that geometry skinned this frame, with
    /// its character's posed sphere.
    fn publish_map_frame(&self, ctx: &PrepareContext<'_>, visible: Buffer) {
        let skinning = self.shared.skinning();
        let (Some(gpu), Some(vertices)) = (&self.gpu, skinning.buffer()) else {
            return;
        };
        let Some((curvature, _)) = gpu.curvature else {
            return;
        };
        let draws: Vec<MapDraw> = self
            .draws
            .iter()
            .enumerate()
            .filter(|(_, d)| d.cast_shadow && d.domain != PartDomain::Translucent)
            .filter(|(_, d)| skinning.skinned(d.owner))
            .map(|(k, d)| MapDraw {
                index: k as u32,
                first_index: d.first_index,
                index_count: d.index_count,
                base_vertex: d.base_vertex,
                sphere: skinning.bounds(ctx.scene, d.owner),
                cut: (d.domain == PartDomain::AlphaCut).then(|| d.coverage.unwrap_or(gpu.white)),
                owner: d.owner.to_bits(),
            })
            .collect();
        casters::lock(&self.map).frame = Some(MapFrame {
            frame: ctx.frame,
            draws,
            visible,
            curvature,
            vertices,
            indices: ctx.scene.meshes().indices(),
        });
    }

    /// Characters as casters in lighting's own shadow maps (CHAR-21), for
    /// `LightingFeature::with_casters`: every character that casts, culled against each map by
    /// its posed sphere, its alpha-cut parts cut as in the renderer's shadow views and its
    /// translucent parts left out. Lighting records them in each map's depth pass with
    /// `char.map_depth` and `char.map_depth_cut`. A character out of every view but in a map is
    /// skinned from the next frame.
    pub fn casters(&self) -> Arc<dyn MapCasters> {
        Arc::new(CharacterCasters(self.map.clone()))
    }

    /// GPU time of the first view's `char.gbuffer`. Geometry's `geo.skin` is timed by
    /// [`Skinning::timings`].
    pub fn timings(&self) -> PassTimings {
        self.timings.clone()
    }

    /// Spawns, moves, poses and despawns the characters of ECS entities to match the last
    /// extract. An entity whose mesh is unknown is skipped.
    fn sync_ecs(&mut self, scene: &mut GpuScene, extracted: &[ExtractedCharacter]) {
        let characters = self.shared.clone();
        // A crowd mesh's part coverage changed (CHAR-35): every promoted character wearing a
        // look takes it again.
        let epoch = self.crowds.coverage_epoch();
        if epoch != self.crowd_coverage_epoch {
            self.crowd_coverage_epoch = epoch;
            for entry in self.ecs.values() {
                if entry.coverage.is_some() {
                    apply_character_coverage(
                        &characters,
                        &self.crowds,
                        entry.id,
                        entry.coverage,
                        entry.coverage,
                    );
                }
            }
        }
        let mut seen = Vec::with_capacity(extracted.len());
        for x in extracted {
            seen.push(x.entity);
            let c = &x.character;
            if let Some(entry) = self.ecs.get_mut(&x.entity) {
                let was = &entry.last.character;
                if was.mesh == c.mesh && was.cast_shadow == c.cast_shadow {
                    let id = entry.id;
                    let Some(instance) = characters.instance(id) else {
                        continue;
                    };
                    let look = x
                        .appearance
                        .and_then(|(mesh, seed)| self.crowds.look(mesh, seed));
                    // A crowd look wins over the entity's own part looks (CHAR-47), which go
                    // before it comes and come after it goes.
                    let parts = x.parts.as_ref().filter(|_| look.is_none());
                    if parts.is_none()
                        && let Some(old) = entry.parts.take()
                    {
                        dress(&characters, scene, id, Some(&old), None, c.material);
                    }
                    let redress = look != entry.look || was.material != c.material;
                    if look != entry.look {
                        apply_character_look(scene, instance, look, c.material);
                        let parts = x
                            .appearance
                            .and_then(|(mesh, seed)| self.crowds.look_parts(mesh, seed));
                        apply_character_parts(&characters, scene, id, parts, c.material);
                        let to = look.and(x.appearance.map(|(mesh, _)| mesh));
                        apply_character_coverage(&characters, &self.crowds, id, entry.coverage, to);
                        entry.coverage = to;
                        entry.look = look;
                    } else if was.material != c.material && look.is_none() {
                        // And the parts a look that has gone left behind.
                        let own = vec![c.material; 1 + characters.part_instances(id).len()];
                        let _ = characters.set_part_materials(scene, id, &own);
                    }
                    if let Some(new) = parts {
                        if redress || !same_parts(entry.parts.as_ref(), new) {
                            let old = entry.parts.as_ref();
                            dress(&characters, scene, id, old, Some(new), c.material);
                        }
                        entry.parts = Some(new.clone());
                    }
                    if entry.last.rows != x.rows {
                        let _ = match &x.rows {
                            Some(rows) => characters.set_pose_rows(scene, id, rows),
                            // Back to the bind pose.
                            None => {
                                let joints = entry.last.rows.as_ref().map_or(0, Vec::len);
                                characters.set_pose(scene, id, &vec![Mat4::IDENTITY; joints])
                            }
                        };
                    }
                    // After the pose: a snap (a teleport, a respawn) is no motion for the
                    // character or its joints on the frame that draws it (REND-28).
                    if entry.last.snaps != x.snaps {
                        let _ = characters.teleport(scene, id, x.position, x.rotation, c.scale);
                    } else if (entry.last.position, entry.last.rotation, was.scale)
                        != (x.position, x.rotation, c.scale)
                    {
                        let _ =
                            characters.set_transform(scene, id, x.position, x.rotation, c.scale);
                    }
                    if was.fade != c.fade {
                        let _ = characters.set_fade(id, c.fade);
                    }
                    if was.fade_flags != c.fade_flags {
                        let _ = characters.set_fade_flags(scene, id, c.fade_flags);
                    }
                    if was.user_flags != c.user_flags {
                        let _ = characters.set_user_flags(scene, id, c.user_flags);
                    }
                    if entry.last.morph_weights != x.morph_weights {
                        let _ = characters
                            .set_morph_weights(id, x.morph_weights.as_deref().unwrap_or(&[]));
                    }
                    if entry.last.skin != x.skin {
                        let _ = characters.set_skin(id, x.skin);
                    }
                    if entry.last.tier != x.tier {
                        let _ = characters.set_tier(id, x.tier);
                    }
                    // Its own blob, or its crowd mesh's, which can change at any time (CHAR-37).
                    let _ = characters.set_blob_shadow(id, ecs_blob(&self.crowds, x));
                    entry.last = x.clone();
                    continue;
                }
                characters.despawn(scene, entry.id);
                self.ecs.remove(&x.entity);
            }
            let desc = CharacterDesc {
                mesh: c.mesh,
                material: c.material,
                position: x.position,
                rotation: x.rotation,
                scale: c.scale,
                cast_shadow: c.cast_shadow,
                user_flags: c.user_flags,
            };
            let Ok(id) = characters.spawn(scene, desc) else {
                continue;
            };
            if let Some(rows) = &x.rows {
                let _ = characters.set_pose_rows(scene, id, rows);
            }
            if let Some(weights) = &x.morph_weights {
                let _ = characters.set_morph_weights(id, weights);
            }
            let _ = characters.set_fade(id, c.fade);
            let _ = characters.set_blob_shadow(id, ecs_blob(&self.crowds, x));
            let _ = characters.set_fade_flags(scene, id, c.fade_flags);
            let _ = characters.set_skin(id, x.skin);
            let _ = characters.set_tier(id, x.tier);
            let look = x
                .appearance
                .and_then(|(mesh, seed)| self.crowds.look(mesh, seed));
            let mut coverage = None;
            if let (Some(instance), Some(_)) = (characters.instance(id), look) {
                apply_character_look(scene, instance, look, c.material);
                let parts = x
                    .appearance
                    .and_then(|(mesh, seed)| self.crowds.look_parts(mesh, seed));
                apply_character_parts(&characters, scene, id, parts, c.material);
                coverage = x.appearance.map(|(mesh, _)| mesh);
                apply_character_coverage(&characters, &self.crowds, id, None, coverage);
            }
            let parts = x.parts.clone().filter(|_| look.is_none());
            if let Some(new) = &parts {
                dress(&characters, scene, id, None, Some(new), c.material);
            }
            self.ecs.insert(
                x.entity,
                EcsCharacter {
                    id,
                    last: x.clone(),
                    look,
                    coverage,
                    parts,
                },
            );
        }
        seen.sort_unstable();
        let gone: Vec<u64> = self
            .ecs
            .keys()
            .filter(|e| seen.binary_search(e).is_err())
            .copied()
            .collect();
        for entity in gone {
            if let Some(entry) = self.ecs.remove(&entity) {
                characters.despawn(scene, entry.id);
            }
        }
    }

    /// Tints every character for `r.char.debug_view`, keeping its own overrides to put back
    /// when the view is turned off.
    fn apply_debug_view(&mut self, scene: &mut GpuScene, state: &State) {
        if self.debug_view == CharacterDebugView::Off {
            for (id, (instance, overrides)) in std::mem::take(&mut self.saved_overrides) {
                // An ECS character's look puts back the tint it last applied (CHAR-26).
                let tint = self
                    .ecs
                    .values()
                    .find(|e| e.id.0 == id)
                    .and_then(|e| e.look)
                    .map_or(overrides.tint, |l| l.tint);
                let _ = scene.set_overrides(instance, InstanceOverrides { tint, ..overrides });
            }
            return;
        }
        self.saved_overrides
            .retain(|id, _| state.characters.contains_key(id));
        for (id, entry) in &state.characters {
            let Some(own) = scene.overrides(entry.instance) else {
                continue;
            };
            let saved = *self
                .saved_overrides
                .entry(*id)
                .or_insert((entry.instance, own));
            let tinted = InstanceOverrides {
                tint: debug_tint(self.debug_view, entry.lod),
                ..saved.1
            };
            if own != tinted {
                let _ = scene.set_overrides(entry.instance, tinted);
            }
        }
    }
}

/// Puts a character's instance in `look`, or back in `material` with a tint of 1 (CHAR-26),
/// keeping its other overrides.
fn apply_character_look(
    scene: &mut GpuScene,
    instance: InstanceId,
    look: Option<CrowdLook>,
    material: MaterialId,
) {
    let (material, tint) = look.map_or((material, [1.0; 4]), |l| (l.material, l.tint));
    if scene.material_of(instance) != Some(material) {
        let _ = scene.set_material(instance, material);
    }
    if let Some(own) = scene.overrides(instance)
        && own.tint != tint
    {
        let _ = scene.set_overrides(instance, InstanceOverrides { tint, ..own });
    }
}

/// Puts a character's later parts in a crowd look's part materials (CHAR-32): the first
/// `min(n, m)` of the crowd mesh's n and the character mesh's m parts, a character part past them
/// in the look's part 0 material; without a look every part goes back to `material`. A one-part
/// character mesh has nothing to set.
fn apply_character_parts(
    characters: &Characters,
    scene: &mut GpuScene,
    id: CharacterId,
    parts: Option<Vec<MaterialId>>,
    material: MaterialId,
) {
    let m = characters.part_count(id);
    if m < 2 {
        return;
    }
    let list: Vec<MaterialId> = match parts {
        Some(p) if !p.is_empty() => (0..m).map(|k| *p.get(k).unwrap_or(&p[0])).collect(),
        _ => vec![material; m],
    };
    let _ = characters.set_part_materials(scene, id, &list);
}

/// A promoted character's part coverage from its crowd mesh (CHAR-35): parts below the smaller
/// part count take crowd mesh `to`'s coverage, `None` included; the parts crowd mesh `from` gave
/// one go back to `None` when the mesh changes or the look goes away.
fn apply_character_coverage(
    characters: &Characters,
    crowds: &Crowds,
    id: CharacterId,
    from: Option<CrowdMeshId>,
    to: Option<CrowdMeshId>,
) {
    let m = characters.part_count(id) as u32;
    if let Some(from) = from.filter(|f| Some(*f) != to) {
        for k in 0..crowds.parts(from).unwrap_or(0).min(m) {
            let _ = characters.set_part_coverage(id, k, None);
            let _ = characters.set_part_maps(id, k, None);
        }
    }
    if let Some(to) = to {
        for k in 0..crowds.parts(to).unwrap_or(0).min(m) {
            let _ = characters.set_part_coverage(id, k, crowds.part_coverage(to, k));
            // The mesh's part maps too (CHAR-40), so promotion keeps the person's colours.
            let _ = characters.set_part_maps(id, k, crowds.part_maps(to, k));
        }
    }
}

/// Whether an entity's part looks are the ones its character has: by pointer, then by value.
fn same_parts(old: Option<&CharacterParts>, new: &CharacterParts) -> bool {
    old.is_some_and(|old| Arc::ptr_eq(&old.0, &new.0) || old == new)
}

/// Puts a character's parts in the looks `new`, over the looks `old` it has (CHAR-47). A part
/// `new` does not list goes back to `material` and to what it was without a look. What cannot be
/// applied is left out: a material the scene does not have, a coverage or a sheen that is not
/// valid, and a look past the mesh's parts.
fn dress(
    characters: &Characters,
    scene: &mut GpuScene,
    id: CharacterId,
    old: Option<&CharacterParts>,
    new: Option<&CharacterParts>,
    material: MaterialId,
) {
    let looks = new.map_or(&[][..], |p| &p.0);
    let count = characters.part_count(id);
    let materials: Vec<MaterialId> = (0..count)
        .map(|k| {
            let own = looks.get(k).and_then(|l| l.material);
            own.filter(|m| scene.material(*m).is_some())
                .unwrap_or(material)
        })
        .collect();
    let _ = characters.set_part_materials(scene, id, &materials);
    let touched = looks.len().max(old.map_or(0, |p| p.0.len())).min(count);
    for k in 0..touched {
        let look = looks.get(k).copied().unwrap_or_default();
        let part = k as u32;
        let _ = characters.set_part_maps(id, part, Some(look.maps));
        let coverage = look.coverage.filter(PartCoverage::is_valid);
        let _ = characters.set_part_coverage(id, part, coverage);
        let sheen = look.sheen.filter(ClothSheen::is_valid);
        let _ = characters.set_part_sheen(id, part, sheen);
    }
}

/// A draw and its index in the visible list.
type ListedDraw = (u32, Draw);

/// What a view's translucent parts draw with in the translucency queue's pass (CHAR-20).
struct TranslucentParts {
    /// `(index in the visible list, draw)`, by queue payload.
    draws: Vec<ListedDraw>,
    pipelines: [PipelineHandle; 2],
    layout: BindGroupLayout,
    view_layout: BindGroupLayout,
    scene_group: euc_rhi::BindGroup,
    normal_layout: BindGroupLayout,
    normal_sampler: Sampler,
    flat_normal: Texture,
    white: Texture,
    visible: Buffer,
    output: Buffer,
    indices: Buffer,
}

impl TranslucentParts {
    /// Records one span of the queue: each payload's part, a two-sided one's back faces first.
    /// `light` and `fog` are the view's forward-lighting entries (group 2, bindings 2 and up).
    fn record(
        &self,
        ctx: &mut PassContext<'_>,
        span: &[u32],
        light: &[BindGroupEntry],
        fog: &[BindGroupEntry],
    ) {
        let Some(view) = ctx.view_uniforms() else {
            return;
        };
        for &payload in span {
            let Some(&(k, draw)) = self.draws.get(payload as usize) else {
                continue;
            };
            let (map, coverage, part_maps) = draw.maps(self.flat_normal, self.white);
            let passes: &[PipelineHandle] = if draw.two_sided {
                &self.pipelines
            } else {
                &self.pipelines[1..]
            };
            for &pipeline in passes {
                ctx.encoder.set_pipeline(pipeline);
                ctx.bind_sequential(
                    0,
                    "renderer.view",
                    self.view_layout,
                    [BindingResource::buffer(view)],
                );
                ctx.encoder.set_bind_group(1, self.scene_group);
                ctx.bind(
                    2,
                    "char.translucent",
                    self.layout,
                    std::iter::once(BindGroupEntry {
                        binding: 0,
                        resource: BindingResource::buffer(self.visible),
                    })
                    .chain(light.iter().cloned())
                    .chain(fog.iter().cloned()),
                );
                ctx.bind(
                    3,
                    "char.normal_map",
                    self.normal_layout,
                    group3_entries(map, self.normal_sampler, coverage, None, part_maps),
                );
                ctx.encoder.set_vertex_buffer(0, self.output, 0);
                ctx.encoder
                    .set_index_buffer(self.indices, 0, IndexFormat::U32);
                ctx.encoder.draw_indexed(
                    draw.index_count,
                    1,
                    draw.first_index,
                    draw.base_vertex,
                    k,
                );
            }
        }
    }
}

fn deformed_layout() -> VertexBufferLayout {
    let attribute = |location, format, offset| VertexAttribute {
        location,
        format,
        offset,
    };
    VertexBufferLayout {
        stride: DEFORMED_STRIDE,
        step: VertexStepMode::Vertex,
        attributes: vec![
            attribute(0, VertexFormat::Float32x3, 0),
            attribute(1, VertexFormat::Float32x3, 12),
            attribute(2, VertexFormat::Float32x2, 24),
            attribute(3, VertexFormat::Float32x3, 32),
            // The skinned tangent (REND-05), after the padding word.
            attribute(4, VertexFormat::Float32x4, 48),
        ],
    }
}

fn grow(
    device: &Device,
    slot: &mut Option<(Buffer, u32)>,
    label: &str,
    entries: u32,
    stride: u64,
    usage: BufferUsage,
) -> Result<Buffer, RenderError> {
    match slot {
        Some((buffer, capacity)) if *capacity >= entries => Ok(*buffer),
        _ => {
            let capacity = entries.max(64).next_power_of_two();
            let buffer =
                device.create_buffer(&BufferDesc::new(label, capacity as u64 * stride, usage))?;
            if let Some((old, _)) = slot.replace((buffer, capacity)) {
                device.destroy_buffer(old);
            }
            Ok(buffer)
        }
    }
}

/// Makes the skin table (on first use) and writes each layer whose wanted mean free path is
/// ready and differs from what the layer holds; asks for the paths not ready yet.
fn write_skin_lut(
    device: &Device,
    gpu: &mut Gpu,
    wanted: &[[f32; 3]; SKIN_LUT_FAMILIES as usize],
    jobs: &LutJobs,
) -> Result<(), RenderError> {
    let size = SKIN_LUT_SIZE;
    let texture = match gpu.lut {
        Some(t) => t,
        None => {
            let t = device.create_texture(
                &TextureDesc::d2(
                    SKIN_LUT,
                    size,
                    size,
                    Format::Rgba16Float,
                    TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                )
                .with_layers(SKIN_LUT_FAMILIES as u16),
            )?;
            gpu.lut = Some(t);
            t
        }
    };
    for (layer, path) in wanted.iter().enumerate() {
        if gpu.lut_layers[layer] == Some(*path) {
            continue;
        }
        let Some(texels) = jobs.get(*path) else {
            jobs.request(layer, *path);
            continue;
        };
        let region = TextureRegion {
            origin: [0, 0, layer as u32],
            ..TextureRegion::full(size, size)
        };
        device.write_texture(texture, &region, &texels, None)?;
        gpu.lut_layers[layer] = Some(*path);
    }
    // Layers no family wants are dropped every frame, written or still waiting, so the ready
    // list holds at most one layer a family and what finished since (CHAR-17).
    jobs.retain(wanted);
    Ok(())
}

impl CharacterFeature {
    /// Characters' G-buffer, shadow depth and translucent parts in `view`.
    fn build_characters(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some(gpu) = &self.gpu else { return };
        if self.draws.is_empty() {
            return;
        }
        let (Some((visible, _)), Some((curvature, _))) = (gpu.visible, gpu.curvature) else {
            return;
        };
        let Some(output) = self.shared.skinning().build(graph, ctx) else {
            return;
        };
        let scene_group = ctx.scene_group;
        let timings = self.timings.clone();

        let shadow = view.kind == ViewKind::Shadow;
        if !shadow && graph.texture(GBUFFER_ALBEDO).is_none() {
            return;
        }
        // Lighting gets the table once every layer is written.
        let complete = gpu.lut_layers.iter().all(Option::is_some);
        if let (false, true, Some(lut)) = (shadow, complete, gpu.lut) {
            graph.import_texture(SKIN_LUT, lut, TextureState::ShaderRead);
        }
        // Cull to the view's frustum, with the jitter its uniforms carry. Translucent parts
        // cast no shadows (as translucent materials do not) and go to the translucency queue.
        let skinning = self.shared.skinning();
        let planes = (view.jitter_matrix() * view.view_proj(ctx.scene.origin())).frustum_planes();
        let (translucent, draws): (Vec<ListedDraw>, Vec<ListedDraw>) = self
            .draws
            .iter()
            .enumerate()
            .filter(|(_, d)| !shadow || (d.cast_shadow && d.domain != PartDomain::Translucent))
            .filter(|(_, d)| skinning.skinned(d.owner))
            .filter(|(_, d)| {
                skinning
                    .bounds(ctx.scene, d.owner)
                    .is_none_or(|s| sphere_in_frustum(&planes, s))
            })
            .map(|(k, d)| (k as u32, *d))
            .partition(|(_, d)| d.domain == PartDomain::Translucent);
        self.shared
            .lock()
            .drawn
            .insert(view.id, (draws.len() + translucent.len()) as u32);
        let indices = ctx.scene.meshes().indices();
        let view_layout = ctx.view_layout;
        let visible_layout = gpu.visible_layout;
        let (normal_layout, normal_sampler, flat_normal, white) = (
            gpu.normal_layout,
            gpu.normal_sampler,
            gpu.flat_normal,
            gpu.white,
        );
        if !translucent.is_empty() && graph.texture(SCENE_HDR).is_some() {
            let sort = SortView::new(view, ctx.scene);
            let items = translucent
                .iter()
                .enumerate()
                .map(|(i, (_, d))| {
                    let centre = skinning
                        .bounds(ctx.scene, d.owner)
                        .map_or(Vec3::ZERO, |(c, _)| c);
                    TranslucentItem {
                        layer: TranslucentLayer::Sorted,
                        depth: sort.depth(centre),
                        tie: d.instance.to_bits(),
                        batch: None,
                        payload: i as u32,
                    }
                })
                .collect();
            let parts = TranslucentParts {
                draws: translucent,
                pipelines: gpu.translucent,
                layout: gpu.translucent_layout,
                view_layout,
                scene_group,
                normal_layout,
                normal_sampler,
                flat_normal,
                white,
                visible,
                output,
                indices,
            };
            let bindings = ctx.scene.forward_bindings();
            let setup: TranslucentSetup = Box::new(move |pass: &mut PassBuilder<'_>| {
                if let Some(b) = pass.buffer(DEFORMED) {
                    pass.read_buffer(b, BufferRead::Vertex);
                }
                let light = ForwardLightReads::declare(pass);
                let fog = ForwardFogReads::declare(pass);
                let recorder: TranslucentRecorder =
                    Box::new(move |ctx: &mut PassContext<'_>, span: &[u32]| {
                        let entries = (
                            light.bind_entries(ctx, &bindings),
                            fog.bind_entries(ctx, &bindings),
                        );
                        parts.record(ctx, span, &entries.0, &entries.1);
                    });
                recorder
            });
            ctx.translucent.submit(TRANSLUCENT_SOURCE, setup, items);
        }
        if draws.is_empty() {
            return;
        }
        let (gbuffer, depth, depth_cut) = (gpu.gbuffer, gpu.depth, gpu.depth_cut);
        let timed = !shadow && self.timed_frame != Some(ctx.frame);
        if timed {
            self.timed_frame = Some(ctx.frame);
        }
        let (name, point) = if shadow {
            ("char.shadow_depth", InsertionPoint::VisibilityBuffer)
        } else {
            (GBUFFER_PASS, InsertionPoint::VisibilityBuffer)
        };
        graph.add_pass(name, point, PassKind::Raster, move |pass| {
            if let Some(b) = pass.buffer(DEFORMED) {
                pass.read_buffer(b, BufferRead::Vertex);
            }
            if shadow {
                if let Some(depth) = pass.texture(SHADOW_DEPTH) {
                    pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                }
            } else {
                let targets = [
                    GBUFFER_ALBEDO,
                    GBUFFER_NORMAL,
                    GBUFFER_EMISSIVE,
                    GBUFFER_MOTION,
                    GBUFFER_IDS,
                ];
                for (slot, name) in targets.iter().enumerate() {
                    if let Some(t) = pass.texture(name) {
                        pass.color_target(slot as u8, t, LoadOp::Load, StoreOp::Store);
                    }
                }
                if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                    pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                }
            }
            Box::new(move |ctx| {
                let Some(view) = ctx.view_uniforms() else {
                    return;
                };
                if timed {
                    timings.begin(ctx.encoder, GBUFFER_PASS);
                }
                if !ctx.begin_render_pass() {
                    return;
                }
                let mut current: Option<PipelineHandle> = None;
                // Group 3 (the G-buffer pipeline's and the cut shadow's): each draw's normal
                // map and coverage, bound when they change.
                let mut bound: Option<Group3> = None;
                for (k, draw) in &draws {
                    // In a shadow view an alpha-cut part needs the cut's fragments; every other
                    // draw keeps the depth-only pipeline.
                    let wanted = if !shadow {
                        gbuffer[usize::from(draw.two_sided)]
                    } else if draw.domain == PartDomain::AlphaCut {
                        depth_cut
                    } else {
                        depth
                    };
                    if current != Some(wanted) {
                        ctx.encoder.set_pipeline(wanted);
                        if current.is_none() {
                            ctx.bind_sequential(
                                0,
                                "renderer.view",
                                view_layout,
                                [BindingResource::buffer(view)],
                            );
                            ctx.encoder.set_bind_group(1, scene_group);
                            ctx.bind_sequential(
                                2,
                                "char.visible",
                                visible_layout,
                                [
                                    BindingResource::buffer(visible),
                                    BindingResource::buffer(curvature),
                                ],
                            );
                            ctx.encoder.set_vertex_buffer(0, output, 0);
                            ctx.encoder.set_index_buffer(indices, 0, IndexFormat::U32);
                        }
                        current = Some(wanted);
                    }
                    let maps = draw.maps(flat_normal, white);
                    let needs_maps = !shadow || wanted == depth_cut;
                    if needs_maps && bound != Some(maps) {
                        ctx.bind(
                            3,
                            "char.normal_map",
                            normal_layout,
                            group3_entries(maps.0, normal_sampler, maps.1, None, maps.2),
                        );
                        bound = Some(maps);
                    }
                    ctx.encoder.draw_indexed(
                        draw.index_count,
                        1,
                        draw.first_index,
                        draw.base_vertex,
                        *k,
                    );
                }
                ctx.end_render_pass();
                if timed {
                    timings.end(ctx.encoder, GBUFFER_PASS);
                    timings.resolve(ctx.encoder, GBUFFER_PASS);
                }
            })
        });
    }

    /// Crowd bodies in `view` (CHAR-07): one instanced draw per batch, in the timed
    /// `char.crowd` pass after `char.gbuffer`, only when a batch exists. A shadow view draws its
    /// own list of casting bodies depth only (CHAR-25).
    fn build_crowd(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some(gpu) = &self.gpu else { return };
        if view.kind == ViewKind::Shadow {
            self.build_crowd_shadow(view, graph, ctx);
            return;
        }
        if graph.texture(GBUFFER_ALBEDO).is_none() {
            return;
        }
        let Some((words, _)) = gpu.crowd_words else {
            return;
        };
        let draws = self.crowds.lock().draws.clone();
        if draws.is_empty() {
            return;
        }
        let timed = self.crowd_timed_frame != Some(ctx.frame);
        if timed {
            self.crowd_timed_frame = Some(ctx.frame);
        }
        let timings = self.crowd_timings.clone();
        let scene_group = ctx.scene_group;
        let view_layout = ctx.view_layout;
        let vertices = ctx.scene.meshes().skinned_vertices();
        let indices = ctx.scene.meshes().indices();
        let (pipeline, layout) = (gpu.crowd, gpu.crowd_layout);
        let (normal_layout, normal_sampler, flat_normal, white) = (
            gpu.normal_layout,
            gpu.normal_sampler,
            gpu.flat_normal,
            gpu.white,
        );
        // Alpha-cut parts (CHAR-35).
        let (cut_pipeline, cut_layout) = (gpu.crowd_cut, gpu.crowd_cut_layout);
        let records = gpu.crowd_cuts.map(|(b, _)| b);
        // Skin parts (CHAR-33): their pipelines and the curvature buffer, and lighting gets the
        // skin table even when no character draws.
        let (skin_pipeline, skin_cut_pipeline) = (gpu.crowd_skin_model, gpu.crowd_skin_model_cut);
        let curvature = gpu.crowd_curvature.map(|(b, _)| b);
        if let (true, true, true, Some(lut)) = (
            draws.iter().any(|d| d.batch.skin),
            gpu.lut_layers.iter().all(Option::is_some),
            graph.texture(SKIN_LUT).is_none(),
            gpu.lut,
        ) {
            graph.import_texture(SKIN_LUT, lut, TextureState::ShaderRead);
        }
        graph.add_pass(
            CROWD_PASS,
            InsertionPoint::VisibilityBuffer,
            PassKind::Raster,
            move |pass| {
                let targets = [
                    GBUFFER_ALBEDO,
                    GBUFFER_NORMAL,
                    GBUFFER_EMISSIVE,
                    GBUFFER_MOTION,
                    GBUFFER_IDS,
                ];
                for (slot, name) in targets.iter().enumerate() {
                    if let Some(t) = pass.texture(name) {
                        pass.color_target(slot as u8, t, LoadOp::Load, StoreOp::Store);
                    }
                }
                if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                    pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let Some(view) = ctx.view_uniforms() else {
                        return;
                    };
                    if timed {
                        timings.begin(ctx.encoder, CROWD_PASS);
                    }
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.bind_sequential(
                        0,
                        "renderer.view",
                        view_layout,
                        [BindingResource::buffer(view)],
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    // Crowd bodies have no normal map or coverage: the flat stand-ins.
                    ctx.bind(
                        3,
                        "char.normal_map",
                        normal_layout,
                        group3_entries(flat_normal, normal_sampler, white, None, [white; 3]),
                    );
                    ctx.encoder.set_vertex_buffer(0, vertices, 0);
                    ctx.encoder.set_index_buffer(indices, 0, IndexFormat::U32);
                    // The bound pipeline as (cut, skin), and whether slot 0 is bound at a skin
                    // batch's mesh (CHAR-33).
                    let mut bound = (false, false);
                    let mut at_mesh = false;
                    for draw in &draws {
                        let cut = draw.cut.zip(records);
                        let skin = curvature.filter(|_| draw.batch.skin);
                        let want = (cut.is_some(), skin.is_some());
                        if want != bound {
                            ctx.encoder.set_pipeline(match want {
                                (false, false) => pipeline,
                                (true, false) => cut_pipeline,
                                (false, true) => skin_pipeline,
                                (true, true) => skin_cut_pipeline,
                            });
                        }
                        // An alpha-cut part (CHAR-35), or one with maps (CHAR-40): its coverage,
                        // record and maps in group 3; back to the stand-ins after.
                        match cut {
                            Some((cut, records)) => {
                                let [color, mr, emissive] = cut.maps.bound(white);
                                ctx.bind_sequential(
                                    3,
                                    "char.crowd_cut",
                                    cut_layout,
                                    [
                                        BindingResource::Texture(flat_normal),
                                        BindingResource::Sampler(normal_sampler),
                                        BindingResource::Texture(cut.coverage.unwrap_or(white)),
                                        BindingResource::Buffer {
                                            buffer: records,
                                            offset: u64::from(cut.offset),
                                            size: Some(16),
                                        },
                                        BindingResource::Texture(color),
                                        BindingResource::Texture(mr),
                                        BindingResource::Texture(emissive),
                                    ],
                                );
                            }
                            None if bound.0 => {
                                ctx.bind(
                                    3,
                                    "char.normal_map",
                                    normal_layout,
                                    group3_entries(
                                        flat_normal,
                                        normal_sampler,
                                        white,
                                        None,
                                        [white; 3],
                                    ),
                                );
                            }
                            None => {}
                        }
                        bound = want;
                        ctx.bind(
                            2,
                            "char.crowd",
                            layout,
                            [
                                BindGroupEntry {
                                    binding: 0,
                                    resource: BindingResource::buffer(words),
                                },
                                BindGroupEntry {
                                    binding: 2,
                                    resource: BindingResource::Texture(draw.texture),
                                },
                            ],
                        );
                        // A skin batch (CHAR-33) draws with the pool bound at its mesh and the
                        // curvature at the mesh's first vertex, so both are fetched by the
                        // mesh-relative index; the next batch binds the pool whole again.
                        if let Some(curvature) = skin {
                            ctx.encoder.set_vertex_buffer(
                                0,
                                vertices,
                                draw.base_vertex.max(0) as u64 * euc_renderer::mesh::SKINNED_STRIDE,
                            );
                            ctx.encoder.set_vertex_buffer(
                                1,
                                curvature,
                                u64::from(draw.curvature) * 4,
                            );
                            at_mesh = true;
                            ctx.encoder.draw_indexed(
                                draw.index_count,
                                draw.batch.instances,
                                draw.first_index,
                                0,
                                draw.batch.first_instance,
                            );
                            continue;
                        }
                        if at_mesh {
                            ctx.encoder.set_vertex_buffer(0, vertices, 0);
                            at_mesh = false;
                        }
                        ctx.encoder.draw_indexed(
                            draw.index_count,
                            draw.batch.instances,
                            draw.first_index,
                            draw.base_vertex,
                            draw.batch.first_instance,
                        );
                    }
                    ctx.end_render_pass();
                    if timed {
                        timings.end(ctx.encoder, CROWD_PASS);
                        timings.resolve(ctx.encoder, CROWD_PASS);
                    }
                })
            },
        );
    }
}

impl CharacterFeature {
    /// Casting crowd bodies in shadow view `view` (CHAR-25): `char.crowd_shadow`, depth only
    /// into the shadow depth, one instanced draw per batch of the view's own list.
    fn build_crowd_shadow(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some(gpu) = &self.gpu else { return };
        if graph.texture(SHADOW_DEPTH).is_none() {
            return;
        }
        let Some((words, _)) = gpu.crowd_words else {
            return;
        };
        let draws = self.crowds.lock().shadow_draws_of(view.id).to_vec();
        if draws.is_empty() {
            return;
        }
        let scene_group = ctx.scene_group;
        let view_layout = ctx.view_layout;
        let vertices = ctx.scene.meshes().skinned_vertices();
        let indices = ctx.scene.meshes().indices();
        let (pipeline, layout) = (gpu.crowd_depth, gpu.crowd_layout);
        // Alpha-cut parts (CHAR-35).
        let (cut_pipeline, cut_layout) = (gpu.crowd_depth_cut, gpu.crowd_cut_layout);
        let records = gpu.crowd_cuts.map(|(b, _)| b);
        let (normal_sampler, flat_normal, white) = (gpu.normal_sampler, gpu.flat_normal, gpu.white);
        graph.add_pass(
            CROWD_SHADOW_PASS,
            InsertionPoint::VisibilityBuffer,
            PassKind::Raster,
            move |pass| {
                if let Some(depth) = pass.texture(SHADOW_DEPTH) {
                    pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let Some(view) = ctx.view_uniforms() else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.bind_sequential(
                        0,
                        "renderer.view",
                        view_layout,
                        [BindingResource::buffer(view)],
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    ctx.encoder.set_vertex_buffer(0, vertices, 0);
                    ctx.encoder.set_index_buffer(indices, 0, IndexFormat::U32);
                    let mut cutting = false;
                    for draw in &draws {
                        // An alpha-cut part's own entries (CHAR-35): `char.crowd_depth_cut`.
                        match (draw.cut, records) {
                            (Some(cut), Some(records)) => {
                                if !cutting {
                                    ctx.encoder.set_pipeline(cut_pipeline);
                                    cutting = true;
                                }
                                ctx.bind_sequential(
                                    3,
                                    "char.crowd_cut",
                                    cut_layout,
                                    [
                                        BindingResource::Texture(flat_normal),
                                        BindingResource::Sampler(normal_sampler),
                                        BindingResource::Texture(cut.coverage.unwrap_or(white)),
                                        BindingResource::Buffer {
                                            buffer: records,
                                            offset: u64::from(cut.offset),
                                            size: Some(16),
                                        },
                                        BindingResource::Texture(white),
                                        BindingResource::Texture(white),
                                        BindingResource::Texture(white),
                                    ],
                                );
                            }
                            _ if cutting => {
                                ctx.encoder.set_pipeline(pipeline);
                                cutting = false;
                            }
                            _ => {}
                        }
                        ctx.bind(
                            2,
                            "char.crowd",
                            layout,
                            [
                                BindGroupEntry {
                                    binding: 0,
                                    resource: BindingResource::buffer(words),
                                },
                                BindGroupEntry {
                                    binding: 2,
                                    resource: BindingResource::Texture(draw.texture),
                                },
                            ],
                        );
                        ctx.encoder.draw_indexed(
                            draw.index_count,
                            draw.batch.instances,
                            draw.first_index,
                            draw.base_vertex,
                            draw.batch.first_instance,
                        );
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }
}

impl RenderFeature for CharacterFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Frees the feature's own stand-ins, sampler, skin look-up table and visible and
    /// curvature lists (REND-55). Parts' maps are the game's, as uploaded.
    fn destroy(&mut self, device: &Device) {
        if let Some(gpu) = self.gpu.take() {
            device.destroy_sampler(gpu.normal_sampler);
            for texture in [Some(gpu.flat_normal), Some(gpu.white), gpu.lut]
                .into_iter()
                .flatten()
            {
                device.destroy_texture(texture);
            }
            for (buffer, _) in [gpu.visible, gpu.curvature, gpu.crowd_words, gpu.crowd_cuts]
                .into_iter()
                .flatten()
            {
                device.destroy_buffer(buffer);
            }
        }
        self.crowds.destroy(device);
        self.draws.clear();
    }

    /// Draws characters into the G-buffer and shadow depth the deferred path cleared.
    fn uses(&self) -> Vec<ResourceUse> {
        let mut uses = gbuffer_uses(InsertionPoint::VisibilityBuffer, UseKind::Modify);
        uses.push(ResourceUse::new(
            InsertionPoint::VisibilityBuffer,
            SHADOW_DEPTH,
            UseKind::Modify,
        ));
        // The skin table lighting looks up by name.
        uses.push(ResourceUse::new(
            InsertionPoint::VisibilityBuffer,
            SKIN_LUT,
            UseKind::Create,
        ));
        // Translucent parts go into the translucency queue (CHAR-20), so this feature builds
        // before the one that draws it.
        uses.push(ResourceUse::new(
            InsertionPoint::Translucency,
            TRANSLUCENT_QUEUE,
            UseKind::Modify,
        ));
        uses
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.shared.skinning().register(ctx)?;
        let device = ctx.device;
        // The visible list, then every mesh's vertex curvature.
        let visible_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "char.visible",
            (0..2)
                .map(|b| {
                    BindGroupLayoutEntry::new(b, ShaderStages::VERTEX, BindingType::STORAGE_READ)
                })
                .collect(),
        ))?;
        // The normal map and its sampler (CHAR-16), and a part's coverage (CHAR-20), for the
        // fragments of every pipeline that has them.
        let normal_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "char.normal_map",
            vec![
                BindGroupLayoutEntry::new(0, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D),
                BindGroupLayoutEntry::new(
                    1,
                    ShaderStages::FRAGMENT,
                    BindingType::Sampler(SamplerKind::Filtering),
                ),
                BindGroupLayoutEntry::new(2, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D),
            ]
            .into_iter()
            .chain(part_map_layout_entries())
            .collect(),
        ))?;
        let translucent_layout = device.create_bind_group_layout(&translucent_layout_desc())?;
        let normal_sampler = device.create_sampler(&SamplerDesc {
            address: AddressMode::Repeat,
            ..SamplerDesc::linear("char.normal_map")
        })?;
        // What characters without a map bind: one flat texel, never read past the strength test.
        let flat_normal = device.create_texture_with_levels(
            &TextureDesc::d2(
                "char.flat_normal",
                1,
                1,
                Format::Rgba8Unorm,
                TextureUsage::SAMPLED,
            ),
            &[&[128, 128, 255, 255]],
        )?;
        // What parts without a coverage texture bind: alpha 1, so the opacity is the material's.
        let white = device.create_texture_with_levels(
            &TextureDesc::d2(
                "char.white_coverage",
                1,
                1,
                Format::Rgba8Unorm,
                TextureUsage::SAMPLED,
            ),
            &[&[255, 255, 255, 255]],
        )?;
        let scene_layout = ctx.scene.layout();
        let draw_source = format!(
            "{VIEW_WGSL}{SCENE_WGSL}{GBUFFER_WGSL}{GBUFFER_MODEL_WGSL}{NORMAL_MAP_WGSL}{COVERAGE_WGSL}{}{}{EYE_SURFACE_WGSL}",
            part_maps_wgsl(),
            draw_wgsl()
        );
        // Into the G-buffer with the culling given, or depth only.
        let make = |label: &str, gbuffer: Option<CullMode>| {
            let mut desc =
                GraphicsPipelineDesc::new(label, ctx.shaders.stage(&draw_source, "vs_deformed"));
            desc.vertex_buffers = vec![deformed_layout()];
            desc.layouts = vec![ctx.view_layout, scene_layout, visible_layout];
            desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
            if label.starts_with("char.map_") {
                // Lighting's maps (CHAR-21): the renderer's shadow raster bias, as lighting's
                // own casters draw (reverse-Z: negative pushes the caster from the light).
                desc.depth = Some(DepthState {
                    bias: -SHADOW_CONSTANT_BIAS,
                    bias_slope_scale: -SHADOW_SLOPE_BIAS,
                    ..DepthState::reverse_z(Format::Depth32Float, true)
                });
            }
            if label.ends_with("depth_cut") {
                // Shadow depth with the cut: both faces, as `char.depth` draws them.
                desc.layouts.push(normal_layout);
                desc.fragment = Some(ctx.shaders.stage(&draw_source, "fs_char_cut_depth"));
                desc.raster = RasterState {
                    cull: CullMode::None,
                    ..RasterState::default()
                };
            } else if let Some(cull) = gbuffer {
                desc.layouts.push(normal_layout);
                desc.fragment = Some(ctx.shaders.stage(&draw_source, "fs_character"));
                desc.color_targets = vec![
                    ColorTarget::new(Format::Rgba8UnormSrgb),
                    ColorTarget::new(Format::Rgba16Float),
                    ColorTarget::new(Format::Rgba16Float),
                    ColorTarget::new(Format::Rg16Float),
                    ColorTarget::new(Format::R32Uint),
                ];
                desc.raster = RasterState {
                    cull,
                    ..RasterState::default()
                };
            } else {
                desc.raster = RasterState {
                    cull: CullMode::None,
                    ..RasterState::default()
                };
            }
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let gbuffer = [
            make("char.gbuffer", Some(CullMode::Back))?,
            make("char.gbuffer.two_sided", Some(CullMode::None))?,
        ];
        let depth = make("char.depth", None)?;
        let depth_cut = make("char.depth_cut", None)?;
        // The same two into lighting's own shadow maps (CHAR-21).
        let map_depth = make("char.map_depth", None)?;
        let map_depth_cut = make("char.map_depth_cut", None)?;
        // Translucent parts (CHAR-20): the translucency pass's contract, as the renderer's own
        // translucent pipelines take it: one premultiplied `Rgba16Float` target, depth tested
        // without writes, group 2 the translucent layout.
        let translucent_source = format!(
            "{VIEW_WGSL}{SCENE_WGSL}{GBUFFER_WGSL}{FORWARD_LIGHT_WGSL}{FORWARD_FOG_WGSL}{TRANSLUCENT_WGSL}{NORMAL_MAP_WGSL}{COVERAGE_WGSL}{}{}",
            part_maps_wgsl(),
            TRANSLUCENT_PART_WGSL.replace("{DRAW_WORDS}", &DRAW_WORDS.to_string())
        );
        let make_translucent = |label: &str, cull: CullMode| {
            let mut desc = GraphicsPipelineDesc::new(
                label,
                ctx.shaders
                    .stage(&translucent_source, "vs_char_translucent"),
            );
            desc.fragment = Some(
                ctx.shaders
                    .stage(&translucent_source, "fs_char_translucent"),
            );
            desc.vertex_buffers = vec![deformed_layout()];
            desc.layouts = vec![
                ctx.view_layout,
                scene_layout,
                translucent_layout,
                normal_layout,
            ];
            desc.raster = RasterState {
                cull,
                ..RasterState::default()
            };
            desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, false));
            desc.color_targets = vec![ColorTarget::blended(
                Format::Rgba16Float,
                BlendMode::Premultiplied,
            )];
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let translucent = [
            make_translucent("char.translucent.back", CullMode::Front)?,
            make_translucent("char.translucent", CullMode::Back)?,
        ];
        // Crowd bodies (CHAR-07): group 2 is the crowd list (the `visible` name `fs_character`'s
        // module declares) and the atlas, read in the vertex stage with `textureLoad`.
        let crowd_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "char.crowd",
            vec![
                BindGroupLayoutEntry::new(0, ShaderStages::VERTEX, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(
                    2,
                    ShaderStages::VERTEX,
                    BindingType::TEXTURE_2D_UNFILTERED,
                ),
            ],
        ))?;
        let crowd_source = format!("{draw_source}{}", crowd_wgsl());
        let crowd = {
            let mut desc =
                GraphicsPipelineDesc::new(CROWD_PASS, ctx.shaders.stage(&crowd_source, "vs_crowd"));
            desc.vertex_buffers = vec![crowd_vertex_layout()];
            desc.layouts = vec![ctx.view_layout, scene_layout, crowd_layout, normal_layout];
            desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
            desc.fragment = Some(ctx.shaders.stage(&crowd_source, "fs_character"));
            desc.color_targets = vec![
                ColorTarget::new(Format::Rgba8UnormSrgb),
                ColorTarget::new(Format::Rgba16Float),
                ColorTarget::new(Format::Rgba16Float),
                ColorTarget::new(Format::Rg16Float),
                ColorTarget::new(Format::R32Uint),
            ];
            desc.raster = RasterState {
                cull: CullMode::Back,
                ..RasterState::default()
            };
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?
        };
        // Crowd bodies depth only (CHAR-25): into the renderer's shadow views with no bias, as
        // `char.depth`, and into lighting's maps with the shadow raster bias, as `char.map_depth`.
        let make_crowd_depth = |label: &str, bias: bool| {
            let mut desc = GraphicsPipelineDesc::new(
                label,
                ctx.shaders.stage(&crowd_source, "vs_crowd_depth"),
            );
            desc.vertex_buffers = vec![crowd_vertex_layout()];
            desc.layouts = vec![ctx.view_layout, scene_layout, crowd_layout];
            desc.depth = Some(if bias {
                DepthState {
                    bias: -SHADOW_CONSTANT_BIAS,
                    bias_slope_scale: -SHADOW_SLOPE_BIAS,
                    ..DepthState::reverse_z(Format::Depth32Float, true)
                }
            } else {
                DepthState::reverse_z(Format::Depth32Float, true)
            });
            desc.raster = RasterState {
                cull: CullMode::None,
                ..RasterState::default()
            };
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let crowd_depth = make_crowd_depth("char.crowd_depth", false)?;
        let crowd_map_depth = make_crowd_depth("char.crowd_map_depth", true)?;
        // Alpha-cut crowd parts (CHAR-35): group 3 is the normal map's three bindings and the
        // part's cutoff record, a uniform range read by `vs_crowd_cut`. Only these three
        // pipelines are made from `vs_crowd_cut`'s source.
        let crowd_cut_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "char.crowd_cut",
            vec![
                BindGroupLayoutEntry::new(0, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D),
                BindGroupLayoutEntry::new(
                    1,
                    ShaderStages::FRAGMENT,
                    BindingType::Sampler(SamplerKind::Filtering),
                ),
                BindGroupLayoutEntry::new(2, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D),
                BindGroupLayoutEntry::new(3, ShaderStages::VERTEX, BindingType::UniformBuffer),
            ]
            .into_iter()
            .chain(part_map_layout_entries())
            .collect(),
        ))?;
        let crowd_cut_source = format!("{draw_source}{}", crowd_cut_wgsl());
        let crowd_cut = {
            let mut desc = GraphicsPipelineDesc::new(
                "char.crowd_cut",
                ctx.shaders.stage(&crowd_cut_source, "vs_crowd_cut"),
            );
            desc.vertex_buffers = vec![crowd_vertex_layout()];
            desc.layouts = vec![
                ctx.view_layout,
                scene_layout,
                crowd_layout,
                crowd_cut_layout,
            ];
            desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
            desc.fragment = Some(ctx.shaders.stage(&crowd_cut_source, "fs_character"));
            desc.color_targets = vec![
                ColorTarget::new(Format::Rgba8UnormSrgb),
                ColorTarget::new(Format::Rgba16Float),
                ColorTarget::new(Format::Rgba16Float),
                ColorTarget::new(Format::Rg16Float),
                ColorTarget::new(Format::R32Uint),
            ];
            desc.raster = RasterState {
                cull: CullMode::Back,
                ..RasterState::default()
            };
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?
        };
        // Their depth with the cut: both faces, as `char.depth_cut` and `char.map_depth_cut`.
        let make_crowd_depth_cut = |label: &str, bias: bool| {
            let mut desc = GraphicsPipelineDesc::new(
                label,
                ctx.shaders.stage(&crowd_cut_source, "vs_crowd_cut"),
            );
            desc.vertex_buffers = vec![crowd_vertex_layout()];
            desc.layouts = vec![
                ctx.view_layout,
                scene_layout,
                crowd_layout,
                crowd_cut_layout,
            ];
            desc.depth = Some(if bias {
                DepthState {
                    bias: -SHADOW_CONSTANT_BIAS,
                    bias_slope_scale: -SHADOW_SLOPE_BIAS,
                    ..DepthState::reverse_z(Format::Depth32Float, true)
                }
            } else {
                DepthState::reverse_z(Format::Depth32Float, true)
            });
            desc.fragment = Some(ctx.shaders.stage(&crowd_cut_source, "fs_char_cut_depth"));
            desc.raster = RasterState {
                cull: CullMode::None,
                ..RasterState::default()
            };
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let crowd_depth_cut = make_crowd_depth_cut("char.crowd_depth_cut", false)?;
        let crowd_map_depth_cut = make_crowd_depth_cut("char.crowd_map_depth_cut", true)?;
        // Skin on crowd bodies (CHAR-33): `char.crowd` and `char.crowd_cut` with the mesh's
        // curvature as a second vertex buffer. Only these two pipelines are made from the skin
        // stages' sources.
        let make_crowd_skin_model = |label: &str, source: &str, entry: &str, group3| {
            let mut desc = GraphicsPipelineDesc::new(label, ctx.shaders.stage(source, entry));
            desc.vertex_buffers = vec![crowd_vertex_layout(), crowd_curvature_layout()];
            desc.layouts = vec![ctx.view_layout, scene_layout, crowd_layout, group3];
            desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
            desc.fragment = Some(ctx.shaders.stage(source, "fs_character"));
            desc.color_targets = vec![
                ColorTarget::new(Format::Rgba8UnormSrgb),
                ColorTarget::new(Format::Rgba16Float),
                ColorTarget::new(Format::Rgba16Float),
                ColorTarget::new(Format::Rg16Float),
                ColorTarget::new(Format::R32Uint),
            ];
            desc.raster = RasterState {
                cull: CullMode::Back,
                ..RasterState::default()
            };
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let crowd_skin_model = make_crowd_skin_model(
            "char.crowd_skin_model",
            &format!("{draw_source}{}", crowd_skin_model_wgsl()),
            "vs_crowd_skin_model",
            normal_layout,
        )?;
        let crowd_skin_model_cut = make_crowd_skin_model(
            "char.crowd_skin_model_cut",
            &format!("{draw_source}{}", crowd_skin_model_cut_wgsl()),
            "vs_crowd_skin_model_cut",
            crowd_cut_layout,
        )?;
        // Blob shadows (CHAR-37): the mask's group 1 is the records, the depth and the normal;
        // the apply's group 0 is the mask.
        let blob_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "char.blob_mask",
            vec![
                BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::VERTEX_FRAGMENT,
                    BindingType::STORAGE_READ,
                ),
                BindGroupLayoutEntry::new(1, ShaderStages::FRAGMENT, BindingType::DEPTH_2D),
                BindGroupLayoutEntry::new(
                    2,
                    ShaderStages::FRAGMENT,
                    BindingType::TEXTURE_2D_UNFILTERED,
                ),
            ],
        ))?;
        let blob_apply_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "char.blob_apply",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::FRAGMENT,
                BindingType::TEXTURE_2D_UNFILTERED,
            )],
        ))?;
        let blob_source = format!("{VIEW_WGSL}{BLOB_WGSL}");
        let blob_mask = {
            let mut desc = GraphicsPipelineDesc::new(
                BLOB_MASK_PASS,
                ctx.shaders.stage(&blob_source, "vs_blob_mask"),
            );
            desc.fragment = Some(ctx.shaders.stage(&blob_source, "fs_blob_mask"));
            desc.layouts = vec![ctx.view_layout, blob_layout];
            desc.color_targets = vec![ColorTarget {
                blend: Some(BlendMode::Max),
                ..ColorTarget::new(Format::R8Unorm)
            }];
            // The inside faces, so a camera inside a blob's box still draws it.
            desc.raster = RasterState {
                cull: CullMode::Front,
                ..RasterState::default()
            };
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?
        };
        let blob_apply = {
            let mut desc = GraphicsPipelineDesc::new(
                BLOB_APPLY_PASS,
                ctx.shaders.stage(BLOB_APPLY_WGSL, "vs_blob_apply"),
            );
            desc.fragment = Some(ctx.shaders.stage(BLOB_APPLY_WGSL, "fs_blob_apply"));
            desc.layouts = vec![blob_apply_layout];
            // The base colour only: alpha, the material occlusion, is kept.
            desc.color_targets = vec![ColorTarget {
                blend: Some(BlendMode::Multiply),
                write_mask: 0b0111,
                ..ColorTarget::new(Format::Rgba8UnormSrgb)
            }];
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?
        };
        self.crowd_timings.create(device, &[CROWD_PASS]);
        self.timings.create(device, &[GBUFFER_PASS]);
        casters::lock(&self.map).pipelines = Some(MapPipelines {
            depth: map_depth,
            depth_cut: map_depth_cut,
            visible_layout,
            normal_layout,
            normal_sampler,
            flat_normal,
            crowd_depth: crowd_map_depth,
            crowd_layout,
            crowd_depth_cut: crowd_map_depth_cut,
            crowd_cut_layout,
            white,
        });
        self.gpu = Some(Gpu {
            gbuffer,
            depth,
            depth_cut,
            translucent,
            visible_layout,
            translucent_layout,
            normal_layout,
            normal_sampler,
            flat_normal,
            white,
            visible: None,
            crowd,
            crowd_layout,
            crowd_words: None,
            crowd_depth,
            crowd_cut,
            crowd_depth_cut,
            crowd_cut_layout,
            crowd_cuts: None,
            crowd_cut_bytes: Vec::new(),
            crowd_skin_model,
            crowd_skin_model_cut,
            crowd_curvature: None,
            curvature: None,
            blob_mask,
            blob_layout,
            blob_apply,
            blob_apply_layout,
            blob_records: None,
            lut: None,
            lut_layers: [None; SKIN_LUT_FAMILIES as usize],
        });
        Ok(())
    }

    fn extract(&mut self, world: &World, out: &mut RenderWorld) {
        let mut query = QueryState::<
            (
                Entity,
                &SkinnedCharacter,
                &WorldTransform,
                Option<&CharacterPose>,
                Option<&CharacterMorphWeights>,
                Option<&CharacterSkin>,
                Option<&CharacterTier>,
                Option<&CrowdCharacter>,
            ),
            Without<CrowdFrame>,
        >::new(world);
        let mut characters: Vec<ExtractedCharacter> = query
            .iter(world)
            .map(
                |(entity, character, transform, pose, morphs, skin, tier, crowd)| {
                    // The drawn pose, as every presentation reader takes it: between the
                    // tick's two poses at the frame's alpha (REND-17), plus the render-only
                    // offset of the nearest of the entity and its ancestors (NETC-13, NETC-15).
                    let drawn = drawn_transform(world, entity).unwrap_or(*transform);
                    ExtractedCharacter {
                        entity: entity.to_bits(),
                        character: *character,
                        position: drawn.position,
                        rotation: drawn.rotation,
                        rows: pose.map(|p| p.rows.clone()),
                        morph_weights: morphs.map(|m| m.0.clone()),
                        skin: skin.map(|s| s.0),
                        snaps: drawn_snaps(world, entity),
                        tier: tier.copied().unwrap_or_default(),
                        appearance: crowd.and_then(|c| Some((c.mesh, c.seed?))),
                        blob: world.get::<CharacterBlobShadow>(entity).map(|b| b.0),
                        crowd_mesh: crowd.map(|c| c.mesh),
                        parts: world.get::<CharacterParts>(entity).cloned(),
                    }
                },
            )
            .collect();
        characters.sort_by_key(|c| c.entity);
        // Crowd bodies (CHAR-07): an entity with a `CrowdFrame` draws as one, and not as a
        // character (the `Without` above), so it is never drawn by both paths.
        let mut query = QueryState::<(
            Entity,
            &CrowdCharacter,
            &WorldTransform,
            &CrowdFrame,
            Option<&CharacterTier>,
            Option<&CharacterSkin>,
            Option<&CrowdClipFade>,
        )>::new(world);
        let mut crowds: Vec<ExtractedCrowd> = query
            .iter(world)
            .map(|(entity, crowd, transform, frame, tier, skin, fade)| {
                let drawn = drawn_transform(world, entity).unwrap_or(*transform);
                ExtractedCrowd {
                    entity: entity.to_bits(),
                    crowd: *crowd,
                    position: drawn.position,
                    rotation: drawn.rotation * Quat::from_axis_angle(Vec3::Y, frame.facing),
                    frame: *frame,
                    snaps: drawn_snaps(world, entity),
                    tier: tier.copied().unwrap_or_default(),
                    skin: skin.map(|s| s.0),
                    fade: fade.copied(),
                }
            })
            .collect();
        crowds.sort_by_key(|c| c.entity);
        out.insert(CharacterExtract { characters, crowds });
        cloth::extract(&mut self.shared.lock(), world);
    }

    fn update_scene(&mut self, scene: &mut GpuScene, render_world: &RenderWorld) {
        let (extracted, crowds) = render_world
            .get::<CharacterExtract>()
            .map_or((&[][..], &[][..]), |x| (&x.characters[..], &x.crowds[..]));
        self.sync_ecs(scene, extracted);
        self.sync_crowds(scene, crowds);
        // Crowd members' forms for this frame, from the last frame's main view (CHAR-08):
        // decided before any feature prepares, so geometry's impostor feature sees the groups
        // whatever order the two prepare in.
        let chain = self.shared.lock().chain;
        self.crowds.lock().decide(scene, &chain);
        self.apply_crowd_debug_view(scene);
        let shared = self.shared.clone();
        let mut state = shared.lock();
        cloth::sync_ecs(&mut state, &self.ecs);
        // A character whose own instance was despawned behind the handle's back takes its
        // part instances with it.
        let orphaned: Vec<u32> = state
            .parts
            .keys()
            .filter(|id| {
                state
                    .characters
                    .get(id)
                    .is_none_or(|e| scene.slot(e.instance).is_none())
            })
            .copied()
            .collect();
        for id in orphaned {
            for part in state.parts.remove(&id).unwrap_or_default() {
                scene.despawn(part);
            }
        }
        // Parts share the character's overrides (a game's tint and emission, the debug view's
        // colours) through its model (CHAR-22), so nothing is copied to them.
        self.apply_debug_view(scene, &state);
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.prepare_blobs(ctx)?;
        let Some(gpu) = &mut self.gpu else {
            return Ok(());
        };
        let device = ctx.device;
        let skinning = self.shared.skinning();
        self.prepared_frame = ctx.frame;
        // Last frame's lighting maps, and nothing for the hook until this frame's draws are
        // made (CHAR-21).
        let maps = {
            let mut map = casters::lock(&self.map);
            map.frame = None;
            map.crowd = None;
            map.last_planes(ctx.frame, ctx.scene.origin())
        };
        // Characters whose instance was despawned behind the handle's back are dropped.
        let mut state = self.shared.lock();
        let scene = &*ctx.scene;
        let stale: Vec<u32> = state
            .characters
            .iter()
            .filter(|(_, e)| scene.slot(e.instance).is_none())
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            if let Some(entry) = state.characters.remove(&id) {
                skinning.remove(entry.instance);
            }
            // `update_scene` despawned its part instances.
            state.parts.remove(&id);
            state.morph_weights.remove(&id);
            drop_coverage(&mut state, id);
        }
        state.drawn.clear();
        let unseen = classify(&mut state, &skinning, scene, ctx.views, &maps);
        place_all(&mut state)?;
        cloth::draw(&mut state, ctx.frame);
        let mut lods = [0u32; 4];
        let mut visible = Vec::new();
        self.draws.clear();
        let mut vertices = 0u32;
        // Where each mesh's curvature starts in the curvature buffer.
        let mut offsets = Vec::with_capacity(state.meshes.len());
        let mut total_curvature = 0u32;
        for mesh in &state.meshes {
            offsets.push(total_curvature);
            total_curvature += mesh.curvature.len() as u32;
        }
        let profile_debug = self.debug_view == CharacterDebugView::Profile;
        let mut any_skin = false;
        let mut drawn_characters = 0u32;
        for (id, entry) in &state.characters {
            if !entry.seen {
                continue;
            }
            lods[entry.lod.index() as usize] += 1;
            let own = entry.mesh.0 as usize;
            let (Some(slot), Some(drawn), Some(first)) = (
                scene.slot(entry.instance),
                entry.drawn,
                skinning.first_vertex(entry.instance),
            ) else {
                continue;
            };
            let mesh = &state.meshes[drawn];
            let (word, eye) = match (entry.skin, entry.eye, entry.teeth) {
                (Some(profile), _, _) => {
                    any_skin = true;
                    (
                        model_word(SKIN_MODEL_ID, skin_param(profile.family)),
                        [0; 2],
                    )
                }
                (None, Some(eye), _) => (model_word(EYE_MODEL_ID, 0), eye.draw_words()),
                (None, None, Some(teeth)) => (model_word(TEETH_MODEL_ID, teeth.param()), [0; 2]),
                (None, None, None) => (0, [0; 2]),
            };
            let word = word | if profile_debug { PROFILE_DEBUG_BIT } else { 0 };
            let delta = offsets[drawn] as i32 - first as i32;
            let normal_map = entry.normal_map.filter(|m| m.strength > 0.0);
            let extra = state.parts.get(id).map_or(&[][..], Vec::as_slice);
            // One draw per part, all from the one skinned copy: the first part with the
            // character's instance and profiles, later ones with their part instance's
            // material and the standard model (a part without one, the first's material).
            for (at, &(first_index, index_count)) in mesh.parts.iter().enumerate() {
                // The character's own part a LOD's submesh stands for.
                let k = state.own_part(own, drawn, at) as usize;
                let part = if k == 0 {
                    None
                } else {
                    extra.get(k - 1).copied()
                };
                let found = part.and_then(|p| scene.slot(p).map(|s| (p, s)));
                let first_part = found.is_none();
                let (instance, slot) = found.unwrap_or((entry.instance, slot));
                let (word, eye, words) = if first_part {
                    (word, eye, normal_map.map_or([0; 2], |m| m.draw_words()))
                } else {
                    (0, [0; 2], [0; 2])
                };
                // The part's domain, from its material as uploaded and its coverage (CHAR-20).
                let flags = scene
                    .slot_material(slot)
                    .map_or(0, |m| scene.uploaded_material_flags(m));
                let coverage = state.coverage.get(&(*id, k as u32)).copied();
                let domain = part_domain(flags, coverage);
                let part_maps = state
                    .part_maps
                    .get(&(*id, k as u32))
                    .copied()
                    .unwrap_or_default();
                // A fabric, where no profile has the part's model already (CHAR-44).
                let sheen = state.sheen.get(&(*id, k as u32)).copied();
                let (word, eye) = match sheen {
                    Some(sheen) if word & 15 == 0 && domain != PartDomain::Translucent => (
                        word | model_word(CLOTH_MODEL_ID, sheen.param()),
                        [sheen.amount.to_bits(), 0],
                    ),
                    _ => (word, eye),
                };
                let cutoff = match (domain, coverage) {
                    (PartDomain::AlphaCut, Some(c)) => c.cutoff,
                    _ => 0.0,
                };
                visible.extend(slot.to_le_bytes());
                visible.extend(entry.fade.to_bits().to_le_bytes());
                visible.extend(word.to_le_bytes());
                visible.extend(delta.to_le_bytes());
                visible.extend(eye[0].to_le_bytes());
                visible.extend(eye[1].to_le_bytes());
                visible.extend(words[0].to_le_bytes());
                visible.extend((words[1] | part_maps.draw_bits()).to_le_bytes());
                visible.extend(cutoff.to_bits().to_le_bytes());
                self.draws.push(Draw {
                    first_index,
                    index_count,
                    base_vertex: first as i32,
                    cast_shadow: entry.cast_shadow,
                    owner: entry.instance,
                    normal_map: if first_part {
                        normal_map.map(|m| m.texture)
                    } else {
                        None
                    },
                    domain,
                    coverage: coverage.and_then(|c| c.texture),
                    two_sided: flags & MATERIAL_FLAG_TWO_SIDED != 0,
                    instance,
                    part_maps,
                });
            }
            drawn_characters += 1;
            vertices += mesh.source.vertex_count;
        }
        self.total_vertices = vertices;
        state.stats = CharacterStats {
            characters: drawn_characters,
            skinned_vertices: vertices,
            unseen,
            lods,
        };
        let curvature: Option<Vec<u8>> =
            (state.curvature_dirty || gpu.curvature.is_none()).then(|| {
                state
                    .meshes
                    .iter()
                    .flat_map(|m| m.curvature.iter().flat_map(|k| k.to_le_bytes()))
                    .collect()
            });
        state.curvature_dirty = false;
        // Written when a drawn character or a crowd skin batch (CHAR-33) has skin.
        let lut = {
            let wanted = state
                .families
                .map(|f| f.unwrap_or_else(default_mean_free_path));
            (wanted, state.lut.clone())
        };
        drop(state);
        skinning.prepare(ctx)?;
        let usage = BufferUsage::STORAGE | BufferUsage::COPY_DST;
        if let Some(bytes) = curvature {
            let entries = (bytes.len() / 4).max(1) as u32;
            let buffer = grow(
                device,
                &mut gpu.curvature,
                "char.curvature",
                entries,
                4,
                usage,
            )?;
            if !bytes.is_empty() {
                device.write_buffer(buffer, 0, &bytes)?;
            }
        }
        let crowd_skin;
        // Crowd bodies (CHAR-07): culled, sorted and batched once a frame, into the crowd list.
        {
            let model_word = if profile_debug { PROFILE_DEBUG_BIT } else { 0 };
            let mut crowd = self.crowds.lock();
            crowd.prepare(device, ctx.scene, ctx.views, &maps, model_word);
            // Clip fades (ANIM-27): each atlas's blended rows, in this frame's half.
            for (texture, width, row, rows, texels) in crowd.fade_uploads() {
                device.write_texture(
                    texture,
                    &TextureRegion {
                        mip: 0,
                        origin: [0, row, 0],
                        extent: [width, rows, 1],
                        aspect: TextureAspect::All,
                    },
                    texels,
                    None,
                )?;
            }
            if !crowd.words.is_empty() {
                let entries = (crowd.words.len() / (CROWD_WORDS * 4)) as u32;
                let buffer = grow(
                    device,
                    &mut gpu.crowd_words,
                    "char.crowd_words",
                    entries,
                    (CROWD_WORDS * 4) as u64,
                    usage,
                )?;
                device.write_buffer(buffer, 0, &crowd.words)?;
            }
            // Alpha-cut parts' cutoff records (CHAR-35), written when they change.
            if !crowd.cut_records.is_empty() {
                let records = (crowd.cut_records.len() / CROWD_CUT_RECORD) as u32;
                let fresh = gpu.crowd_cuts.is_none_or(|(_, c)| c < records);
                let buffer = grow(
                    device,
                    &mut gpu.crowd_cuts,
                    "char.crowd_cuts",
                    records,
                    CROWD_CUT_RECORD as u64,
                    BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                )?;
                if fresh || gpu.crowd_cut_bytes != crowd.cut_records {
                    device.write_buffer(buffer, 0, &crowd.cut_records)?;
                    gpu.crowd_cut_bytes.clone_from(&crowd.cut_records);
                }
            }
            // Casting bodies for lighting's maps (CHAR-25), before the return for no
            // character draws, so a crowd-only scene casts.
            if !crowd.map_members.is_empty() {
                casters::lock(&self.map).crowd = Some(CrowdMapFrame {
                    frame: ctx.frame,
                    origin: ctx.scene.origin(),
                    members: crowd.map_members.clone(),
                    meshes: crowd.map_meshes.clone(),
                    cut_members: crowd.map_cut_members.clone(),
                    cuts: crowd.map_cuts.clone(),
                    cut_buffer: gpu
                        .crowd_cuts
                        .filter(|_| !crowd.cut_records.is_empty())
                        .map(|(b, _)| b),
                    vertices: ctx.scene.meshes().skinned_vertices(),
                    indices: ctx.scene.meshes().indices(),
                });
            }
            if crowd.shadow_stats.shadow_drawn > 0 {
                self.crowd_shadow_latch
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            // Skin on crowd bodies (CHAR-33): every crowd mesh's curvature, written when a skin
            // batch draws and a mesh was added since the last write.
            crowd_skin = crowd.batches.iter().any(|b| b.skin);
            if crowd_skin && (crowd.curvature_dirty || gpu.crowd_curvature.is_none()) {
                let entries = crowd.curvature.len().max(1) as u32;
                let buffer = grow(
                    device,
                    &mut gpu.crowd_curvature,
                    "char.crowd_curvature",
                    entries,
                    4,
                    BufferUsage::VERTEX | BufferUsage::COPY_DST,
                )?;
                if !crowd.curvature.is_empty() {
                    let bytes: Vec<u8> = crowd
                        .curvature
                        .iter()
                        .flat_map(|k| k.to_le_bytes())
                        .collect();
                    device.write_buffer(buffer, 0, &bytes)?;
                }
                crowd.curvature_dirty = false;
            }
        }
        if any_skin || crowd_skin {
            let (wanted, jobs) = lut;
            write_skin_lut(device, gpu, &wanted, &jobs)?;
        }
        if self.draws.is_empty() {
            return Ok(());
        }
        let count = self.draws.len() as u32;
        let stride = (DRAW_WORDS * 4) as u64;
        let visible_buffer = grow(
            device,
            &mut gpu.visible,
            "char.visible",
            count,
            stride,
            usage,
        )?;
        device.write_buffer(visible_buffer, 0, &visible)?;
        self.publish_map_frame(ctx, visible_buffer);
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        self.build_characters(view, graph, ctx);
        self.build_crowd(view, graph, ctx);
        self.build_blobs(view, graph, ctx);
    }

    fn settings(&self) -> &'static [&'static str] {
        KEYS
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        match (key, value) {
            ("r.char.debug_view", SettingValue::Text(text)) => {
                match CharacterDebugView::parse(text) {
                    Some(view) => {
                        self.debug_view = view;
                        true
                    }
                    None => false,
                }
            }
            ("r.char.lod_distances_m", SettingValue::Text(text)) => {
                match CharacterLodChain::parse_distances(text) {
                    Some(distances) => {
                        self.shared.lock().chain.distances_m = distances;
                        true
                    }
                    None => false,
                }
            }
            ("r.char.hero_cap", SettingValue::Int(cap)) if (1..=32).contains(cap) => {
                self.shared.lock().chain.hero_cap = *cap as u32;
                true
            }
            ("r.char.lod2_cap", SettingValue::Int(cap)) if (0..=2000).contains(cap) => {
                self.crowds.lock().lod2_cap = *cap as u32;
                true
            }
            ("r.char.crowd_fade_pct", SettingValue::Int(pct)) if (0..=50).contains(pct) => {
                self.crowds.lock().fade_pct = *pct as u32;
                true
            }
            ("r.char.lod2_cap_margin_pct", SettingValue::Int(pct)) if (0..=50).contains(pct) => {
                self.crowds.lock().cap_margin_pct = *pct as u32;
                true
            }
            ("r.char.crowd_switch_frames", SettingValue::Int(n)) if (0..=60).contains(n) => {
                self.crowds.lock().switch_frames = *n as u32;
                true
            }
            ("r.char.crowd_cast_shadows", SettingValue::Bool(on)) => {
                self.crowds.lock().cast_off = !*on;
                true
            }
            ("r.char.blob_shadows", SettingValue::Bool(on)) => {
                self.blob.off = !*on;
                true
            }
            ("r.char.blob_shadow_distance_m", SettingValue::Int(m)) if (10..=500).contains(m) => {
                self.blob.distance_m = *m as u32;
                true
            }
            ("r.char.near_cap", SettingValue::Int(cap)) if (0..=1000).contains(cap) => {
                self.shared.lock().chain.near_cap = *cap as u32;
                true
            }
            (key, value) => self.shared.skinning().apply_setting(key, value),
        }
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let (drawn, stats) = {
            let state = self.shared.lock();
            (state.drawn.values().sum::<u32>(), state.stats)
        };
        let crowd = self.crowds.stats();
        let crowds_in_use = self.crowds.has_atlas();
        // Blob shadows' counters (CHAR-37), once a frame has listed a blob.
        let blob_counters = self.blob.latch.then_some([
            ("blob_listed", u64::from(self.blob.stats.listed)),
            ("blob_drawn", u64::from(self.blob.stats.drawn)),
        ]);
        let mut counters = vec![
            ("characters", stats.characters as u64),
            ("skinned_vertices", self.total_vertices as u64),
            ("drawn", drawn as u64),
            ("unseen", stats.unseen as u64),
        ];
        // Crowd bodies' counters (CHAR-07), once a game has added an animation texture: a
        // feature with no crowd reports what it did before crowds existed.
        if crowds_in_use {
            counters.extend([
                ("crowd_members", crowd.members as u64),
                ("crowd_drawn", crowd.drawn as u64),
                ("crowd_batches", crowd.batches as u64),
                ("crowd_unbaked", crowd.unbaked as u64),
            ]);
        }
        // Crowd impostors' counters (CHAR-08), once a game has given the crowd a table.
        if self.crowds.has_impostors() {
            let split = self.crowds.impostor_stats();
            counters.extend([
                ("crowd_impostors", split.impostors as u64),
                ("crowd_over_cap", split.over_cap as u64),
                ("crowd_no_impostor", split.no_impostor as u64),
            ]);
        }
        // Crowd shadows' counters (CHAR-25), once a crowd body has cast into a shadow view or a
        // lighting map: a scene that never draws one reports what it did before.
        let map_drawn = casters::lock(&self.map).crowd_drawn(self.prepared_frame);
        let latch = &self.crowd_shadow_latch;
        if map_drawn > 0 {
            latch.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if latch.load(std::sync::atomic::Ordering::Relaxed) {
            counters.extend([
                (
                    "crowd_shadow_drawn",
                    self.crowds.shadow_stats().shadow_drawn as u64,
                ),
                ("crowd_map_drawn", map_drawn),
            ]);
        }
        // The crowd cross-fade's counters (CHAR-28), once a member has faded or the cap margin
        // has kept a body: a scene that never does reports what it did before.
        let band = self.crowds.band_stats();
        let band_latch = &self.crowd_band_latch;
        if band.fading > 0 || band.held > 0 {
            band_latch.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if band_latch.load(std::sync::atomic::Ordering::Relaxed) {
            counters.extend([
                ("crowd_fading", band.fading as u64),
                ("crowd_cap_held", band.held as u64),
            ]);
        }
        // The crowd switch fade's counters (CHAR-31), once a member has switched on its timer,
        // waited or had its out-fade cut: a scene that never does reports what it did before.
        let switches = self.crowds.switch_stats();
        let switch_latch = &self.crowd_switch_latch;
        if switches.switching > 0 || switches.waiting > 0 || switches.cut > 0 {
            switch_latch.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if switch_latch.load(std::sync::atomic::Ordering::Relaxed) {
            counters.extend([
                ("crowd_switching", switches.switching as u64),
                ("crowd_switch_waiting", switches.waiting as u64),
                ("crowd_switch_cut", switches.cut as u64),
            ]);
        }
        counters.extend(blob_counters.into_iter().flatten());
        counters
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Extraction draws the drawn pose: the simulated `WorldTransform` plus the render-only
    /// `VisualOffset` netcode writes (NETC-13), and the pose itself without one.
    #[test]
    fn extraction_draws_the_visual_offset() {
        use euc_ecs::WorldDesc;
        use euc_math::{DVec3, Vec3};
        let mut world = World::new(WorldDesc::default());
        let at = |x: f64| WorldPos(DVec3::new(x, 1.0, 0.0));
        let character = SkinnedCharacter::new(CharacterMeshId(0), MaterialId(0));
        let plain = world.spawn();
        world.insert(plain, character).unwrap();
        world.insert(plain, WorldTransform::at(at(2.0))).unwrap();
        let smoothed = world.spawn();
        world.insert(smoothed, character).unwrap();
        world.insert(smoothed, WorldTransform::at(at(5.0))).unwrap();
        let turn = Quat::from_axis_angle(Vec3::Y, 0.25);
        let offset = euc_physics::VisualOffset {
            translation: Vec3::new(-0.25, 0.0, 0.0),
            rotation: turn,
        };
        world.insert(smoothed, offset).unwrap();
        let mut feature = CharacterFeature::new();
        let mut out = RenderWorld::new();
        feature.extract(&world, &mut out);
        let got = &out.get::<CharacterExtract>().unwrap().characters;
        let find = |e: Entity| got.iter().find(|c| c.entity == e.to_bits()).unwrap();
        assert_eq!(find(plain).position, at(2.0));
        assert_eq!(find(plain).rotation, Quat::IDENTITY);
        let drawn = euc_physics::drawn_transform(&world, smoothed).unwrap();
        assert_eq!(find(smoothed).position, at(4.75));
        assert_eq!(find(smoothed).position, drawn.position);
        assert_eq!(find(smoothed).rotation, drawn.rotation);
        assert!((find(smoothed).rotation.y - turn.y).abs() < 1e-6);
    }

    /// Extraction reads each entity's `CharacterTier`, `Active` without one, as a character and
    /// as a crowd body (CHAR-29).
    #[test]
    fn extraction_reads_the_tier() {
        use euc_ecs::WorldDesc;
        use euc_math::DVec3;
        let mut world = World::new(WorldDesc::default());
        let at = |x: f64| WorldPos(DVec3::new(x, 0.0, 0.0));
        let character = SkinnedCharacter::new(CharacterMeshId(0), MaterialId(0));
        let crowd = CrowdCharacter::new(crate::CrowdMeshId(0), MaterialId(0));
        let frame = CrowdFrame {
            clip_key: 1,
            phase: 0.0,
            facing: 0.0,
        };
        let spawn = |world: &mut World, x: f64, tier: Option<CharacterTier>, as_crowd: bool| {
            let e = world.spawn();
            world.insert(e, WorldTransform::at(at(x))).unwrap();
            world.insert(e, character).unwrap();
            if as_crowd {
                world.insert(e, crowd).unwrap();
                world.insert(e, frame).unwrap();
            }
            if let Some(t) = tier {
                world.insert(e, t).unwrap();
            }
            e
        };
        let plain = spawn(&mut world, 1.0, None, false);
        let minimal = spawn(&mut world, 2.0, Some(CharacterTier::Minimal), false);
        let plain_crowd = spawn(&mut world, 3.0, None, true);
        let minimal_crowd = spawn(&mut world, 4.0, Some(CharacterTier::Minimal), true);
        let mut out = RenderWorld::new();
        CharacterFeature::new().extract(&world, &mut out);
        let got = out.get::<CharacterExtract>().unwrap();
        let character_tier = |e: Entity| {
            got.characters
                .iter()
                .find(|c| c.entity == e.to_bits())
                .map(|c| c.tier)
        };
        let crowd_tier = |e: Entity| {
            got.crowds
                .iter()
                .find(|c| c.entity == e.to_bits())
                .map(|c| c.tier)
        };
        assert_eq!(character_tier(plain), Some(CharacterTier::Active));
        assert_eq!(character_tier(minimal), Some(CharacterTier::Minimal));
        assert_eq!(crowd_tier(plain_crowd), Some(CharacterTier::Active));
        assert_eq!(crowd_tier(minimal_crowd), Some(CharacterTier::Minimal));
        // An entity with a `CrowdFrame` is only in the crowd list.
        assert_eq!(character_tier(minimal_crowd), None);
        assert_eq!(got.characters.len(), 2);
        assert_eq!(got.crowds.len(), 2);
    }

    /// A character with a seeded `CrowdCharacter` extracts its crowd mesh and seed, so its
    /// character form wears the crowd body's look (CHAR-26).
    #[test]
    fn extraction_reads_the_seed() {
        use euc_ecs::WorldDesc;
        use euc_math::DVec3;
        let mut world = World::new(WorldDesc::default());
        let character = SkinnedCharacter::new(CharacterMeshId(0), MaterialId(0));
        let mesh = crate::CrowdMeshId(3);
        let seeded = CrowdCharacter {
            seed: Some(77),
            ..CrowdCharacter::new(mesh, MaterialId(0))
        };
        let frame = CrowdFrame {
            clip_key: 1,
            phase: 0.0,
            facing: 0.0,
        };
        let spawn = |world: &mut World, x: f64, crowd: Option<CrowdCharacter>| {
            let e = world.spawn();
            world
                .insert(e, WorldTransform::at(WorldPos(DVec3::new(x, 0.0, 0.0))))
                .unwrap();
            world.insert(e, character).unwrap();
            if let Some(c) = crowd {
                world.insert(e, c).unwrap();
            }
            e
        };
        let promoted = spawn(&mut world, 1.0, Some(seeded));
        let body = spawn(&mut world, 2.0, Some(seeded));
        world.insert(body, frame).unwrap();
        let seedless = spawn(
            &mut world,
            3.0,
            Some(CrowdCharacter::new(mesh, MaterialId(0))),
        );
        let plain = spawn(&mut world, 4.0, None);
        let mut out = RenderWorld::new();
        CharacterFeature::new().extract(&world, &mut out);
        let got = out.get::<CharacterExtract>().unwrap();
        let appearance = |e: Entity| {
            got.characters
                .iter()
                .find(|c| c.entity == e.to_bits())
                .map(|c| c.appearance)
        };
        assert_eq!(appearance(promoted), Some(Some((mesh, 77))));
        assert_eq!(appearance(seedless), Some(None));
        assert_eq!(appearance(plain), Some(None));
        assert_eq!(appearance(body), None);
        let crowd = got
            .crowds
            .iter()
            .find(|c| c.entity == body.to_bits())
            .unwrap();
        assert_eq!(crowd.crowd.seed, Some(77));
    }

    /// Extraction draws a tracked character between its tick's two poses at the frame's alpha
    /// (REND-17), and a part hung under it moves with it.
    #[test]
    fn extraction_draws_between_ticks() {
        use euc_ecs::{ChildOf, WorldDesc};
        use euc_math::DVec3;
        use euc_physics::{publish_tick_alpha, record_previous, PreviousTransform};
        let mut world = World::new(WorldDesc::default());
        let at = |x: f64| WorldPos(DVec3::new(x, 1.0, 0.0));
        let character = SkinnedCharacter::new(CharacterMeshId(0), MaterialId(0));
        let pawn = world.spawn();
        world.insert(pawn, character).unwrap();
        world.insert(pawn, WorldTransform::at(at(2.0))).unwrap();
        let held = world.spawn();
        world.insert(held, character).unwrap();
        world.insert(held, WorldTransform::at(at(2.5))).unwrap();
        world.insert(held, ChildOf(pawn)).unwrap();
        assert!(PreviousTransform::track(&mut world, pawn));
        // One tick: the record, then the pawn and what it holds move a metre.
        record_previous(&mut world);
        world.get_mut::<WorldTransform>(pawn).unwrap().position = at(3.0);
        world.get_mut::<WorldTransform>(held).unwrap().position = at(3.5);
        let extract = |world: &World| {
            let mut out = RenderWorld::new();
            CharacterFeature::new().extract(world, &mut out);
            let got = out.get::<CharacterExtract>().unwrap().characters.clone();
            let x = |e: Entity| {
                let c = got.iter().find(|c| c.entity == e.to_bits()).unwrap();
                c.position.0.x
            };
            (x(pawn), x(held))
        };
        publish_tick_alpha(&mut world, 0.25, 1, 1);
        assert_eq!(extract(&world), (2.25, 2.75));
        publish_tick_alpha(&mut world, 1.0, 1, 1);
        assert_eq!(extract(&world), (3.0, 3.5));
    }

    #[test]
    fn profile_palette_colours_are_far_apart_and_from_grey() {
        // Measured as shown: after the sRGB encode of the output.
        let encode = |c: f32| {
            if c <= 0.003_130_8 {
                c * 12.92
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            }
        };
        let distance = |a: [f32; 3], b: [f32; 3]| {
            let (a, b) = (a.map(encode), b.map(encode));
            ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
        };
        for (i, a) in PROFILE_PALETTE.iter().enumerate() {
            assert!(distance(*a, [0.5; 3]) > 0.25, "family {i} is near the grey");
            for (j, b) in PROFILE_PALETTE.iter().enumerate().skip(i + 1) {
                assert!(
                    distance(*a, *b) > 0.2,
                    "families {i} and {j}: {a:?} and {b:?}"
                );
            }
        }
        // Every entry is in the shader.
        let wgsl = draw_wgsl();
        assert!(!wgsl.contains("{PROFILE_PALETTE}"));
        assert_eq!(wgsl.matches("vec3<f32>(0.7914").count(), 1);
    }

    #[test]
    fn spheres_outside_a_plane_are_culled_and_broken_ones_kept() {
        let view = euc_renderer::View::perspective(
            ViewId(0),
            WorldPos(euc_math::DVec3::new(0.0, 0.0, 4.0)),
            1.0,
            64,
            64,
        )
        .looking_at(WorldPos::ORIGIN);
        let planes = view.view_proj(WorldPos::ORIGIN).frustum_planes();
        assert!(sphere_in_frustum(&planes, (Vec3::ZERO, 1.0)));
        assert!(!sphere_in_frustum(
            &planes,
            (Vec3::new(4.0, 1.0, 0.0), 1.04)
        ));
        assert!(!sphere_in_frustum(&planes, (Vec3::new(0.0, 0.0, 6.0), 1.0)));
        assert!(sphere_in_frustum(&planes, (Vec3::new(4.0, 1.0, 0.0), 2.5)));
        assert!(sphere_in_frustum(
            &planes,
            (Vec3::new(f32::NAN, 0.0, 0.0), 1.0)
        ));
    }
}
