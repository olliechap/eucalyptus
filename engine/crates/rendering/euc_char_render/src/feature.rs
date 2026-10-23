//! [`CharacterFeature`]: compute skinning of characters into a deformed vertex buffer, and their
//! draw into the renderer's G-buffer with the standard material.
//!
//! A character is a GPU scene instance whose geometry is a skinned mesh and whose joint palette
//! is the scene's ([`euc_renderer::GpuScene::set_skin`]). The instance carries
//! [`FLAG_HIDDEN`], so the renderer's own vertex-skinned bin skips it and this feature draws it
//! instead:
//!
//! 1. `char.skin` (compute, once per frame, in the frame's first view, at
//!    [`InsertionPoint::PreDepth`]): linear-blend skinning of every character's source vertices
//!    by the current and last frame's palettes into [`DEFORMED`]: position, normal, uv and the
//!    previous position, [`DEFORMED_STRIDE`] bytes per vertex.
//! 2. `char.gbuffer` (raster, every main, capture and editor view, at
//!    [`InsertionPoint::VisibilityBuffer`]): draws the deformed vertices into the G-buffer the
//!    deferred feature cleared, with the renderer's `fs_gbuffer`, so the instance's material,
//!    motion vectors and debug ids work as for any other mesh. A character faded with
//!    [`Characters::set_fade`] loses that share of its pixels to a screen-door dither that moves
//!    every frame, which temporal anti-aliasing blends into a fade.
//! 3. `char.shadow_depth` (raster, shadow views): depth of characters that cast shadows. A fade
//!    does not reach the shadow.
//!
//! Each view draws only the characters whose posed bounding sphere touches its frustum (see
//! [`Characters::drawn`]). The sphere follows the pose: every joint moves the mesh's bind
//! sphere, and the skinned mesh lies inside the sphere around all of the moved ones.
//!
//! The feature's declared uses put its draws after the deferred feature's G-buffer clear in
//! any add order.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_ecs::{Entity, QueryState, World};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::{gbuffer_uses, ready_pipeline};
use euc_renderer::mesh::RangeAllocator;
use euc_renderer::shaders::{GBUFFER_WGSL, SCENE_WGSL, VIEW_WGSL};
use euc_renderer::{
    BufferRead, BufferWrite, BuildContext, GpuScene, InsertionPoint, InstanceDesc, InstanceId,
    InstanceOverrides, Mat4, Mat4Ext, MaterialId, MeshData, PassKind, PrepareContext, RenderError,
    RenderFeature, RenderGraph, RenderWorld, ResourceUse, UseKind, View, ViewId, ViewKind,
    FLAG_CAST_SHADOW, FLAG_HIDDEN, GBUFFER_ALBEDO, GBUFFER_DEPTH, GBUFFER_EMISSIVE, GBUFFER_IDS,
    GBUFFER_MOTION, GBUFFER_NORMAL, SHADOW_DEPTH,
};
use euc_rhi::{
    AccessScope, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, ColorTarget, ComputePassDesc,
    ComputePipelineDesc, CullMode, DepthState, Device, Format, GraphicsPipelineDesc, IndexFormat,
    LoadOp, PipelineDesc, PipelineHandle, RasterState, ShaderStages, StoreOp, VertexAttribute,
    VertexBufferLayout, VertexFormat, VertexStepMode,
};

use crate::components::{CharacterPose, SkinnedCharacter};
use crate::timing::PassTimings;
use crate::CharacterError;

/// The deformed vertex buffer's graph name.
pub const DEFORMED: &str = "char.deformed";
/// Bytes per deformed vertex: position, normal, uv, previous position, padding.
pub const DEFORMED_STRIDE: u64 = 48;
/// Bytes per source vertex: position, normal, uv with packed joints, weights.
const SOURCE_STRIDE: u64 = 64;
/// Bytes per skinning job.
const JOB_STRIDE: u64 = 32;
const INITIAL_VERTICES: u32 = 1 << 14;
const SKIN_PASS: &str = "char.skin";
const GBUFFER_PASS: &str = "char.gbuffer";

const SKIN_WGSL: &str = r#"
struct SkinJob {
    slot: u32,
    src: u32,
    count: u32,
    dst: u32,
    joints: u32,
    start: u32,
    pad0: u32,
    pad1: u32,
};
@group(0) @binding(0) var<storage, read> jobs: array<SkinJob>;
@group(0) @binding(1) var<storage, read> source: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read_write> deformed: array<f32>;
@group(0) @binding(3) var<uniform> skin_params: vec4<u32>;

