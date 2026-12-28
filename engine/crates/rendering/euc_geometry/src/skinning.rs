//! Compute skinning (GEOM-04): one dispatch skins every registered skinned instance from the
//! mesh pool's skinned vertices into one shared buffer ([`SKINNED`]), by linear blending or
//! dual quaternions ([`SkinningMethod`], `geo.skinning_method`). Each instance's bounding sphere
//! follows its pose, so views cull it where it is now.
//!
//! The joint palettes are the GPU scene's ([`GpuScene::set_skin`]). [`Skinning`] is the shared
//! handle: character rendering registers its characters and draws from the buffer, and
//! [`SkinningFeature`] runs the pass for anything else. The pass runs once per frame however
//! many features hold the handle. The renderer's own vertex-skinned bin stays as the reference
//! the tests compare against, and as the path for skinned instances nobody registers.
//!
//! Morph targets (blendshapes, CHAR-04) apply in the same pass, in bind space before the
//! joints: an instance given [`MorphTargets`] with [`Skinning::set_morphs`] adds each target's
//! position and normal deltas scaled by its weight ([`Skinning::set_morph_weights`]). Only
//! targets with a weight this frame or last frame are read, and an instance without morphs
//! reads none.
//!
//! A run of an instance's vertices can come from the CPU instead (a simulated garment, CHAR-11):
//! [`Skinning::set_deformed`] gives them for the next prepared frame, which writes them into
//! [`SKINNED`] and leaves them out of the pass. The push lasts one frame, so an instance nobody
//! pushes for is skinned whole. [`Skinning::set_extra_bounds`] grows the culling sphere with them.
//!
//! The CPU functions ([`skin_point`], [`skin_normal`], [`skin_point_dq`], [`skin_normal_dq`],
//! [`morph_point`]) follow the GPU's rules, for tests and tools.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_math::{Quat, Transform, Vec3};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::mesh::RangeAllocator;
use euc_renderer::shaders::SCENE_WGSL;
use euc_renderer::{
    BufferWrite, BuildContext, GpuScene, InsertionPoint, InstanceId, Mat4, MeshData, MeshHandle,
    PassKind, PrepareContext, RenderError, RenderFeature, RenderGraph, View,
};
use euc_rhi::{
    AccessScope, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, Buffer, BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, Device,
    PipelineDesc, PipelineHandle, ShaderStages,
};

use crate::timing::PassTimings;

/// The skinned vertex buffer's render-graph name.
pub const SKINNED: &str = "geo.skinned";
/// Bytes per skinned vertex: position, normal, uv, previous position, padding, then the tangent
/// (`xyz`, bitangent sign in `w`; zero when the mesh has none).
pub const SKINNED_STRIDE: u64 = 64;
/// The compute pass's name.
pub const SKIN_PASS: &str = "geo.skin";
/// Bytes per skinning job.
const JOB_STRIDE: u64 = 48;
/// Bytes per active morph target in a frame: delta record, weight, last frame's weight, pad.
const MORPH_STRIDE: u64 = 16;
/// Floats per morph delta record: position delta, normal delta.
const MORPH_RECORD_FLOATS: usize = 6;
/// Most morph targets one instance takes.
pub const MAX_MORPH_TARGETS: usize = 256;
const INITIAL_VERTICES: u32 = 1 << 14;
const KEYS: &[&str] = &["geo.skinning_method"];

/// How skinned vertices blend their joints (`geo.skinning_method`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkinningMethod {
    /// Linear blend of the joint matrices.
    #[default]
    Linear,
    /// Dual quaternions: keeps volume at twisting joints. Joints are taken as rigid with a
    /// uniform scale (the mean of the three).
    DualQuat,
}

impl SkinningMethod {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "linear" => Some(Self::Linear),
            "dualquat" => Some(Self::DualQuat),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::DualQuat => "dualquat",
        }
    }
}

const SKIN_WGSL: &str = r#"
struct SkinJob {
    slot: u32,
    src: u32,
    count: u32,
    dst: u32,
    joints: u32,
    start: u32,
    method: u32,
    morph_first: u32,
    morph_count: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
};
// A morph target with a weight this frame or last: its first delta record, both weights.
struct MorphUse {
    record: u32,
    weight: f32,
    previous: f32,
    pad: u32,
};
@group(0) @binding(0) var<storage, read> jobs: array<SkinJob>;
// The mesh pool's skinned vertices, 20 words each: position, normal, uv, packed joints,
// weights, second uv, tangent.
@group(0) @binding(1) var<storage, read> source: array<u32>;
@group(0) @binding(2) var<storage, read_write> skinned: array<f32>;
@group(0) @binding(3) var<uniform> skin_params: vec4<u32>;
// Six floats per vertex and target: position delta, normal delta.
@group(0) @binding(4) var<storage, read> morph_deltas: array<f32>;
@group(0) @binding(5) var<storage, read> morph_uses: array<MorphUse>;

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

fn word3(s: u32) -> vec3<f32> {
    return bitcast<vec3<f32>>(vec3<u32>(source[s], source[s + 1u], source[s + 2u]));
}

fn qrotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    return v + 2.0 * cross(q.xyz, cross(q.xyz, v) + q.w * v);
}

// A joint's rotation (scale removed), uniform scale and translation from its affine rows.
struct Rigid {
    q: vec4<f32>,
    scale: f32,
    t: vec3<f32>,
};

fn rigid(r0: vec4<f32>, r1: vec4<f32>, r2: vec4<f32>) -> Rigid {
    let s = (length(vec3<f32>(r0.x, r1.x, r2.x)) + length(vec3<f32>(r0.y, r1.y, r2.y)) + length(vec3<f32>(r0.z, r1.z, r2.z))) / 3.0;
    let k = select(0.0, 1.0 / s, s > 1e-12);
    let m00 = r0.x * k; let m01 = r0.y * k; let m02 = r0.z * k;
    let m10 = r1.x * k; let m11 = r1.y * k; let m12 = r1.z * k;
    let m20 = r2.x * k; let m21 = r2.y * k; let m22 = r2.z * k;
    let trace = m00 + m11 + m22;
    var q: vec4<f32>;
    if (trace > 0.0) {
        let t = sqrt(trace + 1.0) * 2.0;
        q = vec4<f32>((m21 - m12) / t, (m02 - m20) / t, (m10 - m01) / t, 0.25 * t);
    } else if (m00 > m11 && m00 > m22) {
        let t = sqrt(1.0 + m00 - m11 - m22) * 2.0;
        q = vec4<f32>(0.25 * t, (m01 + m10) / t, (m02 + m20) / t, (m21 - m12) / t);
    } else if (m11 > m22) {
        let t = sqrt(1.0 + m11 - m00 - m22) * 2.0;
        q = vec4<f32>((m01 + m10) / t, 0.25 * t, (m12 + m21) / t, (m02 - m20) / t);
    } else {
        let t = sqrt(1.0 + m22 - m00 - m11) * 2.0;
        q = vec4<f32>((m02 + m20) / t, (m12 + m21) / t, 0.25 * t, (m10 - m01) / t);
    }
    return Rigid(normalize(q), s, vec3<f32>(r0.w, r1.w, r2.w));
}

// Dual-quaternion blend of the joints a vertex names. Returns the point, the normal and the
// tangent's direction, unchanged when no weight applies.
fn skin_dq(base: u32, joints: vec4<u32>, w: vec4<f32>, count: u32, p: vec3<f32>, n: vec3<f32>, t: vec3<f32>, previous: bool) -> array<vec3<f32>, 3> {
    var real = vec4<f32>(0.0);
    var dual = vec4<f32>(0.0);
    var scale = 0.0;
    var first = vec4<f32>(0.0);
    var any = false;
    for (var k = 0u; k < 4u; k = k + 1u) {
        if (joints[k] >= count || w[k] == 0.0) {
            continue;
        }
        let j = (base + joints[k]) * 3u;
        var r: Rigid;
        if (previous) {
            r = rigid(scene_prev_palette(j), scene_prev_palette(j + 1u), scene_prev_palette(j + 2u));
        } else {
            r = rigid(scene_palette(j), scene_palette(j + 1u), scene_palette(j + 2u));
        }
        var q = r.q;
        if (!any) {
            first = q;
            any = true;
        } else if (dot(q, first) < 0.0) {
            q = -q;
        }
        let d = vec4<f32>(0.5 * (r.t * q.w + cross(r.t, q.xyz)), -0.5 * dot(r.t, q.xyz));
        real = real + w[k] * q;
        dual = dual + w[k] * d;
        scale = scale + w[k] * r.scale;
    }
    let len = length(real);
    if (!any || len < 1e-12) {
        return array<vec3<f32>, 3>(p, n, t);
    }
    let qr = real / len;
    let qd = dual / len;
    let offset = 2.0 * (qr.w * qd.xyz - qd.w * qr.xyz + cross(qr.xyz, qd.xyz));
    return array<vec3<f32>, 3>(qrotate(qr, p * scale) + offset, qrotate(qr, n), qrotate(qr, t));
}

