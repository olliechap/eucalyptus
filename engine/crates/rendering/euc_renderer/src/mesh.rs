//! Mesh storage: one vertex buffer per vertex layout and one index buffer, carved up by a
//! first-fit suballocator, plus the geometry table that groups meshes into discrete LODs.
//! The vertex and index pools are also storage buffers, so the visibility buffer's fetch
//! ([`crate::shaders::VIS_FETCH_WGSL`]) reads them.
//!
//! Static vertices are 60 bytes (position, normal, uv, tangent, the second UV set, then the
//! vertex colour as four unorm bytes). Skinned
//! vertices are 80 bytes (position, normal, uv, four `u16` joint indices and four `f32` weights,
//! the second UV set, then the tangent, which skins with the normal; REND-05). Indices are `u32`. Buffers grow by doubling with a GPU copy, so mesh handles stay valid.
//!
//! A tangent is `xyz` plus the bitangent sign in `w`, glTF's convention: the bitangent is
//! `cross(normal, tangent) * w` and points where V decreases. A mesh without tangents stores
//! zero, and material shaders then build a tangent frame from screen derivatives.

use euc_math::Vec3;
use euc_rhi::{Buffer, BufferDesc, BufferUsage, Device};

use crate::RenderError;

/// Most discrete LODs one geometry can have.
pub const MAX_LODS: usize = 4;
/// Bytes per static vertex: position, normal and uv (`f32`), the tangent (`f32x4`), the second
/// UV set (`f32x2`), then the vertex colour (`unorm8x4`).
pub const STATIC_STRIDE: u64 = 60;
/// Byte offset of the tangent in a static vertex.
pub const STATIC_TANGENT_OFFSET: u64 = 32;
/// Byte offset of the second UV set in a static vertex.
pub const STATIC_UV1_OFFSET: u64 = 48;
/// Byte offset of the vertex colour (`unorm8x4`, linear RGB and ambient occlusion in alpha) in
/// a static vertex.
pub const STATIC_COLOR_OFFSET: u64 = 56;
/// Bytes per skinned vertex.
pub const SKINNED_STRIDE: u64 = 80;
/// Byte offset of the second UV set in a skinned vertex.
pub const SKINNED_UV1_OFFSET: u64 = 56;
/// Byte offset of the tangent in a skinned vertex.
pub const SKINNED_TANGENT_OFFSET: u64 = 64;
/// Bytes per geometry table entry: `[lod_count, skinned, 0, 0]`, four
/// `[index_count, first_index, base_vertex, 0]`, four LOD errors in metres, and the local
/// bounding sphere `[x, y, z, radius]`.
pub const GEOMETRY_STRIDE: u64 = 112;

const INITIAL_VERTICES: u32 = 1 << 16;
const INITIAL_INDICES: u32 = 1 << 18;
const INITIAL_GEOMETRIES: u32 = 256;

/// Plain mesh data to upload. Normals are computed when empty; uvs default to zero; a mesh is
/// skinned when `joints` is not empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshData {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// The second UV set, such as glTF's `TEXCOORD_1` for baked occlusion. Empty stores a copy
    /// of `uvs`, so a material reading set 1 on a mesh without one reads set 0.
    pub uv1: Vec<[f32; 2]>,
    /// Per-vertex tangents (`xyz`, bitangent sign in `w`) for normal maps, such as the asset
    /// pipeline's imported or generated ones. Empty stores zero: shaders fall back to a frame
    /// from screen derivatives. Skinned vertices skin the tangent with the normal.
    pub tangents: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
    /// Up to four joint indices per vertex, into the instance's joint palette.
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
    /// Per-vertex colours for static meshes, linear RGBA from 0 to 1, stored as four unorm
    /// bytes. Empty is white. The standard materials multiply RGB into the base colour, and
    /// alpha into the material occlusion, which darkens only ambient (sky and GI) light: write
    /// a bake from [`crate::bake::ambient_occlusion`] into it. Skinned meshes take none. Every
    /// surface material gets the multiply, so a material graph that also wires the vertex
    /// colour into its base colour gets it twice.
    pub colors: Vec<[f32; 4]>,
    /// Ranges of `indices`, one per material: a glTF mesh's primitives. Empty is one part, the
    /// whole mesh. [`MeshPool::upload_parts`] makes a geometry of each for
    /// [`crate::GpuScene::spawn_parts`], and characters draw each with its own material. A
    /// plain [`MeshPool::upload`] draws them all as one.
    pub submeshes: Vec<std::ops::Range<u32>>,
}

impl MeshData {
    pub fn new(positions: Vec<[f32; 3]>, indices: Vec<u32>) -> Self {
        Self {
            positions,
            indices,
            ..Self::default()
        }
    }

