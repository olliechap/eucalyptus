//! Meshlet culling into the visibility buffer (GEOM-02).
//!
//! A geometry registered with [`Meshlets`] has its finest LOD split into meshlets: runs of at
//! most [`MESHLET_MAX_TRIANGLES`] consecutive triangles of its index range, each with a
//! bounding sphere and a normal cone. [`order_by_meshlets`] and [`build_meshlets`] put a mesh's
//! indices in that order; the asset pipeline's cooked meshlets (APIPE-07) map onto
//! [`MeshletBounds`] field for field once their triangles are written in meshlet order.
//!
//! Per main view, [`crate::CullingFeature`] tests every meshlet of every such instance against
//! the frustum, its normal cone and last frame's HZB, and writes a [`VisCluster`] record for
//! each survivor into the view's shared record space ([`crate::visbuffer`]), which the id raster
//! draws into `vis.ids` as REND-06's material binning reads them. Materials an id raster does not
//! draw (translucent ones, and ones a feature still raster-draws) are skipped. Meshes without
//! meshlets, and skinned meshes (whose meshlet bounds would not follow the pose), keep the
//! instance path. Under the `visbuffer` pipeline the two culls pick each meshlet instance's LOD
//! the same way: this cull draws it at LOD 0 and the instance cull past it, so each instance is
//! drawn once (GEOM-13, GEOM-19); under `deferred` they still draw into the G-buffer from the
//! instance lists, and the meshlet ids are drawn at `VisibilityBuffer`. Both apply the
//! instance's draw distance range. The work is one entry per instance and the dispatch is rows
//! of workgroups ([`meshlet_dispatch`]), so any count fits (GEOM-17).
//! [`meshlet_test`] is the CPU twin of the GPU test. The id raster needs indirect draws with a
//! first instance (`indirect_first_instance`); without it no meshlet is culled or drawn.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_math::Vec3;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{SCENE_WGSL, VIEW_WGSL};
use euc_renderer::vis::{VertexSource, VisCluster, VIS_CLUSTER_TRIANGLES};
use euc_renderer::{
    BufferWrite, BuildContext, GeometryId, HistoryTexture, InsertionPoint, MeshData, PassKind,
    PrepareContext, RenderError, RenderGraph, TextureRead, View, ViewId, ViewKind, VIS_CLUSTERS,
};
use euc_rhi::{
    BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    Buffer, BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, Device, PipelineDesc,
    PipelineHandle, ShaderStages, Texture, TextureDesc,
};

use crate::culling::{BAND_WGSL, OCCLUSION_WGSL, PICK_LOD_WGSL};
use crate::instancing::CULL_TABLE_WGSL;
use crate::visbuffer::{initial_draws, VisReader, ID_RASTER_WGSL, VIS_DRAWS, VIS_GROUPS};

/// Most triangles in one meshlet, as the asset pipeline cooks them.
pub const MESHLET_MAX_TRIANGLES: u32 = 124;
/// Most distinct vertices in one meshlet.
pub const MESHLET_MAX_VERTICES: usize = 64;
/// Bytes of one meshlet on the GPU: centre and radius, cone axis and cutoff, first index and
/// triangle count.
pub const MESHLET_STRIDE: u64 = 48;
/// Draw groups of the id raster: one-sided, one-sided mirrored, two-sided.
pub const MESHLET_GROUPS: u32 = VIS_GROUPS;
/// The graph buffer with the id raster's indirect draws ([`crate::visbuffer::VIS_DRAWS`]),
/// which the meshlet cull shares with the instance cull.
pub const MESHLET_DRAWS: &str = VIS_DRAWS;
/// Invocations in one workgroup of the meshlet cull.
pub const MESHLET_WORKGROUP: u32 = 64;
/// Workgroups one dispatch dimension may hold: WebGPU's
/// `maxComputeWorkgroupsPerDimension`, which every adapter allows.
pub const MAX_WORKGROUPS_PER_DIMENSION: u32 = 65_535;
/// Bytes of one instance's entry in the work items: `[slot, first meshlet, the mesh's first
/// index, its base vertex]` and `[first work item, meshlets, 0, 0]`.
pub const MESHLET_ENTRY_STRIDE: u64 = 32;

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

