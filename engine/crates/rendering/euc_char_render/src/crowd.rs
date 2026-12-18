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
//! Members draw opaque, with one standard material each: appearance from the agent seed is
//! CHAR-26, and atlases in the cook CHAR-27.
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

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_geometry::{ImpostorId, ImpostorPlacement, ImpostorRange, Impostors};
use euc_math::{Quat, Vec3, WorldPos};
use euc_renderer::mesh::{SKINNED_STRIDE, SKINNED_TANGENT_OFFSET};
use euc_renderer::{
    GeometryId, GpuScene, InstanceDesc, InstanceId, Mat4Ext, MaterialId, MeshData, RenderError,
    View, ViewId, ViewKind, FLAG_HIDDEN,
};
use euc_rhi::{
    Device, Format, Texture, TextureDesc, TextureUsage, VertexAttribute, VertexBufferLayout,
    VertexFormat, VertexStepMode,
};

use crate::anim_texture::SNAP_ULPS;
use crate::casters::{CrowdMapMember, CrowdMapMesh};
use crate::lod::screen_distance;
use crate::{
    AnimTexture, CharacterError, CharacterLod, CharacterLodChain, CharacterTier, CrowdClip,
};

/// The scope of geometry's impostor table that crowd groups live in ("CROW").
pub const CROWD_IMPOSTOR_SCOPE: u32 = 0x4352_4F57;

/// `r.char.lod2_cap`'s default: most crowd bodies drawn a frame.
pub(crate) const DEFAULT_LOD2_CAP: u32 = 400;

/// How a crowd member is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CrowdForm {
    /// Skinned from its animation texture (CHAR-07).
    #[default]
    Body,
    /// One quad of its mesh's impostor (CHAR-08).
    Impostor,
}

/// How the last decision split the members (CHAR-08).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdImpostorStats {
    /// Members drawn as impostors.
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
    let slot = entry & SLOT_MASK;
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
    let slot = visible[base] & SLOT_MASK;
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
    /// Instanced draws a view makes: one a crowd mesh with drawn members.
    pub batches: u32,
    /// Members drawing the bind pose because their clip is not in their mesh's atlas.
    pub unbaked: u32,
    /// Every atlas's palette bytes.
    pub atlas_bytes: u64,
}

/// One instanced draw: the drawn bodies of one crowd mesh, last prepared frame. Its members are
/// entries `first_instance..first_instance + instances` of the crowd list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrowdRenderBatch {
    pub mesh: CrowdMeshId,
    pub atlas: CrowdAtlasId,
    pub first_instance: u32,
    pub instances: u32,
}

/// What a batch draws with, kept for `build`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BatchDraw {
    pub batch: CrowdRenderBatch,
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
    pub texture: Texture,
}

struct AtlasEntry {
    atlas: Arc<AnimTexture>,
    texture: Texture,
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
    /// Whether the impostor table holds its group of casting members, then of members that cast
    /// no shadow (CHAR-25).
    grouped: [bool; 2],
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
}

