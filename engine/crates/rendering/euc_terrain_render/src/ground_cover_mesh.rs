//! Ground cover drawn as meshes (TERR-22): flowers, pebbles, stones and leaf litter scattered by
//! the same integer scatter as the tufts and drawn through the Foliage domain.
//!
//! A ground-cover type whose draw entry has the shape [`GroundCoverShape::Mesh`] is one of the
//! feature's [`GroundCoverMesh`]es, given to [`crate::GroundCoverFeature::with_meshes`]. Each mesh
//! type is a *class* (at most [`MAX_GROUND_COVER_MESHES`]). After a chunk is scattered, the
//! compaction pass ([`GROUND_COVER_COMPACT_PASS`], [`COMPACT_WGSL`]) sorts its instances of
//! mesh types by class into the slot's list and writes one `draw_indirect` a class and slot: the
//! mesh's index count and first index, the class's count and its first entry in the list. The
//! mesh stage ([`ground_cover_mesh_stage`]) reads the instance through the list and the vertex
//! through the pooled indices (vertex pulling: no vertex buffer), so one pipeline a material
//! draws every mesh.
//!
//! What grows is unchanged: the compaction only reads the scatter's instances, and the order
//! of a class's list is the GPU's, used for drawing only.

use euc_materials::FoliageStage;
use euc_rhi::{BindGroupLayoutDesc, BindingType, PrimitiveTopology, ShaderStages};
use euc_terrain::TerrainError;

use crate::ground_cover::{storage_layout, GroundCoverTypeDraw, STAGE_WGSL};

/// The Foliage-domain stage that draws mesh ground cover.
pub const GROUND_COVER_MESH_STAGE: &str = "ground_cover_mesh";
/// The compaction pass, run in the scatter's submission (part of the `foliage.scatter` budget).
pub const GROUND_COVER_COMPACT_PASS: &str = "foliage.ground_cover_compact";
/// Meshes a feature holds, and mesh types it draws.
pub const MAX_GROUND_COVER_MESHES: usize = 16;
/// Vertices of one mesh.
pub const MAX_GROUND_COVER_MESH_VERTICES: usize = 4096;
/// Indices of one mesh (4,096 triangles).
pub const MAX_GROUND_COVER_MESH_INDICES: usize = 12288;

/// Classes a slot has `draw_indirect` arguments for.
pub(crate) const MESH_CLASSES: u32 = MAX_GROUND_COVER_MESHES as u32;
/// Types the mesh table maps to a class; a type at or past this is never a mesh.
pub(crate) const MESH_TABLE_TYPES: usize = 256;
/// The mesh table: a word a type (its class, or [`NO_CLASS`]), then four a class (first index,
/// index count, 0, 0).
pub(crate) const MESH_TABLE_WORDS: usize = MESH_TABLE_TYPES + MESH_CLASSES as usize * 4;
pub(crate) const NO_CLASS: u32 = u32::MAX;
/// Floats a pooled vertex: `[x, y, z, u]`, `[nx, ny, nz, v]`, `[r, g, b, a]`.
pub(crate) const VERTEX_FLOATS: usize = 12;

/// How a ground-cover type is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroundCoverShape {
    /// TERR-09's tuft of three blades, made in the vertex shader.
    #[default]
    Tuft,
    /// The feature's mesh of this index ([`crate::GroundCoverFeature::with_meshes`]).
    Mesh(u16),
}

/// One level of detail of a ground-cover mesh, in the type's space at scale 1: y up, the
/// ground at y 0, turned about the y axis by each instance's yaw. A triangle list. A cooked
/// `euc_geometry_format::FallbackMesh` gives its positions, normals, uvs and indices field for
/// field.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroundCoverMesh {
    pub positions: Vec<[f32; 3]>,
    /// Empty (straight up), or one a vertex.
    pub normals: Vec<[f32; 3]>,
    /// Empty (0, 0), or one a vertex: what a Foliage material reads as `s.uv`.
    pub uv0: Vec<[f32; 2]>,
    /// Empty (white), or one a linear colour and alpha a vertex: multiplied into the plant's
    /// colour, which a Foliage material reads as `material.vertex_color`.
    pub colours: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

