//! Meshlet culling into the visibility buffer (GEOM-02).
//!
//! A geometry registered with [`Meshlets`] has its finest LOD split into meshlets: runs of at
//! most [`MESHLET_MAX_TRIANGLES`] consecutive triangles of its index range, each with a
//! bounding sphere and a normal cone. [`order_by_meshlets`] and [`build_meshlets`] put a mesh's
//! indices in that order; the asset pipeline's cooked meshlets (APIPE-07) map onto
//! [`MeshletBounds`] field for field once their triangles are written in meshlet order.
//!
//! Per main view, [`crate::CullingFeature`] tests every meshlet of every such instance against
//! the frustum, its normal cone and last frame's HZB, writes a [`VisCluster`] record for each
//! survivor into `vis.clusters`, and rasterises those records into `vis.ids` with indirect
//! draws, as REND-06's material binning reads them. Meshes without meshlets, and skinned
//! meshes (whose meshlet bounds would not follow the pose), keep the instance path; meshlet
//! instances still draw there too, into the G-buffer, until REND-06's resolve takes them over.
//! [`meshlet_test`] is the CPU twin of the GPU test. The id raster needs indirect draws with a
//! first instance (`indirect_first_instance`); without it no meshlet is culled or drawn.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_math::Vec3;
use euc_renderer::deferred::ready_pipeline;
use euc_renderer::shaders::{SCENE_WGSL, VIEW_WGSL, VIS_FETCH_WGSL};
use euc_renderer::vis::{
    vis_fetch_layout_desc, VertexSource, VisCluster, VIS_CLUSTER_STRIDE, VIS_CLUSTER_TRIANGLES,
};
use euc_renderer::{
    BufferRead, BufferWrite, BuildContext, GeometryId, GraphTextureDesc, HistoryTexture,
    InsertionPoint, MeshData, PassKind, PrepareContext, RenderError, RenderGraph, TextureRead,
    View, ViewId, ViewKind, GBUFFER_DEPTH, VIS_CLUSTERS, VIS_IDS,
};
use euc_rhi::{
    AccessScope, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, ColorTarget, ComputePassDesc,
    ComputePipelineDesc, CullMode, DepthState, Device, Format, FrontFace, GraphicsPipelineDesc,
    LoadOp, PipelineDesc, PipelineHandle, ShaderStages, StoreOp, Texture, TextureDesc,
};

use crate::culling::OCCLUSION_WGSL;

/// Most triangles in one meshlet, as the asset pipeline cooks them.
pub const MESHLET_MAX_TRIANGLES: u32 = 124;
/// Most distinct vertices in one meshlet.
pub const MESHLET_MAX_VERTICES: usize = 64;
/// Bytes of one meshlet on the GPU: centre and radius, cone axis and cutoff, first index and
/// triangle count.
pub const MESHLET_STRIDE: u64 = 48;
/// Draw groups of the id raster: one-sided, one-sided mirrored, two-sided.
pub const MESHLET_GROUPS: u32 = 3;
/// The graph buffer with the id raster's three indirect draws, `[384, clusters, 0, first]`.
pub const MESHLET_DRAWS: &str = "geometry.meshlet.draws";
/// Corners drawn per record: [`VIS_CLUSTER_TRIANGLES`] × 3.
const CORNERS: u32 = VIS_CLUSTER_TRIANGLES * 3;

/// One meshlet of a mesh's finest LOD.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshletBounds {
    /// Its first index, counted from the start of the mesh's own indices.
    pub first_index: u32,
    /// Triangles: indices `[first_index, first_index + 3 * triangles)`. 1 to 128.
    pub triangles: u32,
    /// Bounding sphere in mesh space.
    pub center: Vec3,
    pub radius: f32,
    /// Normal cone: every triangle faces away from a camera at `p` when
    /// `dot(center − p, axis) ≥ cutoff · |center − p| + radius`. A cutoff of 1 or more never
    /// culls.
    pub cone_axis: Vec3,
    pub cone_cutoff: f32,
}

impl MeshletBounds {
    fn words(&self) -> [u32; 12] {
        let f = f32::to_bits;
        [
            f(self.center.x),
            f(self.center.y),
            f(self.center.z),
            f(self.radius),
            f(self.cone_axis.x),
            f(self.cone_axis.y),
            f(self.cone_axis.z),
            f(self.cone_cutoff),
            self.first_index,
            self.triangles,
            0,
            0,
        ]
    }
}

/// The meshlets of one mesh in index order: its triangles, three mesh-vertex indices each.
pub type MeshletTriangles = Vec<[u32; 3]>;