@compute @workgroup_size(64)
fn skin(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= skin_params.y) {
        return;
    }
    let job = jobs[find_job(i)];
    let v = i - job.start;
    let s = (job.src + v) * 20u;
    let p = word3(s);
    let n = word3(s + 3u);
    let uv = bitcast<vec2<f32>>(vec2<u32>(source[s + 6u], source[s + 7u]));
    let packed = vec2<u32>(source[s + 8u], source[s + 9u]);
    let joints = vec4<u32>(packed.x & 0xffffu, packed.x >> 16u, packed.y & 0xffffu, packed.y >> 16u);
    var w = bitcast<vec4<f32>>(vec4<u32>(source[s + 10u], source[s + 11u], source[s + 12u], source[s + 13u]));
    let t = bitcast<vec4<f32>>(vec4<u32>(source[s + 16u], source[s + 17u], source[s + 18u], source[s + 19u]));
    let base = instance_palette(job.slot);
    // Morph targets in bind space: this frame's weights move the point and the normal, last
    // frame's the previous point.
    var mp = p;
    var mprev = p;
    var mn = n;
    for (var k = 0u; k < job.morph_count; k = k + 1u) {
        let u = morph_uses[job.morph_first + k];
        let o = (u.record + v) * 6u;
        let dp = vec3<f32>(morph_deltas[o], morph_deltas[o + 1u], morph_deltas[o + 2u]);
        let dn = vec3<f32>(morph_deltas[o + 3u], morph_deltas[o + 4u], morph_deltas[o + 5u]);
        mp = mp + u.weight * dp;
        mprev = mprev + u.previous * dp;
        mn = mn + u.weight * dn;
    }
    var pos = mp;
    var prev = mprev;
    var normal = mn;
    var tangent = t.xyz;
    let sum = w.x + w.y + w.z + w.w;
    if (base != NO_SKIN && sum > 1e-6) {
        w = w / sum;
        if (job.method == 1u) {
            let now = skin_dq(base, joints, w, job.joints, mp, mn, t.xyz, false);
            let before = skin_dq(base, joints, w, job.joints, mprev, mn, t.xyz, true);
            pos = now[0];
            normal = now[1];
            tangent = now[2];
            prev = before[0];
        } else {
            pos = vec3<f32>(0.0);
            prev = vec3<f32>(0.0);
            normal = vec3<f32>(0.0);
            tangent = vec3<f32>(0.0);
            for (var k = 0u; k < 4u; k = k + 1u) {
                if (joints[k] >= job.joints || w[k] == 0.0) {
                    continue;
                }
                let j = (base + joints[k]) * 3u;
                pos = pos + w[k] * affine_point(scene_palette(j), scene_palette(j + 1u), scene_palette(j + 2u), mp);
                prev = prev + w[k] * affine_point(scene_prev_palette(j), scene_prev_palette(j + 1u), scene_prev_palette(j + 2u), mprev);
                normal = normal + w[k] * affine_normal(scene_palette(j), scene_palette(j + 1u), scene_palette(j + 2u), mn);
                tangent = tangent + w[k] * affine_vector(scene_palette(j), scene_palette(j + 1u), scene_palette(j + 2u), t.xyz);
            }
        }
    }
    let len = length(normal);
    if (len > 1e-12) {
        normal = normal / len;
    } else {
        normal = n;
    }
    // A tangent skins as a direction, by the joints' linear part, and keeps its sign.
    let along = length(tangent);
    if (along > 1e-12) {
        tangent = tangent / along;
    } else {
        tangent = t.xyz;
    }
    let o = (job.dst + v) * 16u;
    skinned[o] = pos.x;
    skinned[o + 1u] = pos.y;
    skinned[o + 2u] = pos.z;
    skinned[o + 3u] = normal.x;
    skinned[o + 4u] = normal.y;
    skinned[o + 5u] = normal.z;
    skinned[o + 6u] = uv.x;
    skinned[o + 7u] = uv.y;
    skinned[o + 8u] = prev.x;
    skinned[o + 9u] = prev.y;
    skinned[o + 10u] = prev.z;
    skinned[o + 11u] = 0.0;
    skinned[o + 12u] = tangent.x;
    skinned[o + 13u] = tangent.y;
    skinned[o + 14u] = tangent.z;
    skinned[o + 15u] = t.w;
}
"#;

/// Where a skinned mesh sits in the mesh pool, and what its bounds need.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinSource {
    /// First vertex in the pool's skinned vertex buffer.
    pub first_vertex: u32,
    pub vertex_count: u32,
    /// Joints its vertices name (the largest index plus one).
    pub joints: u32,
    /// Model-space bounding sphere of the bind pose.
    pub sphere: (Vec3, f32),
    /// Some vertex has no weight, so it stays at its bind position whatever the pose.
    pub unweighted: bool,
}

impl SkinSource {
    /// The source of `data`, uploaded to the scene's mesh pool as `mesh`.
    pub fn new(scene: &GpuScene, mesh: MeshHandle, data: &MeshData) -> Result<Self, RenderError> {
        if !data.is_skinned() {
            return Err(RenderError::BadMesh(
                "a skinned instance needs joints and weights".into(),
            ));
        }
        let range = scene
            .meshes()
            .range(mesh)
            .filter(|r| r.skinned)
            .ok_or_else(|| RenderError::UnknownHandle("skinned mesh".into()))?;
        let joints = data
            .joints
            .iter()
            .map(|j| j.iter().copied().max().unwrap_or(0) as u32 + 1)
            .max()
            .unwrap_or(0);
        let sphere = data.bounding_sphere();
        Ok(Self {
            first_vertex: range.base_vertex as u32,
            vertex_count: data.positions.len() as u32,
            joints,
            sphere,
            unweighted: data.weights.iter().any(|w| w.iter().sum::<f32>() <= 1e-6),
        })
    }
}

/// One morph target (blendshape): a position delta and a normal delta per vertex of the mesh,
/// in its bind space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MorphTarget {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    /// Empty when the target moves no normal.
    pub normals: Vec<[f32; 3]>,
}

/// The morph targets of one skinned mesh, as the cook writes them (`MorphTargetIr`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MorphTargets {
    pub targets: Vec<MorphTarget>,
}

impl MorphTargets {
    /// The index of the first target named `name`: its place in the weights
    /// ([`Skinning::set_morph_weights`]).
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.targets.iter().position(|t| t.name == name)
    }

    /// Checks the targets against a mesh of `vertex_count` vertices: every delta list has one
    /// entry a vertex, every value is finite, and there are at most [`MAX_MORPH_TARGETS`].
    pub fn check(&self, vertex_count: u32) -> Result<(), RenderError> {
        let bad = |msg: String| Err(RenderError::BadMesh(msg));
        if self.targets.len() > MAX_MORPH_TARGETS {
            return bad(format!(
                "{} morph targets, more than the {MAX_MORPH_TARGETS} an instance takes",
                self.targets.len()
            ));
        }
        for t in &self.targets {
            let n = vertex_count as usize;
            if t.positions.len() != n || !(t.normals.is_empty() || t.normals.len() == n) {
                return bad(format!(
                    "morph target {} has {} position and {} normal deltas for {n} vertices",
                    t.name,
                    t.positions.len(),
                    t.normals.len()
                ));
            }
            if t.positions
                .iter()
                .chain(&t.normals)
                .flatten()
                .any(|v| !v.is_finite())
            {
                return bad(format!("morph target {} has a non-finite delta", t.name));
            }
        }
        Ok(())
    }

    /// The deltas as the pass reads them: per target, per vertex, six floats.
    fn records(&self) -> Vec<f32> {
        let mut out = Vec::new();
        for t in &self.targets {
            for (i, p) in t.positions.iter().enumerate() {
                let n = t.normals.get(i).copied().unwrap_or([0.0; 3]);
                out.extend(p.iter().chain(&n));
            }
        }
        out
    }
}

/// A point moved by morph targets as the pass moves it, before skinning: `point` plus each
/// target's delta for `vertex` times its weight.
pub fn morph_point(point: Vec3, vertex: usize, targets: &MorphTargets, weights: &[f32]) -> Vec3 {
    let mut out = point;
    for (t, w) in targets.targets.iter().zip(weights) {
        let d = t.positions[vertex];
        out += Vec3::new(d[0], d[1], d[2]) * *w;
    }
    out
}

/// One mesh's morph deltas in the morph buffer, shared by every instance given the same
/// [`MorphTargets`] allocation ([`Skinning::set_shared_morphs`]).
#[derive(Clone, Debug)]
struct MorphSet {
    targets: Arc<MorphTargets>,
    /// First delta record in the morph buffer; one record per vertex and target.
    first_record: u32,
    records: u32,
    /// Instances using it; the records are freed with the last.
    users: u32,
    /// Not written to the buffer yet.
    dirty: bool,
}

/// An instance's morph targets: which deltas it reads and its weights.
#[derive(Clone, Debug)]
struct Morphs {
    /// Index into the pass's morph sets.
    set: usize,
    first_record: u32,
    weights: Vec<f32>,
    /// The weights the last prepared frame used, for motion vectors.
    previous: Vec<f32>,
    /// Longest position delta of each target.
    reach: Vec<f32>,
}