impl GroundCoverMesh {
    /// Checks the arrays' lengths, the index range, whole triangles, the size limits and that
    /// every number is finite.
    pub fn validate(&self) -> Result<(), TerrainError> {
        let bad = |what: &'static str| Err(TerrainError::BadFoliage(what));
        let n = self.positions.len();
        if n == 0 || self.indices.is_empty() {
            return bad("a ground-cover mesh has no triangles");
        }
        if n > MAX_GROUND_COVER_MESH_VERTICES {
            return bad("a ground-cover mesh has more than 4096 vertices");
        }
        if self.indices.len() > MAX_GROUND_COVER_MESH_INDICES {
            return bad("a ground-cover mesh has more than 12288 indices");
        }
        if !self.indices.len().is_multiple_of(3) {
            return bad("a ground-cover mesh's indices are not whole triangles");
        }
        if self.indices.iter().any(|i| *i as usize >= n) {
            return bad("a ground-cover mesh's index is past its vertices");
        }
        let per_vertex = |len: usize| len == 0 || len == n;
        if !per_vertex(self.normals.len())
            || !per_vertex(self.uv0.len())
            || !per_vertex(self.colours.len())
        {
            return bad("a ground-cover mesh's normals, uvs or colours are not one a vertex");
        }
        let finite = self.positions.iter().flatten().all(|v| v.is_finite())
            && self.normals.iter().flatten().all(|v| v.is_finite())
            && self.uv0.iter().flatten().all(|v| v.is_finite())
            && self.colours.iter().flatten().all(|v| v.is_finite());
        if !finite {
            return bad("a ground-cover mesh has a number that is not finite");
        }
        Ok(())
    }

    /// The highest point, in metres above the ground at scale 1 (at least 1 mm).
    pub(crate) fn top_m(&self) -> f32 {
        self.positions.iter().map(|p| p[1]).fold(0.001, f32::max)
    }

    /// The furthest point from the y axis, in metres at scale 1.
    pub(crate) fn radius_m(&self) -> f32 {
        self.positions
            .iter()
            .map(|p| p[0].hypot(p[2]))
            .fold(0.0, f32::max)
    }
}

/// A feature's meshes pooled into one vertex array and one index array.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MeshPool {
    /// [`VERTEX_FLOATS`] a vertex.
    pub vertices: Vec<f32>,
    /// Indices into the whole pool.
    pub indices: Vec<u32>,
    /// Per mesh: its first index and index count.
    pub ranges: Vec<(u32, u32)>,
    pub tops: Vec<f32>,
    pub radii: Vec<f32>,
}

impl MeshPool {
    pub(crate) fn new(meshes: &[GroundCoverMesh]) -> Result<MeshPool, TerrainError> {
        if meshes.len() > MAX_GROUND_COVER_MESHES {
            return Err(TerrainError::BadFoliage("more than 16 ground-cover meshes"));
        }
        let mut pool = MeshPool::default();
        for mesh in meshes {
            mesh.validate()?;
            let base = (pool.vertices.len() / VERTEX_FLOATS) as u32;
            for (k, p) in mesh.positions.iter().enumerate() {
                let n = mesh.normals.get(k).copied().unwrap_or([0.0, 1.0, 0.0]);
                let uv = mesh.uv0.get(k).copied().unwrap_or([0.0, 0.0]);
                let c = mesh.colours.get(k).copied().unwrap_or([1.0; 4]);
                pool.vertices
                    .extend([p[0], p[1], p[2], uv[0], n[0], n[1], n[2], uv[1]]);
                pool.vertices.extend(c);
            }
            pool.ranges
                .push((pool.indices.len() as u32, mesh.indices.len() as u32));
            pool.indices.extend(mesh.indices.iter().map(|i| base + i));
            pool.tops.push(mesh.top_m());
            pool.radii.push(mesh.radius_m());
        }
        Ok(pool)
    }
}