pub(crate) struct CrowdState {
    atlases: Vec<AtlasEntry>,
    meshes: Vec<MeshEntry>,
    members: BTreeMap<u32, Member>,
    next_id: u32,
    stats: CrowdStats,
    batches: Vec<CrowdRenderBatch>,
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
    impostor_stats: CrowdImpostorStats,
    /// Kept between frames: body candidates as (not a player, distance, id), and each
    /// member's verdict in id order.
    candidates: Vec<(bool, f32, u32)>,
    verdicts: Vec<(u32, Verdict)>,
    /// Kept from frame to frame (CHAR-25): one shadow view's members by (mesh, id), the shadow
    /// views' batch draws, and each shadow view's range of them.
    shadow_order: Vec<(u32, u32)>,
    pub(crate) shadow_draws: Vec<BatchDraw>,
    pub(crate) shadow_views: Vec<(ViewId, std::ops::Range<usize>)>,
    pub(crate) shadow_stats: CrowdShadowStats,
    /// Casting bodies in id order and every mesh's draw, for lighting's maps.
    pub(crate) map_members: Vec<CrowdMapMember>,
    pub(crate) map_meshes: Vec<Option<CrowdMapMesh>>,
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
            impostor_stats: CrowdImpostorStats::default(),
            candidates: Vec::new(),
            verdicts: Vec::new(),
            shadow_order: Vec::new(),
            shadow_draws: Vec::new(),
            shadow_views: Vec::new(),
            shadow_stats: CrowdShadowStats::default(),
            map_members: Vec::new(),
            map_meshes: Vec::new(),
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
        let (width, height) = atlas.extent();
        let bytes: Vec<u8> = atlas
            .texels()
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        let texture = device.create_texture_with_levels(
            &TextureDesc::d2(
                "char.crowd_atlas",
                width,
                height,
                Format::Rgba32Float,
                TextureUsage::SAMPLED,
            ),
            &[&bytes],
        )?;
        let mut state = self.lock();
        state.atlases.push(AtlasEntry {
            atlas: Arc::new(atlas),
            texture,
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
        let spheres = clip_spheres(&texture, mesh);
        let handle = scene.meshes_mut().upload(device, mesh)?;
        let geometry = scene.meshes_mut().single(handle)?;
        let range = scene
            .meshes()
            .range(handle)
            .ok_or_else(|| RenderError::UnknownHandle("crowd mesh".into()))?;
        let mut state = self.lock();
        state.meshes.push(MeshEntry {
            atlas,
            geometry,
            first_index: range.first_index,
            index_count: range.index_count,
            base_vertex: range.base_vertex,
            spheres,
            impostor: None,
            grouped: [false; 2],
        });
        Ok(CrowdMeshId(state.meshes.len() as u32 - 1))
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
        let instance = scene.spawn(InstanceDesc {
            position: desc.position,
            rotation: desc.rotation,
            scale: desc.scale,
            geometry,
            material: desc.material,
            flags: FLAG_HIDDEN,
        })?;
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
            },
        );
        Ok(CrowdId(id))
    }

    /// Removes a member and its scene instance.
    pub fn despawn(&self, scene: &mut GpuScene, id: CrowdId) {
        if let Some(member) = self.lock().members.remove(&id.0) {
            scene.despawn(member.instance);
        }
    }

    /// Sets the clip (`None`, or one past the atlas: the bind pose) and the phase in 0..1 (it
    /// wraps) a member draws from the next frame. A clip change draws with no motion.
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

    /// The instanced draws of the last prepared frame, in mesh order.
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
    /// [`CrowdImpostorStats::no_impostor`].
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

    pub fn cast_shadow(&self, id: CrowdId) -> Option<bool> {
        self.lock().members.get(&id.0).map(|m| m.cast_shadow)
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
    let (center, radius) = mesh.spheres[index];
    let rows = scene.transform(member.instance)?.to_affine_rows();
    let (_, _, scale) = scene.pose(member.instance)?;
    let largest = scale.x.abs().max(scale.y.abs()).max(scale.z.abs());
    Some((affine_point(&rows, center), radius * largest))
}