    /// An axis-aligned box centred on the origin with flat normals: a neutral test fixture.
    pub fn cube(half: f32) -> Self {
        let mut mesh = Self::default();
        let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            ([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]),
            ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        ];
        for (n, u, v) in faces {
            let base = mesh.positions.len() as u32;
            for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let p = [0, 1, 2].map(|i| (n[i] + u[i] * su + v[i] * sv) * half);
                mesh.positions.push(p);
                mesh.normals.push(n);
                mesh.uvs.push([(su + 1.0) * 0.5, (sv + 1.0) * 0.5]);
                // U runs along `u`. V runs along `v`, which is `cross(n, u)`, so the bitangent
                // (where V decreases) is `cross(n, u) * -1`.
                mesh.tangents.push([u[0], u[1], u[2], -1.0]);
            }
            // Counter-clockwise seen from outside: u × v = n for every face above.
            mesh.indices
                .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        mesh
    }

    /// A flat rectangle in the XZ plane, centred on the origin and facing +Y, `half_x` by
    /// `half_z` either side, with UVs from 0 to 1 (U along +X, V along +Z) and tangents: a
    /// ground tile, a card or a billboard leaf to rotate into place.
    pub fn plane(half_x: f32, half_z: f32) -> Self {
        let mut mesh = Self::default();
        for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            mesh.positions.push([su * half_x, 0.0, sv * half_z]);
            mesh.normals.push([0.0, 1.0, 0.0]);
            mesh.uvs.push([(su + 1.0) * 0.5, (sv + 1.0) * 0.5]);
            // V runs along +Z, which is `cross(+Y, +X) * -1`, so the bitangent sign is +1.
            mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
        }
        // Counter-clockwise seen from above.
        mesh.indices.extend([0, 2, 1, 0, 3, 2]);
        mesh
    }

    /// The index ranges of its parts: [`Self::submeshes`], or the whole mesh when empty.
    pub fn parts(&self) -> Vec<std::ops::Range<u32>> {
        if self.submeshes.is_empty() {
            std::iter::once(0..self.indices.len() as u32).collect()
        } else {
            self.submeshes.clone()
        }
    }

    /// Each part as a mesh of its own, holding only the vertices its triangles use (in their
    /// first-use order), without submeshes.
    pub fn split_parts(&self) -> Vec<MeshData> {
        fn take<T: Copy>(v: &[T], keep: &[u32]) -> Vec<T> {
            if v.is_empty() {
                Vec::new()
            } else {
                keep.iter().map(|&i| v[i as usize]).collect()
            }
        }
        self.parts()
            .into_iter()
            .map(|part| {
                let mut map = std::collections::HashMap::new();
                let mut keep = Vec::new();
                let indices = self.indices[part.start as usize..part.end as usize]
                    .iter()
                    .map(|&i| {
                        *map.entry(i).or_insert_with(|| {
                            keep.push(i);
                            keep.len() as u32 - 1
                        })
                    })
                    .collect();
                MeshData {
                    positions: take(&self.positions, &keep),
                    normals: take(&self.normals, &keep),
                    uvs: take(&self.uvs, &keep),
                    uv1: take(&self.uv1, &keep),
                    tangents: take(&self.tangents, &keep),
                    indices,
                    joints: take(&self.joints, &keep),
                    weights: take(&self.weights, &keep),
                    colors: take(&self.colors, &keep),
                    submeshes: Vec::new(),
                }
            })
            .collect()
    }

    pub fn is_skinned(&self) -> bool {
        !self.joints.is_empty()
    }

    /// Checks lengths and index ranges.
    pub fn validate(&self) -> Result<(), RenderError> {
        let n = self.positions.len();
        let bad = |what: &str| Err(RenderError::BadMesh(what.to_string()));
        if n == 0 || self.indices.is_empty() {
            return bad("a mesh needs vertices and indices");
        }
        if !self.indices.len().is_multiple_of(3) {
            return bad("index count is not a multiple of 3");
        }
        for part in &self.submeshes {
            if part.start >= part.end
                || part.end as usize > self.indices.len()
                || !part.start.is_multiple_of(3)
                || !part.end.is_multiple_of(3)
            {
                return bad("a submesh is not a non-empty range of whole triangles in the indices");
            }
        }
        if !self.normals.is_empty() && self.normals.len() != n {
            return bad("normal count differs from position count");
        }
        if !self.uvs.is_empty() && self.uvs.len() != n {
            return bad("uv count differs from position count");
        }
        if !self.tangents.is_empty() && self.tangents.len() != n {
            return bad("tangent count differs from position count");
        }
        if self.tangents.iter().flatten().any(|v| !v.is_finite()) {
            return bad("a tangent is not finite");
        }
        if !self.colors.is_empty() && self.colors.len() != n {
            return bad("colour count differs from position count");
        }
        if self.colors.iter().flatten().any(|v| !v.is_finite()) {
            return bad("a colour is not finite");
        }
        if self.is_skinned() && !self.colors.is_empty() {
            return bad("vertex colours are for static meshes; a skinned mesh takes none");
        }
        if self.is_skinned() && (self.joints.len() != n || self.weights.len() != n) {
            return bad("joint or weight count differs from position count");
        }
        if self.indices.iter().any(|&i| i as usize >= n) {
            return bad("an index points past the last vertex");
        }
        if self.positions.iter().flatten().any(|v| !v.is_finite()) {
            return bad("a position is not finite");
        }
        Ok(())
    }

    /// Bounding sphere `(centre, radius)` around the AABB of the positions.
    pub fn bounding_sphere(&self) -> (Vec3, f32) {
        let mut min = [f32::MAX; 3];
        let mut max = [f32::MIN; 3];
        for p in &self.positions {
            for i in 0..3 {
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
            }
        }
        if self.positions.is_empty() {
            return (Vec3::ZERO, 0.0);
        }
        let center = Vec3::new(
            (min[0] + max[0]) * 0.5,
            (min[1] + max[1]) * 0.5,
            (min[2] + max[2]) * 0.5,
        );
        let radius = self
            .positions
            .iter()
            .map(|p| (Vec3::new(p[0], p[1], p[2]) - center).length())
            .fold(0.0, f32::max);
        (center, radius)
    }

    /// Area-weighted vertex normals.
    pub fn computed_normals(&self) -> Vec<[f32; 3]> {
        let mut normals = vec![Vec3::ZERO; self.positions.len()];
        let v = |i: u32| {
            let p = self.positions[i as usize];
            Vec3::new(p[0], p[1], p[2])
        };
        for tri in self.indices.as_chunks::<3>().0 {
            let n = (v(tri[1]) - v(tri[0])).cross(v(tri[2]) - v(tri[0]));
            for &i in tri {
                normals[i as usize] += n;
            }
        }
        normals
            .into_iter()
            .map(|n| {
                let n = n.normalize_or_zero();
                [n.x, n.y, n.z]
            })
            .collect()
    }

    fn vertex_bytes(&self) -> Vec<u8> {
        let normals = if self.normals.is_empty() {
            self.computed_normals()
        } else {
            self.normals.clone()
        };
        let stride = if self.is_skinned() {
            SKINNED_STRIDE
        } else {
            STATIC_STRIDE
        };
        let mut out = Vec::with_capacity(self.positions.len() * stride as usize);
        for (i, p) in self.positions.iter().enumerate() {
            let uv = self.uvs.get(i).copied().unwrap_or([0.0; 2]);
            for f in p.iter().chain(&normals[i]).chain(&uv) {
                out.extend(f.to_le_bytes());
            }
            if !self.is_skinned() {
                let tangent = self.tangents.get(i).copied().unwrap_or([0.0; 4]);
                for f in tangent {
                    out.extend(f.to_le_bytes());
                }
            }
            if self.is_skinned() {
                for j in self.joints[i] {
                    out.extend(j.to_le_bytes());
                }
                for w in self.weights[i] {
                    out.extend(w.to_le_bytes());
                }
            }
            let uv1 = self.uv1.get(i).copied().unwrap_or(uv);
            for f in uv1 {
                out.extend(f.to_le_bytes());
            }
            if !self.is_skinned() {
                let color = self.colors.get(i).copied().unwrap_or([1.0; 4]);
                out.extend(color.map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8));
            }
            if self.is_skinned() {
                let tangent = self.tangents.get(i).copied().unwrap_or([0.0; 4]);
                for f in tangent {
                    out.extend(f.to_le_bytes());
                }
            }
        }
        out
    }
}