/// The mesh types of `draw` in type order: `(type index, mesh index)`, one a class. Refuses a
/// shape naming a mesh past `meshes`, a mesh type at or past type 256 and more than 16 mesh
/// types.
pub(crate) fn mesh_classes(
    draw: &[Option<GroundCoverTypeDraw>],
    meshes: usize,
) -> Result<Vec<(u16, u16)>, TerrainError> {
    let mut classes = Vec::new();
    for (k, d) in draw.iter().enumerate() {
        let Some(GroundCoverShape::Mesh(mesh)) = d.map(|d| d.shape) else {
            continue;
        };
        if usize::from(mesh) >= meshes {
            return Err(TerrainError::BadFoliage(
                "a ground-cover type names a mesh the feature was not given",
            ));
        }
        if k >= MESH_TABLE_TYPES {
            return Err(TerrainError::BadFoliage(
                "a ground-cover mesh type's index is 256 or more",
            ));
        }
        classes.push((k as u16, mesh));
    }
    if classes.len() > MAX_GROUND_COVER_MESHES {
        return Err(TerrainError::BadFoliage(
            "more than 16 ground-cover mesh types",
        ));
    }
    Ok(classes)
}

/// The mesh table's words for `classes` over `pool` ([`MESH_TABLE_WORDS`]).
pub(crate) fn mesh_table_words(classes: &[(u16, u16)], pool: &MeshPool) -> Vec<u32> {
    let mut words = vec![NO_CLASS; MESH_TABLE_TYPES];
    words.resize(MESH_TABLE_WORDS, 0);
    for (class, &(ty, mesh)) in classes.iter().enumerate() {
        words[usize::from(ty)] = class as u32;
        let (first, count) = pool.ranges[usize::from(mesh)];
        let at = MESH_TABLE_TYPES + class * 4;
        words[at] = first;
        words[at + 1] = count;
    }
    words
}

/// The compaction's layout: the mesh table, the frame's jobs, the scatter's `draw_indirect`
/// arguments and instances, then the lists and the mesh draws' arguments (written).
pub(crate) fn compact_layout_desc() -> BindGroupLayoutDesc {
    let read = BindingType::STORAGE_READ;
    storage_layout(
        GROUND_COVER_COMPACT_PASS,
        ShaderStages::COMPUTE,
        &[
            read,
            read,
            read,
            read,
            BindingType::STORAGE_RW,
            BindingType::STORAGE_RW,
        ],
    )
}

/// The compaction pass: [`COMPACT_WGSL`] with its constants in front.
pub fn compact_wgsl() -> String {
    format!(
        "const CLASSES: u32 = {MESH_CLASSES}u;\nconst TABLE_TYPES: u32 = {MESH_TABLE_TYPES}u;\nconst NO_CLASS: u32 = {NO_CLASS}u;\n{COMPACT_WGSL}"
    )
}

/// One workgroup a scattered chunk: count the slot's mesh instances by class in workgroup
/// memory, write each class's `draw_indirect` arguments, then the list (instance indices
/// grouped by class). Integers only, no uniforms.
pub const COMPACT_WGSL: &str = r#"
struct Job {
    a: vec4<u32>,
    b: vec4<u32>,
};
@group(0) @binding(0) var<storage, read> mesh_table: array<u32>;
@group(0) @binding(1) var<storage, read> jobs: array<Job>;
@group(0) @binding(2) var<storage, read> args: array<u32>;
@group(0) @binding(3) var<storage, read> instances: array<vec4<u32>>;
@group(0) @binding(4) var<storage, read_write> list: array<u32>;
@group(0) @binding(5) var<storage, read_write> mesh_args: array<u32>;

var<workgroup> counts: array<atomic<u32>, CLASSES>;
var<workgroup> cursors: array<atomic<u32>, CLASSES>;

fn class_of(kind: u32) -> u32 {
    if (kind >= TABLE_TYPES) {
        return NO_CLASS;
    }
    return mesh_table[kind];
}