/// Mesh `k`'s impostor group: its casting members (`g` 0) or those that cast none (1).
fn group_key(k: usize, g: usize) -> u64 {
    if g == 0 {
        k as u64
    } else {
        k as u64 | CROWD_GROUP_NO_SHADOW
    }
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
    /// member draws with (the profile view's bit, or 0).
    pub(crate) fn prepare(&mut self, scene: &GpuScene, views: &[View], model_word: u32) {
        let origin = scene.origin();
        let frustums: Vec<[[f32; 4]; 6]> = views
            .iter()
            .filter(|v| v.kind != ViewKind::Shadow)
            .map(|v| v.view_proj(origin).frustum_planes())
            .collect();
        let any_view = views.iter().any(|v| v.kind != ViewKind::Shadow);
        // Kept for the next frame's decision (CHAR-08): the main view as `classify` finds it.
        self.kept_main = views
            .iter()
            .find(|v| v.kind == ViewKind::Main)
            .or_else(|| views.iter().find(|v| v.kind != ViewKind::Shadow))
            .cloned();
        self.kept_frustums.clear();
        self.kept_frustums.extend_from_slice(&frustums);
        let mut order = std::mem::take(&mut self.order);
        order.clear();
        let (mut unbaked, mut culled) = (0u32, 0u32);
        // Members whose instance was despawned behind the handle's back are dropped.
        self.members.retain(|_, m| scene.slot(m.instance).is_some());
        for (id, member) in &self.members {
            let Some(mesh) = self.meshes.get(member.mesh.0 as usize) else {
                continue;
            };
            // An impostor member is geometry's to draw; it still remembers its phase below.
            if member.form == CrowdForm::Impostor {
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
        for &(mesh_id, id) in &order {
            self.push_entry(scene, mesh_id, id, model_word, &mut words, &mut draws);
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
                if member.form != CrowdForm::Body
                    || !member.cast_shadow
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
            for &(mesh_id, id) in &shadow_order {
                if self.push_entry(
                    scene,
                    mesh_id,
                    id,
                    model_word,
                    &mut words,
                    &mut shadow_draws,
                ) {
                    shadow_drawn += 1;
                }
            }
            if shadow_draws.len() > start {
                self.shadow_views.push((view.id, start..shadow_draws.len()));
            }
        }
        // Casting bodies for lighting's maps, culled per map by the hook.
        self.map_members.clear();
        let mut casting = 0u32;
        for (id, member) in &self.members {
            if member.form != CrowdForm::Body || !member.cast_shadow {
                continue;
            }
            casting += 1;
            if let Some(words) = self.entry_words(scene, member, model_word) {
                self.map_members.push(CrowdMapMember {
                    mesh: member.mesh.0,
                    id: *id,
                    sphere: member_sphere(self, scene, member),
                    words,
                });
            }
        }
        self.map_meshes.clear();
        for mesh in &self.meshes {
            let entry = self
                .atlases
                .get(mesh.atlas.0 as usize)
                .map(|a| CrowdMapMesh {
                    first_index: mesh.first_index,
                    index_count: mesh.index_count,
                    base_vertex: mesh.base_vertex,
                    texture: a.texture,
                });
            self.map_meshes.push(entry);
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

    /// A member's eight words in the crowd list: its slot, this frame's clip rows and phase,
    /// last frame's (this frame's after a snap or a clip change) and `model_word`.
    fn entry_words(
        &self,
        scene: &GpuScene,
        member: &Member,
        model_word: u32,
    ) -> Option<[u32; CROWD_WORDS]> {
        let mesh = self.meshes.get(member.mesh.0 as usize)?;
        let atlas = self.atlases.get(mesh.atlas.0 as usize)?;
        let clip = member.clip.filter(|_| baked(self, mesh, member.clip));
        let (first, frames) = atlas.atlas.clip_rows(clip);
        let phase = word_phase(member.phase);
        let (prev_first, prev_frames, prev_phase) = match member.last {
            Some((last_clip, last_phase)) if !member.snap && last_clip == clip => {
                let (f, n) = atlas.atlas.clip_rows(last_clip);
                (f, n, word_phase(last_phase))
            }
            _ => (first, frames, phase),
        };
        let slot = scene.slot(member.instance).unwrap_or(0);
        Some([
            slot,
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
    /// one for its mesh. False when it has no mesh or atlas.
    fn push_entry(
        &self,
        scene: &GpuScene,
        mesh_id: u32,
        id: u32,
        model_word: u32,
        words: &mut Vec<u8>,
        draws: &mut Vec<BatchDraw>,
    ) -> bool {
        let (Some(member), Some(mesh)) = (self.members.get(&id), self.meshes.get(mesh_id as usize))
        else {
            return false;
        };
        let (Some(atlas), Some(entry)) = (
            self.atlases.get(mesh.atlas.0 as usize),
            self.entry_words(scene, member, model_word),
        ) else {
            return false;
        };
        let k = (words.len() / (CROWD_WORDS * 4)) as u32;
        for word in entry {
            words.extend(word.to_le_bytes());
        }
        match draws.last_mut() {
            Some(draw) if draw.batch.mesh.0 == mesh_id => draw.batch.instances += 1,
            _ => draws.push(BatchDraw {
                batch: CrowdRenderBatch {
                    mesh: CrowdMeshId(mesh_id),
                    atlas: mesh.atlas,
                    first_instance: k,
                    instances: 1,
                },
                first_index: mesh.first_index,
                index_count: mesh.index_count,
                base_vertex: mesh.base_vertex,
                texture: atlas.texture,
            }),
        }
        true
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
            for (k, mesh) in self.meshes.iter_mut().enumerate() {
                for (g, grouped) in mesh.grouped.iter_mut().enumerate() {
                    if *grouped {
                        table.remove_group(group_key(k, g));
                        *grouped = false;
                    }
                }
            }
        }
        for member in self.members.values_mut() {
            member.form = CrowdForm::Body;
        }
    }

    /// Removes both of mesh `k`'s groups.
    fn remove_mesh_groups(&mut self, table: &Impostors, k: usize) {
        for g in 0..2 {
            if self.meshes[k].grouped[g] {
                table.remove_group(group_key(k, g));
                self.meshes[k].grouped[g] = false;
            }
        }
    }

    /// Decides every member's form for the coming frame from the last prepared frame's main
    /// view, the LOD table and `r.char.lod2_cap`, and writes the impostor groups (CHAR-08). With
    /// no table or no prepared frame yet, every member is a body.
    pub(crate) fn decide(&mut self, scene: &GpuScene, chain: &CharacterLodChain) {
        self.members.retain(|_, m| scene.slot(m.instance).is_some());
        let (Some(table), Some(main)) = (self.impostors.clone(), self.kept_main.clone()) else {
            for member in self.members.values_mut() {
                member.form = CrowdForm::Body;
            }
            self.impostor_stats = CrowdImpostorStats::default();
            return;
        };
        let origin = scene.origin();
        let camera = main.position.relative_to(origin);
        let mut stats = CrowdImpostorStats::default();
        let mut candidates = std::mem::take(&mut self.candidates);
        candidates.clear();
        let mut verdicts = std::mem::take(&mut self.verdicts);
        verdicts.clear();
        // 1. The table: LOD3 members are impostors where their mesh has one; the others in a
        //    kept frustum are body candidates for the cap.
        for (id, member) in &self.members {
            let has = self
                .meshes
                .get(member.mesh.0 as usize)
                .is_some_and(|m| m.impostor.is_some());
            let sphere = member_sphere(self, scene, member);
            let d = sphere.map_or(0.0, |(c, _)| screen_distance(&main, (c - camera).length()));
            let verdict = if chain.classify(member.tier, d) == CharacterLod::Impostor {
                if has {
                    Verdict::Far
                } else {
                    stats.no_impostor += 1;
                    Verdict::Body
                }
            } else {
                let seen = self.kept_frustums.is_empty()
                    || sphere
                        .is_none_or(|s| self.kept_frustums.iter().any(|f| sphere_in_frustum(f, s)));
                if seen {
                    candidates.push((member.tier != CharacterTier::Player, d, *id));
                }
                Verdict::Body
            };
            verdicts.push((*id, verdict));
        }
        // 2. The cap: players first, then nearest, then by id; the rest turn where they can.
        candidates
            .sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
        for &(_, _, id) in candidates.iter().skip(self.lod2_cap as usize) {
            let Ok(k) = verdicts.binary_search_by_key(&id, |v| v.0) else {
                continue;
            };
            let has = self
                .members
                .get(&id)
                .and_then(|m| self.meshes.get(m.mesh.0 as usize))
                .is_some_and(|m| m.impostor.is_some());
            if has {
                verdicts[k].1 = Verdict::OverCap;
            } else {
                stats.no_impostor += 1;
            }
        }
        for (member, (_, verdict)) in self.members.values_mut().zip(&verdicts) {
            member.form = match verdict {
                Verdict::Body => CrowdForm::Body,
                Verdict::Far | Verdict::OverCap => CrowdForm::Impostor,
            };
        }
        self.candidates = candidates;
        // Up to two groups a crowd mesh with impostor members, placements in id order: its
        // casting members with shadows on, and those that cast none with shadows off (CHAR-25).
        for k in 0..self.meshes.len() {
            let Some(impostor) = self.meshes[k].impostor else {
                self.remove_mesh_groups(&table, k);
                continue;
            };
            let mut refused = false;
            let mut count = 0u32;
            for g in 0..2 {
                let casting = g == 0;
                let placements: Vec<ImpostorPlacement> = self
                    .members
                    .values()
                    .filter(|m| {
                        m.mesh.0 as usize == k
                            && m.form == CrowdForm::Impostor
                            && m.cast_shadow == casting
                    })
                    .map(|m| ImpostorPlacement {
                        impostor,
                        position: m.position,
                        rotation: m.rotation,
                        scale: m.scale,
                    })
                    .collect();
                let key = group_key(k, g);
                if placements.is_empty() || refused {
                    if self.meshes[k].grouped[g] {
                        table.remove_group(key);
                        self.meshes[k].grouped[g] = false;
                    }
                    continue;
                }
                let n = placements.len() as u32;
                let written = table.set_group(key, placements).and_then(|()| {
                    table.set_range(
                        key,
                        ImpostorRange {
                            min_distance: 0.0,
                            max_distance: 0.0,
                            shadows: casting,
                        },
                    )
                });
                match written {
                    Ok(()) => {
                        self.meshes[k].grouped[g] = true;
                        count += n;
                    }
                    Err(_) => refused = true,
                }
            }
            if refused {
                // The impostor was removed from the table: these members stay bodies.
                self.remove_mesh_groups(&table, k);
                let mut turned = 0u32;
                for member in self.members.values_mut() {
                    if member.mesh.0 as usize == k && member.form == CrowdForm::Impostor {
                        member.form = CrowdForm::Body;
                        turned += 1;
                    }
                }
                stats.no_impostor += turned;
            } else {
                stats.impostors += count;
            }
        }
        // Over-cap members still drawn as impostors (a refused group turned its members back).
        stats.over_cap = self
            .members
            .values()
            .zip(&verdicts)
            .filter(|(m, (_, v))| *v == Verdict::OverCap && m.form == CrowdForm::Impostor)
            .count() as u32;
        self.verdicts = verdicts;
        self.impostor_stats = stats;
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
/// and a joint past the atlas; never panics.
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

    /// Joint rows: joint 0 lifted by `lift`, joint 1 turned by `angle` about Z at 1 m.
    fn rows(angle: f32, lift: f32) -> [[f32; 12]; 2] {
        let (s, c) = (angle.sin(), angle.cos());
        // Rotation about Z through (0, 1, 0): p' = R (p - pivot) + pivot.
        [
            [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, lift, 0.0, 0.0, 1.0, 0.0],
            [c, -s, 0.0, s, s, c, 0.0, 1.0 - c + lift, 0.0, 0.0, 1.0, 0.0],
        ]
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
}