/// First-fit range allocator over `0..capacity` with coalescing frees.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RangeAllocator {
    capacity: u32,
    /// Free ranges `(start, len)`, sorted by start, never adjacent.
    free: Vec<(u32, u32)>,
}

impl RangeAllocator {
    pub fn new(capacity: u32) -> Self {
        Self {
            capacity,
            free: if capacity > 0 {
                vec![(0, capacity)]
            } else {
                Vec::new()
            },
        }
    }

    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    /// Units not allocated.
    pub fn free_units(&self) -> u32 {
        self.free.iter().map(|r| r.1).sum()
    }

    /// The first free range that fits `len`, or `None`.
    pub fn alloc(&mut self, len: u32) -> Option<u32> {
        if len == 0 {
            return Some(0);
        }
        let i = self.free.iter().position(|r| r.1 >= len)?;
        let (start, size) = self.free[i];
        if size == len {
            self.free.remove(i);
        } else {
            self.free[i] = (start + len, size - len);
        }
        Some(start)
    }

    /// Returns a range, merging it with free neighbours.
    pub fn free(&mut self, start: u32, len: u32) {
        if len == 0 {
            return;
        }
        let i = self.free.partition_point(|r| r.0 < start);
        self.free.insert(i, (start, len));
        if i + 1 < self.free.len() && self.free[i].0 + self.free[i].1 == self.free[i + 1].0 {
            self.free[i].1 += self.free[i + 1].1;
            self.free.remove(i + 1);
        }
        if i > 0 && self.free[i - 1].0 + self.free[i - 1].1 == self.free[i].0 {
            self.free[i - 1].1 += self.free[i].1;
            self.free.remove(i);
        }
    }

    /// Adds `capacity..new_capacity` to the free list.
    pub fn grow(&mut self, new_capacity: u32) {
        if new_capacity > self.capacity {
            let old = self.capacity;
            self.capacity = new_capacity;
            self.free(old, new_capacity - old);
        }
    }
}

/// A mesh in the pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MeshHandle {
    index: u32,
    generation: u32,
}

/// Where a mesh's indices and vertices sit in the pool's buffers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeshRange {
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
    pub skinned: bool,
}

/// A geometry: one to [`MAX_LODS`] meshes, finest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GeometryId(pub u32);

#[derive(Clone, Debug)]
struct MeshEntry {
    generation: u32,
    range: Option<MeshRange>,
    vertex_count: u32,
    sphere: (Vec3, f32),
}

/// A geometry entry as the CPU sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    /// `(mesh, geometric error in metres)` per LOD, finest first. LOD 0 has error 0.
    pub lods: Vec<(MeshHandle, f32)>,
    /// Local bounding sphere enclosing every LOD.
    pub sphere: (Vec3, f32),
    pub skinned: bool,
}