@compute @workgroup_size(256)
fn cs_compact(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) lid: u32) {
    let job = jobs[wg.y];
    let slot = job.a.w;
    let capacity = job.b.w;
    let base = slot * capacity;
    let count = min(args[slot * 4u + 1u], capacity);
    if (lid < CLASSES) {
        atomicStore(&counts[lid], 0u);
    }
    workgroupBarrier();
    for (var i = lid; i < count; i = i + 256u) {
        let c = class_of(instances[base + i].z & 0xffffu);
        if (c < CLASSES) {
            atomicAdd(&counts[c], 1u);
        }
    }
    workgroupBarrier();
    if (lid < CLASSES) {
        var offset = 0u;
        for (var k = 0u; k < lid; k = k + 1u) {
            offset = offset + atomicLoad(&counts[k]);
        }
        atomicStore(&cursors[lid], offset);
        let at = (slot * CLASSES + lid) * 4u;
        mesh_args[at] = mesh_table[TABLE_TYPES + lid * 4u + 1u];
        mesh_args[at + 1u] = atomicLoad(&counts[lid]);
        mesh_args[at + 2u] = mesh_table[TABLE_TYPES + lid * 4u];
        mesh_args[at + 3u] = base + offset;
    }
    workgroupBarrier();
    for (var i = lid; i < count; i = i + 256u) {
        let c = class_of(instances[base + i].z & 0xffffu);
        if (c < CLASSES) {
            let at = atomicAdd(&cursors[c], 1u);
            list[base + at] = base + i;
        }
    }
}
"#;

/// Group 1 of the mesh stage: the tuft stage's four bindings (instances, chunk origins, type
/// table, draw uniform), then the slots' lists and the pooled vertices and indices.
pub(crate) fn mesh_data_layout_desc() -> BindGroupLayoutDesc {
    let read = BindingType::STORAGE_READ;
    storage_layout(
        "ground_cover.mesh",
        ShaderStages::VERTEX,
        &[
            read,
            read,
            read,
            BindingType::UniformBuffer,
            read,
            read,
            read,
        ],
    )
}

/// The Foliage-domain stage the feature registers when it has mesh types: one instance of a
/// class's list a mesh, its vertices pulled from the pool by `vertex_index` (the draw's first
/// vertex is the mesh's first index), one `draw_indirect` a class and chunk. A cook with no
/// device gives it to `PsoCook::add_foliage_stage`.
pub fn ground_cover_mesh_stage() -> FoliageStage {
    FoliageStage {
        name: GROUND_COVER_MESH_STAGE.into(),
        wgsl: mesh_stage_wgsl(),
        vertex_entry: "vs_ground_cover_mesh".into(),
        shadow_vertex_entry: Some("vs_ground_cover_mesh_shadow".into()),
        layout: mesh_data_layout_desc(),
        inputs_layout: crate::ground_cover::inputs_layout_desc(),
        topology: PrimitiveTopology::TriangleList,
        vertex_buffers: Vec::new(),
    }
}

/// The mesh stage's WGSL: the tuft stage's draw uniform, wind, sway and hidden vertex (taken
/// from its text, so the two cannot drift), the mesh stage's bindings and its vertex entries.
pub(crate) fn mesh_stage_wgsl() -> String {
    let uniform = &STAGE_WGSL[..STAGE_WGSL.find("@group(1)").expect("the tuft stage")];
    let common = &STAGE_WGSL[STAGE_WGSL.find("const GC_TAU").expect("the tuft stage")
        ..STAGE_WGSL
            .find("// One vertex of a tuft")
            .expect("the tuft stage")];
    format!("{uniform}{MESH_BINDINGS_WGSL}{common}{MESH_VERTEX_WGSL}")
}