impl Morphs {
    /// How far the morphs can move a vertex from its bind position, at this frame's weights or
    /// last frame's.
    fn pad(&self) -> f32 {
        self.reach
            .iter()
            .zip(self.weights.iter().zip(&self.previous))
            .map(|(r, (w, p))| r * w.abs().max(p.abs()))
            .sum()
    }
}

/// One vertex of [`SKINNED`] in the instance's model space: read back from the GPU, or given to
/// [`Skinning::set_deformed`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinnedVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    /// Where the vertex was last frame, for motion vectors.
    pub previous: [f32; 3],
    /// The tangent skinned with the normal (`xyz`, bitangent sign in `w`); zero when the mesh
    /// has none.
    pub tangent: [f32; 4],
}

impl SkinnedVertex {
    /// The vertex as [`SKINNED`] holds it.
    fn words(&self) -> [f32; 16] {
        let ([px, py, pz], [nx, ny, nz], [u, v]) = (self.position, self.normal, self.uv);
        let ([qx, qy, qz], [tx, ty, tz, tw]) = (self.previous, self.tangent);
        [
            px, py, pz, nx, ny, nz, u, v, qx, qy, qz, 0.0, tx, ty, tz, tw,
        ]
    }
}

/// Counters of the last prepared frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SkinningStats {
    pub instances: u32,
    /// Vertices the pass skins.
    pub vertices: u32,
    /// Vertices written as given instead ([`Skinning::set_deformed`]).
    pub deformed: u32,
    /// Instances left out: no view sees them ([`Skinning::set_skipped`]), or they are drawn
    /// another way ([`Skinning::release`]).
    pub skipped: u32,
    /// Morph targets read this frame, over every instance.
    pub morph_targets: u32,
    /// Copies of a mesh's morph deltas on the GPU ([`Skinning::set_shared_morphs`]).
    pub morph_sets: u32,
}

/// A run of vertices given for the next prepared frame ([`Skinning::set_deformed`]).
#[derive(Clone, Copy, Debug)]
struct Deformed {
    first: u32,
    count: u32,
    /// Its first byte in [`State::staged`].
    at: usize,
}

#[derive(Clone, Debug)]
struct Entry {
    instance: InstanceId,
    source: SkinSource,
    /// First vertex in [`SKINNED`].
    out_first: u32,
    /// Vertices it holds there: its source's, or 0 once released ([`Skinning::release`]).
    out_len: u32,
    /// Joints in the current palette.
    joints: u32,
    /// Model-space bounding sphere of the current pose.
    sphere: (Vec3, f32),
    /// The palette last given to [`Skinning::set_pose`], so a morph weight change can move the
    /// sphere; empty for the bind pose.
    palette: Vec<Mat4>,
    /// This instance's method; `None` follows the pass's.
    method: Option<SkinningMethod>,
    /// Left out of the pass until cleared ([`Skinning::set_skipped`]).
    skip: bool,
    /// In the last prepared frame's jobs.
    skinned: bool,
    morphs: Option<Morphs>,
    deformed: Option<Deformed>,
    /// A sphere the bounds hold besides the posed one ([`Skinning::set_extra_bounds`]).
    extra: Option<(Vec3, f32)>,
}

impl Entry {
    /// The posed sphere, with the bind sphere grown by how far the morphs reach.
    fn update_sphere(&mut self) {
        let (center, radius) = self.source.sphere;
        let pad = self.morphs.as_ref().map_or(0.0, Morphs::pad);
        let bind = (center, radius + pad);
        self.sphere = if self.palette.is_empty() {
            bind
        } else {
            posed_sphere(
                bind,
                &self.palette,
                self.source.joints,
                self.source.unweighted,
            )
        };
    }

    /// The posed sphere, with [`Self::extra`] when there is one.
    fn bounds(&self) -> (Vec3, f32) {
        match self.extra {
            Some(extra) => enclosing(&[self.sphere, extra]),
            None => self.sphere,
        }
    }

    /// The vertex ranges the pass skins: all of them, or those either side of the given run.
    fn skinned_ranges(&self) -> impl Iterator<Item = std::ops::Range<u32>> + use<> {
        let count = self.source.vertex_count;
        let (first, end) = self
            .deformed
            .map_or((count, count), |d| (d.first, d.first + d.count));
        [0..first, end..count].into_iter().filter(|r| !r.is_empty())
    }
}

struct Gpu {
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
    params: Buffer,
    jobs: Option<(Buffer, u32)>,
    /// This frame's [`MorphUse`] list and its capacity in entries.
    uses: Option<(Buffer, u32)>,
}

struct State {
    entries: Vec<Entry>,
    index: HashMap<InstanceId, usize>,
    output: Option<Buffer>,
    output_alloc: RangeAllocator,
    /// Morph delta records of every set in use.
    morph_buffer: Option<Buffer>,
    morph_alloc: RangeAllocator,
    morph_sets: Vec<Option<MorphSet>>,
    /// The bytes of every entry's [`Deformed`] run, and how many runs there are. Reused.
    staged: Vec<u8>,
    staged_runs: u32,
    method: SkinningMethod,
    gpu: Option<Gpu>,
    /// Vertices the last prepared frame's jobs skin, and those it wrote as given.
    total_vertices: u32,
    deformed_vertices: u32,
    prepared_frame: Option<u64>,
    built_frame: Option<u64>,
    stats: SkinningStats,
    timings: PassTimings,
}

impl Default for State {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            index: HashMap::new(),
            output: None,
            output_alloc: RangeAllocator::new(INITIAL_VERTICES),
            morph_buffer: None,
            morph_alloc: RangeAllocator::new(0),
            morph_sets: Vec::new(),
            staged: Vec::new(),
            staged_runs: 0,
            method: SkinningMethod::default(),
            gpu: None,
            total_vertices: 0,
            deformed_vertices: 0,
            prepared_frame: None,
            built_frame: None,
            stats: SkinningStats::default(),
            timings: PassTimings::default(),
        }
    }
}

impl State {
    /// Room for `count` vertices in [`SKINNED`], which grows when none is free.
    fn alloc_output(&mut self, count: u32) -> u32 {
        loop {
            if let Some(first) = self.output_alloc.alloc(count) {
                return first;
            }
            let grown = (self.output_alloc.capacity() + count).next_power_of_two();
            self.output_alloc.grow(grown);
        }
    }

    fn push_entry(
        &mut self,
        instance: InstanceId,
        source: SkinSource,
        out_first: u32,
        out_len: u32,
    ) {
        let at = self.entries.len();
        self.entries.push(Entry {
            instance,
            source,
            out_first,
            out_len,
            joints: source.joints,
            sphere: source.sphere,
            palette: Vec::new(),
            method: None,
            skip: false,
            skinned: false,
            morphs: None,
            deformed: None,
            extra: None,
        });
        self.index.insert(instance, at);
    }

    /// Forgets the vertices given for entry `at`, so it is skinned whole.
    fn drop_deformed(&mut self, at: usize) {
        if self.entries[at].deformed.take().is_some() {
            self.staged_runs -= 1;
            if self.staged_runs == 0 {
                self.staged.clear();
            }
        }
    }

    /// Takes an instance off its morph set, whose records are freed with its last user.
    fn drop_morphs(&mut self, morphs: Option<Morphs>) {
        let Some(m) = morphs else { return };
        let Some(set) = self.morph_sets[m.set].as_mut() else {
            return;
        };
        set.users -= 1;
        if set.users == 0 {
            self.morph_alloc.free(set.first_record, set.records);
            self.morph_sets[m.set] = None;
        }
    }
}

/// The skinning pass's shared handle: which instances it skins, where their vertices land in
/// [`SKINNED`], and their posed bounds. Clones share one pass.
#[derive(Clone, Default)]
pub struct Skinning(Arc<Mutex<State>>);

impl Skinning {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Skins `instance` from `source` every frame from now on, and returns where its vertices
    /// land in [`SKINNED`]. Adding an instance again replaces its source. The instance's
    /// palette is whatever [`GpuScene::set_skin`] gave it; until then it stays in bind pose.
    pub fn add(&self, instance: InstanceId, source: SkinSource) -> u32 {
        self.remove(instance);
        let mut state = self.lock();
        let out_first = state.alloc_output(source.vertex_count);
        state.push_entry(instance, source, out_first, source.vertex_count);
        out_first
    }

    /// Skins `instance` from another mesh of the same skeleton from the next prepared frame,
    /// such as a lighter one for its level of detail. Its palette, method and bounds carry over,
    /// so the change is no motion; its morph targets, which fit the old mesh, are taken away.
    /// It also ends a [`Self::release`]. Does nothing for an instance not added, or one already
    /// skinned from `source`.
    pub fn set_source(&self, instance: InstanceId, source: SkinSource) {
        let mut guard = self.lock();
        let state = &mut *guard;
        let Some(at) = state.index.get(&instance).copied() else {
            return;
        };
        let entry = &mut state.entries[at];
        let same = entry.source == source;
        if same && entry.out_len == source.vertex_count {
            return;
        }
        state.drop_deformed(at);
        let entry = &mut state.entries[at];
        let (first, len) = (entry.out_first, entry.out_len);
        entry.skinned = false;
        entry.source = source;
        let morphs = if same { None } else { entry.morphs.take() };
        entry.update_sphere();
        state.drop_morphs(morphs);
        state.output_alloc.free(first, len);
        let first = state.alloc_output(source.vertex_count);
        let entry = &mut state.entries[at];
        entry.out_first = first;
        entry.out_len = source.vertex_count;
    }