// The job whose vertex range holds vertex `i` of the dispatch.
fn find_job(i: u32) -> u32 {
    var lo = 0u;
    var hi = skin_params.x;
    while (lo + 1u < hi) {
        let mid = (lo + hi) / 2u;
        if (jobs[mid].start <= i) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    return lo;
}

@compute @workgroup_size(64)
fn skin(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= skin_params.y) {
        return;
    }
    let job = jobs[find_job(i)];
    let v = i - job.start;
    let s = (job.src + v) * 4u;
    let p = bitcast<vec3<f32>>(source[s].xyz);
    let n = bitcast<vec3<f32>>(source[s + 1u].xyz);
    let extra = source[s + 2u];
    let uv = bitcast<vec2<f32>>(extra.xy);
    let joints = vec4<u32>(extra.z & 0xffffu, extra.z >> 16u, extra.w & 0xffffu, extra.w >> 16u);
    var w = bitcast<vec4<f32>>(source[s + 3u]);
    let base = instance_info[job.slot].w;
    var pos = p;
    var prev = p;
    var normal = n;
    let sum = w.x + w.y + w.z + w.w;
    if (base != NO_SKIN && sum > 1e-6) {
        w = w / sum;
        pos = vec3<f32>(0.0);
        prev = vec3<f32>(0.0);
        normal = vec3<f32>(0.0);
        for (var k = 0u; k < 4u; k = k + 1u) {
            if (joints[k] >= job.joints || w[k] == 0.0) {
                continue;
            }
            let j = (base + joints[k]) * 3u;
            pos = pos + w[k] * affine_point(palette[j], palette[j + 1u], palette[j + 2u], p);
            prev = prev + w[k] * affine_point(prev_palette[j], prev_palette[j + 1u], prev_palette[j + 2u], p);
            normal = normal + w[k] * affine_normal(palette[j], palette[j + 1u], palette[j + 2u], n);
        }
    }
    let len = length(normal);
    if (len > 1e-12) {
        normal = normal / len;
    } else {
        normal = n;
    }
    let o = (job.dst + v) * 12u;
    deformed[o] = pos.x;
    deformed[o + 1u] = pos.y;
    deformed[o + 2u] = pos.z;
    deformed[o + 3u] = normal.x;
    deformed[o + 4u] = normal.y;
    deformed[o + 5u] = normal.z;
    deformed[o + 6u] = uv.x;
    deformed[o + 7u] = uv.y;
    deformed[o + 8u] = prev.x;
    deformed[o + 9u] = prev.y;
    deformed[o + 10u] = prev.z;
    deformed[o + 11u] = 0.0;
}
"#;

/// Draws deformed vertices with the renderer's G-buffer output. Each draw has two words in the
/// visible list: `visible[2 * instance]` is the character's scene slot, as for the renderer's own
/// draws, and the next is its fade as `f32` bits.
const DRAW_WGSL: &str = r#"
struct CharOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) cur_clip: vec4<f32>,
    @location(3) prev_clip: vec4<f32>,
    @location(4) @interpolate(flat) ids: vec2<u32>,
    @location(5) @interpolate(flat) fade: f32,
};

@vertex
fn vs_deformed(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) previous: vec3<f32>,
) -> CharOut {
    let entry = visible[2u * instance];
    let slot = entry & SLOT_MASK;
    let v = finish(entry, instance_point(slot, position), prev_instance_point(slot, previous), instance_normal(slot, normal), uv);
    return CharOut(v.clip, v.normal, v.uv, v.cur_clip, v.prev_clip, v.ids, bitcast<f32>(visible[2u * instance + 1u]));
}

// Interleaved gradient noise in [0, 1) at a pixel, moved every frame.
fn fade_noise(pixel: vec2<f32>) -> f32 {
    let p = floor(pixel) + 5.588238 * (u_view.params.w % 64.0);
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_character(in: CharOut, @builtin(front_facing) front: bool) -> GBufferOut {
    if (in.fade > 0.0 && fade_noise(in.clip.xy) < in.fade) {
        discard;
    }
    return gbuffer_out(VsOut(in.clip, in.normal, in.uv, in.cur_clip, in.prev_clip, in.ids), front);
}
"#;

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
        }
    }
}

/// One skinned vertex read back from the GPU, in the character's model space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinnedVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    /// Where the vertex was last frame, for motion vectors.
    pub previous: [f32; 3],
}

/// Counters of the last prepared frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CharacterStats {
    pub characters: u32,
    pub skinned_vertices: u32,
}

#[derive(Clone, Copy, Debug)]
struct MeshEntry {
    src_first: u32,
    vertex_count: u32,
    first_index: u32,
    index_count: u32,
    joints: u32,
    geometry: euc_renderer::GeometryId,
    /// Model-space bounding sphere of the bind pose.
    sphere: (Vec3, f32),
    /// Some vertex has no weight, so it stays at its bind position whatever the pose.
    unweighted: bool,
}

#[derive(Clone, Copy, Debug)]
struct CharacterEntry {
    instance: InstanceId,
    mesh: CharacterMeshId,
    out_first: u32,
    joints: u32,
    cast_shadow: bool,
    /// Model-space bounding sphere of the current pose.
    sphere: (Vec3, f32),
    /// 0 solid to 1 gone.
    fade: f32,
}