/// Rewrites `mesh`'s indices as `groups` one after another, and gives each group's bounds. The
/// groups must hold every triangle of the mesh once, at most [`VIS_CLUSTER_TRIANGLES`] each.
pub fn order_by_meshlets(
    mut mesh: MeshData,
    groups: &[MeshletTriangles],
) -> Result<(MeshData, Vec<MeshletBounds>), String> {
    let total: usize = groups.iter().map(Vec::len).sum();
    if total * 3 != mesh.indices.len() {
        return Err(format!(
            "the meshlets hold {total} triangles; the mesh has {}",
            mesh.indices.len() / 3
        ));
    }
    let mut want: Vec<[u32; 3]> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| canonical(*t))
        .collect();
    let mut got: Vec<[u32; 3]> = groups.iter().flatten().map(|t| canonical(*t)).collect();
    want.sort_unstable();
    got.sort_unstable();
    if want != got {
        return Err("the meshlets do not hold the mesh's triangles once each".into());
    }
    let mut indices = Vec::with_capacity(mesh.indices.len());
    let mut bounds = Vec::with_capacity(groups.len());
    for group in groups {
        if group.is_empty() || group.len() > VIS_CLUSTER_TRIANGLES as usize {
            return Err(format!(
                "a meshlet has {} triangles; 1 to {VIS_CLUSTER_TRIANGLES} fit",
                group.len()
            ));
        }
        let first_index = indices.len() as u32;
        indices.extend(group.iter().flatten());
        bounds.push(meshlet_bounds(&mesh.positions, group, first_index));
    }
    mesh.indices = indices;
    Ok((mesh, bounds))
}

/// A triangle with its smallest index first, keeping the winding.
fn canonical(t: [u32; 3]) -> [u32; 3] {
    let k = (0..3).min_by_key(|&k| t[k]).unwrap_or(0);
    [t[k], t[(k + 1) % 3], t[(k + 2) % 3]]
}

/// Splits `mesh` into meshlets of consecutive triangles, at most [`MESHLET_MAX_TRIANGLES`]
/// triangles and [`MESHLET_MAX_VERTICES`] vertices each, in index order. For meshes that were
/// not cooked; cooked meshes carry better ones.
pub fn build_meshlets(mesh: MeshData) -> (MeshData, Vec<MeshletBounds>) {
    let mut groups: Vec<MeshletTriangles> = Vec::new();
    let mut current: MeshletTriangles = Vec::new();
    let mut vertices: Vec<u32> = Vec::new();
    for t in mesh.indices.as_chunks::<3>().0 {
        let new = t.iter().filter(|v| !vertices.contains(v)).count();
        if current.len() == MESHLET_MAX_TRIANGLES as usize
            || vertices.len() + new > MESHLET_MAX_VERTICES
        {
            groups.push(std::mem::take(&mut current));
            vertices.clear();
        }
        for v in t {
            if !vertices.contains(v) {
                vertices.push(*v);
            }
        }
        current.push(*t);
    }
    if !current.is_empty() {
        groups.push(current);
    }
    order_by_meshlets(mesh, &groups).expect("the groups are the mesh's own triangles")
}

/// A meshlet's sphere (the box centre and the farthest vertex) and normal cone (the mean of its
/// face normals, and the sine of the widest angle a face makes with it; no cone past 90°).
fn meshlet_bounds(
    positions: &[[f32; 3]],
    triangles: &[[u32; 3]],
    first_index: u32,
) -> MeshletBounds {
    let p = |i: u32| {
        let [x, y, z] = positions[i as usize];
        Vec3::new(x, y, z)
    };
    let mut lo = Vec3::new(f32::MAX, f32::MAX, f32::MAX);
    let mut hi = Vec3::new(f32::MIN, f32::MIN, f32::MIN);
    for &i in triangles.iter().flatten() {
        let v = p(i);
        lo = Vec3::new(lo.x.min(v.x), lo.y.min(v.y), lo.z.min(v.z));
        hi = Vec3::new(hi.x.max(v.x), hi.y.max(v.y), hi.z.max(v.z));
    }
    let center = (lo + hi) * 0.5;
    let radius = triangles
        .iter()
        .flatten()
        .map(|&i| (p(i) - center).length())
        .fold(0.0f32, f32::max);
    let faces: Vec<Vec3> = triangles
        .iter()
        .map(|t| {
            (p(t[1]) - p(t[0]))
                .cross(p(t[2]) - p(t[0]))
                .normalize_or_zero()
        })
        .filter(|n| n.length() > 0.5)
        .collect();
    let sum = faces.iter().fold(Vec3::ZERO, |a, n| a + *n);
    let axis = sum.normalize_or_zero();
    let min_dot = faces.iter().map(|n| n.dot(axis)).fold(1.0f32, f32::min);
    let cone_cutoff = if axis.length() < 0.5 || faces.is_empty() || min_dot <= 0.0 {
        1.0
    } else {
        (1.0 - min_dot * min_dot).max(0.0).sqrt()
    };
    MeshletBounds {
        first_index,
        triangles: triangles.len() as u32,
        center,
        radius,
        cone_axis: axis,
        cone_cutoff,
    }
}

/// What [`meshlet_test`] decided, in the order the GPU tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeshletVerdict {
    Visible,
    Frustum,
    /// Every triangle faces away from the camera.
    Cone,
}

/// The view a meshlet is tested against.
#[derive(Clone, Copy, Debug)]
pub struct MeshletView {
    /// [`euc_renderer::Mat4Ext::frustum_planes`] of the view-projection, origin-relative.
    pub planes: [[f32; 4]; 6],
    /// The camera position for a perspective view; `None` for orthographic views, which skip
    /// the cone test.
    pub camera: Option<Vec3>,
}