    /// Gives back `instance`'s room in [`SKINNED`] and leaves it out of the pass until
    /// [`Self::set_source`], for one drawn some other way or not yet drawn. Its palette, bounds and morph targets stay.
    pub fn release(&self, instance: InstanceId) {
        let mut guard = self.lock();
        let state = &mut *guard;
        let Some(at) = state.index.get(&instance).copied() else {
            return;
        };
        state.drop_deformed(at);
        let entry = &mut state.entries[at];
        let (first, len) = (entry.out_first, std::mem::take(&mut entry.out_len));
        entry.skinned = false;
        state.output_alloc.free(first, len);
    }

    /// [`Self::add`] without room in [`SKINNED`]: the instance has its pose and bounds, and is
    /// left out of the pass until [`Self::set_source`], as after [`Self::release`].
    pub fn add_released(&self, instance: InstanceId, source: SkinSource) {
        self.remove(instance);
        let mut state = self.lock();
        state.push_entry(instance, source, 0, 0);
    }

    /// Gives `instance` morph targets, all at weight 0, replacing any it had. An empty set
    /// takes them away. Fails for an instance not added, or targets that do not fit its mesh
    /// ([`MorphTargets::check`]). Each call holds its own copy of the deltas on the GPU;
    /// instances of one mesh share a copy with [`Self::set_shared_morphs`].
    pub fn set_morphs(
        &self,
        instance: InstanceId,
        targets: &MorphTargets,
    ) -> Result<(), RenderError> {
        self.set_shared_morphs(instance, &Arc::new(targets.clone()))
    }

    /// [`Self::set_morphs`], with one copy of the deltas on the GPU for every instance given
    /// clones of the same `Arc`. Only the weights are the instance's own.
    pub fn set_shared_morphs(
        &self,
        instance: InstanceId,
        targets: &Arc<MorphTargets>,
    ) -> Result<(), RenderError> {
        let mut guard = self.lock();
        let state = &mut *guard;
        let at = *state
            .index
            .get(&instance)
            .ok_or_else(|| RenderError::UnknownHandle("skinned instance".into()))?;
        let vertices = state.entries[at].source.vertex_count;
        let shared = state
            .morph_sets
            .iter()
            .position(|s| s.as_ref().is_some_and(|s| Arc::ptr_eq(&s.targets, targets)));
        // A set in the buffer was checked against its own mesh's vertex count.
        let count = targets.targets.len() as u32;
        match shared.and_then(|k| state.morph_sets[k].as_ref()) {
            Some(set) if set.records == count * vertices => {}
            _ => targets.check(vertices)?,
        }
        // Joined before the old set is left, so setting the same one again keeps its records.
        let joined = match shared {
            _ if targets.targets.is_empty() => None,
            Some(k) => state.morph_sets[k].as_mut().map(|set| {
                set.users += 1;
                (k, set.first_record)
            }),
            None => {
                let records = count * vertices;
                let first_record = loop {
                    if let Some(first) = state.morph_alloc.alloc(records) {
                        break first;
                    }
                    let grown = (state.morph_alloc.capacity() + records).next_power_of_two();
                    state.morph_alloc.grow(grown);
                };
                let set = Some(MorphSet {
                    targets: Arc::clone(targets),
                    first_record,
                    records,
                    users: 1,
                    dirty: true,
                });
                let k = match state.morph_sets.iter().position(Option::is_none) {
                    Some(k) => {
                        state.morph_sets[k] = set;
                        k
                    }
                    None => {
                        state.morph_sets.push(set);
                        state.morph_sets.len() - 1
                    }
                };
                Some((k, first_record))
            }
        };
        let old = state.entries[at].morphs.take();
        state.drop_morphs(old);
        let Some((set, first_record)) = joined else {
            state.entries[at].update_sphere();
            return Ok(());
        };
        let reach = targets
            .targets
            .iter()
            .map(|t| {
                t.positions
                    .iter()
                    .map(|d| Vec3::new(d[0], d[1], d[2]).length())
                    .fold(0.0, f32::max)
            })
            .collect();
        let entry = &mut state.entries[at];
        entry.morphs = Some(Morphs {
            set,
            first_record,
            weights: vec![0.0; count as usize],
            previous: vec![0.0; count as usize],
            reach,
        });
        entry.update_sphere();
        Ok(())
    }

    /// Sets `instance`'s morph weights, one a target in order; targets past the end of
    /// `weights` go to 0. Fails for an instance without morph targets, more weights than
    /// targets, or a weight that is not finite.
    pub fn set_morph_weights(
        &self,
        instance: InstanceId,
        weights: &[f32],
    ) -> Result<(), RenderError> {
        let mut state = self.lock();
        let at = *state
            .index
            .get(&instance)
            .ok_or_else(|| RenderError::UnknownHandle("skinned instance".into()))?;
        let morphs = state.entries[at]
            .morphs
            .as_mut()
            .ok_or_else(|| RenderError::BadMesh("the instance has no morph targets".into()))?;
        if weights.len() > morphs.weights.len() || weights.iter().any(|w| !w.is_finite()) {
            return Err(RenderError::BadMesh(format!(
                "{} morph weights for {} targets, or one not finite",
                weights.len(),
                morphs.weights.len()
            )));
        }
        morphs.weights.fill(0.0);
        morphs.weights[..weights.len()].copy_from_slice(weights);
        state.entries[at].update_sphere();
        Ok(())
    }

    /// Makes last frame's morph weights this frame's, so the weights set now are no motion: for
    /// an instance that has just been given its targets by a change of mesh.
    pub fn still_morphs(&self, instance: InstanceId) {
        let mut state = self.lock();
        if let Some(at) = state.index.get(&instance).copied()
            && let Some(m) = state.entries[at].morphs.as_mut()
        {
            m.previous.clone_from(&m.weights);
        }
    }

    /// `instance`'s morph weights, one a target; `None` without morph targets.
    pub fn morph_weights(&self, instance: InstanceId) -> Option<Vec<f32>> {
        let state = self.lock();
        let at = *state.index.get(&instance)?;
        state.entries[at].morphs.as_ref().map(|m| m.weights.clone())
    }

    /// Stops skinning `instance` and frees its vertices.
    pub fn remove(&self, instance: InstanceId) {
        let mut guard = self.lock();
        let state = &mut *guard;
        let Some(at) = state.index.remove(&instance) else {
            return;
        };
        state.drop_deformed(at);
        let entry = state.entries.swap_remove(at);
        if let Some(moved) = state.entries.get(at).map(|e| e.instance) {
            state.index.insert(moved, at);
        }
        state.output_alloc.free(entry.out_first, entry.out_len);
        state.drop_morphs(entry.morphs);
    }

    /// In the next prepared frame, vertices `first..` of `instance` are these, in model space, and
    /// the pass skips them. It holds for that frame only, and only for the mesh the instance has
    /// now: a change of mesh drops it. A second call before the frame replaces the first.
    ///
    /// Refused for a run outside the instance's mesh or a value that is not finite, and then the
    /// whole mesh is skinned. Allocates nothing once the frame's runs have been this long.
    pub fn set_deformed(
        &self,
        instance: InstanceId,
        first: u32,
        vertices: &[SkinnedVertex],
    ) -> Result<(), RenderError> {
        let mut guard = self.lock();
        let state = &mut *guard;
        let at = *state
            .index
            .get(&instance)
            .ok_or_else(|| RenderError::UnknownHandle("skinned instance".into()))?;
        let mesh = state.entries[at].source.vertex_count;
        let refused = if first as usize + vertices.len() > mesh as usize {
            Some(format!(
                "{} given vertices from vertex {first} of a mesh of {mesh}",
                vertices.len()
            ))
        } else {
            vertices
                .iter()
                .position(|v| v.words().iter().any(|w| !w.is_finite()))
                .map(|k| format!("given vertex {} is not finite", first as usize + k))
        };
        if let Some(why) = refused {
            state.drop_deformed(at);
            return Err(RenderError::BadMesh(why));
        }
        let count = vertices.len() as u32;
        let old = state.entries[at].deformed.filter(|d| d.count == count);
        if old.is_none() {
            state.drop_deformed(at);
            if vertices.is_empty() {
                return Ok(());
            }
            state.staged_runs += 1;
        }
        let bytes = vertices.len() * SKINNED_STRIDE as usize;
        let start = old.map_or(state.staged.len(), |d| d.at);
        state
            .staged
            .resize(state.staged.len().max(start + bytes), 0);
        let out = state.staged[start..start + bytes].as_chunks_mut::<4>().0;
        let words = vertices.iter().flat_map(SkinnedVertex::words);
        for (out, word) in out.iter_mut().zip(words) {
            *out = word.to_le_bytes();
        }
        state.entries[at].deformed = Some(Deformed {
            first,
            count,
            at: start,
        });
        Ok(())
    }