/// A sphere about the finest LOD's centre that encloses every LOD.
fn lods_sphere(meshes: &[MeshEntry], lods: &[(MeshHandle, f32)]) -> (Vec3, f32) {
    let of = |mesh: &MeshHandle| meshes[mesh.index as usize].sphere;
    let Some(((first, _), rest)) = lods.split_first() else {
        return (Vec3::ZERO, 0.0);
    };
    let (center, radius) = of(first);
    let radius = rest.iter().fold(radius, |radius, (mesh, _)| {
        let (c, r) = of(mesh);
        radius.max((c - center).length() + r)
    });
    (center, radius)
}

/// Vertex, index and geometry-table buffers with their allocators.
pub struct MeshPool {
    static_vertices: Buffer,
    skinned_vertices: Buffer,
    indices: Buffer,
    geometry_table: Buffer,
    static_alloc: RangeAllocator,
    skinned_alloc: RangeAllocator,
    index_alloc: RangeAllocator,
    meshes: Vec<MeshEntry>,
    free_meshes: Vec<u32>,
    geometries: Vec<Option<Geometry>>,
    geometry_capacity: u32,
    geometry_dirty: bool,
    /// Bumped whenever a geometry or a mesh one names changes ([`Self::geometry_revision`]).
    geometry_revision: u64,
    /// Bumped whenever a buffer handle changes, so bind groups can be rebuilt.
    pub(crate) epoch: u64,
}

impl MeshPool {
    /// Destroys the pool's four buffers; the pool is not used again (REND-52, the GPU scene's
    /// drop).
    pub(crate) fn destroy(&self, device: &Device) {
        for buffer in [
            self.static_vertices,
            self.skinned_vertices,
            self.indices,
            self.geometry_table,
        ] {
            device.destroy_buffer(buffer);
        }
    }

    pub fn new(device: &Device) -> Result<Self, RenderError> {
        // Storage too: the visibility buffer's fetch reads the vertices and indices.
        let vertex_usage = BufferUsage::VERTEX
            | BufferUsage::STORAGE
            | BufferUsage::COPY_SRC
            | BufferUsage::COPY_DST;
        Ok(Self {
            static_vertices: device.create_buffer(&BufferDesc::new(
                "renderer.mesh.static",
                INITIAL_VERTICES as u64 * STATIC_STRIDE,
                vertex_usage,
            ))?,
            // Geometry's compute skinning reads it too (GEOM-04).
            skinned_vertices: device.create_buffer(&BufferDesc::new(
                "renderer.mesh.skinned",
                INITIAL_VERTICES as u64 * SKINNED_STRIDE,
                vertex_usage,
            ))?,
            indices: device.create_buffer(&BufferDesc::new(
                "renderer.mesh.indices",
                INITIAL_INDICES as u64 * 4,
                BufferUsage::INDEX
                    | BufferUsage::STORAGE
                    | BufferUsage::COPY_SRC
                    | BufferUsage::COPY_DST,
            ))?,
            geometry_table: device.create_buffer(&BufferDesc::new(
                "renderer.geometry_table",
                INITIAL_GEOMETRIES as u64 * GEOMETRY_STRIDE,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))?,
            static_alloc: RangeAllocator::new(INITIAL_VERTICES),
            skinned_alloc: RangeAllocator::new(INITIAL_VERTICES),
            index_alloc: RangeAllocator::new(INITIAL_INDICES),
            meshes: Vec::new(),
            free_meshes: Vec::new(),
            geometries: Vec::new(),
            geometry_capacity: INITIAL_GEOMETRIES,
            geometry_dirty: false,
            geometry_revision: 0,
            epoch: 0,
        })
    }

    /// Uploads a mesh. Normals are computed when missing.
    pub fn upload(&mut self, device: &Device, mesh: &MeshData) -> Result<MeshHandle, RenderError> {
        mesh.validate()?;
        let skinned = mesh.is_skinned();
        let vertex_count = mesh.positions.len() as u32;
        let index_count = mesh.indices.len() as u32;
        let first_vertex = self.alloc_vertices(device, skinned, vertex_count)?;
        let first_index = self.alloc_indices(device, index_count)?;
        let stride = if skinned {
            SKINNED_STRIDE
        } else {
            STATIC_STRIDE
        };
        let vertex_buffer = if skinned {
            self.skinned_vertices
        } else {
            self.static_vertices
        };
        device.write_buffer(
            vertex_buffer,
            first_vertex as u64 * stride,
            &mesh.vertex_bytes(),
        )?;
        let index_bytes: Vec<u8> = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        device.write_buffer(self.indices, first_index as u64 * 4, &index_bytes)?;
        let entry = MeshEntry {
            generation: 0,
            range: Some(MeshRange {
                first_index,
                index_count,
                base_vertex: first_vertex as i32,
                skinned,
            }),
            vertex_count,
            sphere: mesh.bounding_sphere(),
        };
        let index = match self.free_meshes.pop() {
            Some(index) => {
                let generation = self.meshes[index as usize].generation + 1;
                self.meshes[index as usize] = MeshEntry {
                    generation,
                    ..entry
                };
                index
            }
            None => {
                self.meshes.push(entry);
                self.meshes.len() as u32 - 1
            }
        };
        Ok(MeshHandle {
            index,
            generation: self.meshes[index as usize].generation,
        })
    }