/// The CPU twin of the GPU test, without the HZB: `rows` is the instance's affine transform
/// ([`euc_renderer::Mat4Ext::to_affine_rows`]). Also returns how far the deciding test was
/// from going the other way (in metres), so a comparison can skip meshlets on an edge.
pub fn meshlet_test(
    view: &MeshletView,
    rows: &[f32; 12],
    two_sided: bool,
    meshlet: &MeshletBounds,
) -> (MeshletVerdict, f32) {
    let row = |r: usize| {
        [
            rows[r * 4],
            rows[r * 4 + 1],
            rows[r * 4 + 2],
            rows[r * 4 + 3],
        ]
    };
    let (r0, r1, r2) = (row(0), row(1), row(2));
    let point = |v: Vec3| {
        let d = |r: [f32; 4]| r[0] * v.x + r[1] * v.y + r[2] * v.z + r[3];
        Vec3::new(d(r0), d(r1), d(r2))
    };
    let c0 = Vec3::new(r0[0], r1[0], r2[0]);
    let c1 = Vec3::new(r0[1], r1[1], r2[1]);
    let c2 = Vec3::new(r0[2], r1[2], r2[2]);
    let (l0, l1, l2) = (c0.length(), c1.length(), c2.length());
    let scale = l0.max(l1).max(l2);
    let c = point(meshlet.center);
    let r = meshlet.radius * scale;
    let mut margin = f32::MAX;
    for p in &view.planes {
        let d = p[0] * c.x + p[1] * c.y + p[2] * c.z + p[3] + r;
        if d < 0.0 {
            return (MeshletVerdict::Frustum, -d);
        }
        margin = margin.min(d);
    }
    let uniform = (scale - l0.min(l1).min(l2)) <= 1e-3 * scale;
    if let Some(eye) = view.camera
        && meshlet.cone_cutoff < 1.0
        && uniform
        && !two_sided
    {
        // As `affine_normal`: the inverse-transpose up to scale, flipped by a mirror.
        let n = meshlet.cone_axis;
        let m = c1.cross(c2) * n.x + c2.cross(c0) * n.y + c0.cross(c1) * n.z;
        let axis = (m * c0.dot(c1.cross(c2)).signum()).normalize_or_zero();
        let d = c - eye;
        let gap = d.dot(axis) - (meshlet.cone_cutoff * d.length() + r);
        if gap >= 0.0 {
            return (MeshletVerdict::Cone, gap);
        }
        margin = margin.min(-gap);
    }
    (MeshletVerdict::Visible, margin)
}

/// The record a visible meshlet writes: its instance's `slot` at LOD 0, and its run of the
/// pool's indices given the mesh's `first_index` and `base_vertex`.
pub fn meshlet_cluster(
    slot: u32,
    mesh_first_index: u32,
    base_vertex: i32,
    source: VertexSource,
    meshlet: &MeshletBounds,
) -> VisCluster {
    VisCluster {
        slot,
        lod: 0,
        first_index: mesh_first_index + meshlet.first_index,
        base_vertex,
        triangles: meshlet.triangles,
        source,
    }
}

#[derive(Default)]
pub(crate) struct MeshletTable {
    pub(crate) by_geometry: BTreeMap<GeometryId, Vec<MeshletBounds>>,
    pub(crate) dirty: bool,
}

impl MeshletTable {
    /// The GPU table and each geometry's first meshlet in it.
    pub(crate) fn flatten(&self) -> (Vec<u8>, BTreeMap<GeometryId, (u32, u32)>) {
        let mut bytes = Vec::new();
        let mut ranges = BTreeMap::new();
        let mut first = 0u32;
        for (geometry, meshlets) in &self.by_geometry {
            ranges.insert(*geometry, (first, meshlets.len() as u32));
            first += meshlets.len() as u32;
            for m in meshlets {
                bytes.extend(m.words().iter().flat_map(|w| w.to_le_bytes()));
            }
        }
        (bytes, ranges)
    }
}

/// Which geometries draw by meshlet, and their meshlets. Cloning shares the table; give it to
/// [`crate::CullingFeature::with_meshlets`].
#[derive(Clone, Default)]
pub struct Meshlets(pub(crate) Arc<Mutex<MeshletTable>>);

impl Meshlets {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, MeshletTable> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Draws `geometry`'s finest LOD by `meshlets`, whose index runs its mesh's indices must
    /// already follow ([`order_by_meshlets`]). Replaces any earlier meshlets.
    pub fn register(&self, geometry: GeometryId, meshlets: &[MeshletBounds]) -> Result<(), String> {
        if meshlets.is_empty() {
            return Err("a geometry needs at least one meshlet".into());
        }
        for (i, m) in meshlets.iter().enumerate() {
            let finite = [m.center.x, m.center.y, m.center.z, m.radius, m.cone_cutoff]
                .iter()
                .all(|v| v.is_finite());
            if m.triangles == 0 || m.triangles > VIS_CLUSTER_TRIANGLES || !finite || m.radius < 0.0
            {
                return Err(format!("meshlet {i} is not valid: {m:?}"));
            }
        }
        let mut table = self.lock();
        table.by_geometry.insert(geometry, meshlets.to_vec());
        table.dirty = true;
        Ok(())
    }