/// The workgroups the meshlet cull dispatches for `work_items` (instance, meshlet) tests: one
/// row of at most `max_per_dimension` workgroups, and as many rows as that takes, so a count
/// past `max_per_dimension × 64` still fits one dispatch (GEOM-17). Invocation
/// `(y × x_groups + x) × 64 + local` tests work item that number.
pub fn meshlet_dispatch(work_items: u32, max_per_dimension: u32) -> [u32; 3] {
    let groups = work_items.div_ceil(MESHLET_WORKGROUP);
    if groups == 0 {
        return [0, 1, 1];
    }
    let x = groups.min(max_per_dimension.max(1));
    [x, groups.div_ceil(x), 1]
}

/// The CPU twin of the GPU's lookup: which instance entry and which of its meshlets work item
/// `work` tests, given each entry's first work item (`firsts`, ascending, the first 0) and the
/// total. `None` past the last.
pub fn meshlet_work_item(firsts: &[u32], total: u32, work: u32) -> Option<(usize, u32)> {
    if work >= total || firsts.is_empty() {
        return None;
    }
    // The last entry whose first work item is at most `work`, as the shader's binary search.
    let (mut lo, mut hi) = (0usize, firsts.len());
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if firsts[mid] <= work {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some((lo, work - firsts[lo]))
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
        fade: 0,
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

/// The GPU test's bindings: one invocation per (instance, meshlet) work item, found from one
/// entry per instance. It follows the view and scene preludes; the shared occlusion test, the
/// id raster filter and [`MESHLET_CULL_WGSL`] follow it.
pub(crate) const MESHLET_HEADER_WGSL: &str = r#"
struct CullParams {
    items: u32,
    capacity: u32,
    flags: u32,
    hzb_mips: u32,
    threshold_px: f32,
    // Unread since POST-18: the occlusion test maps NDC with `u_view`'s render sizes.
    hzb_width: f32,
    hzb_height: f32,
    // Instance entries in `items`.
    instances: u32,
    // The impostor cross-fade band in metres (GEOM-26), with `FLAG_IMPOSTOR_HANDOFF`.
    fade_band: f32,
};
@group(2) @binding(0) var<uniform> params: CullParams;
// Two per instance: [slot, first meshlet, the mesh's first index, its base vertex] and
// [first work item, meshlets, 0, 0], in ascending first work item.
@group(2) @binding(1) var<storage, read> items: array<vec4<u32>>;
@group(2) @binding(2) var<storage, read> meshlets: array<vec4<u32>>;
@group(2) @binding(3) var<storage, read_write> clusters: array<vec4<u32>>;
// The shared draws (`crate::visbuffer::VIS_DRAWS`): [384, records, 0, first record] per group.
@group(2) @binding(4) var<storage, read_write> draws: array<atomic<u32>>;
// Tested, frustum culled, cone culled, occlusion culled, visible.
@group(2) @binding(5) var<storage, read_write> stats: array<atomic<u32>>;
@group(2) @binding(6) var hzb: texture_2d<f32>;
// Per slot, with `FLAG_CULL_DATA`, the cull table as the instance cull reads it
// (`crate::instancing::CULL_TABLE_WGSL`): a texture, so this cull stays within WebGPU's 8
// storage buffers a stage (GEOM-28).
@group(2) @binding(7) var cull_table: texture_2d<u32>;

const FLAG_HZB: u32 = 1u;
// Per-instance cull data is bound.
const FLAG_CULL_DATA: u32 = 2u;
// The instance cull draws a meshlet instance's records when it picks a LOD past 0
// (`visbuffer`; GEOM-19), so this cull keeps only the instances it picks at LOD 0.
const FLAG_LOD_HANDOFF: u32 = 4u;
// The instance cull hands instances past their impostor distance (the cull data's fourth
// value) to the impostor path (GEOM-24), so this cull leaves them out.
const FLAG_IMPOSTOR_HANDOFF: u32 = 8u;
const INSTANCE_HIDDEN: u32 = 2u;
"#;

/// The meshlet cull's WGSL.
fn meshlet_cull_source() -> String {
    format!(
        "{VIEW_WGSL}{SCENE_WGSL}{MESHLET_HEADER_WGSL}{CULL_TABLE_WGSL}{BAND_WGSL}{OCCLUSION_WGSL}{PICK_LOD_WGSL}{ID_RASTER_WGSL}{MESHLET_CULL_WGSL}"
    )
}

pub(crate) const MESHLET_CULL_WGSL: &str = r#"
@compute @workgroup_size(64)
fn meshlet_cull(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
) {
    // Rows of workgroups (`crate::meshlet_dispatch`), so the count may pass one dimension.
    let w = (wg.y * groups.x + wg.x) * 64u + local;
    // Read before any lane returns (GEOM-27: no uniform load in a branch no lane may take).
    let band = params.fade_band;
    if (w >= params.items || params.instances == 0u) {
        return;
    }
    // The last entry whose first work item is at most `w` (`crate::meshlet_work_item`).
    var lo = 0u;
    var hi = params.instances;
    while (hi - lo > 1u) {
        let mid = (lo + hi) / 2u;
        if (items[mid * 2u + 1u].x <= w) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let head = items[lo * 2u];
    let meshlet = head.y + (w - items[lo * 2u + 1u].x);
    let slot = head.x;
    let info = instance_info(slot);
    // Materials an id raster does not draw stay with their features.
    if ((info.z & INSTANCE_HIDDEN) != 0u || !id_raster_draws(info.y)) {
        return;
    }
    // The instance's own culling, as the instance cull applies it (GEOM-19): its draw distance
    // range in perspective views (meshlets cull in main views only) and its LOD bias.
    var threshold = params.threshold_px;
    // The impostor's share while the instance is in its cross-fade band (GEOM-26).
    var fade = 0u;
    if ((params.flags & FLAG_CULL_DATA) != 0u) {
        let data = cull_data(slot);
        if (u_view.camera_pos.w > 0.0) {
            let distance = length(instance_sphere(slot).xyz - u_view.camera_pos.xyz);
            if (distance < data.y || (data.z > 0.0 && distance >= data.z)) {
                return;
            }
            // Past its impostor distance the instance cull hands the instance over; inside the
            // band both draw it, its records carrying the share, as the instance cull's do.
            if ((params.flags & FLAG_IMPOSTOR_HANDOFF) != 0u && data.w > 0.0 && distance >= data.w) {
                fade = band_share(distance - data.w, band, slot);
                if (fade == 0u) {
                    return;
                }
            }
        }
        threshold = threshold * exp2(data.x);
    }
    if ((params.flags & FLAG_LOD_HANDOFF) != 0u && pick_lod(instance_sphere(slot).xyz, instance_sphere(slot).w, info.x, threshold) != 0u) {
        return;
    }
    atomicAdd(&stats[0], 1u);
    let m0 = bitcast<vec4<f32>>(meshlets[meshlet * 3u]);
    let m1 = bitcast<vec4<f32>>(meshlets[meshlet * 3u + 1u]);
    let m2 = meshlets[meshlet * 3u + 2u];
    let m = instance_transform(slot);
    let r0 = m.r0;
    let r1 = m.r1;
    let r2 = m.r2;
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
    let group = vis_group(slot, info.y);
    let k = atomicAdd(&draws[group * 4u + 1u], 1u);
    if (k >= params.capacity) {
        return;
    }
    // LOD 0, static vertices, and the share of a fading instance (`VisCluster::fade`).
    clusters[group * params.capacity + k] = vec4<u32>(slot, head.z + m2.x, head.w, (m2.y & 0xffu) | (fade << 12u));
}
"#;

/// One main view's meshlet counts from the last frame that culled it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeshletStats {
    /// Meshlets of instances that are not hidden and that an id raster draws.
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
    /// The view's records per draw group (one-sided, mirrored, two-sided), in the order the GPU
    /// wrote them. Record `k` of group `g` is cluster `g * capacity + k` of `vis.clusters`.
    /// Under the `visbuffer` pipeline these are every record of the view
    /// ([`crate::VisFrame::groups`]), the instance cull's among them; under `deferred` only
    /// the meshlets' are.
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

/// Bytes of the meshlet cull's `CullParams` uniform.
const PARAMS_BYTES: u64 = 48;

/// What the meshlet cull takes from the instance cull for one view: its cull data (GEOM-19) and
/// the record space.
#[derive(Clone, Copy)]
pub(crate) struct MeshletCull {
    /// The error threshold in pixels (`geo.error_threshold_px`).
    pub(crate) threshold_px: f32,
    /// The per-instance cull data ([`crate::InstanceCulling`]), when any instance has some.
    pub(crate) data: Option<Texture>,
    /// A texture to bind without cull data.
    pub(crate) dummy_data: Texture,
    /// The instance cull draws meshlet instances it picks past LOD 0 (`visbuffer`).
    pub(crate) lod_handoff: bool,
    /// The instance cull hands instances past their impostor distance to the impostor path.
    pub(crate) impostors: bool,
    /// The cross-fade band past the impostor distance, in metres (GEOM-26).
    pub(crate) fade_band: f32,
    /// Records each group of [`VIS_CLUSTERS`] has room for.
    pub(crate) capacity: u32,
    /// This pass is the first to write the records this frame, so it sets the draws up.
    pub(crate) first: bool,
}

#[derive(Clone, Copy)]
struct ViewBuffers {
    params: Buffer,
    stats: Buffer,
}

/// A shared handle to read meshlet results after a frame
/// ([`crate::CullingFeature::meshlet_reader`]).
#[derive(Clone, Default)]
pub struct MeshletReader {
    views: Arc<Mutex<HashMap<ViewId, ViewBuffers>>>,
    records: VisReader,
}

impl MeshletReader {
    /// Reads `view`'s counters and records back, waiting for the GPU. For tests and tools.
    pub fn read(&self, device: &Device, view: ViewId) -> Option<MeshletFrame> {
        let buffers = *self
            .views
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&view)?;
        let bytes = device.read_buffer(buffers.stats, 0, 32).ok()?;
        let s: Vec<u32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        let records = self.records.read(device, view)?;
        Some(MeshletFrame {
            stats: MeshletStats {
                tested: s[0],
                frustum_culled: s[1],
                cone_culled: s[2],
                occlusion_culled: s[3],
                visible: s[4],
            },
            groups: records.groups,
            capacity: records.capacity,
        })
    }
}

struct MeshletGpu {
    cull: PipelineHandle,
    cull_layout: BindGroupLayout,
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
    /// Bumped whenever the GPU table is written again.
    table_epoch: u64,
    /// Each registered geometry's first meshlet and count in the GPU table.
    ranges: BTreeMap<GeometryId, (u32, u32)>,
    /// One entry per instance that culls by meshlet ([`MESHLET_ENTRY_STRIDE`]).
    items: Grown,
    /// Entries in `items`.
    instance_count: u32,
    /// (instance, meshlet) tests: the sum of the entries' meshlets.
    item_count: u32,
    /// Instances whose entry did not fit the items binding, or whose tests would pass `u32`:
    /// they stay on the instance path.
    left_out: u32,
    /// Workgroups per dispatch dimension ([`MAX_WORKGROUPS_PER_DIMENSION`]; lowered by tests).
    dispatch_limit: u32,
    /// Bytes the items buffer may hold, below the device's binding and buffer limits (tests).
    items_limit: Option<u64>,
    /// One bit per scene slot: set when the slot's meshlets are work items.
    slots: Grown,
    /// What the items were built from: the scene's draw revision, the mesh pool's geometry
    /// revision and the table epoch.
    built: Option<(u64, u64, u64)>,
    /// Times the items were built.
    item_scans: u64,
    views: HashMap<ViewId, ViewBuffers>,
    reader: MeshletReader,
}

impl MeshletPath {
    pub(crate) fn new(meshlets: Meshlets, records: VisReader) -> Self {
        Self {
            meshlets,
            gpu: None,
            table: Grown::default(),
            table_epoch: 0,
            ranges: BTreeMap::new(),
            items: Grown::default(),
            instance_count: 0,
            item_count: 0,
            left_out: 0,
            dispatch_limit: MAX_WORKGROUPS_PER_DIMENSION,
            items_limit: None,
            slots: Grown::default(),
            built: None,
            item_scans: 0,
            views: HashMap::new(),
            reader: MeshletReader {
                views: Arc::default(),
                records,
            },
        }
    }

    pub(crate) fn reader(&self) -> MeshletReader {
        self.reader.clone()
    }

    /// This frame's work items: one per meshlet of every instance that culls by meshlet.
    pub(crate) fn item_count(&self) -> u32 {
        self.item_count
    }

    pub(crate) fn item_scans(&self) -> u64 {
        self.item_scans
    }

    /// Instances left on the instance path because their entry did not fit.
    pub(crate) fn left_out(&self) -> u32 {
        self.left_out
    }

    /// Lowers the workgroups per dispatch dimension and the items buffer's bytes, so tests
    /// reach both bounds with a small scene.
    pub(crate) fn set_limits(&mut self, workgroups_per_dimension: u32, item_bytes: Option<u64>) {
        self.dispatch_limit = workgroups_per_dimension.clamp(1, MAX_WORKGROUPS_PER_DIMENSION);
        self.items_limit = item_bytes;
        self.built = None;
    }

    /// The slot bits of the instances that cull by meshlet, when any do.
    pub(crate) fn slot_bits(&self) -> Option<Buffer> {
        (self.item_count > 0)
            .then(|| self.slots.0.map(|(b, _)| b))
            .flatten()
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
            BindingType::TEXTURE_2D_UINT,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, ShaderStages::COMPUTE, ty))
        .collect();
        let cull_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "geometry.meshlet_cull",
            entries,
        ))?;
        let source = meshlet_cull_source();
        let cull = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: "geometry.meshlet_cull".to_string(),
                shader: ctx.shaders.stage(&source, "meshlet_cull"),
                layouts: vec![ctx.view_layout, ctx.scene.layout(), cull_layout],
                push_constant_bytes: 0,
            }),
        )?;
        self.gpu = Some(MeshletGpu { cull, cull_layout });
        Ok(())
    }

    /// Uploads the meshlet table when it changed, and the work items and slot bits when the
    /// table or the scene's slots or geometries did: one entry per static instance whose
    /// geometry has meshlets that fit its finest LOD, as many as the items binding holds
    /// (GEOM-17). The rest stay on the instance path.
    pub(crate) fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        if self.gpu.is_none() {
            self.item_count = 0;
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
                self.table_epoch += 1;
                table.dirty = false;
            }
        }
        let scene = &*ctx.scene;
        let key = (
            scene.draw_revision(),
            scene.meshes().geometry_revision(),
            self.table_epoch,
        );
        if self.built == Some(key) {
            return Ok(());
        }
        self.built = Some(key);
        self.item_scans += 1;
        self.item_count = 0;
        self.instance_count = 0;
        self.left_out = 0;
        let caps = device.caps();
        let max_entries = self
            .items_limit
            .unwrap_or(u64::MAX)
            .min(caps.max_storage_buffer_binding_size)
            .min(caps.max_buffer_size)
            / MESHLET_ENTRY_STRIDE;
        let mut work = 0u32;
        let mut words: Vec<u32> = Vec::new();
        let mut bits = vec![0u32; (scene.capacity() as usize).div_ceil(32).max(4)];
        let table = self.meshlets.lock();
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
            let fits = table.by_geometry.get(&geometry).is_some_and(|m| {
                m.iter()
                    .all(|m| m.first_index + 3 * m.triangles <= range.index_count)
            });
            if !fits {
                continue;
            }
            // Past the binding, or past what one dispatch can number, the instance keeps the
            // instance path, which draws it at its LOD.
            let entries = (words.len() / 8) as u64;
            let Some(next) = work
                .checked_add(count)
                .filter(|n| *n <= u32::MAX - MESHLET_WORKGROUP)
                .filter(|_| entries < max_entries)
            else {
                self.left_out += 1;
                continue;
            };
            words.extend([slot, first, range.first_index, range.base_vertex as u32]);
            words.extend([work, count, 0, 0]);
            work = next;
            bits[slot as usize / 32] |= 1 << (slot % 32);
        }
        drop(table);
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        if let Some(buffer) =
            self.items
                .ensure(device, "geometry.meshlet.items", bytes.len() as u64, usage)
            && !bytes.is_empty()
        {
            device.write_buffer(buffer, 0, &bytes)?;
            self.instance_count = (words.len() / 8) as u32;
            self.item_count = work;
        }
        let bits: Vec<u8> = bits.iter().flat_map(|w| w.to_le_bytes()).collect();
        if let Some(buffer) =
            self.slots
                .ensure(device, "geometry.meshlet.slots", bits.len() as u64, usage)
        {
            device.write_buffer(buffer, 0, &bits)?;
        }
        Ok(())
    }

    /// Frees the meshlet table, items and slot buffers and every view's buffers (REND-55).
    pub(crate) fn destroy(&mut self, device: &Device) {
        let views: Vec<ViewId> = self.views.keys().copied().collect();
        for view in views {
            self.forget_view(device, view);
        }
        for grown in [&mut self.table, &mut self.items, &mut self.slots] {
            if let Some((buffer, _)) = grown.0.take() {
                device.destroy_buffer(buffer);
            }
        }
    }

    /// Frees a gone view's parameters and stats (REND-46). Its records are the culling
    /// feature's [`VisReader`], which frees them.
    pub(crate) fn forget_view(&mut self, device: &Device, view: ViewId) {
        self.reader
            .views
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&view);
        if let Some(buffers) = self.views.remove(&view) {
            device.destroy_buffer(buffers.params);
            device.destroy_buffer(buffers.stats);
        }
    }

    fn view_buffers(&mut self, device: &Device, view: ViewId) -> Option<ViewBuffers> {
        if let Some(buffers) = self.views.get(&view) {
            return Some(*buffers);
        }
        let params = device
            .create_buffer(&BufferDesc::new(
                "geometry.meshlet.params",
                PARAMS_BYTES,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))
            .ok()?;
        let stats = device
            .create_buffer(&BufferDesc::new(
                "geometry.meshlet.stats",
                32,
                BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST,
            ))
            .ok()?;
        let buffers = ViewBuffers { params, stats };
        self.views.insert(view, buffers);
        self.reader
            .views
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(view, buffers);
        Some(buffers)
    }

    /// Main views: the meshlet cull at `PreDepth` against last frame's HZB (or the stand-in
    /// bound without one), into [`VIS_CLUSTERS`] and [`VIS_DRAWS`], which the caller made with
    /// room for `instance.capacity` records per group.
    pub(crate) fn build(
        &mut self,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
        (hzb, dummy_hzb): (Option<HistoryTexture>, Texture),
        instance: MeshletCull,
    ) {
        let (capacity, first) = (instance.capacity, instance.first);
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
        let (cull, cull_layout) = (gpu.cull, gpu.cull_layout);
        let Some(ViewBuffers { params, stats }) = self.view_buffers(ctx.device, view.id) else {
            return;
        };
        let (view_layout, scene_group) = (ctx.view_layout, ctx.scene_group);
        let (item_count, instance_count) = (self.item_count, self.instance_count);
        let dispatch = meshlet_dispatch(item_count, self.dispatch_limit);
        // The HZB's mips: it covers the view's allocation (POST-18).
        let [alloc_w, alloc_h] = view.alloc_size().map(|n| n.max(1));
        let mips =
            TextureDesc::full_mip_count(alloc_w.max(view.width), alloc_h.max(view.height)) as u32;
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
                    .buffer(VIS_DRAWS)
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
                    let cull_data = instance.data;
                    let flags = u32::from(hzb_valid)
                        | if cull_data.is_some() { 2 } else { 0 }
                        | if instance.lod_handoff { 4 } else { 0 }
                        | if instance.impostors { 8 } else { 0 };
                    let mut bytes = Vec::with_capacity(PARAMS_BYTES as usize);
                    for word in [item_count, capacity, flags, mips] {
                        bytes.extend(word.to_le_bytes());
                    }
                    for value in [instance.threshold_px, hzb_width as f32, hzb_height as f32] {
                        bytes.extend(value.to_le_bytes());
                    }
                    bytes.extend(instance_count.to_le_bytes());
                    bytes.extend(instance.fade_band.to_le_bytes());
                    bytes.resize(PARAMS_BYTES as usize, 0);
                    ctx.encoder.update_buffer(params, 0, &bytes);
                    if first {
                        ctx.encoder
                            .update_buffer(draws, 0, &initial_draws(capacity));
                    }
                    ctx.encoder.clear_buffer(stats, 0, None);
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new("geometry.meshlet_cull"));
                    ctx.encoder.set_pipeline(cull);
                    ctx.bind_sequential(
                        0,
                        "geometry.view",
                        view_layout,
                        [BindingResource::buffer(view_buffer)],
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    ctx.bind_sequential(
                        2,
                        "geometry.meshlet_cull",
                        cull_layout,
                        [
                            BindingResource::buffer(params),
                            BindingResource::buffer(items),
                            BindingResource::buffer(table),
                            BindingResource::buffer(clusters),
                            BindingResource::buffer(draws),
                            BindingResource::buffer(stats),
                            BindingResource::Texture(hzb_texture.unwrap_or(dummy_hzb)),
                            BindingResource::Texture(cull_data.unwrap_or(instance.dummy_data)),
                        ],
                    );
                    let [x, y, z] = dispatch;
                    ctx.encoder.dispatch(x, y, z);
                    ctx.encoder.end_compute_pass();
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
    fn the_meshlet_cull_binds_within_webgpus_eight_storage_buffers() {
        // The scene's three (REND-48) and its own five, the cull table being a texture
        // (GEOM-28).
        let storage = meshlet_cull_source().matches("var<storage").count() as u32;
        assert_eq!(storage, euc_renderer::SCENE_STORAGE_BUFFERS + 5);
        assert!(storage <= 8);
    }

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
    fn work_past_one_dispatch_row_is_numbered_once_each() {
        // GEOM-17's example: 2,100 instances of a 2,000-meshlet mesh, past 65,535 × 64.
        let (instances, per) = (2_100u32, 2_000u32);
        let total = instances * per;
        assert!(total > MAX_WORKGROUPS_PER_DIMENSION * MESHLET_WORKGROUP);
        let [x, y, z] = meshlet_dispatch(total, MAX_WORKGROUPS_PER_DIMENSION);
        assert!(x <= MAX_WORKGROUPS_PER_DIMENSION && y <= MAX_WORKGROUPS_PER_DIMENSION);
        assert_eq!((y, z), (2, 1));
        assert!(x as u64 * y as u64 * MESHLET_WORKGROUP as u64 >= total as u64);
        // The rows cover every work item, and the invocations past the total test none.
        assert!(((x * (y - 1)) as u64) * (MESHLET_WORKGROUP as u64) < total as u64);
        assert_eq!(meshlet_dispatch(0, 8), [0, 1, 1]);
        assert_eq!(meshlet_dispatch(64, 8), [1, 1, 1]);
        assert_eq!(meshlet_dispatch(65, 1), [1, 2, 1]);
        assert_eq!(meshlet_dispatch(64 * 9, 4), [4, 3, 1]);
        // Each work item names one instance and meshlet, in order, across the rows.
        let firsts: Vec<u32> = (0..instances).map(|i| i * per).collect();
        let row = x * MESHLET_WORKGROUP;
        for w in [
            0,
            1,
            per - 1,
            per,
            row - 1,
            row,
            row + 1,
            total - per,
            total - 1,
        ] {
            assert_eq!(
                meshlet_work_item(&firsts, total, w),
                Some(((w / per) as usize, w % per)),
                "work item {w}"
            );
        }
        assert_eq!(meshlet_work_item(&firsts, total, total), None);
        // Uneven runs.
        let firsts = [0, 3, 3, 10];
        let expect = [(0, 0), (0, 1), (0, 2), (2, 0), (2, 6), (3, 0), (3, 4)];
        for (w, want) in [0, 1, 2, 3, 9, 10, 14].into_iter().zip(expect) {
            assert_eq!(
                meshlet_work_item(&firsts, 15, w),
                Some(want),
                "work item {w}"
            );
        }
        // The entries the items binding holds at WebGPU's 128 MiB.
        assert_eq!((128u64 << 20) / MESHLET_ENTRY_STRIDE, 4_194_304);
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