    /// Writes a mesh's vertices again where they lie: `mesh` must have as many vertices and
    /// indices as the one uploaded, and the same layout. Normals are computed when missing.
    /// [`crate::GpuScene::update_mesh`] calls this and tells the instances that draw it.
    pub(crate) fn rewrite(
        &mut self,
        device: &Device,
        handle: MeshHandle,
        mesh: &MeshData,
    ) -> Result<(), RenderError> {
        mesh.validate()?;
        let range = self
            .range(handle)
            .ok_or_else(|| RenderError::UnknownHandle(format!("mesh {handle:?}")))?;
        let entry = &mut self.meshes[handle.index as usize];
        let (vertices, indices) = (mesh.positions.len() as u32, mesh.indices.len() as u32);
        if (vertices, indices, mesh.is_skinned())
            != (entry.vertex_count, range.index_count, range.skinned)
        {
            return Err(RenderError::BadMesh(format!(
                "an update keeps the mesh's shape in memory: it has {} vertices and {} indices \
                 (skinned: {}), the update {vertices} and {indices} (skinned: {})",
                entry.vertex_count,
                range.index_count,
                range.skinned,
                mesh.is_skinned()
            )));
        }
        entry.sphere = mesh.bounding_sphere();
        let (buffer, stride) = if range.skinned {
            (self.skinned_vertices, SKINNED_STRIDE)
        } else {
            (self.static_vertices, STATIC_STRIDE)
        };
        device.write_buffer(
            buffer,
            range.base_vertex as u64 * stride,
            &mesh.vertex_bytes(),
        )?;
        let index_bytes: Vec<u8> = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        device.write_buffer(self.indices, range.first_index as u64 * 4, &index_bytes)?;
        // Ranges stand, so draw lists keep; only the spheres follow.
        for geometry in self.geometries.iter_mut().flatten() {
            if geometry.lods.iter().any(|(m, _)| *m == handle) {
                geometry.sphere = lods_sphere(&self.meshes, &geometry.lods);
                self.geometry_dirty = true;
            }
        }
        Ok(())
    }

    /// Frees a mesh's ranges. Geometries that use it keep drawing nothing for that LOD.
    pub fn remove(&mut self, handle: MeshHandle) {
        let Some(entry) = self.meshes.get_mut(handle.index as usize) else {
            return;
        };
        if entry.generation != handle.generation {
            return;
        }
        if let Some(range) = entry.range.take() {
            let alloc = if range.skinned {
                &mut self.skinned_alloc
            } else {
                &mut self.static_alloc
            };
            alloc.free(range.base_vertex as u32, entry.vertex_count);
            self.index_alloc.free(range.first_index, range.index_count);
            self.free_meshes.push(handle.index);
            self.geometry_dirty = true;
            self.geometry_revision += 1;
        }
    }

    pub fn range(&self, handle: MeshHandle) -> Option<MeshRange> {
        let entry = self.meshes.get(handle.index as usize)?;
        (entry.generation == handle.generation)
            .then_some(entry.range)
            .flatten()
    }

    /// A geometry from LODs `(mesh, error in metres)`, finest first. All LODs must share a
    /// vertex layout.
    pub fn add_geometry(&mut self, lods: &[(MeshHandle, f32)]) -> Result<GeometryId, RenderError> {
        if lods.is_empty() || lods.len() > MAX_LODS {
            return Err(RenderError::BadMesh(format!(
                "a geometry needs 1 to {MAX_LODS} LODs, got {}",
                lods.len()
            )));
        }
        let mut skinned = None;
        for (mesh, _) in lods {
            let range = self
                .range(*mesh)
                .ok_or_else(|| RenderError::UnknownHandle(format!("mesh {mesh:?}")))?;
            if skinned.is_some_and(|s| s != range.skinned) {
                return Err(RenderError::BadMesh(
                    "LODs mix static and skinned meshes".into(),
                ));
            }
            skinned = Some(range.skinned);
        }
        let geometry = Geometry {
            lods: lods.to_vec(),
            sphere: lods_sphere(&self.meshes, lods),
            skinned: skinned.unwrap_or(false),
        };
        let slot = match self.geometries.iter().position(Option::is_none) {
            Some(slot) => {
                self.geometries[slot] = Some(geometry);
                slot
            }
            None => {
                self.geometries.push(Some(geometry));
                self.geometries.len() - 1
            }
        };
        self.geometry_dirty = true;
        self.geometry_revision += 1;
        Ok(GeometryId(slot as u32))
    }

    /// Uploads each part of `mesh` ([`MeshData::submeshes`]) as a mesh of its own and returns a
    /// one-LOD geometry for each, in part order, for [`crate::GpuScene::spawn_parts`]. A mesh
    /// without submeshes gives one. On an error nothing it uploaded is left behind.
    pub fn upload_parts(
        &mut self,
        device: &Device,
        mesh: &MeshData,
    ) -> Result<Vec<GeometryId>, RenderError> {
        mesh.validate()?;
        let mut out = Vec::new();
        for part in mesh.split_parts() {
            let uploaded = self
                .upload(device, &part)
                .and_then(|handle| self.single(handle).inspect_err(|_| self.remove(handle)));
            match uploaded {
                Ok(geometry) => out.push(geometry),
                Err(e) => {
                    for geometry in out {
                        self.release_geometry(geometry);
                    }
                    return Err(e);
                }
            }
        }
        Ok(out)
    }

    /// Removes a geometry and frees the meshes of its LODs, as for one [`Self::upload_parts`]
    /// made: for a geometry whose meshes nothing else uses.
    pub fn release_geometry(&mut self, id: GeometryId) {
        let lods = self
            .geometry(id)
            .map(|g| g.lods.iter().map(|&(mesh, _)| mesh).collect::<Vec<_>>())
            .unwrap_or_default();
        self.remove_geometry(id);
        for mesh in lods {
            self.remove(mesh);
        }
    }