const MESH_BINDINGS_WGSL: &str = r#"@group(1) @binding(0) var<storage, read> gc_instances: array<vec4<u32>>;
@group(1) @binding(1) var<storage, read> gc_origins: array<vec4<f32>>;
@group(1) @binding(2) var<storage, read> gc_types: array<vec4<f32>>;
@group(1) @binding(3) var<uniform> u_gc: GcDraw;
@group(1) @binding(4) var<storage, read> gc_list: array<u32>;
@group(1) @binding(5) var<storage, read> gc_mesh_vertices: array<vec4<f32>>;
@group(1) @binding(6) var<storage, read> gc_mesh_indices: array<u32>;
@group(2) @binding(0) var gc_wind_tex: texture_3d<f32>;
@group(2) @binding(1) var<storage, read> gc_push: array<u32>;

"#;

/// The mesh vertex. Every uniform and the wind volume's size are read before the first branch
/// (GEOM-27).
pub(crate) const MESH_VERTEX_WGSL: &str = r#"// One vertex of a mesh: list entry `instance`, pooled index `vertex`. A type's row 0 is
// [0, top, stiffness, cull]. In shadow views an instance past its type's shadow reach is hidden.
fn gm_vertex(vertex: u32, instance: u32, shadow: bool) -> FoliageVarying {
    // Uniforms and the volume's size first, before any branch (GEOM-27).
    let g = u_gc;
    let view_proj = u_view.view_proj;
    let prev_view_proj = u_view.prev_view_proj;
    let time = u_view.params.z;
    let wind_size = textureDimensions(gc_wind_tex);

    let capacity = max(bitcast<u32>(g.info.y), 1u);
    let at = gc_list[instance];
    let slot = at / capacity;
    let p = gc_instances[at];
    let kind = p.z & 0xffffu;
    let t0 = gc_types[kind * GC_TYPE_ROWS];
    let t1 = gc_types[kind * GC_TYPE_ROWS + 1u];
    let t2 = gc_types[kind * GC_TYPE_ROWS + 2u];
    let t3 = gc_types[kind * GC_TYPE_ROWS + 3u];
    let corner = gc_origins[slot].xyz;
    let index = gc_mesh_indices[vertex];
    let v0 = gc_mesh_vertices[index * 3u];
    let v1 = gc_mesh_vertices[index * 3u + 1u];
    let v2 = gc_mesh_vertices[index * 3u + 2u];
    let base = vec3<f32>(
        corner.x + f32(p.x & 0xffffu) / 1024.0,
        corner.y + f32(bitcast<i32>(p.y)) / 1024.0,
        corner.z + f32(p.x >> 16u) / 1024.0,
    );
    let distance = length((base - g.eye.xyz).xz);
    let cull = t0.w;
    let threshold = f32(p.w & 0xffffu) / 65536.0;
    if (!(cull > 0.0) || !(distance < cull) || !(t0.y > 0.0)) {
        return gc_hidden();
    }
    if (shadow && !(distance < t3.x)) {
        return gc_hidden();
    }
    let fade = clamp((distance / cull - 0.6) / 0.4, 0.0, 1.0);
    if (threshold < fade) {
        return gc_hidden();
    }
    let scale = mix(t1.w, t2.w, f32(p.z >> 24u) / 255.0) * (1.0 - 0.5 * fade);
    let yaw = f32((p.z >> 16u) & 255u) / 256.0 * GC_TAU;
    let c = cos(yaw);
    let s = sin(yaw);
    let local = v0.xyz * scale;
    let turned = vec3<f32>(c * local.x - s * local.z, local.y, s * local.x + c * local.z);
    let n = vec3<f32>(c * v1.x - s * v1.z, v1.y, s * v1.x + c * v1.z);
    let top = t0.y * scale;
    let wind = gc_wind(g, wind_size, base + vec3<f32>(0.0, top * 0.5, 0.0));
    let phase = f32((p.w >> 16u) & 255u) / 256.0;
    // The interaction field lays the mesh over about its base, as it does a tuft (TERR-10).
    let push = gc_push_at(g, base) * t3.y;
    let pushed = min(length(push), 1.0);
    let away = push / max(length(push), 1e-6);
    let lay = pushed * 1.4;
    let sway = gc_sway(wind.xyz, wind.w, t0.z, time, phase) * (1.0 - pushed);
    let h = clamp(turned.y / top, 0.0, 1.0);
    let bend = sway * h * h * top + away * sin(lay) * turned.y;
    let rise = turned.y / sqrt(1.0 + dot(sway, sway) * h * h) * cos(lay);
    let world = base + vec3<f32>(turned.x + bend.x, rise, turned.z + bend.y);

    var out: FoliageVarying;
    out.clip = view_proj * vec4<f32>(world, 1.0);
    out.cur_clip = out.clip;
    out.prev_clip = prev_view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    out.uv = vec2<f32>(v0.w, v1.w);
    out.normal = select(vec3<f32>(0.0, 1.0, 0.0), normalize(n), dot(n, n) > 1e-12);
    let tint = 0.85 + 0.3 * f32((p.w >> 8u) & 255u) / 255.0;
    out.color = vec4<f32>(v2.xyz * mix(t1.xyz, t2.xyz, h) * tint, v2.w);
    return out;
}

