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
//! Members draw opaque, with one standard material each, and cast no shadow: appearance from the
//! agent seed is CHAR-26, crowd shadows CHAR-25, and atlases in the cook CHAR-27.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_math::{Quat, Vec3, WorldPos};
use euc_renderer::mesh::{SKINNED_STRIDE, SKINNED_TANGENT_OFFSET};
use euc_renderer::{
    GeometryId, GpuScene, InstanceDesc, InstanceId, Mat4Ext, MaterialId, MeshData, RenderError,
    View, ViewKind, FLAG_HIDDEN,
};
use euc_rhi::{
    Device, Format, Texture, TextureDesc, TextureUsage, VertexAttribute, VertexBufferLayout,
    VertexFormat, VertexStepMode,
};

use crate::anim_texture::SNAP_ULPS;
use crate::feature::FADES;
use crate::{AnimTexture, CharacterError, CrowdClip};

/// The pass crowd bodies draw in, timed under this name.
pub const CROWD_PASS: &str = "char.crowd";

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
}

impl CrowdDesc {
    /// An unrotated, unscaled member.
    pub fn new(mesh: CrowdMeshId, material: MaterialId, position: WorldPos) -> Self {
        Self {
            mesh,
            material,
            position,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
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
}

#[derive(Default)]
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
        let instance = self.instance(id).ok_or(CharacterError::UnknownCrowd(id))?;
        scene.set_transform(instance, position, rotation, scale)?;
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

    /// Frees every atlas's texture (REND-55).
    pub(crate) fn destroy(&self, device: &Device) {
        let mut state = self.lock();
        for atlas in state.atlases.drain(..) {
            device.destroy_texture(atlas.texture);
        }
        state.meshes.clear();
        state.draws.clear();
        state.batches.clear();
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
        let mut order = std::mem::take(&mut self.order);
        order.clear();
        let (mut unbaked, mut culled) = (0u32, 0u32);
        // Members whose instance was despawned behind the handle's back are dropped.
        self.members.retain(|_, m| scene.slot(m.instance).is_some());
        for (id, member) in &self.members {
            let Some(mesh) = self.meshes.get(member.mesh.0 as usize) else {
                continue;
            };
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
        for (k, &(mesh_id, id)) in order.iter().enumerate() {
            let (Some(member), Some(mesh)) =
                (self.members.get(&id), self.meshes.get(mesh_id as usize))
            else {
                continue;
            };
            let Some(atlas) = self.atlases.get(mesh.atlas.0 as usize) else {
                continue;
            };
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
            for word in [
                slot,
                first,
                frames,
                phase.to_bits(),
                prev_first,
                prev_frames,
                prev_phase.to_bits(),
                model_word,
            ] {
                self.words.extend(word.to_le_bytes());
            }
            let k = k as u32;
            match self.draws.last_mut() {
                Some(draw) if draw.batch.mesh.0 == mesh_id => draw.batch.instances += 1,
                _ => self.draws.push(BatchDraw {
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
        }
        self.batches.extend(self.draws.iter().map(|d| d.batch));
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

    /// The batch index each crowd mesh drew in last frame, for the `batch` debug view.
    pub(crate) fn batch_of(&self, mesh: CrowdMeshId) -> Option<usize> {
        self.batches.iter().position(|b| b.mesh == mesh)
    }
}