    /// `geometry` goes back to the instance path alone.
    pub fn remove(&self, geometry: GeometryId) {
        let mut table = self.lock();
        if table.by_geometry.remove(&geometry).is_some() {
            table.dirty = true;
        }
    }

    pub fn of(&self, geometry: GeometryId) -> Option<Vec<MeshletBounds>> {
        self.lock().by_geometry.get(&geometry).cloned()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().by_geometry.is_empty()
    }
}

/// The GPU test's bindings: one invocation per (instance, meshlet) work item. It follows the
/// view and scene preludes; the shared occlusion test and [`MESHLET_CULL_WGSL`] follow it.
pub(crate) const MESHLET_HEADER_WGSL: &str = r#"
struct CullParams {
    items: u32,
    capacity: u32,
    flags: u32,
    hzb_mips: u32,
    pad0: f32,
    hzb_width: f32,
    hzb_height: f32,
    pad1: f32,
};
@group(2) @binding(0) var<uniform> params: CullParams;
// [slot, meshlet, the mesh's first index, its base vertex].
@group(2) @binding(1) var<storage, read> items: array<vec4<u32>>;
@group(2) @binding(2) var<storage, read> meshlets: array<vec4<u32>>;
@group(2) @binding(3) var<storage, read_write> clusters: array<vec4<u32>>;
// Three draws [384, clusters, 0, first cluster]: one-sided, mirrored, two-sided.
@group(2) @binding(4) var<storage, read_write> draws: array<atomic<u32>>;
// Tested, frustum culled, cone culled, occlusion culled, visible.
@group(2) @binding(5) var<storage, read_write> stats: array<atomic<u32>>;
@group(2) @binding(6) var hzb: texture_2d<f32>;

const FLAG_HZB: u32 = 1u;
const INSTANCE_HIDDEN: u32 = 2u;
"#;

pub(crate) const MESHLET_CULL_WGSL: &str = r#"
@compute @workgroup_size(64)
fn meshlet_cull(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.items) {
        return;
    }
    let item = items[gid.x];
    let slot = item.x;
    let info = instance_info[slot];
    if ((info.z & INSTANCE_HIDDEN) != 0u) {
        return;
    }
    atomicAdd(&stats[0], 1u);
    let m0 = bitcast<vec4<f32>>(meshlets[item.y * 3u]);
    let m1 = bitcast<vec4<f32>>(meshlets[item.y * 3u + 1u]);
    let m2 = meshlets[item.y * 3u + 2u];
    let r0 = transforms[slot * 3u];
    let r1 = transforms[slot * 3u + 1u];
    let r2 = transforms[slot * 3u + 2u];
    let l = vec3<f32>(length(vec3<f32>(r0.x, r1.x, r2.x)), length(vec3<f32>(r0.y, r1.y, r2.y)), length(vec3<f32>(r0.z, r1.z, r2.z)));
    let scale = max(l.x, max(l.y, l.z));
    let c = affine_point(r0, r1, r2, m0.xyz);
    let r = m0.w * scale;
    for (var i = 0u; i < 6u; i = i + 1u) {
        let p = u_view.planes[i];
        if (dot(p.xyz, c) + p.w + r < 0.0) {
            atomicAdd(&stats[1], 1u);
            return;
        }
    }
    let two_sided = (material_flags(info.y) & MATERIAL_TWO_SIDED) != 0u;
    let uniform = scale - min(l.x, min(l.y, l.z)) <= 1e-3 * scale;
    if (u_view.camera_pos.w > 0.0 && m1.w < 1.0 && uniform && !two_sided) {
        let axis = normalize(affine_normal(r0, r1, r2, m1.xyz));
        let d = c - u_view.camera_pos.xyz;
        if (dot(d, axis) - (m1.w * length(d) + r) >= 0.0) {
            atomicAdd(&stats[2], 1u);
            return;
        }
    }
    if ((params.flags & FLAG_HZB) != 0u && occluded(c, r)) {
        atomicAdd(&stats[3], 1u);
        return;
    }
    atomicAdd(&stats[4], 1u);
    var group = 0u;
    if (two_sided) {
        group = 2u;
    } else if (instance_mirrored(slot)) {
        group = 1u;
    }
    let k = atomicAdd(&draws[group * 4u + 1u], 1u);
    // LOD 0, static vertices.
    clusters[group * params.capacity + k] = vec4<u32>(slot, item.z + m2.x, item.w, m2.y & 0xffu);
}
"#;

/// The id raster: `draw(384, n, 0, first)` per group, as `euc_renderer::vis` lays ids out.
pub(crate) const MESHLET_RASTER_WGSL: &str = r#"
struct VisOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) id: u32,
};

@vertex
fn vs_meshlet(@builtin(vertex_index) corner: u32, @builtin(instance_index) cluster: u32) -> VisOut {
    var out: VisOut;
    out.clip = vis_cluster_clip(cluster, corner);
    out.id = ((cluster + 1u) << VIS_TRIANGLE_BITS) | (corner / 3u);
    return out;
}

@fragment
fn fs_meshlet(in: VisOut) -> @location(0) vec4<u32> {
    return vec4<u32>(in.id, 0u, 0u, 0u);
}
"#;