    /// A one-LOD geometry for `mesh`.
    pub fn single(&mut self, mesh: MeshHandle) -> Result<GeometryId, RenderError> {
        self.add_geometry(&[(mesh, 0.0)])
    }

    pub fn remove_geometry(&mut self, id: GeometryId) {
        if let Some(slot) = self.geometries.get_mut(id.0 as usize) {
            *slot = None;
            self.geometry_dirty = true;
            self.geometry_revision += 1;
        }
    }

    pub fn geometry(&self, id: GeometryId) -> Option<&Geometry> {
        self.geometries.get(id.0 as usize)?.as_ref()
    }

    /// The mesh range a geometry draws at `lod` (clamped to its last LOD).
    pub fn lod_range(&self, id: GeometryId, lod: usize) -> Option<MeshRange> {
        let geometry = self.geometry(id)?;
        let (mesh, _) = geometry.lods[lod.min(geometry.lods.len() - 1)];
        self.range(mesh)
    }

    /// Writes the geometry table when it changed.
    pub fn sync(&mut self, device: &Device) -> Result<(), RenderError> {
        if !self.geometry_dirty {
            return Ok(());
        }
        let needed = (self.geometries.len() as u32).max(1);
        if needed > self.geometry_capacity {
            let capacity = needed.next_power_of_two();
            let table = device.create_buffer(&BufferDesc::new(
                "renderer.geometry_table",
                capacity as u64 * GEOMETRY_STRIDE,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))?;
            device.destroy_buffer(self.geometry_table);
            self.geometry_table = table;
            self.geometry_capacity = capacity;
            self.epoch += 1;
        }
        let mut bytes = Vec::with_capacity(self.geometries.len() * GEOMETRY_STRIDE as usize);
        for geometry in &self.geometries {
            let mut header = [0u32; 4];
            let mut lods = [[0u32; 4]; MAX_LODS];
            let mut errors = [0f32; 4];
            let mut sphere = [0f32; 4];
            if let Some(geometry) = geometry {
                header = [geometry.lods.len() as u32, geometry.skinned as u32, 0, 0];
                for (i, (mesh, error)) in geometry.lods.iter().enumerate() {
                    if let Some(range) = self.range(*mesh) {
                        lods[i] = [
                            range.index_count,
                            range.first_index,
                            range.base_vertex as u32,
                            0,
                        ];
                    }
                    errors[i] = *error;
                }
                let (c, r) = geometry.sphere;
                sphere = [c.x, c.y, c.z, r];
            }
            bytes.extend(header.iter().flat_map(|v| v.to_le_bytes()));
            bytes.extend(lods.iter().flatten().flat_map(|v| v.to_le_bytes()));
            bytes.extend(errors.iter().flat_map(|v| v.to_le_bytes()));
            bytes.extend(sphere.iter().flat_map(|v| v.to_le_bytes()));
        }
        device.write_buffer(self.geometry_table, 0, &bytes)?;
        self.geometry_dirty = false;
        Ok(())
    }

    pub fn static_vertices(&self) -> Buffer {
        self.static_vertices
    }

    pub fn skinned_vertices(&self) -> Buffer {
        self.skinned_vertices
    }

    pub fn indices(&self) -> Buffer {
        self.indices
    }

    /// The geometry table ([`GEOMETRY_STRIDE`] bytes per [`GeometryId`]).
    pub fn geometry_table(&self) -> Buffer {
        self.geometry_table
    }

    /// Moves whenever a geometry is added or removed, or a mesh is freed, so what a
    /// [`GeometryId`] draws may have changed: an added geometry can reuse a removed one's id.
    pub fn geometry_revision(&self) -> u64 {
        self.geometry_revision
    }

    /// Geometry slots, including freed ones.
    pub fn geometry_count(&self) -> u32 {
        self.geometries.len() as u32
    }

    /// `(used, capacity)` for static vertices, skinned vertices and indices.
    pub fn usage(&self) -> [(u32, u32); 3] {
        [&self.static_alloc, &self.skinned_alloc, &self.index_alloc]
            .map(|a| (a.capacity() - a.free_units(), a.capacity()))
    }

    fn alloc_vertices(
        &mut self,
        device: &Device,
        skinned: bool,
        count: u32,
    ) -> Result<u32, RenderError> {
        let stride = if skinned {
            SKINNED_STRIDE
        } else {
            STATIC_STRIDE
        };
        loop {
            let alloc = if skinned {
                &mut self.skinned_alloc
            } else {
                &mut self.static_alloc
            };
            if let Some(start) = alloc.alloc(count) {
                return Ok(start);
            }
            let old_capacity = alloc.capacity();
            let new_capacity = grown(old_capacity, count)?;
            let buffer = if skinned {
                &mut self.skinned_vertices
            } else {
                &mut self.static_vertices
            };
            *buffer = grow_buffer(
                device,
                *buffer,
                "renderer.mesh.vertices",
                old_capacity as u64 * stride,
                new_capacity as u64 * stride,
            )?;
            alloc.grow(new_capacity);
            self.epoch += 1;
        }
    }