struct State {
    meshes: Vec<MeshEntry>,
    source: Option<Buffer>,
    source_bytes: Vec<u8>,
    source_alloc: RangeAllocator,
    characters: BTreeMap<u32, CharacterEntry>,
    next_id: u32,
    output: Option<Buffer>,
    output_alloc: RangeAllocator,
    stats: CharacterStats,
    /// Characters each view drew last frame, after culling.
    drawn: BTreeMap<ViewId, u32>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            meshes: Vec::new(),
            source: None,
            source_bytes: Vec::new(),
            source_alloc: RangeAllocator::new(0),
            characters: BTreeMap::new(),
            next_id: 0,
            output: None,
            output_alloc: RangeAllocator::new(INITIAL_VERTICES),
            stats: CharacterStats::default(),
            drawn: BTreeMap::new(),
        }
    }
}

/// The handle game code uses to make and pose characters. Changes go straight into the GPU
/// scene, so they show in the next rendered frame. Clone it before adding the feature.
#[derive(Clone, Default)]
pub struct Characters(Arc<Mutex<State>>);

impl Characters {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Uploads a skinned mesh: its indices into the scene's mesh pool and its vertices, joints
    /// and weights into the skinning source buffer.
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
        let normals = if mesh.normals.is_empty() {
            mesh.computed_normals()
        } else {
            mesh.normals.clone()
        };
        let sphere = scene
            .meshes()
            .geometry(geometry)
            .map_or((Vec3::ZERO, 0.0), |g| g.sphere);
        let unweighted = mesh.weights.iter().any(|w| w.iter().sum::<f32>() <= 1e-6);
        let mut bytes = Vec::with_capacity(mesh.positions.len() * SOURCE_STRIDE as usize);
        let mut joints = 0u32;
        for (i, p) in mesh.positions.iter().enumerate() {
            let n = normals[i];
            let uv = mesh.uvs.get(i).copied().unwrap_or([0.0; 2]);
            let j = mesh.joints[i];
            joints = joints.max(j.iter().copied().max().unwrap_or(0) as u32 + 1);
            let words = [
                p[0].to_bits(),
                p[1].to_bits(),
                p[2].to_bits(),
                0,
                n[0].to_bits(),
                n[1].to_bits(),
                n[2].to_bits(),
                0,
                uv[0].to_bits(),
                uv[1].to_bits(),
                j[0] as u32 | (j[1] as u32) << 16,
                j[2] as u32 | (j[3] as u32) << 16,
                mesh.weights[i][0].to_bits(),
                mesh.weights[i][1].to_bits(),
                mesh.weights[i][2].to_bits(),
                mesh.weights[i][3].to_bits(),
            ];
            for w in words {
                bytes.extend(w.to_le_bytes());
            }
        }
        let count = mesh.positions.len() as u32;
        let mut state = self.lock();
        let src_first = match state.source_alloc.alloc(count) {
            Some(first) => first,
            None => {
                let grown = (state.source_alloc.capacity() + count)
                    .next_power_of_two()
                    .max(INITIAL_VERTICES);
                state.source_alloc.grow(grown);
                state
                    .source_bytes
                    .resize(grown as usize * SOURCE_STRIDE as usize, 0);
                let buffer = device.create_buffer(&BufferDesc::new(
                    "char.source",
                    grown as u64 * SOURCE_STRIDE,
                    BufferUsage::STORAGE | BufferUsage::COPY_DST,
                ))?;
                if let Some(old) = state.source.replace(buffer) {
                    device.destroy_buffer(old);
                }
                let first = state
                    .source_alloc
                    .alloc(count)
                    .ok_or_else(|| RenderError::BadMesh("skinning source is full".into()))?;
                let all = state.source_bytes.clone();
                device.write_buffer(buffer, 0, &all)?;
                first
            }
        };
        let offset = src_first as usize * SOURCE_STRIDE as usize;
        state.source_bytes[offset..offset + bytes.len()].copy_from_slice(&bytes);
        if let Some(source) = state.source {
            device.write_buffer(source, offset as u64, &bytes)?;
        }
        state.meshes.push(MeshEntry {
            src_first,
            vertex_count: count,
            first_index: range.first_index,
            index_count: range.index_count,
            joints,
            geometry,
            sphere,
            unweighted,
        });
        Ok(CharacterMeshId(state.meshes.len() as u32 - 1))
    }

    /// Spawns a character in its bind pose (identity joints).
    pub fn spawn(
        &self,
        scene: &mut GpuScene,
        desc: CharacterDesc,
    ) -> Result<CharacterId, CharacterError> {
        let mut state = self.lock();
        let mesh = *state
            .meshes
            .get(desc.mesh.0 as usize)
            .ok_or(CharacterError::UnknownMesh(desc.mesh))?;
        let flags = FLAG_HIDDEN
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
        scene.set_skin(instance, &vec![Mat4::IDENTITY; mesh.joints as usize])?;
        let out_first = loop {
            if let Some(first) = state.output_alloc.alloc(mesh.vertex_count) {
                break first;
            }
            let grown = (state.output_alloc.capacity() + mesh.vertex_count).next_power_of_two();
            state.output_alloc.grow(grown);
        };
        let id = state.next_id;
        state.next_id += 1;
        state.characters.insert(
            id,
            CharacterEntry {
                instance,
                mesh: desc.mesh,
                out_first,
                joints: mesh.joints,
                cast_shadow: desc.cast_shadow,
                sphere: mesh.sphere,
                fade: 0.0,
            },
        );
        Ok(CharacterId(id))
    }

    /// Removes a character and its scene instance.
    pub fn despawn(&self, scene: &mut GpuScene, id: CharacterId) {
        let mut state = self.lock();
        if let Some(entry) = state.characters.remove(&id.0) {
            scene.despawn(entry.instance);
            if let Some(mesh) = state.meshes.get(entry.mesh.0 as usize).copied() {
                state.output_alloc.free(entry.out_first, mesh.vertex_count);
            }
        }
    }

    /// Sets the joint matrices: model space, already multiplied by the inverse bind matrices,
    /// one per joint the mesh's vertices name. Last frame's palette is kept for motion vectors.
    pub fn set_pose(
        &self,
        scene: &mut GpuScene,
        id: CharacterId,
        joints: &[Mat4],
    ) -> Result<(), CharacterError> {
        let mut state = self.lock();
        let state = &mut *state;
        let entry = state
            .characters
            .get_mut(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?;
        scene.set_skin(entry.instance, joints)?;
        entry.joints = joints.len() as u32;
        if let Some(mesh) = state.meshes.get(entry.mesh.0 as usize) {
            entry.sphere = posed_sphere(mesh.sphere, joints, mesh.joints, mesh.unweighted);
        }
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
        scene.set_transform(instance, position, rotation, scale)?;
        Ok(())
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

    /// The character's fade, from [`Self::set_fade`].
    pub fn fade(&self, id: CharacterId) -> Option<f32> {
        self.lock().characters.get(&id.0).map(|e| e.fade)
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
        world_sphere(scene, entry.instance, entry.sphere)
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
        let mesh = state
            .meshes
            .get(entry.mesh.0 as usize)
            .ok_or(CharacterError::UnknownMesh(entry.mesh))?;
        let output = state.output.ok_or(CharacterError::NotReady)?;
        let bytes = device.read_buffer(
            output,
            entry.out_first as u64 * DEFORMED_STRIDE,
            mesh.vertex_count as u64 * DEFORMED_STRIDE,
        )?;
        let floats: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        Ok(floats
            .as_chunks::<12>()
            .0
            .iter()
            .map(|v| SkinnedVertex {
                position: [v[0], v[1], v[2]],
                normal: [v[3], v[4], v[5]],
                uv: [v[6], v[7]],
                previous: [v[8], v[9], v[10]],
            })
            .collect())
    }
}

/// The largest factor `m` scales a length by: its longest basis column.
fn max_scale(m: &Mat4) -> f32 {
    (0..3)
        .map(|c| (0..3).map(|r| m.at(r, c) * m.at(r, c)).sum::<f32>().sqrt())
        .fold(0.0, f32::max)
}

/// The sphere around `spheres`, centred on their bounding box.
fn enclosing(spheres: &[(Vec3, f32)]) -> (Vec3, f32) {
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for (c, r) in spheres {
        for (i, v) in [c.x, c.y, c.z].into_iter().enumerate() {
            lo[i] = lo[i].min(v - r);
            hi[i] = hi[i].max(v + r);
        }
    }
    let center = Vec3::new(
        (lo[0] + hi[0]) * 0.5,
        (lo[1] + hi[1]) * 0.5,
        (lo[2] + hi[2]) * 0.5,
    );
    let radius = spheres
        .iter()
        .map(|(c, r)| (*c - center).length() + r)
        .fold(0.0, f32::max);
    (center, radius)
}

/// A model-space sphere holding every vertex of a mesh with bind sphere `bind` and
/// `mesh_joints` joints, skinned by `joints` as the skinning pass does. Weights are normalised,
/// so a skinned vertex is a blend of where each of its joints puts it, and each joint puts the
/// bind sphere inside a moved sphere. A joint the palette lacks adds nothing, which blends
/// toward the model origin, and a vertex with no weight stays where it was bound.
fn posed_sphere(
    bind: (Vec3, f32),
    joints: &[Mat4],
    mesh_joints: u32,
    unweighted: bool,
) -> (Vec3, f32) {
    let used = &joints[..joints.len().min(mesh_joints as usize)];
    let mut spheres: Vec<(Vec3, f32)> = used
        .iter()
        .map(|m| (m.transform_point(bind.0), bind.1 * max_scale(m)))
        .collect();
    if used.len() < mesh_joints as usize {
        spheres.push((Vec3::ZERO, 0.0));
    }
    if unweighted || used.is_empty() {
        spheres.push(bind);
    }
    enclosing(&spheres)
}

/// A model-space sphere placed by the instance's transform, relative to the scene origin.
fn world_sphere(
    scene: &GpuScene,
    instance: InstanceId,
    sphere: (Vec3, f32),
) -> Option<(Vec3, f32)> {
    let m = scene.transform(instance)?;
    Some((m.transform_point(sphere.0), sphere.1 * max_scale(&m)))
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
    instance: InstanceId,
    /// Model-space bounding sphere of the pose.
    sphere: (Vec3, f32),
}

struct Gpu {
    skin: PipelineHandle,
    gbuffer: PipelineHandle,
    depth: PipelineHandle,
    skin_layout: BindGroupLayout,
    visible_layout: BindGroupLayout,
    params: Buffer,
    jobs: Option<(Buffer, u32)>,
    visible: Option<(Buffer, u32)>,
}

/// Skins characters on the GPU and draws them into the G-buffer. See the module docs.
#[derive(Default)]
pub struct CharacterFeature {
    shared: Characters,
    gpu: Option<Gpu>,
    timings: PassTimings,
    draws: Vec<Draw>,
    total_vertices: u32,
    skinned_frame: Option<u64>,
    timed_frame: Option<u64>,
    /// Characters spawned for ECS entities, by entity bits.
    ecs: BTreeMap<u64, EcsCharacter>,
    debug_view: CharacterDebugView,
    /// Each character's own overrides while a debug view colours it.
    saved_overrides: BTreeMap<u32, (InstanceId, InstanceOverrides)>,
}

/// `r.char.debug_view`: colours characters by one of their render properties.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CharacterDebugView {
    #[default]
    Off,
    /// By LOD. Every character is drawn at the hero LOD for now, so all are green.
    Lod,
    /// By skin profile: one colour per material.
    Profile,
}