    /// A model-space sphere [`Self::bounds`] also holds, until changed: for vertices given with
    /// [`Self::set_deformed`], which the pose does not bound.
    pub fn set_extra_bounds(&self, instance: InstanceId, sphere: Option<(Vec3, f32)>) {
        let mut state = self.lock();
        if let Some(at) = state.index.get(&instance).copied() {
            state.entries[at].extra = sphere;
        }
    }

    /// Whether [`Self::prepare`] has run for `frame` ([`PrepareContext::frame`]): vertices given
    /// now ([`Self::set_deformed`]) would wait for the next one.
    pub fn prepared(&self, frame: u64) -> bool {
        self.lock().prepared_frame == Some(frame)
    }

    pub fn contains(&self, instance: InstanceId) -> bool {
        self.lock().index.contains_key(&instance)
    }

    /// Sets `instance`'s joint matrices in the scene ([`GpuScene::set_skin`]) and moves its
    /// bounding sphere with the pose.
    pub fn set_pose(
        &self,
        scene: &mut GpuScene,
        instance: InstanceId,
        joints: &[Mat4],
    ) -> Result<(), RenderError> {
        scene.set_skin(instance, joints)?;
        let mut state = self.lock();
        let Some(at) = state.index.get(&instance).copied() else {
            return Ok(());
        };
        let entry = &mut state.entries[at];
        entry.joints = joints.len() as u32;
        entry.palette.clear();
        entry.palette.extend_from_slice(joints);
        entry.update_sphere();
        Ok(())
    }

    /// Replaces `out` with the palette last given to [`Self::set_pose`], as affine rows: three rows
    /// of four per joint, row-major. Empty for an instance in its bind pose.
    pub fn palette_rows(&self, instance: InstanceId, out: &mut Vec<[f32; 12]>) {
        out.clear();
        let state = self.lock();
        if let Some(at) = state.index.get(&instance) {
            let rows = |m: &Mat4| {
                let cols = m.to_cols_array();
                std::array::from_fn(|k| cols[k % 4][k / 4])
            };
            out.extend(state.entries[*at].palette.iter().map(rows));
        }
    }

    /// What `instance` is skinned from.
    pub fn source(&self, instance: InstanceId) -> Option<SkinSource> {
        let state = self.lock();
        state
            .index
            .get(&instance)
            .map(|at| state.entries[*at].source)
    }

    /// The first vertex of `instance` in [`SKINNED`].
    pub fn first_vertex(&self, instance: InstanceId) -> Option<u32> {
        let state = self.lock();
        state
            .index
            .get(&instance)
            .map(|at| state.entries[*at].out_first)
    }

    /// Leaves `instance` out of the pass from the next prepared frame while `skip` holds, such as
    /// for a character no view sees. Its vertices in [`SKINNED`] keep their last skinned values,
    /// and its palettes stay current, so the frame it comes back has right motion vectors.
    pub fn set_skipped(&self, instance: InstanceId, skip: bool) {
        let mut state = self.lock();
        if let Some(at) = state.index.get(&instance).copied() {
            state.entries[at].skip = skip;
        }
    }

    /// Whether the last prepared frame wrote `instance`'s vertices, skinned or given: false for one
    /// skipped or not added. Draw only these, since the others' vertices are stale or never written.
    pub fn skinned(&self, instance: InstanceId) -> bool {
        let state = self.lock();
        state
            .index
            .get(&instance)
            .is_some_and(|at| state.entries[*at].skinned)
    }

    /// Model-space bounding sphere of `instance`'s current pose and its extra bounds
    /// ([`Self::set_extra_bounds`]).
    pub fn local_bounds(&self, instance: InstanceId) -> Option<(Vec3, f32)> {
        let state = self.lock();
        state
            .index
            .get(&instance)
            .map(|at| state.entries[*at].bounds())
    }

    /// World bounding sphere of `instance`'s current pose and its extra bounds, relative to the
    /// scene origin.
    pub fn bounds(&self, scene: &GpuScene, instance: InstanceId) -> Option<(Vec3, f32)> {
        world_sphere(scene, instance, self.local_bounds(instance)?)
    }

    pub fn method(&self) -> SkinningMethod {
        self.lock().method
    }

    pub fn set_method(&self, method: SkinningMethod) {
        self.lock().method = method;
    }

    /// Skins `instance` with `method` whatever the pass's method is, or with the pass's again
    /// when `None`. Adding the instance again clears it.
    pub fn set_instance_method(&self, instance: InstanceId, method: Option<SkinningMethod>) {
        let mut state = self.lock();
        if let Some(at) = state.index.get(&instance).copied() {
            state.entries[at].method = method;
        }
    }

    /// The method `instance` is skinned with: its own, else the pass's.
    pub fn instance_method(&self, instance: InstanceId) -> Option<SkinningMethod> {
        let state = self.lock();
        let at = *state.index.get(&instance)?;
        Some(state.entries[at].method.unwrap_or(state.method))
    }

    /// The skinned vertex buffer, once a frame was prepared.
    pub fn buffer(&self) -> Option<Buffer> {
        self.lock().output
    }

    /// Counters of the last prepared frame.
    pub fn stats(&self) -> SkinningStats {
        self.lock().stats
    }

    /// GPU time of [`SKIN_PASS`].
    pub fn timings(&self) -> PassTimings {
        self.lock().timings.clone()
    }

    /// Reads `instance`'s skinned vertices back from the last frame. Blocks until the GPU is
    /// done, so it is for tests and tools.
    pub fn read(
        &self,
        device: &Device,
        instance: InstanceId,
    ) -> Result<Vec<SkinnedVertex>, RenderError> {
        let state = self.lock();
        let entry = state
            .index
            .get(&instance)
            .map(|at| state.entries[*at].clone())
            .ok_or_else(|| RenderError::UnknownHandle("skinned instance".into()))?;
        if entry.out_len == 0 {
            return Err(RenderError::UnknownHandle(
                "skinned vertices of a released instance".into(),
            ));
        }
        let output = state.output.ok_or_else(|| {
            RenderError::UnknownHandle("skinned buffer (render a frame first)".into())
        })?;
        let bytes = device.read_buffer(
            output,
            entry.out_first as u64 * SKINNED_STRIDE,
            entry.source.vertex_count as u64 * SKINNED_STRIDE,
        )?;
        let floats: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        Ok(floats
            .as_chunks::<16>()
            .0
            .iter()
            .map(|v| SkinnedVertex {
                position: [v[0], v[1], v[2]],
                normal: [v[3], v[4], v[5]],
                uv: [v[6], v[7]],
                previous: [v[8], v[9], v[10]],
                tangent: [v[12], v[13], v[14], v[15]],
            })
            .collect())
    }