/// One main view's meshlet counts from the last frame that culled it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeshletStats {
    /// Meshlets of instances that are not hidden.
    pub tested: u32,
    pub frustum_culled: u32,
    /// Culled because every triangle faces away.
    pub cone_culled: u32,
    pub occlusion_culled: u32,
    pub visible: u32,
}

/// One main view's meshlet results, read back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshletFrame {
    pub stats: MeshletStats,
    /// The visible records per draw group (one-sided, mirrored, two-sided), in the order the
    /// GPU wrote them. Record `k` of group `g` is cluster `g * capacity + k` of `vis.clusters`.
    pub groups: [Vec<VisCluster>; 3],
    pub capacity: u32,
}

impl MeshletFrame {
    /// The record a `vis.ids` cluster number names.
    pub fn cluster(&self, cluster: u32) -> Option<VisCluster> {
        let capacity = self.capacity.max(1);
        let group = self.groups.get((cluster / capacity) as usize)?;
        group.get((cluster % capacity) as usize).copied()
    }
}

struct ViewBuffers {
    params: Buffer,
    stats: Buffer,
    draws: Buffer,
    clusters: Buffer,
    /// Records each group's region holds.
    capacity: u32,
}

/// A shared handle to read meshlet results after a frame
/// ([`crate::CullingFeature::meshlet_reader`]).
#[derive(Clone, Default)]
pub struct MeshletReader(Arc<Mutex<HashMap<ViewId, ViewBuffers>>>);

impl MeshletReader {
    fn words(device: &Device, buffer: Buffer, size: u64) -> Option<Vec<u32>> {
        let bytes = device.read_buffer(buffer, 0, size).ok()?;
        Some(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| u32::from_le_bytes(*b))
                .collect(),
        )
    }

    /// Reads `view`'s counters and records back, waiting for the GPU. For tests and tools.
    pub fn read(&self, device: &Device, view: ViewId) -> Option<MeshletFrame> {
        let views = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let buffers = views.get(&view)?;
        let s = Self::words(device, buffers.stats, 32)?;
        let draws = Self::words(device, buffers.draws, 16 * MESHLET_GROUPS as u64)?;
        let capacity = buffers.capacity;
        let mut groups: [Vec<VisCluster>; 3] = Default::default();
        for (g, group) in groups.iter_mut().enumerate() {
            let count = draws[g * 4 + 1].min(capacity);
            if count == 0 {
                continue;
            }
            let offset = g as u64 * capacity as u64 * VIS_CLUSTER_STRIDE;
            let bytes = device
                .read_buffer(buffers.clusters, offset, count as u64 * VIS_CLUSTER_STRIDE)
                .ok()?;
            *group = bytes
                .as_chunks::<16>()
                .0
                .iter()
                .map(|r| {
                    let w = |k: usize| u32::from_le_bytes([r[k], r[k + 1], r[k + 2], r[k + 3]]);
                    VisCluster::from_words([w(0), w(4), w(8), w(12)])
                })
                .collect();
        }
        Some(MeshletFrame {
            stats: MeshletStats {
                tested: s[0],
                frustum_culled: s[1],
                cone_culled: s[2],
                occlusion_culled: s[3],
                visible: s[4],
            },
            groups,
            capacity,
        })
    }
}

struct MeshletGpu {
    cull: PipelineHandle,
    /// One-sided, one-sided mirrored (clockwise front faces), two-sided.
    raster: [PipelineHandle; 3],
    cull_layout: BindGroupLayout,
    fetch_layout: BindGroupLayout,
}

/// A buffer that keeps its size until a frame needs more.
#[derive(Default)]
struct Grown(Option<(Buffer, u64)>);

impl Grown {
    fn ensure(
        &mut self,
        device: &Device,
        label: &str,
        size: u64,
        usage: BufferUsage,
    ) -> Option<Buffer> {
        let size = size.max(16).next_multiple_of(16);
        if self.0.is_none_or(|(_, s)| s < size) {
            if let Some((old, _)) = self.0.take() {
                device.destroy_buffer(old);
            }
            let buffer = device
                .create_buffer(&BufferDesc::new(label, size, usage))
                .ok()?;
            self.0 = Some((buffer, size));
        }
        self.0.map(|(b, _)| b)
    }
}

/// [`crate::CullingFeature`]'s meshlet path.
pub(crate) struct MeshletPath {
    meshlets: Meshlets,
    gpu: Option<MeshletGpu>,
    table: Grown,
    /// Each registered geometry's first meshlet and count in the GPU table.
    ranges: BTreeMap<GeometryId, (u32, u32)>,
    items: Grown,
    item_count: u32,
    reader: MeshletReader,
}

impl MeshletPath {
    pub(crate) fn new(meshlets: Meshlets) -> Self {
        Self {
            meshlets,
            gpu: None,
            table: Grown::default(),
            ranges: BTreeMap::new(),
            items: Grown::default(),
            item_count: 0,
            reader: MeshletReader::default(),
        }
    }

    pub(crate) fn reader(&self) -> MeshletReader {
        self.reader.clone()
    }