    fn alloc_indices(&mut self, device: &Device, count: u32) -> Result<u32, RenderError> {
        loop {
            if let Some(start) = self.index_alloc.alloc(count) {
                return Ok(start);
            }
            let old_capacity = self.index_alloc.capacity();
            let new_capacity = grown(old_capacity, count)?;
            self.indices = grow_buffer(
                device,
                self.indices,
                "renderer.mesh.indices",
                old_capacity as u64 * 4,
                new_capacity as u64 * 4,
            )?;
            self.index_alloc.grow(new_capacity);
            self.epoch += 1;
        }
    }
}

fn grown(capacity: u32, need: u32) -> Result<u32, RenderError> {
    capacity
        .checked_add(need)
        .and_then(|n| n.checked_next_power_of_two())
        .map(|n| n.max(capacity.saturating_mul(2)))
        .ok_or_else(|| RenderError::BadMesh("mesh pool would exceed 4G elements".into()))
}

/// A bigger copy of `old`: the old contents are copied on the GPU and `old` is destroyed once the
/// copy has run.
fn grow_buffer(
    device: &Device,
    old: Buffer,
    label: &str,
    old_size: u64,
    new_size: u64,
) -> Result<Buffer, RenderError> {
    let desc = device
        .buffer_desc(old)
        .ok_or_else(|| RenderError::UnknownHandle(label.to_string()))?;
    let new = device.create_buffer(&BufferDesc::new(label, new_size, desc.usage))?;
    device.submit_with("renderer.mesh.grow", |encoder| {
        encoder.copy_buffer(old, 0, new, 0, old_size);
    });
    device.destroy_buffer(old);
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocator_first_fit_and_coalescing() {
        let mut a = RangeAllocator::new(100);
        assert_eq!(a.alloc(30), Some(0));
        assert_eq!(a.alloc(30), Some(30));
        assert_eq!(a.alloc(30), Some(60));
        assert_eq!(a.alloc(30), None);
        a.free(30, 30);
        a.free(0, 30);
        assert_eq!(a.free, vec![(0, 60), (90, 10)]);
        assert_eq!(a.alloc(50), Some(0));
        a.free(60, 30);
        assert_eq!(a.free, vec![(50, 50)]);
        a.grow(200);
        assert_eq!(a.free, vec![(50, 150)]);
        assert_eq!(a.free_units(), 150);
    }

    #[test]
    fn cube_is_valid_and_bounded() {
        let cube = MeshData::cube(0.5);
        cube.validate().unwrap();
        assert_eq!(cube.positions.len(), 24);
        assert_eq!(cube.indices.len(), 36);
        let (c, r) = cube.bounding_sphere();
        assert!(c.length() < 1e-6 && (r - 0.75f32.sqrt()).abs() < 1e-5);
        // Winding: computed normals match the declared ones.
        for (a, b) in cube.computed_normals().iter().zip(&cube.normals) {
            assert!((a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs() < 1e-5);
        }
        let mut bad = cube.clone();
        bad.indices.push(99);
        assert!(bad.validate().is_err());
        assert_eq!(cube.vertex_bytes().len(), 24 * STATIC_STRIDE as usize);
    }

    fn v3(a: [f32; 3]) -> Vec3 {
        Vec3::new(a[0], a[1], a[2])
    }

    #[test]
    fn submeshes_split_into_parts_with_their_own_vertices() {
        let mut cube = MeshData::cube(0.5);
        cube.colors = vec![[1.0, 0.0, 0.0, 1.0]; cube.positions.len()];
        assert_eq!(cube.parts(), vec![0..36]);
        // The top and bottom faces' 12 indices first in a second part.
        cube.submeshes = vec![0..12, 12..36];
        cube.validate().unwrap();
        let parts = cube.split_parts();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].indices.len(), 12);
        assert_eq!(parts[1].indices.len(), 24);
        for (part, range) in parts.iter().zip(cube.parts()) {
            part.validate().unwrap();
            assert!(part.submeshes.is_empty());
            assert_eq!(part.colors.len(), part.positions.len());
            // The same triangles, through the part's own vertices.
            for (k, &i) in part.indices.iter().enumerate() {
                let original = cube.indices[range.start as usize + k] as usize;
                assert_eq!(part.positions[i as usize], cube.positions[original]);
            }
        }
        assert_eq!(
            parts.iter().map(|p| p.positions.len()).sum::<usize>(),
            cube.positions.len()
        );
        for (start, end) in [(0, 13), (3, 3), (0, 39)] {
            cube.submeshes = std::iter::once(start..end).collect();
            assert!(cube.validate().is_err());
        }
    }

    #[test]
    fn static_vertices_carry_colours_and_default_to_white() {
        let mut cube = MeshData::cube(0.5);
        let at = |bytes: &[u8], v: usize| {
            let o = v * STATIC_STRIDE as usize + STATIC_COLOR_OFFSET as usize;
            [bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]
        };
        assert_eq!(at(&cube.vertex_bytes(), 3), [255; 4]);
        cube.colors = vec![[0.5, 0.0, 1.0, 0.25]; cube.positions.len()];
        cube.validate().unwrap();
        let bytes = cube.vertex_bytes();
        assert_eq!(bytes.len(), cube.positions.len() * STATIC_STRIDE as usize);
        assert_eq!(at(&bytes, 7), [128, 0, 255, 64]);
        cube.colors.pop();
        assert!(cube.validate().is_err());
        cube.colors = vec![[f32::NAN; 4]; cube.positions.len()];
        assert!(cube.validate().is_err());
    }

    #[test]
    fn static_vertices_carry_tangents_and_old_meshes_store_zero() {
        let cube = MeshData::cube(0.5);
        // Each face's tangent runs along +U and the bitangent where V decreases.
        for (i, t) in cube.tangents.iter().enumerate() {
            let n = v3(cube.normals[i]);
            let t3 = Vec3::new(t[0], t[1], t[2]);
            assert!(n.dot(t3).abs() < 1e-6 && (t3.length() - 1.0).abs() < 1e-6);
            let face = i / 4 * 4;
            let (p0, p1) = (cube.positions[face], cube.positions[face + 1]);
            let along_u = v3(p1) - v3(p0);
            assert!(along_u.normalize_or_zero().dot(t3) > 0.999, "face {face}");
            let (q0, q3) = (cube.positions[face], cube.positions[face + 3]);
            let up_v = v3(q3) - v3(q0);
            let bitangent = n.cross(t3) * t[3];
            assert!(
                bitangent.dot(up_v) < 0.0,
                "the bitangent points where V decreases"
            );
        }
        let bytes = cube.vertex_bytes();
        let at = |v: usize, k: usize| {
            let o = v * STATIC_STRIDE as usize + STATIC_TANGENT_OFFSET as usize + k * 4;
            f32::from_le_bytes(bytes[o..o + 4].try_into().unwrap())
        };
        assert_eq!([0, 1, 2, 3].map(|k| at(5, k)), cube.tangents[5]);

        // A mesh made without tangents still uploads; its tangents are zero.
        let mut plain = MeshData::cube(0.5);
        plain.tangents.clear();
        plain.validate().unwrap();
        let bytes = plain.vertex_bytes();
        assert_eq!(bytes.len(), 24 * STATIC_STRIDE as usize);
        let o = STATIC_TANGENT_OFFSET as usize;
        assert!(bytes[o..o + 16].iter().all(|b| *b == 0));
        let mut short = MeshData::cube(0.5);
        short.tangents.pop();
        assert!(short.validate().is_err());
        short.tangents.push([f32::NAN; 4]);
        assert!(short.validate().is_err());
    }

    #[test]
    fn skinned_vertices_carry_tangents_after_the_second_uv_set() {
        let mut mesh = MeshData::cube(0.5);
        mesh.joints = vec![[0, 1, 0, 0]; mesh.positions.len()];
        mesh.weights = vec![[0.75, 0.25, 0.0, 0.0]; mesh.positions.len()];
        mesh.validate().unwrap();
        let bytes = mesh.vertex_bytes();
        assert_eq!(bytes.len(), 24 * SKINNED_STRIDE as usize);
        let word = |v: usize, offset: u64, k: usize| {
            let o = v * SKINNED_STRIDE as usize + offset as usize + k * 4;
            f32::from_le_bytes(bytes[o..o + 4].try_into().unwrap())
        };
        assert_eq!(
            [0, 1, 2, 3].map(|k| word(7, SKINNED_TANGENT_OFFSET, k)),
            mesh.tangents[7]
        );
        assert_eq!([0, 1].map(|k| word(7, SKINNED_UV1_OFFSET, k)), mesh.uvs[7]);
        assert_eq!(word(7, 40, 0), 0.75, "the weights stay where they were");

        // Old skinned data without tangents still uploads, with zero tangents.
        mesh.tangents.clear();
        mesh.validate().unwrap();
        let bytes = mesh.vertex_bytes();
        assert_eq!(bytes.len(), 24 * SKINNED_STRIDE as usize);
        let o = SKINNED_TANGENT_OFFSET as usize;
        assert!(bytes[o..o + 16].iter().all(|b| *b == 0));
    }

    #[test]
    fn grown_doubles_at_least() {
        assert_eq!(grown(1024, 10).unwrap(), 2048);
        assert_eq!(grown(1024, 5000).unwrap(), 8192);
    }

    #[test]
    fn mesh_pool_buffers_bind_as_storage() {
        use crate::vis::vis_fetch_layout_desc;
        use euc_rhi::{BindGroupDesc, BindingResource, BufferDesc};
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let mut pool = MeshPool::new(&device).unwrap();
        let records = device
            .create_buffer(&BufferDesc::new("test.records", 64, BufferUsage::STORAGE))
            .unwrap();
        let layout = device
            .create_bind_group_layout(&vis_fetch_layout_desc())
            .unwrap();
        let bind = |pool: &MeshPool| {
            device
                .create_bind_group(&BindGroupDesc::sequential(
                    "test.vis_fetch",
                    layout,
                    vec![
                        BindingResource::buffer(records),
                        BindingResource::buffer(pool.static_vertices()),
                        BindingResource::buffer(pool.skinned_vertices()),
                        BindingResource::buffer(pool.indices()),
                    ],
                ))
                .unwrap()
        };
        bind(&pool);
        // Grow both pools past their first size: the new buffers bind as storage too.
        let mut big = MeshData::cube(0.5);
        let n = INITIAL_VERTICES as usize + 8;
        big.positions = (0..n).map(|i| [i as f32, 0.0, 0.0]).collect();
        big.normals.clear();
        big.uvs.clear();
        big.tangents.clear();
        big.indices = (0..INITIAL_INDICES + 2).map(|i| i % n as u32).collect();
        pool.upload(&device, &big).unwrap();
        assert!(pool.usage()[0].1 > INITIAL_VERTICES && pool.usage()[2].1 > INITIAL_INDICES);
        bind(&pool);
        assert_eq!(device.take_validation_errors(), Vec::new());
    }
}