impl CharacterDebugView {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "off" => Self::Off,
            "lod" => Self::Lod,
            "profile" => Self::Profile,
            _ => return None,
        })
    }
}

/// The colour a debug view tints a character's albedo with.
fn debug_tint(view: CharacterDebugView, material: MaterialId) -> [f32; 4] {
    match view {
        CharacterDebugView::Off => [1.0; 4],
        CharacterDebugView::Lod => [0.1, 1.0, 0.1, 1.0],
        CharacterDebugView::Profile => {
            const PALETTE: [[f32; 4]; 6] = [
                [1.0, 0.2, 0.2, 1.0],
                [0.2, 0.4, 1.0, 1.0],
                [1.0, 0.8, 0.1, 1.0],
                [0.7, 0.2, 1.0, 1.0],
                [0.1, 0.9, 0.9, 1.0],
                [1.0, 0.5, 0.1, 1.0],
            ];
            PALETTE[material.0 as usize % PALETTE.len()]
        }
    }
}

const KEYS: &[&str] = &["r.char.debug_view"];

/// One ECS character as extract copied it.
#[derive(Clone, Debug, PartialEq)]
struct ExtractedCharacter {
    entity: u64,
    character: SkinnedCharacter,
    position: WorldPos,
    rotation: Quat,
    rows: Option<Vec<[f32; 12]>>,
}