    /// Creates the pipeline, once.
    pub fn register(&self, ctx: &PrepareContext<'_>) -> Result<(), RenderError> {
        let mut state = self.lock();
        if state.gpu.is_some() {
            return Ok(());
        }
        let device = ctx.device;
        let compute = ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            SKIN_PASS,
            vec![
                BindGroupLayoutEntry::new(0, compute, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(1, compute, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(2, compute, BindingType::STORAGE_RW),
                BindGroupLayoutEntry::new(3, compute, BindingType::UniformBuffer),
                BindGroupLayoutEntry::new(4, compute, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(5, compute, BindingType::STORAGE_READ),
            ],
        ))?;
        let source = format!("{SCENE_WGSL}{SKIN_WGSL}");
        let pipeline = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: SKIN_PASS.into(),
                shader: ctx.shaders.stage(&source, "skin"),
                layouts: vec![layout, ctx.scene.layout()],
                push_constant_bytes: 0,
            }),
        )?;
        let params = device.create_buffer(&BufferDesc::new(
            "geo.skin.params",
            16,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        state.timings.create(device, &[SKIN_PASS]);
        state.gpu = Some(Gpu {
            pipeline,
            layout,
            params,
            jobs: None,
            uses: None,
        });
        Ok(())
    }

    /// Writes this frame's jobs, once per frame: every registered instance still in the scene.
    /// Instances despawned behind the handle's back are dropped.
    pub fn prepare(&self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let mut guard = self.lock();
        let state = &mut *guard;
        if state.prepared_frame == Some(ctx.frame) {
            return Ok(());
        }
        state.prepared_frame = Some(ctx.frame);
        let device = ctx.device;
        let needed = state.output_alloc.capacity() as u64 * SKINNED_STRIDE;
        if state
            .output
            .and_then(|b| device.buffer_desc(b))
            .is_none_or(|d| d.size < needed)
        {
            let buffer = device.create_buffer(&BufferDesc::new(
                SKINNED,
                needed,
                BufferUsage::STORAGE
                    | BufferUsage::VERTEX
                    | BufferUsage::COPY_SRC
                    | BufferUsage::COPY_DST,
            ))?;
            if let Some(old) = state.output.replace(buffer) {
                device.destroy_buffer(old);
            }
        }
        let scene = &*ctx.scene;
        let stale: Vec<InstanceId> = state
            .entries
            .iter()
            .filter(|e| scene.slot(e.instance).is_none())
            .map(|e| e.instance)
            .collect();
        drop(guard);
        for instance in stale {
            self.remove(instance);
        }
        let mut guard = self.lock();
        let state = &mut *guard;
        // The morph deltas: the buffer always exists, so the pass binds something.
        let morph_needed =
            (state.morph_alloc.capacity() as u64 * MORPH_RECORD_FLOATS as u64 * 4).max(16);
        if state
            .morph_buffer
            .and_then(|b| device.buffer_desc(b))
            .is_none_or(|d| d.size < morph_needed)
        {
            let buffer = device.create_buffer(&BufferDesc::new(
                "geo.skin.morph_deltas",
                morph_needed,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))?;
            if let Some(old) = state.morph_buffer.replace(buffer) {
                device.destroy_buffer(old);
            }
            for set in state.morph_sets.iter_mut().flatten() {
                set.dirty = true;
            }
        }
        if let Some(buffer) = state.morph_buffer {
            for set in state.morph_sets.iter_mut().flatten().filter(|s| s.dirty) {
                let records = set.targets.records();
                let bytes: Vec<u8> = records.iter().flat_map(|f| f.to_le_bytes()).collect();
                let offset = set.first_record as u64 * MORPH_RECORD_FLOATS as u64 * 4;
                device.write_buffer(buffer, offset, &bytes)?;
                set.dirty = false;
            }
        }
        let method = state.method;
        let mut jobs = Vec::with_capacity(state.entries.len() * JOB_STRIDE as usize);
        let mut uses: Vec<u8> = Vec::new();
        let mut use_count = 0u32;
        let mut morph_targets = 0u32;
        let mut start = 0u32;
        // Jobs: one an instance, two around a run of given vertices, none when all are given.
        let mut count = 0u32;
        let mut instances = 0u32;
        let mut deformed = 0u32;
        let mut skipped = 0u32;
        for e in &mut state.entries {
            e.skinned = false;
            let Some(slot) = scene.slot(e.instance) else {
                continue;
            };
            if e.skip || e.out_len == 0 {
                skipped += 1;
                continue;
            }
            e.skinned = true;
            instances += 1;
            if let (Some(d), Some(output)) = (e.deformed, state.output) {
                let to = u64::from(e.out_first + d.first) * SKINNED_STRIDE;
                let bytes = d.at..d.at + d.count as usize * SKINNED_STRIDE as usize;
                device.write_buffer(output, to, &state.staged[bytes])?;
                deformed += d.count;
            }
            for (k, range) in e.skinned_ranges().enumerate() {
                let morph_first = use_count;
                let morphs = e.morphs.iter().flat_map(|m| {
                    m.weights
                        .iter()
                        .zip(&m.previous)
                        .enumerate()
                        .filter(|(_, (w, p))| **w != 0.0 || **p != 0.0)
                        .map(|(t, wp)| (m.first_record + t as u32 * e.source.vertex_count, wp))
                });
                for (record, (w, p)) in morphs {
                    uses.extend((record + range.start).to_le_bytes());
                    uses.extend(w.to_le_bytes());
                    uses.extend(p.to_le_bytes());
                    uses.extend(0u32.to_le_bytes());
                    use_count += 1;
                }
                if k == 0 {
                    morph_targets += use_count - morph_first;
                }
                for word in [
                    slot,
                    e.source.first_vertex + range.start,
                    range.end - range.start,
                    e.out_first + range.start,
                    e.joints,
                    start,
                    e.method.unwrap_or(method) as u32,
                    morph_first,
                    use_count - morph_first,
                    0,
                    0,
                    0,
                ] {
                    jobs.extend(word.to_le_bytes());
                }
                start += range.end - range.start;
                count += 1;
            }
            if let Some(m) = &mut e.morphs {
                m.previous.copy_from_slice(&m.weights);
                e.update_sphere();
            }
        }
        // The given vertices were this frame's, drawn or not.
        for e in &mut state.entries {
            e.deformed = None;
        }
        state.staged.clear();
        state.staged_runs = 0;
        state.deformed_vertices = deformed;
        state.total_vertices = start;
        state.stats = SkinningStats {
            instances,
            vertices: start,
            deformed,
            skipped,
            morph_targets,
            morph_sets: state.morph_sets.iter().flatten().count() as u32,
        };
        let Some(gpu) = &mut state.gpu else {
            return Ok(());
        };
        if count == 0 {
            return Ok(());
        }
        let job_buffer = match gpu.jobs {
            Some((buffer, capacity)) if capacity >= count => buffer,
            _ => {
                let capacity = count.max(64).next_power_of_two();
                let buffer = device.create_buffer(&BufferDesc::new(
                    "geo.skin.jobs",
                    capacity as u64 * JOB_STRIDE,
                    BufferUsage::STORAGE | BufferUsage::COPY_DST,
                ))?;
                if let Some((old, _)) = gpu.jobs.replace((buffer, capacity)) {
                    device.destroy_buffer(old);
                }
                buffer
            }
        };
        device.write_buffer(job_buffer, 0, &jobs)?;
        let use_buffer = match gpu.uses {
            Some((buffer, capacity)) if capacity >= use_count => buffer,
            _ => {
                let capacity = use_count.max(64).next_power_of_two();
                let buffer = device.create_buffer(&BufferDesc::new(
                    "geo.skin.morph_uses",
                    capacity as u64 * MORPH_STRIDE,
                    BufferUsage::STORAGE | BufferUsage::COPY_DST,
                ))?;
                if let Some((old, _)) = gpu.uses.replace((buffer, capacity)) {
                    device.destroy_buffer(old);
                }
                buffer
            }
        };
        if !uses.is_empty() {
            device.write_buffer(use_buffer, 0, &uses)?;
        }
        let params: Vec<u8> = [count, start, 0, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        device.write_buffer(gpu.params, 0, &params)?;
        Ok(())
    }

    /// Imports [`SKINNED`] into `graph`, and adds [`SKIN_PASS`] at
    /// [`InsertionPoint::PreDepth`] in the frame's first view, unless every vertex was given
    /// ([`Self::set_deformed`]). Returns the buffer when there is something in it to draw.
    pub fn build(&self, graph: &mut RenderGraph, ctx: &BuildContext<'_>) -> Option<Buffer> {
        let mut state = self.lock();
        let output = state.output?;
        if state.total_vertices == 0 {
            if state.deformed_vertices == 0 {
                return None;
            }
            // Written before the frame's submit: there is a buffer to draw and nothing to skin.
            if graph.buffer(SKINNED).is_none() {
                graph.import_buffer(SKINNED, output, AccessScope::VERTEX);
            }
            return Some(output);
        }
        let morph_deltas = state.morph_buffer?;
        let gpu = state.gpu.as_ref()?;
        let (jobs, _) = gpu.jobs?;
        let (uses, _) = gpu.uses?;
        let (pipeline, layout, params) = (gpu.pipeline, gpu.layout, gpu.params);
        if graph.buffer(SKINNED).is_none() {
            graph.import_buffer(SKINNED, output, AccessScope::VERTEX);
        }
        if state.built_frame == Some(ctx.frame) {
            return Some(output);
        }
        state.built_frame = Some(ctx.frame);
        let source = ctx.scene.meshes().skinned_vertices();
        let scene_group = ctx.scene_group;
        let groups = state.total_vertices.div_ceil(64);
        let timings = state.timings.clone();
        graph.add_pass(
            SKIN_PASS,
            InsertionPoint::PreDepth,
            PassKind::Compute { async_ok: true },
            move |pass| {
                if let Some(out) = pass.buffer(SKINNED) {
                    pass.write_buffer(out, BufferWrite::Storage);
                }
                pass.side_effect();
                Box::new(move |ctx| {
                    let mut desc = ComputePassDesc::new(SKIN_PASS);
                    desc.timestamps = timings.pass(SKIN_PASS);
                    ctx.encoder.begin_compute_pass(&desc);
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.bind_sequential(
                        0,
                        SKIN_PASS,
                        layout,
                        [
                            BindingResource::buffer(jobs),
                            BindingResource::buffer(source),
                            BindingResource::buffer(output),
                            BindingResource::buffer(params),
                            BindingResource::buffer(morph_deltas),
                            BindingResource::buffer(uses),
                        ],
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    ctx.encoder.dispatch(groups, 1, 1);
                    ctx.encoder.end_compute_pass();
                    timings.resolve(ctx.encoder, SKIN_PASS);
                })
            },
        );
        Some(output)
    }

    /// Applies `geo.skinning_method`. Unknown values are refused.
    pub fn apply_setting(&self, key: &str, value: &SettingValue) -> bool {
        match (key, value) {
            ("geo.skinning_method", SettingValue::Text(text)) => {
                match SkinningMethod::parse(text) {
                    Some(method) => {
                        self.set_method(method);
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        }
    }

    /// The settings the skinning pass reads.
    pub fn settings() -> &'static [&'static str] {
        KEYS
    }
}

/// Runs the skinning pass for a [`Skinning`] handle. Add it when skinned instances that no
/// other feature draws should be skinned; character rendering runs the pass itself.
#[derive(Default)]
pub struct SkinningFeature {
    skinning: Skinning,
}

impl SkinningFeature {
    pub const NAME: &'static str = "geo.skinning";

    pub fn new(skinning: Skinning) -> Self {
        Self { skinning }
    }

    pub fn skinning(&self) -> Skinning {
        self.skinning.clone()
    }
}

impl RenderFeature for SkinningFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Frees the skinned output, the morph buffer and the job, use and parameter buffers
    /// (REND-55). Entries stay registered, without GPU state.
    fn destroy(&mut self, device: &Device) {
        let mut state = self.skinning.lock();
        if let Some(gpu) = state.gpu.take() {
            device.destroy_buffer(gpu.params);
            for (buffer, _) in [gpu.jobs, gpu.uses].into_iter().flatten() {
                device.destroy_buffer(buffer);
            }
        }
        for buffer in [state.output.take(), state.morph_buffer.take()]
            .into_iter()
            .flatten()
        {
            device.destroy_buffer(buffer);
        }
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.skinning.register(ctx)
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.skinning.prepare(ctx)
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        self.skinning.build(graph, ctx);
    }

    fn settings(&self) -> &'static [&'static str] {
        KEYS
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        self.skinning.apply_setting(key, value)
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let stats = self.skinning.stats();
        vec![
            ("skinned_instances", stats.instances as u64),
            ("skinned_vertices", stats.vertices as u64),
        ]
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
/// toward the model origin, and a vertex with no weight stays where it was bound. Dual
/// quaternion blends stay inside the same spheres for rigid joints.
pub fn posed_sphere(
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
pub fn world_sphere(
    scene: &GpuScene,
    instance: InstanceId,
    sphere: (Vec3, f32),
) -> Option<(Vec3, f32)> {
    let m = scene.transform(instance)?;
    Some((m.transform_point(sphere.0), sphere.1 * max_scale(&m)))
}

/// Up to four joint influences of one vertex.
#[derive(Clone, Copy, Debug)]
pub struct SkinWeights {
    pub joints: [u16; 4],
    pub weights: [f32; 4],
}

/// Linear-blend skinning of one point on the CPU. Weights are normalised by their sum; joints
/// past the end of `joints` are skipped. The GPU pass follows the same rules.
pub fn skin_point(point: Vec3, joints: &[Transform], weights: SkinWeights) -> Vec3 {
    let sum = weights.weights.iter().copied().sum::<f32>();
    if sum <= f32::EPSILON {
        return point;
    }
    let mut out = Vec3::ZERO;
    for (joint, weight) in weights.joints.iter().zip(weights.weights) {
        let Some(transform) = joints.get(*joint as usize) else {
            continue;
        };
        out += transform.transform_point(point) * (weight / sum);
    }
    out
}

/// Linear-blend skinning of one normal on the CPU, by each joint's rotation and inverse scale,
/// normalised. Returns `normal` unchanged when no weight applies.
pub fn skin_normal(normal: Vec3, joints: &[Transform], weights: SkinWeights) -> Vec3 {
    let sum = weights.weights.iter().copied().sum::<f32>();
    if sum <= f32::EPSILON {
        return normal;
    }
    let mut out = Vec3::ZERO;
    for (joint, weight) in weights.joints.iter().zip(weights.weights) {
        let Some(t) = joints.get(*joint as usize) else {
            continue;
        };
        let scaled = Vec3::new(
            normal.x * safe_inverse(t.scale.x),
            normal.y * safe_inverse(t.scale.y),
            normal.z * safe_inverse(t.scale.z),
        );
        out += t.rotation.rotate(scaled) * (weight / sum);
    }
    let n = out.normalize_or_zero();
    if n == Vec3::ZERO {
        normal
    } else {
        n
    }
}

/// Linear-blend skinning of one tangent direction on the CPU, by each joint's rotation and
/// scale, normalised. A tangent's bitangent sign does not change. Returns `tangent` unchanged
/// when no weight applies.
pub fn skin_tangent(tangent: Vec3, joints: &[Transform], weights: SkinWeights) -> Vec3 {
    let sum = weights.weights.iter().copied().sum::<f32>();
    if sum <= f32::EPSILON {
        return tangent;
    }
    let mut out = Vec3::ZERO;
    for (joint, weight) in weights.joints.iter().zip(weights.weights) {
        let Some(t) = joints.get(*joint as usize) else {
            continue;
        };
        let scaled = Vec3::new(
            tangent.x * t.scale.x,
            tangent.y * t.scale.y,
            tangent.z * t.scale.z,
        );
        out += t.rotation.rotate(scaled) * (weight / sum);
    }
    let along = out.normalize_or_zero();
    if along == Vec3::ZERO {
        tangent
    } else {
        along
    }
}

fn safe_inverse(v: f32) -> f32 {
    if v.abs() <= f32::EPSILON {
        0.0
    } else {
        1.0 / v
    }
}

/// `q` as `[x, y, z, w]`, unit length.
fn q4(q: Quat) -> [f32; 4] {
    let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    if len <= f32::EPSILON {
        return [0.0, 0.0, 0.0, 1.0];
    }
    [q.x / len, q.y / len, q.z / len, q.w / len]
}

fn qrotate(q: [f32; 4], v: Vec3) -> Vec3 {
    let u = Vec3::new(q[0], q[1], q[2]);
    v + u.cross(u.cross(v) + v * q[3]) * 2.0
}

/// The blended rotation, dual part and scale of the joints `weights` names, or `None` when no
/// weight applies.
fn dq_blend(joints: &[Transform], weights: SkinWeights) -> Option<([f32; 4], Vec3, f32)> {
    let sum = weights.weights.iter().copied().sum::<f32>();
    if sum <= 1e-6 {
        return None;
    }
    let (mut real, mut dual, mut scale) = ([0.0f32; 4], [0.0f32; 4], 0.0f32);
    let mut first: Option<[f32; 4]> = None;
    for (joint, weight) in weights.joints.iter().zip(weights.weights) {
        let w = weight / sum;
        let Some(t) = joints.get(*joint as usize) else {
            continue;
        };
        if w == 0.0 {
            continue;
        }
        let mut q = q4(t.rotation);
        match first {
            None => first = Some(q),
            Some(f) if q.iter().zip(f).map(|(a, b)| a * b).sum::<f32>() < 0.0 => {
                q = q.map(|v| -v);
            }
            Some(_) => {}
        }
        let tr = t.translation;
        let u = Vec3::new(q[0], q[1], q[2]);
        let dv = (tr * q[3] + tr.cross(u)) * 0.5;
        let d = [dv.x, dv.y, dv.z, -0.5 * tr.dot(u)];
        for i in 0..4 {
            real[i] += w * q[i];
            dual[i] += w * d[i];
        }
        scale += w * (t.scale.x + t.scale.y + t.scale.z) / 3.0;
    }
    first?;
    let len = real.iter().map(|v| v * v).sum::<f32>().sqrt();
    if len < 1e-12 {
        return None;
    }
    let (r, d) = (real.map(|v| v / len), dual.map(|v| v / len));
    let (ru, du) = (Vec3::new(r[0], r[1], r[2]), Vec3::new(d[0], d[1], d[2]));
    let t = (du * r[3] - ru * d[3] + ru.cross(du)) * 2.0;
    Some((r, t, scale))
}

/// Dual-quaternion skinning of one point on the CPU: each joint as its rotation, translation
/// and mean scale. Weights are normalised; joints past the end of `joints` are skipped. The
/// GPU pass follows the same rules.
pub fn skin_point_dq(point: Vec3, joints: &[Transform], weights: SkinWeights) -> Vec3 {
    match dq_blend(joints, weights) {
        Some((r, t, s)) => qrotate(r, point * s) + t,
        None => point,
    }
}

/// Dual-quaternion skinning of one normal on the CPU.
pub fn skin_normal_dq(normal: Vec3, joints: &[Transform], weights: SkinWeights) -> Vec3 {
    match dq_blend(joints, weights) {
        Some((r, _, _)) => qrotate(r, normal).normalize_or_zero(),
        None => normal,
    }
}

/// Dual-quaternion skinning of one tangent direction on the CPU.
pub fn skin_tangent_dq(tangent: Vec3, joints: &[Transform], weights: SkinWeights) -> Vec3 {
    match dq_blend(joints, weights) {
        Some((r, _, _)) => qrotate(r, tangent).normalize_or_zero(),
        None => tangent,
    }
}

/// A joint's rotation without its scale, its mean scale and its translation, from its affine rows:
/// the pass's `rigid`, but for the rotation's length, which [`dq_blend`] makes 1. A joint scaled
/// unevenly gives another.
fn rigid_row(r: &[f32; 12]) -> Transform {
    let column = |c: usize| Vec3::new(r[c], r[c + 4], r[c + 8]).length();
    let s = (column(0) + column(1) + column(2)) / 3.0;
    let k = if s > 1e-12 { 1.0 / s } else { 0.0 };
    let m = |row: usize, c: usize| r[row * 4 + c] * k;
    let trace = m(0, 0) + m(1, 1) + m(2, 2);
    let [x, y, z, w] = if trace > 0.0 {
        let t = (trace + 1.0).sqrt() * 2.0;
        [
            (m(2, 1) - m(1, 2)) / t,
            (m(0, 2) - m(2, 0)) / t,
            (m(1, 0) - m(0, 1)) / t,
            0.25 * t,
        ]
    } else if m(0, 0) > m(1, 1) && m(0, 0) > m(2, 2) {
        let t = (1.0 + m(0, 0) - m(1, 1) - m(2, 2)).sqrt() * 2.0;
        [
            0.25 * t,
            (m(0, 1) + m(1, 0)) / t,
            (m(0, 2) + m(2, 0)) / t,
            (m(2, 1) - m(1, 2)) / t,
        ]
    } else if m(1, 1) > m(2, 2) {
        let t = (1.0 + m(1, 1) - m(0, 0) - m(2, 2)).sqrt() * 2.0;
        [
            (m(0, 1) + m(1, 0)) / t,
            0.25 * t,
            (m(1, 2) + m(2, 1)) / t,
            (m(0, 2) - m(2, 0)) / t,
        ]
    } else {
        let t = (1.0 + m(2, 2) - m(0, 0) - m(1, 1)).sqrt() * 2.0;
        [
            (m(0, 2) + m(2, 0)) / t,
            (m(1, 2) + m(2, 1)) / t,
            0.25 * t,
            (m(1, 0) - m(0, 1)) / t,
        ]
    };
    Transform {
        translation: Vec3::new(r[3], r[7], r[11]),
        rotation: Quat { x, y, z, w },
        scale: Vec3::new(s, s, s),
    }
}

/// Position, normal and tangent of one vertex skinned on the CPU from joint rows (three rows of
/// four, row-major), by the pass's rules for `method`: weights are normalised by their sum, a joint
/// `rows` lacks is skipped, a vertex without weight stays at its bind place, and a normal or a
/// tangent of no length stays the bind one. Morph targets are not applied.
pub fn skin_vertex_rows(
    vertex: &SkinnedVertex,
    joints: [u16; 4],
    weights: [f32; 4],
    rows: &[[f32; 12]],
    method: SkinningMethod,
) -> [Vec3; 3] {
    let [px, py, pz] = vertex.position;
    let [nx, ny, nz] = vertex.normal;
    let [tx, ty, tz, _] = vertex.tangent;
    let (p, n, t) = (
        Vec3::new(px, py, pz),
        Vec3::new(nx, ny, nz),
        Vec3::new(tx, ty, tz),
    );
    let sum = weights[0] + weights[1] + weights[2] + weights[3];
    let unit_or = |v: Vec3, bind: Vec3| {
        let len = v.length();
        if len > 1e-12 {
            v / len
        } else {
            bind
        }
    };
    if sum <= 1e-6 {
        return [p, unit_or(n, n), unit_or(t, t)];
    }
    let used = |k: usize| rows.get(joints[k] as usize).filter(|_| weights[k] != 0.0);
    let (position, normal, tangent) = match method {
        SkinningMethod::Linear => {
            let (mut position, mut normal, mut tangent) = (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
            for (k, weight) in weights.iter().enumerate() {
                let Some(r) = used(k) else { continue };
                let w = weight / sum;
                let point = |i: usize| r[i] * p.x + r[i + 1] * p.y + r[i + 2] * p.z + r[i + 3];
                let along = |i: usize| r[i] * t.x + r[i + 1] * t.y + r[i + 2] * t.z;
                position += Vec3::new(point(0), point(4), point(8)) * w;
                tangent += Vec3::new(along(0), along(4), along(8)) * w;
                // The inverse transpose, up to scale.
                let column = |c: usize| Vec3::new(r[c], r[c + 4], r[c + 8]);
                let (c0, c1, c2) = (column(0), column(1), column(2));
                let m = c1.cross(c2) * n.x + c2.cross(c0) * n.y + c0.cross(c1) * n.z;
                let volume = c0.dot(c1.cross(c2));
                let sign = if volume == 0.0 { 0.0 } else { volume.signum() };
                normal += m * (sign * w);
            }
            (position, normal, tangent)
        }
        SkinningMethod::DualQuat => {
            // The four joints it names, those `rows` lacks out of the list's range.
            let four = std::array::from_fn(|k| used(k).map_or(Transform::IDENTITY, rigid_row));
            let joints = std::array::from_fn(|k| used(k).map_or(u16::MAX, |_| k as u16));
            match dq_blend(&four as &[Transform; 4], SkinWeights { joints, weights }) {
                Some((r, offset, s)) => (qrotate(r, p * s) + offset, qrotate(r, n), qrotate(r, t)),
                None => (p, n, t),
            }
        }
    };
    [position, unit_or(normal, n), unit_or(tangent, t)]
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn skin_follows_the_joint() {
        let mut transform = Transform::IDENTITY;
        transform.translation = Vec3::new(1.0, 0.0, 0.0);
        let weights = SkinWeights {
            joints: [0, 0, 0, 0],
            weights: [1.0, 0.0, 0.0, 0.0],
        };
        assert!((skin_point(Vec3::ZERO, &[transform], weights).x - 1.0).abs() < 1e-4);
        assert!((skin_point_dq(Vec3::ZERO, &[transform], weights).x - 1.0).abs() < 1e-4);
    }

    #[test]
    fn normals_turn_with_the_joint_and_ignore_translation() {
        let transform = Transform {
            translation: Vec3::new(5.0, 0.0, 0.0),
            rotation: Quat::from_axis_angle(Vec3::Z, std::f32::consts::FRAC_PI_2),
            scale: Vec3::ONE,
        };
        // Joint 3 does not exist, so it is skipped and the result is still unit length.
        let weights = SkinWeights {
            joints: [0, 3, 0, 0],
            weights: [1.0, 1.0, 0.0, 0.0],
        };
        for n in [
            skin_normal(Vec3::X, &[transform], weights),
            skin_normal_dq(Vec3::X, &[transform], weights),
        ] {
            assert!((n.y - 1.0).abs() < 1e-5 && n.x.abs() < 1e-5, "{n:?}");
        }
        let none = SkinWeights {
            joints: [0; 4],
            weights: [0.0; 4],
        };
        assert_eq!(skin_normal(Vec3::Z, &[transform], none), Vec3::Z);
        assert_eq!(skin_normal_dq(Vec3::Z, &[transform], none), Vec3::Z);
    }

    #[test]
    fn dual_quaternions_keep_volume_where_linear_blending_collapses() {
        // A point 0.1 m off a joint's axis, half bound to a joint twisted half a turn.
        let twist = joint(
            Vec3::ZERO,
            Quat::from_axis_angle(Vec3::Y, std::f32::consts::PI),
            1.0,
        );
        let joints = [Transform::IDENTITY, twist];
        let weights = SkinWeights {
            joints: [0, 1, 0, 0],
            weights: [0.5, 0.5, 0.0, 0.0],
        };
        let p = Vec3::new(0.1, 0.5, 0.0);
        let linear = skin_point(p, &joints, weights);
        let dq = skin_point_dq(p, &joints, weights);
        let radius = |v: Vec3| (v.x * v.x + v.z * v.z).sqrt();
        assert!(
            radius(linear) < 1e-4,
            "linear collapses to the axis: {linear:?}"
        );
        assert!(
            (radius(dq) - 0.1).abs() < 1e-4,
            "dual quaternions keep it: {dq:?}"
        );
        assert!((dq.y - 0.5).abs() < 1e-5);
        // Rigid joints with one weight agree between the methods.
        let moved = joint(
            Vec3::new(1.0, 2.0, 3.0),
            Quat::from_axis_angle(Vec3::X, 0.7),
            2.0,
        );
        let one = SkinWeights {
            joints: [0, 0, 0, 0],
            weights: [1.0, 0.0, 0.0, 0.0],
        };
        let (a, b) = (
            skin_point(p, &[moved], one),
            skin_point_dq(p, &[moved], one),
        );
        assert!((a - b).length() < 1e-5, "{a:?} {b:?}");
    }

    #[test]
    fn methods_parse_from_the_setting() {
        assert_eq!(
            SkinningMethod::parse("linear"),
            Some(SkinningMethod::Linear)
        );
        assert_eq!(
            SkinningMethod::parse("dualquat"),
            Some(SkinningMethod::DualQuat)
        );
        assert_eq!(SkinningMethod::parse("cubic"), None);
        let skinning = Skinning::new();
        assert!(skinning.apply_setting(
            "geo.skinning_method",
            &SettingValue::Text("dualquat".into())
        ));
        assert_eq!(skinning.method(), SkinningMethod::DualQuat);
        assert!(!skinning.apply_setting("geo.skinning_method", &SettingValue::Text("cubic".into())));
        assert_eq!(skinning.method().as_str(), "dualquat");
    }
}