@vertex
fn vs_ground_cover_mesh(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> FoliageVarying {
    return gm_vertex(vertex, instance, false);
}

@vertex
fn vs_ground_cover_mesh_shadow(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> FoliageVarying {
    return gm_vertex(vertex, instance, true);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use euc_terrain::{FoliageTier, FoliageType};

    /// A 0.2 m pyramid on a 0.3 m square.
    pub(crate) fn pyramid() -> GroundCoverMesh {
        GroundCoverMesh {
            positions: vec![
                [-0.15, 0.0, -0.15],
                [0.15, 0.0, -0.15],
                [0.15, 0.0, 0.15],
                [-0.15, 0.0, 0.15],
                [0.0, 0.2, 0.0],
            ],
            indices: vec![0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4],
            ..GroundCoverMesh::default()
        }
    }

    #[test]
    fn a_ground_cover_mesh_is_checked() {
        assert!(pyramid().validate().is_ok());
        type Change = fn(&mut GroundCoverMesh);
        let cases: [(Change, &str); 8] = [
            (|m| m.indices.clear(), "no triangles"),
            (
                |m| {
                    m.indices.pop();
                },
                "whole triangles",
            ),
            (|m| m.indices[0] = 5, "past its vertices"),
            (|m| m.normals = vec![[0.0, 1.0, 0.0]], "one a vertex"),
            (|m| m.colours = vec![[1.0; 4]; 4], "one a vertex"),
            (|m| m.positions[1][0] = f32::NAN, "not finite"),
            (
                |m| m.positions = vec![[0.0; 3]; MAX_GROUND_COVER_MESH_VERTICES + 1],
                "4096 vertices",
            ),
            (
                |m| m.indices = vec![0; MAX_GROUND_COVER_MESH_INDICES + 3],
                "12288 indices",
            ),
        ];
        for (change, want) in cases {
            let mut bad = pyramid();
            change(&mut bad);
            match bad.validate() {
                Err(TerrainError::BadFoliage(message)) => {
                    assert!(message.contains(want), "{message}: wanted {want}")
                }
                other => panic!("{other:?}: wanted {want}"),
            }
        }
        let m = pyramid();
        assert_eq!((m.top_m(), m.radius_m()), (0.2, 0.15f32.hypot(0.15)));
    }

    #[test]
    fn meshes_pool_with_defaults_and_absolute_indices() {
        let mut second = pyramid();
        second.colours = vec![[1.0, 0.0, 0.0, 1.0]; 5];
        let pool = MeshPool::new(&[pyramid(), second]).unwrap();
        assert_eq!(pool.vertices.len(), 10 * VERTEX_FLOATS);
        assert_eq!(pool.ranges, [(0, 12), (12, 12)]);
        assert_eq!(pool.indices[12..15], [5, 6, 9]);
        // Defaults: straight up, uv 0, white; then the second mesh's red.
        assert_eq!(
            pool.vertices[..VERTEX_FLOATS],
            [-0.15, 0.0, -0.15, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]
        );
        assert_eq!(
            pool.vertices[5 * VERTEX_FLOATS + 8..6 * VERTEX_FLOATS],
            [1.0, 0.0, 0.0, 1.0]
        );
        assert!(MeshPool::new(&vec![pyramid(); 17]).is_err());
    }

    #[test]
    fn mesh_types_have_a_class_and_the_table_maps_them() {
        let ty = FoliageType::new(0, "stone", FoliageTier::GroundCover, 0.25);
        let tuft = Some(GroundCoverTypeDraw::new(&ty));
        let draw = vec![
            tuft,
            Some(GroundCoverTypeDraw::mesh(&ty, 1)),
            None,
            Some(GroundCoverTypeDraw::mesh(&ty, 0)),
        ];
        let classes = mesh_classes(&draw, 2).unwrap();
        assert_eq!(classes, [(1, 1), (3, 0)]);
        assert!(mesh_classes(&draw, 1).is_err());
        let pool = MeshPool::new(&[pyramid(), pyramid()]).unwrap();
        let words = mesh_table_words(&classes, &pool);
        assert_eq!(words.len(), MESH_TABLE_WORDS);
        assert_eq!(words[..4], [NO_CLASS, 0, NO_CLASS, 1]);
        assert!(words[4..MESH_TABLE_TYPES].iter().all(|w| *w == NO_CLASS));
        // Class 0 is type 1's mesh 1; class 1 is type 3's mesh 0.
        assert_eq!(
            words[MESH_TABLE_TYPES..MESH_TABLE_TYPES + 8],
            [12, 12, 0, 0, 0, 12, 0, 0]
        );
        let many = vec![Some(GroundCoverTypeDraw::mesh(&ty, 0)); 17];
        assert!(mesh_classes(&many, 1).is_err());
    }

    #[test]
    fn the_compaction_and_mesh_shaders_meet_their_layouts() {
        let c = compact_wgsl();
        assert!(c.contains("const CLASSES: u32 = 16u;") && c.contains("fn cs_compact("));
        assert!(!c.contains("f32") && !c.contains("var<uniform>"));
        assert_eq!(compact_layout_desc().entries.len(), 6);
        let m = mesh_stage_wgsl();
        for want in [
            "struct GcDraw",
            "fn gc_wind(",
            "fn gc_sway(",
            "fn gc_hidden(",
            "fn vs_ground_cover_mesh(",
            "fn vs_ground_cover_mesh_shadow(",
        ] {
            assert!(m.contains(want), "{want}");
        }
        // Nothing of the tuft's own vertex or bindings.
        assert!(!m.contains("fn gc_vertex(") && !m.contains("fn vs_ground_cover("));
        assert_eq!(m.matches("@group(1)").count(), 7);
        assert_eq!(mesh_data_layout_desc().entries.len(), 7);
    }

    #[test]
    fn the_mesh_stage_reads_its_uniforms_before_branching() {
        let body = &MESH_VERTEX_WGSL[MESH_VERTEX_WGSL.find("fn gm_vertex(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let first_branch = ["if (", "return ", "select("]
            .iter()
            .filter_map(|k| body.find(k))
            .min()
            .unwrap();
        for read in ["u_gc", "u_view", "textureDimensions("] {
            let last = body.rfind(read).expect(read);
            assert!(last < first_branch, "{read} is read after a branch");
        }
        let stage = ground_cover_mesh_stage();
        assert_eq!(stage.name, GROUND_COVER_MESH_STAGE);
        let mut cook = euc_materials::PsoCook::new(euc_materials::MaterialSettings::default());
        cook.add_foliage_stage(stage).unwrap();
        let labels: Vec<String> = cook
            .manifest()
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.label)
            .collect();
        assert_eq!(
            labels,
            [
                "materials.fallback.foliage.ground_cover_mesh",
                "materials.fallback.foliage_shadow.ground_cover_mesh"
            ]
        );
    }
}