/// The feature's slot of the render world.
#[derive(Clone, Debug, Default)]
struct CharacterExtract {
    characters: Vec<ExtractedCharacter>,
}

/// A character the feature spawned for an entity, and what it was last set to.
struct EcsCharacter {
    id: CharacterId,
    last: ExtractedCharacter,
}

impl CharacterFeature {
    pub const NAME: &'static str = "char.characters";

    pub fn new() -> Self {
        Self::default()
    }

    /// The handle to make and pose characters with after the feature is added.
    pub fn characters(&self) -> Characters {
        self.shared.clone()
    }

    /// GPU time of `char.skin` and the first view's `char.gbuffer`.
    pub fn timings(&self) -> PassTimings {
        self.timings.clone()
    }

    /// Spawns, moves, poses and despawns the characters of ECS entities to match the last
    /// extract. An entity whose mesh is unknown is skipped.
    fn sync_ecs(&mut self, scene: &mut GpuScene, extracted: &[ExtractedCharacter]) {
        let characters = self.shared.clone();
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
                    if was.material != c.material {
                        let _ = scene.set_material(instance, c.material);
                    }
                    if (entry.last.position, entry.last.rotation, was.scale)
                        != (x.position, x.rotation, c.scale)
                    {
                        let _ =
                            characters.set_transform(scene, id, x.position, x.rotation, c.scale);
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
                    if was.fade != c.fade {
                        let _ = characters.set_fade(id, c.fade);
                    }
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
            };
            let Ok(id) = characters.spawn(scene, desc) else {
                continue;
            };
            if let Some(rows) = &x.rows {
                let _ = characters.set_pose_rows(scene, id, rows);
            }
            let _ = characters.set_fade(id, c.fade);
            self.ecs.insert(
                x.entity,
                EcsCharacter {
                    id,
                    last: x.clone(),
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
            for (instance, overrides) in std::mem::take(&mut self.saved_overrides).into_values() {
                let _ = scene.set_overrides(instance, overrides);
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
            let Some(material) = scene.material_of(entry.instance) else {
                continue;
            };
            let tinted = InstanceOverrides {
                tint: debug_tint(self.debug_view, material),
                ..saved.1
            };
            if own != tinted {
                let _ = scene.set_overrides(entry.instance, tinted);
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

impl RenderFeature for CharacterFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Draws characters into the G-buffer and shadow depth the deferred path cleared.
    fn uses(&self) -> Vec<ResourceUse> {
        let mut uses = gbuffer_uses(InsertionPoint::VisibilityBuffer, UseKind::Modify);
        uses.push(ResourceUse::new(
            InsertionPoint::VisibilityBuffer,
            SHADOW_DEPTH,
            UseKind::Modify,
        ));
        uses
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let compute = ShaderStages::COMPUTE;
        let skin_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "char.skin",
            vec![
                BindGroupLayoutEntry::new(0, compute, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(1, compute, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(2, compute, BindingType::STORAGE_RW),
                BindGroupLayoutEntry::new(3, compute, BindingType::UniformBuffer),
            ],
        ))?;
        // The same description as the renderer's visible-list layout, so it is the same layout.
        let visible_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "renderer.visible",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::VERTEX,
                BindingType::STORAGE_READ,
            )],
        ))?;
        let scene_layout = ctx.scene.layout();
        let skin_source = format!("{SCENE_WGSL}{SKIN_WGSL}");
        let skin = ready_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: "char.skin".into(),
                shader: ctx.shaders.stage(&skin_source, "skin"),
                layouts: vec![skin_layout, scene_layout],
                push_constant_bytes: 0,
            }),
        )?;
        let draw_source = format!("{VIEW_WGSL}{SCENE_WGSL}{GBUFFER_WGSL}{DRAW_WGSL}");
        let make = |label: &str, fragment: bool| {
            let mut desc =
                GraphicsPipelineDesc::new(label, ctx.shaders.stage(&draw_source, "vs_deformed"));
            desc.vertex_buffers = vec![deformed_layout()];
            desc.layouts = vec![ctx.view_layout, scene_layout, visible_layout];
            desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
            if fragment {
                desc.fragment = Some(ctx.shaders.stage(&draw_source, "fs_character"));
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
            } else {
                desc.raster = RasterState {
                    cull: CullMode::None,
                    ..RasterState::default()
                };
            }
            ready_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let gbuffer = make("char.gbuffer", true)?;
        let depth = make("char.depth", false)?;
        let params = device.create_buffer(&BufferDesc::new(
            "char.skin.params",
            16,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        self.timings.create(device, &[SKIN_PASS, GBUFFER_PASS]);
        self.gpu = Some(Gpu {
            skin,
            gbuffer,
            depth,
            skin_layout,
            visible_layout,
            params,
            jobs: None,
            visible: None,
        });
        Ok(())
    }

    fn extract(&mut self, world: &World, out: &mut RenderWorld) {
        let mut query = QueryState::<(
            Entity,
            &SkinnedCharacter,
            &WorldTransform,
            Option<&CharacterPose>,
        )>::new(world);
        let mut characters: Vec<ExtractedCharacter> = query
            .iter(world)
            .map(|(entity, character, transform, pose)| ExtractedCharacter {
                entity: entity.to_bits(),
                character: *character,
                position: transform.position,
                rotation: transform.rotation,
                rows: pose.map(|p| p.rows.clone()),
            })
            .collect();
        characters.sort_by_key(|c| c.entity);
        out.insert(CharacterExtract { characters });
    }

    fn update_scene(&mut self, scene: &mut GpuScene, render_world: &RenderWorld) {
        let extracted = render_world
            .get::<CharacterExtract>()
            .map_or(&[][..], |x| &x.characters[..]);
        self.sync_ecs(scene, extracted);
        let shared = self.shared.clone();
        let state = shared.lock();
        self.apply_debug_view(scene, &state);
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let Some(gpu) = &mut self.gpu else {
            return Ok(());
        };
        let device = ctx.device;
        let mut state = self.shared.lock();
        let needed = state.output_alloc.capacity() as u64 * DEFORMED_STRIDE;
        if state
            .output
            .and_then(|b| device.buffer_desc(b))
            .is_none_or(|d| d.size < needed)
        {
            let buffer = device.create_buffer(&BufferDesc::new(
                DEFORMED,
                needed,
                BufferUsage::STORAGE | BufferUsage::VERTEX | BufferUsage::COPY_SRC,
            ))?;
            if let Some(old) = state.output.replace(buffer) {
                device.destroy_buffer(old);
            }
        }
        // Characters whose instance was despawned behind the handle's back are dropped.
        let scene = &*ctx.scene;
        let stale: Vec<u32> = state
            .characters
            .iter()
            .filter(|(_, e)| scene.slot(e.instance).is_none())
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            if let Some(entry) = state.characters.remove(&id) {
                if let Some(mesh) = state.meshes.get(entry.mesh.0 as usize).copied() {
                    state.output_alloc.free(entry.out_first, mesh.vertex_count);
                }
            }
        }
        state.drawn.clear();
        let mut jobs = Vec::new();
        let mut visible = Vec::new();
        self.draws.clear();
        let mut start = 0u32;
        for entry in state.characters.values() {
            let (Some(slot), Some(mesh)) = (
                scene.slot(entry.instance),
                state.meshes.get(entry.mesh.0 as usize),
            ) else {
                continue;
            };
            for word in [
                slot,
                mesh.src_first,
                mesh.vertex_count,
                entry.out_first,
                entry.joints,
                start,
                0,
                0,
            ] {
                jobs.extend(word.to_le_bytes());
            }
            visible.extend(slot.to_le_bytes());
            visible.extend(entry.fade.to_bits().to_le_bytes());
            self.draws.push(Draw {
                first_index: mesh.first_index,
                index_count: mesh.index_count,
                base_vertex: entry.out_first as i32,
                cast_shadow: entry.cast_shadow,
                instance: entry.instance,
                sphere: entry.sphere,
            });
            start += mesh.vertex_count;
        }
        self.total_vertices = start;
        state.stats = CharacterStats {
            characters: self.draws.len() as u32,
            skinned_vertices: start,
        };
        if self.draws.is_empty() {
            return Ok(());
        }
        let count = self.draws.len() as u32;
        let usage = BufferUsage::STORAGE | BufferUsage::COPY_DST;
        let job_buffer = grow(device, &mut gpu.jobs, "char.jobs", count, JOB_STRIDE, usage)?;
        device.write_buffer(job_buffer, 0, &jobs)?;
        let visible_buffer = grow(device, &mut gpu.visible, "char.visible", count, 8, usage)?;
        device.write_buffer(visible_buffer, 0, &visible)?;
        let params: Vec<u8> = [count, start, 0, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        device.write_buffer(gpu.params, 0, &params)?;
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some(gpu) = &self.gpu else { return };
        if self.draws.is_empty() {
            return;
        }
        let (output, source) = {
            let state = self.shared.lock();
            (state.output, state.source)
        };
        let (Some(output), Some(source), Some((jobs, _)), Some((visible, _))) =
            (output, source, gpu.jobs, gpu.visible)
        else {
            return;
        };
        graph.import_buffer(DEFORMED, output, AccessScope::VERTEX);
        let scene_group = ctx.scene_group;
        let timings = self.timings.clone();

        if self.skinned_frame != Some(ctx.frame) {
            self.skinned_frame = Some(ctx.frame);
            let (pipeline, layout, params) = (gpu.skin, gpu.skin_layout, gpu.params);
            let groups = self.total_vertices.div_ceil(64);
            let timings = timings.clone();
            graph.add_pass(
                SKIN_PASS,
                InsertionPoint::PreDepth,
                PassKind::Compute { async_ok: true },
                move |pass| {
                    if let Some(out) = pass.buffer(DEFORMED) {
                        pass.write_buffer(out, BufferWrite::Storage);
                    }
                    pass.side_effect();
                    Box::new(move |ctx| {
                        let mut desc = ComputePassDesc::new(SKIN_PASS);
                        desc.timestamps = timings.pass(SKIN_PASS);
                        ctx.encoder.begin_compute_pass(&desc);
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.encoder.bind_transient(
                            0,
                            &BindGroupDesc::sequential(
                                "char.skin",
                                layout,
                                vec![
                                    BindingResource::buffer(jobs),
                                    BindingResource::buffer(source),
                                    BindingResource::buffer(output),
                                    BindingResource::buffer(params),
                                ],
                            ),
                        );
                        ctx.encoder.set_bind_group(1, scene_group);
                        ctx.encoder.dispatch(groups, 1, 1);
                        ctx.encoder.end_compute_pass();
                        timings.resolve(ctx.encoder, SKIN_PASS);
                    })
                },
            );
        }

        let shadow = view.kind == ViewKind::Shadow;
        if !shadow && graph.texture(GBUFFER_ALBEDO).is_none() {
            return;
        }
        // Cull to the view's frustum, with the jitter its uniforms carry.
        let planes = (view.jitter_matrix() * view.view_proj(ctx.scene.origin())).frustum_planes();
        let draws: Vec<(u32, Draw)> = self
            .draws
            .iter()
            .enumerate()
            .filter(|(_, d)| !shadow || d.cast_shadow)
            .filter(|(_, d)| {
                world_sphere(ctx.scene, d.instance, d.sphere)
                    .is_none_or(|s| sphere_in_frustum(&planes, s))
            })
            .map(|(k, d)| (k as u32, *d))
            .collect();
        self.shared.lock().drawn.insert(view.id, draws.len() as u32);
        if draws.is_empty() {
            return;
        }
        let indices = ctx.scene.meshes().indices();
        let view_layout = ctx.view_layout;
        let visible_layout = gpu.visible_layout;
        let pipeline = if shadow { gpu.depth } else { gpu.gbuffer };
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
                ctx.encoder.set_pipeline(pipeline);
                ctx.encoder.bind_transient(
                    0,
                    &BindGroupDesc::sequential(
                        "renderer.view",
                        view_layout,
                        vec![BindingResource::buffer(view)],
                    ),
                );
                ctx.encoder.set_bind_group(1, scene_group);
                ctx.encoder.bind_transient(
                    2,
                    &BindGroupDesc::sequential(
                        "char.visible",
                        visible_layout,
                        vec![BindingResource::buffer(visible)],
                    ),
                );
                ctx.encoder.set_vertex_buffer(0, output, 0);
                ctx.encoder.set_index_buffer(indices, 0, IndexFormat::U32);
                for (k, draw) in &draws {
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
            _ => false,
        }
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let drawn: u32 = self.shared.lock().drawn.values().sum();
        vec![
            ("characters", self.draws.len() as u64),
            ("skinned_vertices", self.total_vertices as u64),
            ("drawn", drawn as u64),
        ]
    }
}

#[cfg(test)]
mod tests {
    use euc_math::Transform;

    use super::*;
    use crate::{skin_point, SkinWeights};

    fn joint(translation: Vec3, rotation: Quat, scale: f32) -> Transform {
        Transform {
            translation,
            rotation,
            scale: Vec3::new(scale, scale, scale),
        }
    }

    #[test]
    fn the_posed_sphere_holds_every_skinned_vertex() {
        // Points of a 2 m bar, and its bind sphere.
        let points: Vec<Vec3> = (0..9)
            .flat_map(|i| {
                let y = i as f32 * 0.25;
                [(-0.2, -0.2), (0.2, -0.2), (0.2, 0.2), (-0.2, 0.2)]
                    .map(|(x, z)| Vec3::new(x, y, z))
            })
            .collect();
        let bind = (Vec3::new(0.0, 1.0, 0.0), (1.0f32 + 0.08).sqrt());
        assert!(points
            .iter()
            .all(|p| (*p - bind.0).length() <= bind.1 + 1e-5));
        let pose = [
            joint(Vec3::new(3.0, 0.0, 0.0), Quat::IDENTITY, 1.0),
            joint(
                Vec3::new(-1.0, 2.0, 0.5),
                Quat::from_axis_angle(Vec3::Z, 1.2),
                1.5,
            ),
        ];
        let matrices: Vec<Mat4> = pose
            .iter()
            .map(|t| euc_renderer::math::instance_matrix(t, Vec3::ZERO))
            .collect();
        let weights = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.3, 0.7, 0.0, 0.0],
            [0.1, 0.3, 0.0, 0.0],
            [0.5, 0.0, 0.5, 0.0], // joint 2 is not in the pose
            [0.0, 0.0, 0.0, 0.0], // stays bound
        ];
        let inside = |sphere: (Vec3, f32), p: Vec3| (p - sphere.0).length() <= sphere.1 + 1e-4;
        for (unweighted, palette) in [(false, 2), (true, 2), (false, 1)] {
            let sphere = posed_sphere(bind, &matrices[..palette], 3, unweighted);
            for w in &weights {
                if !unweighted && w.iter().sum::<f32>() == 0.0 {
                    continue;
                }
                let skin = SkinWeights {
                    joints: [0, 1, 2, 0],
                    weights: *w,
                };
                for p in &points {
                    let skinned = if w.iter().sum::<f32>() == 0.0 {
                        *p
                    } else {
                        skin_point(*p, &pose[..palette], skin)
                    };
                    assert!(
                        inside(sphere, skinned),
                        "{skinned:?} outside {sphere:?} ({w:?}, palette {palette})"
                    );
                }
            }
        }
        // The identity pose keeps the bind sphere.
        let still = posed_sphere(bind, &[Mat4::IDENTITY; 2], 2, false);
        assert!((still.0 - bind.0).length() < 1e-6 && (still.1 - bind.1).abs() < 1e-6);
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