    pub(crate) fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        if !ctx.device.caps().indirect_first_instance {
            return Ok(());
        }
        let device = ctx.device;
        let entries = [
            BindingType::UniformBuffer,
            BindingType::STORAGE_READ,
            BindingType::STORAGE_READ,
            BindingType::STORAGE_RW,
            BindingType::STORAGE_RW,
            BindingType::STORAGE_RW,
            BindingType::TEXTURE_2D_UNFILTERED,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, ShaderStages::COMPUTE, ty))
        .collect();
        let cull_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "geometry.meshlet_cull",
            entries,
        ))?;
        let fetch_layout = device.create_bind_group_layout(&vis_fetch_layout_desc())?;
        let source = format!(
            "{VIEW_WGSL}{SCENE_WGSL}{MESHLET_HEADER_WGSL}{OCCLUSION_WGSL}{MESHLET_CULL_WGSL}"
        );
        let cull = ready_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: "geometry.meshlet_cull".to_string(),
                shader: ctx.shaders.stage(&source, "meshlet_cull"),
                layouts: vec![ctx.view_layout, ctx.scene.layout(), cull_layout],
                push_constant_bytes: 0,
            }),
        )?;
        let source = format!("{VIEW_WGSL}{SCENE_WGSL}{VIS_FETCH_WGSL}{MESHLET_RASTER_WGSL}");
        let raster = |cull: CullMode, front_face: FrontFace| {
            let mut desc = GraphicsPipelineDesc::new(
                "geometry.meshlet_raster",
                ctx.shaders.stage(&source, "vs_meshlet"),
            );
            desc.fragment = Some(ctx.shaders.stage(&source, "fs_meshlet"));
            desc.color_targets = vec![ColorTarget::new(Format::R32Uint)];
            desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
            desc.raster.cull = cull;
            desc.raster.front_face = front_face;
            desc.layouts = vec![ctx.view_layout, ctx.scene.layout(), fetch_layout];
            ready_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let raster = [
            raster(CullMode::Back, FrontFace::Ccw)?,
            raster(CullMode::Back, FrontFace::Cw)?,
            raster(CullMode::None, FrontFace::Ccw)?,
        ];
        self.gpu = Some(MeshletGpu {
            cull,
            raster,
            cull_layout,
            fetch_layout,
        });
        Ok(())
    }

    /// Uploads the meshlet table when it changed and this frame's work items: one per meshlet
    /// of every static instance whose geometry has meshlets that fit its finest LOD.
    pub(crate) fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.item_count = 0;
        if self.gpu.is_none() {
            return Ok(());
        }
        let device = ctx.device;
        let usage = BufferUsage::STORAGE | BufferUsage::COPY_DST;
        {
            let mut table = self.meshlets.lock();
            if table.dirty || self.table.0.is_none() {
                let (bytes, ranges) = table.flatten();
                if let Some(buffer) =
                    self.table
                        .ensure(device, "geometry.meshlets", bytes.len() as u64, usage)
                    && !bytes.is_empty()
                {
                    device.write_buffer(buffer, 0, &bytes)?;
                }
                self.ranges = ranges;
                table.dirty = false;
            }
        }
        let scene = &*ctx.scene;
        let mut words: Vec<u32> = Vec::new();
        for (slot, geometry, _) in scene.draw_items() {
            let Some(&(first, count)) = self.ranges.get(&geometry) else {
                continue;
            };
            let Some(range) = scene.meshes().lod_range(geometry, 0) else {
                continue;
            };
            if range.skinned {
                continue;
            }
            // Meshlets that run past the mesh were registered for another one.
            let table = self.meshlets.lock();
            let fits = table.by_geometry.get(&geometry).is_some_and(|m| {
                m.iter()
                    .all(|m| m.first_index + 3 * m.triangles <= range.index_count)
            });
            drop(table);
            if !fits {
                continue;
            }
            for k in 0..count {
                words.extend([slot, first + k, range.first_index, range.base_vertex as u32]);
            }
        }
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        if let Some(buffer) =
            self.items
                .ensure(device, "geometry.meshlet.items", bytes.len() as u64, usage)
            && !bytes.is_empty()
        {
            device.write_buffer(buffer, 0, &bytes)?;
            self.item_count = (words.len() / 4) as u32;
        }
        Ok(())
    }

    /// Main views: the meshlet cull at `PreDepth`, and the id raster into `vis.ids` at
    /// `VisibilityBuffer` after the G-buffer's depth.
    pub(crate) fn build(
        &mut self,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
        hzb: Option<HistoryTexture>,
        dummy_hzb: Texture,
    ) {
        if view.kind == ViewKind::Shadow || self.item_count == 0 {
            return;
        }
        let (Some(gpu), Some(table), Some(items)) = (
            self.gpu.as_ref(),
            self.table.0.map(|(b, _)| b),
            self.items.0.map(|(b, _)| b),
        ) else {
            return;
        };
        let Some((width, height)) = graph
            .texture(GBUFFER_DEPTH)
            .and_then(|t| graph.texture_desc(t))
            .map(|d| (d.width, d.height))
        else {
            return;
        };
        let device = ctx.device;
        let capacity = self.item_count;
        let mut views = self.reader.0.lock().unwrap_or_else(PoisonError::into_inner);
        let clusters_size = MESHLET_GROUPS as u64 * capacity as u64 * VIS_CLUSTER_STRIDE;
        let fits = views.get(&view.id).is_some_and(|b| b.capacity >= capacity);
        if !fits {
            if let Some(old) = views.remove(&view.id) {
                for buffer in [old.params, old.stats, old.draws, old.clusters] {
                    device.destroy_buffer(buffer);
                }
            }
            let make = |label: &str, size: u64, usage: BufferUsage| {
                device
                    .create_buffer(&BufferDesc::new(label, size, usage))
                    .ok()
            };
            let readable = BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST;
            let (Some(params), Some(stats), Some(draws), Some(clusters)) = (
                make(
                    "geometry.meshlet.params",
                    32,
                    BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                ),
                make("geometry.meshlet.stats", 32, readable),
                make(
                    "geometry.meshlet.draws",
                    16 * MESHLET_GROUPS as u64,
                    readable | BufferUsage::INDIRECT,
                ),
                make("geometry.meshlet.clusters", clusters_size, readable),
            ) else {
                return;
            };
            views.insert(
                view.id,
                ViewBuffers {
                    params,
                    stats,
                    draws,
                    clusters,
                    capacity,
                },
            );
        }
        let buffers = &views[&view.id];
        // A larger buffer from an earlier frame keeps its own region size.
        let capacity = buffers.capacity;
        let (params, stats) = (buffers.params, buffers.stats);
        graph.import_buffer(VIS_CLUSTERS, buffers.clusters, AccessScope::SHADER_READ);
        graph.import_buffer(MESHLET_DRAWS, buffers.draws, AccessScope::SHADER_READ);
        drop(views);
        graph.create_texture(
            VIS_IDS,
            GraphTextureDesc::new(width, height, Format::R32Uint),
        );

        let (cull, cull_layout, fetch_layout, raster) =
            (gpu.cull, gpu.cull_layout, gpu.fetch_layout, gpu.raster);
        let (view_layout, scene_group) = (ctx.view_layout, ctx.scene_group);
        let item_count = self.item_count;
        let mips = TextureDesc::full_mip_count(view.width, view.height) as u32;
        let (hzb_width, hzb_height) = (view.width, view.height);
        graph.add_pass(
            "geometry.meshlet_cull",
            InsertionPoint::PreDepth,
            PassKind::Compute { async_ok: true },
            move |pass| {
                let clusters = pass
                    .buffer(VIS_CLUSTERS)
                    .map(|b| pass.write_buffer(b, BufferWrite::Storage));
                let draws = pass
                    .buffer(MESHLET_DRAWS)
                    .map(|b| pass.write_buffer(b, BufferWrite::Storage));
                let previous = hzb.map(|h| pass.read_texture(h.previous, TextureRead::Sampled));
                pass.side_effect();
                Box::new(move |ctx| {
                    let (Some(clusters), Some(draws), Some(view_buffer)) = (
                        clusters.and_then(|b| ctx.buffer(b)),
                        draws.and_then(|b| ctx.buffer(b)),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    let hzb_texture = previous.and_then(|t| ctx.texture(t));
                    let hzb_valid = previous.is_some_and(|t| ctx.resources.history_valid(t))
                        && hzb_texture.is_some();
                    let mut bytes = Vec::with_capacity(32);
                    for word in [item_count, capacity, u32::from(hzb_valid), mips] {
                        bytes.extend(word.to_le_bytes());
                    }
                    for value in [0.0, hzb_width as f32, hzb_height as f32, 0.0f32] {
                        bytes.extend(value.to_le_bytes());
                    }
                    ctx.encoder.update_buffer(params, 0, &bytes);
                    let args: Vec<u8> = (0..MESHLET_GROUPS)
                        .flat_map(|g| [CORNERS, 0, 0, g * capacity])
                        .flat_map(u32::to_le_bytes)
                        .collect();
                    ctx.encoder.update_buffer(draws, 0, &args);
                    ctx.encoder.clear_buffer(stats, 0, None);
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new("geometry.meshlet_cull"));
                    ctx.encoder.set_pipeline(cull);
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "geometry.view",
                            view_layout,
                            vec![BindingResource::buffer(view_buffer)],
                        ),
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    ctx.encoder.bind_transient(
                        2,
                        &BindGroupDesc::sequential(
                            "geometry.meshlet_cull",
                            cull_layout,
                            vec![
                                BindingResource::buffer(params),
                                BindingResource::buffer(items),
                                BindingResource::buffer(table),
                                BindingResource::buffer(clusters),
                                BindingResource::buffer(draws),
                                BindingResource::buffer(stats),
                                BindingResource::Texture(hzb_texture.unwrap_or(dummy_hzb)),
                            ],
                        ),
                    );
                    ctx.encoder.dispatch(item_count.div_ceil(64), 1, 1);
                    ctx.encoder.end_compute_pass();
                })
            },
        );

        let meshes = ctx.scene.meshes();
        let mesh_buffers = [
            meshes.static_vertices(),
            meshes.skinned_vertices(),
            meshes.indices(),
        ];
        graph.add_pass(
            "geometry.meshlet_raster",
            InsertionPoint::VisibilityBuffer,
            PassKind::Raster,
            move |pass| {
                if let Some(ids) = pass.texture(VIS_IDS) {
                    pass.color_target(0, ids, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                }
                if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                    pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                }
                let clusters = pass
                    .buffer(VIS_CLUSTERS)
                    .map(|b| pass.read_buffer(b, BufferRead::Storage));
                let draws = pass
                    .buffer(MESHLET_DRAWS)
                    .map(|b| pass.read_buffer(b, BufferRead::Indirect));
                Box::new(move |ctx| {
                    let (Some(clusters), Some(draws), Some(view)) = (
                        clusters.and_then(|b| ctx.buffer(b)),
                        draws.and_then(|b| ctx.buffer(b)),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    for (group, pipeline) in raster.into_iter().enumerate() {
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.encoder.bind_transient(
                            0,
                            &BindGroupDesc::sequential(
                                "geometry.view",
                                view_layout,
                                vec![BindingResource::buffer(view)],
                            ),
                        );
                        ctx.encoder.set_bind_group(1, scene_group);
                        ctx.encoder.bind_transient(
                            2,
                            &BindGroupDesc::sequential(
                                "geometry.meshlet_fetch",
                                fetch_layout,
                                vec![
                                    BindingResource::buffer(clusters),
                                    BindingResource::buffer(mesh_buffers[0]),
                                    BindingResource::buffer(mesh_buffers[1]),
                                    BindingResource::buffer(mesh_buffers[2]),
                                ],
                            ),
                        );
                        ctx.encoder.draw_indirect(draws, group as u64 * 16);
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_renderer::test_scene::uv_sphere;

    #[test]
    fn built_meshlets_cover_the_mesh_within_the_limits() {
        let mesh = uv_sphere(1.0, 16, 32);
        let triangles = mesh.indices.len() / 3;
        let (out, meshlets) = build_meshlets(mesh.clone());
        assert_eq!(out.indices.len(), mesh.indices.len());
        let mut covered = 0;
        for (k, m) in meshlets.iter().enumerate() {
            assert_eq!(m.first_index, covered * 3, "meshlet {k} follows the last");
            assert!(m.triangles >= 1 && m.triangles <= MESHLET_MAX_TRIANGLES);
            let run = &out.indices[m.first_index as usize..][..m.triangles as usize * 3];
            let mut vertices: Vec<u32> = run.to_vec();
            vertices.sort_unstable();
            vertices.dedup();
            assert!(vertices.len() <= MESHLET_MAX_VERTICES);
            for &v in run {
                let [x, y, z] = out.positions[v as usize];
                let d = (Vec3::new(x, y, z) - m.center).length();
                assert!(
                    d <= m.radius + 1e-5,
                    "vertex {v} outside meshlet {k}'s sphere"
                );
            }
            covered += m.triangles;
        }
        assert_eq!(covered as usize, triangles);
        assert!(meshlets.len() > 4);
    }

    #[test]
    fn order_by_meshlets_refuses_groups_that_are_not_the_mesh() {
        let mesh = MeshData::cube(0.5);
        let tris: Vec<[u32; 3]> = mesh.indices.as_chunks::<3>().0.to_vec();
        assert!(order_by_meshlets(mesh.clone(), &[tris[1..].to_vec()]).is_err());
        let mut twice = tris.clone();
        twice[0] = twice[1];
        assert!(order_by_meshlets(mesh.clone(), &[twice]).is_err());
        let (_, bounds) =
            order_by_meshlets(mesh, &[tris[..6].to_vec(), tris[6..].to_vec()]).unwrap();
        assert_eq!(bounds.len(), 2);
        assert_eq!(bounds[1].first_index, 18);
    }

    #[test]
    fn a_flat_meshlet_is_cone_culled_from_behind_only() {
        // Two triangles in z = 0 facing +z.
        let mesh = MeshData::new(
            vec![
                [-1.0, -1.0, 0.0],
                [1.0, -1.0, 0.0],
                [1.0, 1.0, 0.0],
                [-1.0, 1.0, 0.0],
            ],
            vec![0, 1, 2, 0, 2, 3],
        );
        let (_, meshlets) = build_meshlets(mesh);
        let m = meshlets[0];
        assert!((m.cone_axis - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-6);
        assert!(m.cone_cutoff.abs() < 1e-6);
        let identity = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let all = [[0.0, 0.0, 0.0, 1.0]; 6];
        let view = |z: f32| MeshletView {
            planes: all,
            camera: Some(Vec3::new(0.0, 0.0, z)),
        };
        // From far behind, the sphere's radius no longer reaches the plane of the faces.
        assert_eq!(
            meshlet_test(&view(-5.0), &identity, false, &m).0,
            MeshletVerdict::Cone
        );
        assert_eq!(
            meshlet_test(&view(5.0), &identity, false, &m).0,
            MeshletVerdict::Visible
        );
        assert_eq!(
            meshlet_test(&view(-5.0), &identity, true, &m).0,
            MeshletVerdict::Visible
        );
        // A mirror flips which side is the back.
        let mirror = [-1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0];
        assert_eq!(
            meshlet_test(&view(5.0), &mirror, false, &m).0,
            MeshletVerdict::Cone
        );
        assert_eq!(
            meshlet_test(
                &MeshletView {
                    planes: all,
                    camera: None
                },
                &identity,
                false,
                &m
            )
            .0,
            MeshletVerdict::Visible
        );
    }
}
