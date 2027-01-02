//! Mesh processing: generated normals and tangents, vertex deduplication, meshoptimizer
//! vertex-cache and overdraw ordering, vertex-fetch ordering, and the cooked `MSH2` format.

#[cfg(mesh)]
use std::collections::hash_map::DefaultHasher;
#[cfg(mesh)]
use std::collections::BTreeMap;
#[cfg(mesh)]
use std::hash::BuildHasherDefault;

use crate::codec::{Reader, Writer};
use crate::ir::{MeshIr, MorphTargetIr, Submesh};
use crate::AssetError;

/// Vertex dedup lookups keyed by a vertex's bits. Lookup-only (never iterated) with fixed hash
/// keys, so cooked bytes cannot depend on a run's hash seed.
#[allow(clippy::disallowed_types)]
#[cfg(mesh)]
pub(crate) type VertexIndex =
    std::collections::HashMap<Vec<u32>, u32, BuildHasherDefault<DefaultHasher>>;

/// The mesh processor's version. Bump it on any change to cooked mesh bytes.
pub const MESH_PROCESSOR_VERSION: u32 = 3;

const MSH2_MAGIC: &[u8; 4] = b"MSH2";
/// Version 2 adds the meshlet section; version 1 files still load, without meshlets. Version 3
/// adds morph targets after the meshlets (APIPE-05).
const MSH2_VERSION: u16 = 3;
/// The version of a mesh with lightmap UVs of its own cook's (LGT-71): version 3 and, at its end,
/// the side in texels they were laid out for. Every other mesh is still written as version 3.
const MSH2_LIGHTMAP_VERSION: u16 = 4;

/// Most vertices in one meshlet.
pub const MESHLET_MAX_VERTICES: usize = 64;
/// Most triangles in one meshlet.
pub const MESHLET_MAX_TRIANGLES: usize = 124;
/// How much meshoptimizer favours tight normal cones over full meshlets (0 to 1).
pub const MESHLET_CONE_WEIGHT: f32 = 0.25;

/// One cluster of a cooked mesh, for cluster culling: a run of [`Meshlets::vertices`] (mesh
/// vertex indices) and of [`Meshlets::triangles`] (three local indices each), its bounding
/// sphere, and its normal cone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meshlet {
    /// The submesh it belongs to; a meshlet never mixes materials.
    pub submesh: u32,
    pub vertex_offset: u32,
    pub vertex_count: u32,
    /// Offset into [`Meshlets::triangles`], in bytes (three per triangle).
    pub triangle_offset: u32,
    pub triangle_count: u32,
    pub center: [f32; 3],
    pub radius: f32,
    pub cone_apex: [f32; 3],
    pub cone_axis: [f32; 3],
    /// Cosine of the cone's half angle; a meshlet is back-facing from a view direction `d`
    /// when `dot(normalize(apex - eye), axis) >= cutoff`. 1 or more means no useful cone.
    pub cone_cutoff: f32,
}

/// A cooked mesh's meshlets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meshlets {
    pub meshlets: Vec<Meshlet>,
    pub vertices: Vec<u32>,
    pub triangles: Vec<u8>,
}

impl Meshlets {
    /// The mesh-vertex indices of meshlet `i`'s triangles, three per triangle.
    pub fn triangle_indices(&self, i: usize) -> impl Iterator<Item = [u32; 3]> + '_ {
        let m = self.meshlets[i];
        let verts = &self.vertices[m.vertex_offset as usize..][..m.vertex_count as usize];
        self.triangles[m.triangle_offset as usize..][..m.triangle_count as usize * 3]
            .as_chunks::<3>()
            .0
            .iter()
            .map(move |t| {
                [
                    verts[t[0] as usize],
                    verts[t[1] as usize],
                    verts[t[2] as usize],
                ]
            })
    }
}

/// Splits each submesh (or the whole mesh, without submeshes) into meshlets of at most
/// [`MESHLET_MAX_VERTICES`] vertices and [`MESHLET_MAX_TRIANGLES`] triangles, with bounds and
/// normal cones. Deterministic for the same mesh. A mesh that fails [`MeshIr::validate`] (an index
/// past the last vertex, or a stream of the wrong length) gives no meshlets: meshopt's wrapper does
/// not bound-check indices before its C call (APIPE-23).
#[cfg(mesh)]
pub fn build_meshlets(mesh: &MeshIr) -> Meshlets {
    if mesh.validate().is_err() {
        return Meshlets::default();
    }
    let bytes: Vec<u8> = mesh
        .positions
        .iter()
        .flat_map(|p| p.iter().flat_map(|c| c.to_le_bytes()))
        .collect();
    let mut out = Meshlets::default();
    let Ok(adapter) = meshopt::VertexDataAdapter::new(&bytes, 12, 0) else {
        return out;
    };
    let whole = [Submesh {
        first_index: 0,
        index_count: mesh.indices.len() as u32,
        material: None,
    }];
    let ranges = if mesh.submeshes.is_empty() {
        &whole[..]
    } else {
        &mesh.submeshes[..]
    };
    for (s, sub) in ranges.iter().enumerate() {
        let start = sub.first_index as usize;
        let Some(indices) = mesh.indices.get(start..start + sub.index_count as usize) else {
            continue;
        };
        // meshopt asserts whole triangles, and its assert aborts in debug and tool builds:
        // a submesh that is not whole triangles is skipped.
        if indices.len() < 3 || !indices.len().is_multiple_of(3) || mesh.positions.is_empty() {
            continue;
        }
        let built = meshopt::build_meshlets(
            indices,
            &adapter,
            MESHLET_MAX_VERTICES,
            MESHLET_MAX_TRIANGLES,
            MESHLET_CONE_WEIGHT,
        );
        for (k, raw) in built.meshlets.iter().enumerate() {
            let b = meshopt::compute_meshlet_bounds(built.get(k), &adapter);
            out.meshlets.push(Meshlet {
                submesh: s as u32,
                vertex_offset: out.vertices.len() as u32,
                vertex_count: raw.vertex_count,
                triangle_offset: out.triangles.len() as u32,
                triangle_count: raw.triangle_count,
                center: b.center,
                radius: b.radius,
                cone_apex: b.cone_apex,
                cone_axis: b.cone_axis,
                cone_cutoff: b.cone_cutoff,
            });
            let m = built.get(k);
            out.vertices.extend_from_slice(m.vertices);
            out.triangles
                .extend_from_slice(&m.triangles[..raw.triangle_count as usize * 3]);
        }
    }
    out
}

/// Area-weighted vertex normals. Vertices no triangle touches get +Y.
pub fn generate_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0f32; 3]; positions.len()];
    for tri in indices.as_chunks::<3>().0 {
        let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| i as usize);
        if a >= positions.len() || b >= positions.len() || c >= positions.len() {
            continue;
        }
        let n = cross(
            sub(positions[b], positions[a]),
            sub(positions[c], positions[a]),
        );
        for v in [a, b, c] {
            out[v] = add(out[v], n);
        }
    }
    out.into_iter()
        .map(|n| normalize(n).unwrap_or([0.0, 1.0, 0.0]))
        .collect()
}

/// Per-vertex tangents in the manner of MikkTSpace, the tangent space glTF normal maps are
/// baked in: each triangle's tangent and bitangent come from its UV derivatives and are
/// normalised, projected into each corner's normal plane and summed weighted by the corner's
/// angle, then orthonormalised against the vertex normal. `w` is the bitangent sign in glTF's
/// convention: the bitangent is `cross(normal, tangent) * w` and points where V decreases, which
/// is "up" in a texture whose V runs down, as glTF's does.
///
/// A vertex shared by triangles whose UVs are mirrored relative to each other gets one averaged
/// sign; run `split_mirrored_vertices` first to give each side its own vertex, as MikkTSpace
/// does. Vertices no triangle with usable UVs touches get a tangent perpendicular to the normal.
pub fn generate_tangents(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    uvs: &[[f32; 2]],
    indices: &[u32],
) -> Vec<[f32; 4]> {
    let n = positions.len();
    if normals.len() != n || uvs.len() != n {
        return vec![[1.0, 0.0, 0.0, 1.0]; n];
    }
    let mut tan = vec![[0.0f32; 3]; n];
    let mut bit = vec![[0.0f32; 3]; n];
    for tri in indices.as_chunks::<3>().0 {
        let corners = [tri[0], tri[1], tri[2]].map(|i| i as usize);
        if corners.iter().any(|v| *v >= n) {
            continue;
        }
        let Some((sdir, tdir)) = face_frame(positions, uvs, corners) else {
            continue;
        };
        for k in 0..3 {
            let (v, prev, next) = (corners[k], corners[(k + 2) % 3], corners[(k + 1) % 3]);
            let to_next = normalize(sub(positions[next], positions[v]));
            let to_prev = normalize(sub(positions[prev], positions[v]));
            let (Some(a), Some(b)) = (to_next, to_prev) else {
                continue;
            };
            let angle = dot(a, b).clamp(-1.0, 1.0).acos();
            let normal = normals[v];
            let t = normalize(sub(sdir, scale(normal, dot(normal, sdir))));
            let b = normalize(sub(tdir, scale(normal, dot(normal, tdir))));
            if let Some(t) = t {
                tan[v] = add(tan[v], scale(t, angle));
            }
            if let Some(b) = b {
                bit[v] = add(bit[v], scale(b, angle));
            }
        }
    }
    (0..n)
        .map(|v| {
            let normal = normals[v];
            let t = sub(tan[v], scale(normal, dot(normal, tan[v])));
            let t = normalize(t).unwrap_or_else(|| any_perpendicular(normal));
            // `bit` points where V increases; the bitangent is the other way.
            let w = if dot(cross(normal, t), bit[v]) > 0.0 {
                -1.0
            } else {
                1.0
            };
            [t[0], t[1], t[2], w]
        })
        .collect()
}

/// A triangle's unit tangent and bitangent from its UV derivatives, or `None` when its UVs or
/// positions are degenerate.
fn face_frame(
    positions: &[[f32; 3]],
    uvs: &[[f32; 2]],
    [a, b, c]: [usize; 3],
) -> Option<([f32; 3], [f32; 3])> {
    let e1 = sub(positions[b], positions[a]);
    let e2 = sub(positions[c], positions[a]);
    let (du1, dv1) = (uvs[b][0] - uvs[a][0], uvs[b][1] - uvs[a][1]);
    let (du2, dv2) = (uvs[c][0] - uvs[a][0], uvs[c][1] - uvs[a][1]);
    let det = du1 * dv2 - du2 * dv1;
    if det.abs() < 1e-12 || !det.is_finite() {
        return None;
    }
    let r = 1.0 / det;
    let sdir = normalize(scale(sub(scale(e1, dv2), scale(e2, dv1)), r))?;
    let tdir = normalize(scale(sub(scale(e2, du1), scale(e1, du2)), r))?;
    Some((sdir, tdir))
}

/// The sign of a triangle's UV area: +1 or -1 by which way its UVs wind, 0 when degenerate.
#[cfg(mesh)]
fn uv_winding(uvs: &[[f32; 2]], [a, b, c]: [usize; 3]) -> i8 {
    let (du1, dv1) = (uvs[b][0] - uvs[a][0], uvs[b][1] - uvs[a][1]);
    let (du2, dv2) = (uvs[c][0] - uvs[a][0], uvs[c][1] - uvs[a][1]);
    let det = du1 * dv2 - du2 * dv1;
    if det.abs() < 1e-12 || !det.is_finite() {
        0
    } else if det > 0.0 {
        1
    } else {
        -1
    }
}

/// Gives the triangles on each side of a UV mirror their own vertices, as MikkTSpace does, so
/// each copy can carry one bitangent sign. A vertex used by triangles whose UVs wind both ways
/// is copied for the triangles that wind backwards, and their indices move to the copy.
/// Returns the source vertex of every copy, in order; the caller appends each stream's value
/// for those vertices. Empty when nothing is mirrored.
#[cfg(mesh)]
pub fn split_mirrored_vertices(uvs: &[[f32; 2]], indices: &mut [u32]) -> Vec<u32> {
    let n = uvs.len();
    let mut seen = vec![[false; 2]; n];
    let windings: Vec<i8> = indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|tri| {
            let corners = [tri[0], tri[1], tri[2]].map(|i| i as usize);
            if corners.iter().any(|v| *v >= n) {
                return 0;
            }
            let w = uv_winding(uvs, corners);
            for v in corners {
                match w {
                    1 => seen[v][0] = true,
                    -1 => seen[v][1] = true,
                    _ => {}
                }
            }
            w
        })
        .collect();
    let mut copies = Vec::new();
    let mut copy_of: BTreeMap<u32, u32> = BTreeMap::new();
    for (tri, winding) in indices.as_chunks_mut::<3>().0.iter_mut().zip(windings) {
        if winding >= 0 {
            continue;
        }
        for index in tri {
            let v = *index as usize;
            if v >= n || !(seen[v][0] && seen[v][1]) {
                continue;
            }
            let next = (n + copies.len()) as u32;
            *index = *copy_of.entry(*index).or_insert_with(|| {
                copies.push(v as u32);
                next
            });
        }
    }
    copies
}

/// Appends the value of each vertex in `copies` to a vertex stream, for
/// [`split_mirrored_vertices`]. An empty stream stays empty.
#[cfg(mesh)]
pub(crate) fn push_copies<T: Copy>(stream: &mut Vec<T>, copies: &[u32]) {
    if stream.is_empty() {
        return;
    }
    for c in copies {
        let value = stream[*c as usize];
        stream.push(value);
    }
}

/// Splits mirrored UV seams and generates tangents for a mesh with `uv0`, in place.
#[cfg(mesh)]
pub(crate) fn split_and_generate_tangents(mesh: &mut MeshIr) {
    if mesh.uv0.is_empty() {
        return;
    }
    let copies = split_mirrored_vertices(&mesh.uv0, &mut mesh.indices);
    push_copies(&mut mesh.positions, &copies);
    push_copies(&mut mesh.normals, &copies);
    push_copies(&mut mesh.uv0, &copies);
    push_copies(&mut mesh.uv1, &copies);
    push_copies(&mut mesh.colors, &copies);
    push_copies(&mut mesh.joints, &copies);
    push_copies(&mut mesh.weights, &copies);
    for target in &mut mesh.morph_targets {
        push_copies(&mut target.deltas, &copies);
        push_copies(&mut target.normal_deltas, &copies);
    }
    mesh.tangents = generate_tangents(&mesh.positions, &mesh.normals, &mesh.uv0, &mesh.indices);
}

fn any_perpendicular(n: [f32; 3]) -> [f32; 3] {
    let axis = if n[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    normalize(sub(axis, scale(n, dot(n, axis)))).unwrap_or([1.0, 0.0, 0.0])
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn normalize(a: [f32; 3]) -> Option<[f32; 3]> {
    let len = dot(a, a).sqrt();
    (len > 1e-20 && len.is_finite()).then(|| scale(a, 1.0 / len))
}

/// What [`optimize_mesh`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshStats {
    pub vertices_in: usize,
    pub vertices_out: usize,
    /// Average cache miss ratio (misses per triangle, 16-entry FIFO) before and after.
    pub acmr_before: f32,
    pub acmr_after: f32,
}

/// Removes duplicate vertices, reorders each submesh's triangles for the post-transform
/// cache and overdraw (meshoptimizer), then orders vertices by first use. Unused vertices
/// are dropped. Submesh ranges and materials are kept.
#[cfg(mesh)]
pub fn optimize_mesh(mesh: &MeshIr) -> Result<(MeshIr, MeshStats), AssetError> {
    mesh.validate()?;
    let vertices_in = mesh.vertex_count();
    let acmr_before = acmr(&mesh.indices, vertices_in);

    // Deduplicate on the exact bits of every stream.
    let mut first = VertexIndex::default();
    let mut dedup = vec![0u32; vertices_in];
    let mut key = Vec::new();
    for (v, slot) in dedup.iter_mut().enumerate() {
        key.clear();
        vertex_key(mesh, v, &mut key);
        *slot = *first.entry(key.clone()).or_insert(v as u32);
    }
    let mut indices: Vec<u32> = mesh.indices.iter().map(|i| dedup[*i as usize]).collect();

    // Per submesh: vertex cache, then overdraw.
    let ranges: Vec<(usize, usize)> = if mesh.submeshes.is_empty() {
        vec![(0, indices.len())]
    } else {
        mesh.submeshes
            .iter()
            .map(|s| {
                (
                    s.first_index as usize,
                    (s.first_index + s.index_count) as usize,
                )
            })
            .collect()
    };
    for (start, end) in &ranges {
        let range = &mut indices[*start..*end];
        if range.len() < 3 {
            continue;
        }
        let cached = meshopt::optimize_vertex_cache(range, vertices_in);
        range.copy_from_slice(&cached);
        meshopt::optimize_overdraw_in_place_decoder(range, &mesh.positions, 1.05);
    }

    // Vertex fetch: number vertices by first use.
    let mut remap = vec![u32::MAX; vertices_in];
    let mut order = Vec::new();
    for index in &mut indices {
        let old = *index as usize;
        if remap[old] == u32::MAX {
            remap[old] = order.len() as u32;
            order.push(old);
        }
        *index = remap[old];
    }
    let pick = |stream_len: usize| stream_len != 0;
    let mut out = MeshIr {
        name: mesh.name.clone(),
        indices,
        submeshes: mesh.submeshes.clone(),
        lightmap_resolution: mesh.lightmap_resolution,
        ..MeshIr::default()
    };
    out.positions = order.iter().map(|v| mesh.positions[*v]).collect();
    if pick(mesh.normals.len()) {
        out.normals = order.iter().map(|v| mesh.normals[*v]).collect();
    }
    if pick(mesh.tangents.len()) {
        out.tangents = order.iter().map(|v| mesh.tangents[*v]).collect();
    }
    if pick(mesh.uv0.len()) {
        out.uv0 = order.iter().map(|v| mesh.uv0[*v]).collect();
    }
    if pick(mesh.uv1.len()) {
        out.uv1 = order.iter().map(|v| mesh.uv1[*v]).collect();
    }
    if pick(mesh.colors.len()) {
        out.colors = order.iter().map(|v| mesh.colors[*v]).collect();
    }
    if pick(mesh.joints.len()) {
        out.joints = order.iter().map(|v| mesh.joints[*v]).collect();
        out.weights = order.iter().map(|v| mesh.weights[*v]).collect();
    }
    out.morph_targets = mesh
        .morph_targets
        .iter()
        .map(|t| MorphTargetIr {
            name: t.name.clone(),
            deltas: order.iter().map(|v| t.deltas[*v]).collect(),
            normal_deltas: if t.normal_deltas.is_empty() {
                Vec::new()
            } else {
                order.iter().map(|v| t.normal_deltas[*v]).collect()
            },
        })
        .collect();
    let stats = MeshStats {
        vertices_in,
        vertices_out: out.vertex_count(),
        acmr_before,
        acmr_after: acmr(&out.indices, out.vertex_count()),
    };
    Ok((out, stats))
}

/// How [`simplify_mesh`] reduces a mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimplifySettings {
    /// Most triangles to keep, over every submesh.
    pub max_triangles: usize,
    /// The largest distance a surface may move, as a share of the mesh's extent (0.01 is 1%).
    pub max_error: f32,
    /// What to do when `max_error` stops the careful pass above `max_triangles`: `true` finishes
    /// with meshoptimizer's sloppy pass, which ignores topology and always reaches the count;
    /// `false` keeps the triangles the error bound protects.
    pub force_count: bool,
}

/// What [`simplify_mesh`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SimplifyStats {
    pub triangles_in: usize,
    pub triangles_out: usize,
    /// The largest error any submesh reports, as a share of the mesh's extent.
    pub error: f32,
    /// Submeshes the sloppy pass finished.
    pub sloppy_submeshes: usize,
}

/// Reduces a mesh to at most `settings.max_triangles` triangles with meshoptimizer's simplifier.
/// [`optimize_mesh`] runs before, to weld vertices that are the same in every stream, and after,
/// to drop the vertices no triangle uses.
///
/// Each submesh keeps its material and gets a share of the triangle budget in proportion to its
/// size; a submesh left with no triangle is dropped. Submeshes are simplified one at a time, so
/// an edge two materials share can open by up to the error. Vertices are never moved or made:
/// every stream of a kept vertex (skin and blend shapes too) is what it was. A mesh already
/// within the budget is only optimised. The same mesh and settings give the same result.
#[cfg(mesh)]
pub fn simplify_mesh(
    mesh: &MeshIr,
    settings: &SimplifySettings,
) -> Result<(MeshIr, SimplifyStats), AssetError> {
    mesh.validate()?;
    if !settings.max_error.is_finite() || settings.max_error < 0.0 {
        return Err(AssetError::Mesh(format!(
            "{}: the simplifier's error bound must be zero or more",
            mesh.name
        )));
    }
    let triangles_in = mesh.triangle_count();
    let mut stats = SimplifyStats {
        triangles_in,
        triangles_out: triangles_in,
        ..SimplifyStats::default()
    };
    // Weld first: the simplifier treats two vertices at one position as a seam it must keep,
    // so a mesh with a vertex per corner would not reduce at all.
    let (welded, _) = optimize_mesh(mesh)?;
    if triangles_in <= settings.max_triangles {
        return Ok((welded, stats));
    }
    let mesh = &welded;
    let whole = [Submesh {
        first_index: 0,
        index_count: mesh.indices.len() as u32,
        material: None,
    }];
    let ranges = if mesh.submeshes.is_empty() {
        &whole[..]
    } else {
        &mesh.submeshes[..]
    };
    if ranges.iter().any(|s| !s.index_count.is_multiple_of(3)) {
        return Err(AssetError::Mesh(format!(
            "{}: a submesh's index count is not a multiple of 3",
            mesh.name
        )));
    }
    let bytes: Vec<u8> = mesh
        .positions
        .iter()
        .flat_map(|p| p.iter().flat_map(|c| c.to_le_bytes()))
        .collect();
    let adapter = meshopt::VertexDataAdapter::new(&bytes, 12, 0)
        .map_err(|e| AssetError::Mesh(format!("{}: {e}", mesh.name)))?;
    // Triangles the submeshes cover; the budget is shared out over these, in whole triangles.
    let covered: u64 = ranges.iter().map(|s| u64::from(s.index_count / 3)).sum();
    let mut indices = Vec::new();
    let mut submeshes = Vec::new();
    for sub in ranges {
        let start = sub.first_index as usize;
        let source = &mesh.indices[start..start + sub.index_count as usize];
        let triangles = u64::from(sub.index_count / 3);
        if triangles == 0 {
            continue;
        }
        let share = (settings.max_triangles as u64 * triangles / covered.max(1)) as usize;
        let target = share * 3;
        let mut error = 0.0f32;
        let mut kept = if source.len() <= target {
            source.to_vec()
        } else {
            meshopt::simplify(
                source,
                &adapter,
                target,
                settings.max_error,
                meshopt::SimplifyOptions::None,
                Some(&mut error),
            )
        };
        if kept.len() > target && settings.force_count {
            let mut sloppy_error = 0.0f32;
            kept = if target == 0 {
                Vec::new()
            } else {
                meshopt::simplify_sloppy(&kept, &adapter, target, 1.0, Some(&mut sloppy_error))
            };
            // The sloppy pass may stop a triangle or two over; the budget is a hard cap.
            kept.truncate(target);
            error = error.max(sloppy_error);
            stats.sloppy_submeshes += 1;
        }
        stats.error = stats.error.max(error);
        if kept.is_empty() {
            continue;
        }
        submeshes.push(Submesh {
            first_index: indices.len() as u32,
            index_count: kept.len() as u32,
            material: sub.material,
        });
        indices.extend(kept);
    }
    let mut reduced = mesh.clone();
    reduced.indices = indices;
    reduced.submeshes = if mesh.submeshes.is_empty() {
        Vec::new()
    } else {
        submeshes
    };
    let (out, _) = optimize_mesh(&reduced)?;
    stats.triangles_out = out.triangle_count();
    Ok((out, stats))
}

#[cfg(mesh)]
fn vertex_key(mesh: &MeshIr, v: usize, key: &mut Vec<u32>) {
    let bits = |key: &mut Vec<u32>, values: &[f32]| {
        key.extend(
            values
                .iter()
                .map(|f| if *f == 0.0 { 0 } else { f.to_bits() }),
        )
    };
    bits(key, &mesh.positions[v]);
    if let Some(n) = mesh.normals.get(v) {
        bits(key, n);
    }
    if let Some(t) = mesh.tangents.get(v) {
        bits(key, t);
    }
    if let Some(uv) = mesh.uv0.get(v) {
        bits(key, uv);
    }
    if let Some(uv) = mesh.uv1.get(v) {
        bits(key, uv);
    }
    if let Some(c) = mesh.colors.get(v) {
        bits(key, c);
    }
    if let Some(j) = mesh.joints.get(v) {
        key.extend(j.iter().map(|j| u32::from(*j)));
    }
    if let Some(w) = mesh.weights.get(v) {
        bits(key, w);
    }
    // Vertices that move apart under a blend shape stay apart.
    for target in &mesh.morph_targets {
        bits(key, &target.deltas[v]);
        if let Some(n) = target.normal_deltas.get(v) {
            bits(key, n);
        }
    }
}

/// Average cache miss ratio with a 16-entry FIFO cache.
#[cfg(mesh)]
pub fn acmr(indices: &[u32], vertex_count: usize) -> f32 {
    if indices.len() < 3 || vertex_count == 0 {
        return 0.0;
    }
    meshopt::analyze_vertex_cache(indices, vertex_count, 16, 0, 0).acmr
}

// --- Cooked mesh (MSH2) ---

const HAS_NORMALS: u8 = 1;
const HAS_TANGENTS: u8 = 2;
const HAS_UV0: u8 = 4;
const HAS_UV1: u8 = 8;
const HAS_COLORS: u8 = 16;
const HAS_SKIN: u8 = 32;
const WIDE_INDICES: u8 = 64;
const HAS_MORPHS: u8 = 128;

fn snorm16(v: f32) -> u16 {
    ((v.clamp(-1.0, 1.0) * 32767.0).round() as i16) as u16
}
fn from_snorm16(v: u16) -> f32 {
    (f32::from(v as i16) / 32767.0).max(-1.0)
}
fn unorm16(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0).round() as u16
}
fn from_unorm16(v: u16) -> f32 {
    f32::from(v) / 65535.0
}

/// Writes the cooked mesh: f32 positions and UVs, snorm16 normals and tangents, unorm16
/// colours and weights, u16 joints, u16 indices when they fit, and its meshlets
/// ([`build_meshlets`]).
#[cfg(mesh)]
pub fn encode_cooked_mesh(mesh: &MeshIr) -> Result<Vec<u8>, AssetError> {
    mesh.validate()?;
    let meshlets = build_meshlets(mesh);
    encode_mesh(mesh, Some(&meshlets))
}

/// [`encode_cooked_mesh`] with the meshlets given, or none.
pub fn encode_cooked_mesh_with(
    mesh: &MeshIr,
    meshlets: Option<&Meshlets>,
) -> Result<Vec<u8>, AssetError> {
    mesh.validate()?;
    encode_mesh(mesh, meshlets)
}

fn encode_mesh(mesh: &MeshIr, meshlets: Option<&Meshlets>) -> Result<Vec<u8>, AssetError> {
    let n = mesh.vertex_count();
    let mut flags = 0u8;
    for (has, flag) in [
        (!mesh.normals.is_empty(), HAS_NORMALS),
        (!mesh.tangents.is_empty(), HAS_TANGENTS),
        (!mesh.uv0.is_empty(), HAS_UV0),
        (!mesh.uv1.is_empty(), HAS_UV1),
        (!mesh.colors.is_empty(), HAS_COLORS),
        (mesh.is_skinned(), HAS_SKIN),
        (n > 65536, WIDE_INDICES),
        (!mesh.morph_targets.is_empty(), HAS_MORPHS),
    ] {
        if has {
            flags |= flag;
        }
    }
    let version = if mesh.lightmap_resolution == 0 {
        MSH2_VERSION
    } else {
        MSH2_LIGHTMAP_VERSION
    };
    let mut w = Writer::with_magic(MSH2_MAGIC, version);
    w.str(&mesh.name);
    w.u8(flags);
    let (min, max) = mesh.bounds().unwrap_or(([0.0; 3], [0.0; 3]));
    w.put(&min);
    w.put(&max);
    w.len(n);
    w.len(mesh.indices.len());
    w.put(&mesh.submeshes);
    for p in &mesh.positions {
        w.put(p);
    }
    for n in &mesh.normals {
        for c in n {
            w.u16(snorm16(*c));
        }
    }
    for t in &mesh.tangents {
        for c in t {
            w.u16(snorm16(*c));
        }
    }
    for uv in mesh.uv0.iter().chain(&mesh.uv1) {
        w.put(uv);
    }
    for c in &mesh.colors {
        for v in c {
            w.u16(unorm16(*v));
        }
    }
    for (j, wt) in mesh.joints.iter().zip(&mesh.weights) {
        w.put(j);
        w.put(&quantize_weights(*wt));
    }
    for i in &mesh.indices {
        if flags & WIDE_INDICES != 0 {
            w.u32(*i);
        } else {
            w.u16(*i as u16);
        }
    }
    match meshlets {
        None => w.u8(0),
        Some(m) => {
            w.u8(1);
            w.len(m.meshlets.len());
            for l in &m.meshlets {
                for v in [
                    l.submesh,
                    l.vertex_offset,
                    l.vertex_count,
                    l.triangle_offset,
                    l.triangle_count,
                ] {
                    w.u32(v);
                }
                w.put(&l.center);
                w.f32(l.radius);
                w.put(&l.cone_apex);
                w.put(&l.cone_axis);
                w.f32(l.cone_cutoff);
            }
            w.len(m.vertices.len());
            for v in &m.vertices {
                w.u32(*v);
            }
            w.len(m.triangles.len());
            for t in &m.triangles {
                w.u8(*t);
            }
        }
    }
    if flags & HAS_MORPHS != 0 {
        w.len(mesh.morph_targets.len());
        for target in &mesh.morph_targets {
            w.str(&target.name);
            write_deltas(&mut w, &target.deltas);
            write_deltas(&mut w, &target.normal_deltas);
        }
    }
    if version == MSH2_LIGHTMAP_VERSION {
        w.u32(mesh.lightmap_resolution);
    }
    Ok(w.finish())
}

/// Four skin weights as unorm16 that sum to exactly 65535: the rounding error goes to the
/// largest. Weights that sum to more than that error can absorb (past about 2) are first scaled
/// down in proportion, so the written weights always sum to one and writing a decoded mesh
/// again gives the same bytes.
fn quantize_weights(weights: [f32; 4]) -> [u16; 4] {
    let mut q = weights.map(unorm16);
    let sum: u64 = q.iter().map(|v| u64::from(*v)).sum();
    let big = |q: &[u16; 4]| {
        q.iter()
            .enumerate()
            .max_by_key(|(_, v)| **v)
            .map_or(0, |(i, _)| i)
    };
    if sum - u64::from(q[big(&q)]) > 65535 {
        q = q.map(|v| ((u64::from(v) * 65535 + sum / 2) / sum) as u16);
    }
    let sum: i32 = q.iter().map(|v| i32::from(*v)).sum();
    let at = big(&q);
    q[at] = (i32::from(q[at]) + 65535 - sum).clamp(0, 65535) as u16;
    q
}

/// Offsets as snorm16 of the largest component: the scale, then three values per vertex. An
/// empty stream is a scale of zero and nothing else.
fn write_deltas(w: &mut Writer, deltas: &[[f32; 3]]) {
    let largest = deltas.iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
    if deltas.is_empty() {
        w.f32(0.0);
        return;
    }
    // A zero target still writes its values, so the reader knows the stream is there.
    let scale = if largest > 0.0 { largest } else { 1.0 };
    w.f32(scale);
    for d in deltas {
        for c in d {
            w.u16(snorm16(c / scale));
        }
    }
}

fn read_deltas(r: &mut Reader<'_>, n: usize) -> Result<Vec<[f32; 3]>, AssetError> {
    let scale = r.f32()?;
    if scale == 0.0 {
        return Ok(Vec::new());
    }
    if !scale.is_finite() || scale < 0.0 || n.saturating_mul(6) > r.remaining() {
        return Err(r.err("morph offsets past the end").into());
    }
    (0..n)
        .map(|_| Ok([r.u16()?, r.u16()?, r.u16()?].map(|v| from_snorm16(v) * scale)))
        .collect()
}

/// Reads a cooked mesh back into [`MeshIr`] with dequantised streams.
pub fn decode_cooked_mesh(bytes: &[u8]) -> Result<MeshIr, AssetError> {
    decode_cooked_mesh_with_meshlets(bytes).map(|(mesh, _)| mesh)
}

/// Reads a cooked mesh and its meshlets: `None` for a version 1 file or one written without
/// them. Every meshlet is checked against the mesh.
pub fn decode_cooked_mesh_with_meshlets(
    bytes: &[u8],
) -> Result<(MeshIr, Option<Meshlets>), AssetError> {
    // A mesh with LODs (IO-26) holds its cooked mesh in a LOD set or a package level.
    let payload = crate::mesh_lod::cooked_mesh_payload(bytes)?;
    let bytes = payload.as_ref();
    let (mut r, version) =
        Reader::with_magic(bytes, MSH2_MAGIC, MSH2_LIGHTMAP_VERSION, "cooked mesh")?;
    let name = r.str()?;
    let flags = r.u8()?;
    let _min: [f32; 3] = r.get()?;
    let _max: [f32; 3] = r.get()?;
    let n = r.len(12)?;
    let index_count = r.len(2)?;
    let submeshes: Vec<Submesh> = r.get()?;
    let mut mesh = MeshIr {
        name,
        submeshes,
        ..MeshIr::default()
    };
    mesh.positions = (0..n).map(|_| r.get()).collect::<Result<_, _>>()?;
    if flags & HAS_NORMALS != 0 {
        mesh.normals = (0..n)
            .map(|_| Ok([r.u16()?, r.u16()?, r.u16()?].map(from_snorm16)))
            .collect::<Result<_, AssetError>>()?;
    }
    if flags & HAS_TANGENTS != 0 {
        mesh.tangents = (0..n)
            .map(|_| Ok([r.u16()?, r.u16()?, r.u16()?, r.u16()?].map(from_snorm16)))
            .collect::<Result<_, AssetError>>()?;
    }
    if flags & HAS_UV0 != 0 {
        mesh.uv0 = (0..n).map(|_| r.get()).collect::<Result<_, _>>()?;
    }
    if flags & HAS_UV1 != 0 {
        mesh.uv1 = (0..n).map(|_| r.get()).collect::<Result<_, _>>()?;
    }
    if flags & HAS_COLORS != 0 {
        mesh.colors = (0..n)
            .map(|_| Ok([r.u16()?, r.u16()?, r.u16()?, r.u16()?].map(from_unorm16)))
            .collect::<Result<_, AssetError>>()?;
    }
    if flags & HAS_SKIN != 0 {
        for _ in 0..n {
            mesh.joints.push(r.get()?);
            let q: [u16; 4] = r.get()?;
            mesh.weights.push(q.map(from_unorm16));
        }
    }
    let wide = flags & WIDE_INDICES != 0;
    if index_count.saturating_mul(if wide { 4 } else { 2 }) > r.remaining() {
        return Err(r.err("index count past the end").into());
    }
    mesh.indices = (0..index_count)
        .map(|_| {
            if wide {
                r.u32()
            } else {
                r.u16().map(u32::from)
            }
        })
        .collect::<Result<_, _>>()?;
    let meshlets = if version >= 2 && r.u8()? == 1 {
        let count = r.len(20 + 12 * 3 + 8)?;
        let mut m = Meshlets::default();
        for _ in 0..count {
            let mut u = [0u32; 5];
            for v in &mut u {
                *v = r.u32()?;
            }
            let center = r.get()?;
            let radius = r.f32()?;
            let cone_apex = r.get()?;
            let cone_axis = r.get()?;
            let cone_cutoff = r.f32()?;
            m.meshlets.push(Meshlet {
                submesh: u[0],
                vertex_offset: u[1],
                vertex_count: u[2],
                triangle_offset: u[3],
                triangle_count: u[4],
                center,
                radius,
                cone_apex,
                cone_axis,
                cone_cutoff,
            });
        }
        let nv = r.len(4)?;
        m.vertices = (0..nv).map(|_| r.u32()).collect::<Result<_, _>>()?;
        let nt = r.len(1)?;
        m.triangles = (0..nt).map(|_| r.u8()).collect::<Result<_, _>>()?;
        Some(m)
    } else {
        None
    };
    if version >= 3 && flags & HAS_MORPHS != 0 {
        let count = r.len(8)?;
        for _ in 0..count {
            let name = r.str()?;
            let deltas = read_deltas(&mut r, n)?;
            let normal_deltas = read_deltas(&mut r, n)?;
            mesh.morph_targets.push(MorphTargetIr {
                name,
                deltas,
                normal_deltas,
            });
        }
    }
    if version >= MSH2_LIGHTMAP_VERSION {
        mesh.lightmap_resolution = r.u32()?;
        if mesh.lightmap_resolution == 0 || flags & HAS_UV1 == 0 {
            return Err(r
                .err("a lightmap layout without its size or its UVs")
                .into());
        }
    }
    r.end()?;
    mesh.validate()?;
    if let Some(m) = &meshlets {
        check_meshlets(&mesh, m).map_err(|why| r.err(&why))?;
    }
    Ok((mesh, meshlets))
}

/// Every meshlet within its arrays and limits, pointing at vertices the mesh has.
fn check_meshlets(mesh: &MeshIr, m: &Meshlets) -> Result<(), String> {
    let n = mesh.vertex_count() as u32;
    for (i, l) in m.meshlets.iter().enumerate() {
        let verts = (l.vertex_offset as usize)
            .checked_add(l.vertex_count as usize)
            .filter(|end| *end <= m.vertices.len());
        let tris = (l.triangle_offset as usize)
            .checked_add(l.triangle_count as usize * 3)
            .filter(|end| *end <= m.triangles.len());
        if verts.is_none()
            || tris.is_none()
            || l.vertex_count as usize > MESHLET_MAX_VERTICES
            || l.triangle_count as usize > MESHLET_MAX_TRIANGLES
        {
            return Err(format!("meshlet {i} is out of range"));
        }
        let local = &m.triangles[l.triangle_offset as usize..][..l.triangle_count as usize * 3];
        if local.iter().any(|t| u32::from(*t) >= l.vertex_count) {
            return Err(format!("meshlet {i} names a vertex it does not have"));
        }
        let own = &m.vertices[l.vertex_offset as usize..][..l.vertex_count as usize];
        if own.iter().any(|v| *v >= n) {
            return Err(format!("meshlet {i} names a vertex past the mesh"));
        }
    }
    Ok(())
}

#[cfg(all(test, mesh))]
mod tests {
    use super::*;

    /// A grid of `n` x `n` quads with duplicated vertices per quad and a shuffled order.
    fn grid(n: usize) -> MeshIr {
        let mut mesh = MeshIr {
            name: "grid".into(),
            ..MeshIr::default()
        };
        let mut quads: Vec<(usize, usize)> =
            (0..n).flat_map(|y| (0..n).map(move |x| (x, y))).collect();
        // Deterministic shuffle.
        let mut seed = 12345u64;
        for i in (1..quads.len()).rev() {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            quads.swap(i, (seed >> 33) as usize % (i + 1));
        }
        for (x, y) in quads {
            let base = mesh.positions.len() as u32;
            for (dx, dy) in [(0, 0), (1, 0), (1, 1), (0, 1)] {
                let p = [(x + dx) as f32, 0.0, (y + dy) as f32];
                mesh.positions.push(p);
                mesh.uv0.push([p[0] / n as f32, p[2] / n as f32]);
            }
            mesh.indices
                .extend([base, base + 2, base + 1, base, base + 3, base + 2]);
        }
        mesh.normals = generate_normals(&mesh.positions, &mesh.indices);
        mesh.tangents = vec![[1.0, 0.0, 0.0, 1.0]; mesh.positions.len()];
        mesh.submeshes.push(Submesh {
            first_index: 0,
            index_count: mesh.indices.len() as u32,
            material: Some(0),
        });
        mesh
    }

    /// The largest distance from a vertex of `mesh` to the plane y = 0.
    fn off_plane(mesh: &MeshIr) -> f32 {
        mesh.positions.iter().fold(0.0, |m, p| m.max(p[1].abs()))
    }

    #[test]
    fn simplify_reaches_the_triangle_budget_and_keeps_the_shape() {
        let mesh = grid(32);
        assert_eq!(mesh.triangle_count(), 2048);
        let settings = SimplifySettings {
            max_triangles: 200,
            max_error: 0.01,
            force_count: false,
        };
        let (out, stats) = simplify_mesh(&mesh, &settings).unwrap();
        out.validate().unwrap();
        assert_eq!(stats.triangles_in, 2048);
        assert_eq!(stats.triangles_out, out.triangle_count());
        // A flat grid loses nothing, so the careful pass gets there on its own.
        assert!(out.triangle_count() <= 200, "{}", out.triangle_count());
        assert!(out.triangle_count() >= 2);
        assert_eq!(stats.sloppy_submeshes, 0);
        assert!(stats.error <= 0.01);
        // Still the same square, still flat, and no vertex nothing draws.
        assert_eq!(out.bounds(), mesh.bounds());
        assert_eq!(off_plane(&out), 0.0);
        let used: std::collections::BTreeSet<u32> = out.indices.iter().copied().collect();
        assert_eq!(used.len(), out.vertex_count());
        assert_eq!(out.normals.len(), out.vertex_count());
        assert_eq!(out.uv0.len(), out.vertex_count());
        assert_eq!(out.submeshes.len(), 1);
        assert_eq!(out.submeshes[0].material, Some(0));
        assert_eq!(out.submeshes[0].index_count as usize, out.indices.len());
    }

    #[test]
    fn simplify_shares_the_budget_between_submeshes() {
        // Two grids side by side, one four times the triangles of the other.
        let mut mesh = grid(16);
        let small = grid(8);
        let base = mesh.positions.len() as u32;
        let first = mesh.indices.len() as u32;
        mesh.positions
            .extend(small.positions.iter().map(|p| [p[0] + 100.0, p[1], p[2]]));
        mesh.normals.extend(&small.normals);
        mesh.tangents.extend(&small.tangents);
        mesh.uv0.extend(&small.uv0);
        mesh.indices.extend(small.indices.iter().map(|i| i + base));
        mesh.submeshes.push(Submesh {
            first_index: first,
            index_count: small.indices.len() as u32,
            material: Some(7),
        });
        let settings = SimplifySettings {
            max_triangles: 100,
            max_error: 0.05,
            force_count: true,
        };
        let (out, stats) = simplify_mesh(&mesh, &settings).unwrap();
        out.validate().unwrap();
        assert!(stats.triangles_out <= 100);
        assert_eq!(out.submeshes.len(), 2);
        assert_eq!(out.submeshes[0].material, Some(0));
        assert_eq!(out.submeshes[1].material, Some(7));
        // 512 and 128 triangles share 100 as 80 and 20.
        assert!(out.submeshes[0].index_count / 3 <= 80);
        assert!(out.submeshes[1].index_count / 3 <= 20);
        assert!(out.submeshes[1].index_count >= 3);
        // The second submesh still draws the second grid.
        let s = out.submeshes[1];
        let range = s.first_index as usize..(s.first_index + s.index_count) as usize;
        assert!(out.indices[range]
            .iter()
            .all(|i| out.positions[*i as usize][0] >= 100.0));
    }

    /// A grid with a bump on every other vertex: nothing can go without moving the surface.
    fn bumpy(n: usize) -> MeshIr {
        let mut mesh = MeshIr::default();
        for y in 0..=n {
            for x in 0..=n {
                let h = if (x + y) % 2 == 0 { 0.0 } else { 0.5 };
                mesh.positions.push([x as f32, h, y as f32]);
            }
        }
        let at = |x: usize, y: usize| (y * (n + 1) + x) as u32;
        for y in 0..n {
            for x in 0..n {
                mesh.indices.extend([
                    at(x, y),
                    at(x + 1, y + 1),
                    at(x + 1, y),
                    at(x, y),
                    at(x, y + 1),
                    at(x + 1, y + 1),
                ]);
            }
        }
        mesh.normals = generate_normals(&mesh.positions, &mesh.indices);
        mesh
    }

    #[test]
    fn simplify_stops_at_the_error_bound_unless_the_count_is_forced() {
        let mesh = bumpy(16);
        let careful = SimplifySettings {
            max_triangles: 40,
            max_error: 0.001,
            force_count: false,
        };
        let (kept, stats) = simplify_mesh(&mesh, &careful).unwrap();
        assert!(kept.triangle_count() > 40, "{}", kept.triangle_count());
        assert!(stats.error <= 0.001);
        assert_eq!(stats.sloppy_submeshes, 0);
        let forced = SimplifySettings {
            force_count: true,
            ..careful
        };
        let (out, stats) = simplify_mesh(&mesh, &forced).unwrap();
        out.validate().unwrap();
        assert!(out.triangle_count() <= 40, "{}", out.triangle_count());
        assert!(out.triangle_count() > 0);
        assert_eq!(stats.sloppy_submeshes, 1);
        assert!(stats.error > 0.001);
        // No submesh list in, none out.
        assert!(out.submeshes.is_empty());
    }

    #[test]
    fn simplify_only_optimises_a_mesh_within_the_budget() {
        let mesh = grid(4);
        let settings = SimplifySettings {
            max_triangles: 32,
            max_error: 0.5,
            force_count: true,
        };
        let (out, stats) = simplify_mesh(&mesh, &settings).unwrap();
        assert_eq!(out, optimize_mesh(&mesh).unwrap().0);
        assert_eq!((stats.triangles_in, stats.triangles_out), (32, 32));
        assert_eq!(stats.error, 0.0);
    }

    #[test]
    fn simplify_repeats_and_refuses_bad_input() {
        let mesh = grid(24);
        let settings = SimplifySettings {
            max_triangles: 150,
            max_error: 0.02,
            force_count: true,
        };
        let first = simplify_mesh(&mesh, &settings).unwrap();
        assert_eq!(simplify_mesh(&mesh, &settings).unwrap(), first);
        let bad = SimplifySettings {
            max_error: f32::NAN,
            ..settings
        };
        assert!(simplify_mesh(&mesh, &bad).is_err());
        let mut broken = mesh.clone();
        broken.indices.push(0);
        assert!(simplify_mesh(&broken, &settings).is_err());
        // A budget of nothing leaves nothing.
        let none = SimplifySettings {
            max_triangles: 0,
            ..settings
        };
        let (out, stats) = simplify_mesh(&mesh, &none).unwrap();
        assert_eq!((out.triangle_count(), out.vertex_count()), (0, 0));
        assert_eq!(stats.triangles_out, 0);
    }

    #[test]
    fn normals_and_tangents_are_generated() {
        let mut mesh = grid(2);
        mesh.tangents = generate_tangents(&mesh.positions, &mesh.normals, &mesh.uv0, &mesh.indices);
        for n in &mesh.normals {
            assert!((n[1] - 1.0).abs() < 1e-6, "{n:?}");
        }
        for t in &mesh.tangents {
            assert!((t[0] - 1.0).abs() < 1e-5, "{t:?}");
            assert!(t[3] == 1.0 || t[3] == -1.0);
        }
    }

    #[test]
    fn tangents_follow_uvs_and_mirrored_vertices_split() {
        // A strip of two quads in the XZ plane facing +Y, sharing the middle edge. The right
        // quad's U runs backwards (a mirrored UV island sharing its seam with the left one).
        let positions = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [2.0, 0.0, 1.0],
        ];
        let normals = vec![[0.0, 1.0, 0.0]; 6];
        let uvs = vec![
            [0.0, 0.0],
            [1.0, 0.0],
            [0.0, 0.0],
            [0.0, 1.0],
            [1.0, 1.0],
            [0.0, 1.0],
        ];
        let mut indices = vec![0, 3, 1, 1, 3, 4, 1, 4, 2, 2, 4, 5];
        let copies = split_mirrored_vertices(&uvs, &mut indices);
        assert_eq!(copies, vec![1, 4], "the seam's two vertices are copied");
        // The left quad's UVs wind backwards relative to its triangles, so it is the one moved.
        assert_eq!(
            &indices[..6],
            &[0, 3, 6, 6, 3, 7],
            "the left quad moves to the copies"
        );
        assert_eq!(
            &indices[6..],
            &[1, 4, 2, 2, 4, 5],
            "the right quad keeps its vertices"
        );
        let mut positions = positions;
        let mut normals = normals;
        let mut uvs = uvs;
        for c in &copies {
            positions.push(positions[*c as usize]);
            normals.push(normals[*c as usize]);
            uvs.push(uvs[*c as usize]);
        }
        let t = generate_tangents(&positions, &normals, &uvs, &indices);
        // V runs along +Z, so the bitangent points along -Z: on the left, cross(+Y, +X) = -Z
        // gives w = +1; on the mirrored right, cross(+Y, -X) = +Z gives w = -1.
        for v in [0, 3, 6, 7] {
            assert!(
                (t[v][0] - 1.0).abs() < 1e-5 && t[v][3] == 1.0,
                "left {v}: {:?}",
                t[v]
            );
        }
        for v in [1, 2, 4, 5] {
            assert!(
                (t[v][0] + 1.0).abs() < 1e-5 && t[v][3] == -1.0,
                "right {v}: {:?}",
                t[v]
            );
        }

        // Without the split the seam averages to nothing useful but still gives a unit tangent.
        let mut unsplit = vec![0, 3, 1, 1, 3, 4, 1, 4, 2, 2, 4, 5];
        let t = generate_tangents(&positions[..6], &normals[..6], &uvs[..6], &unsplit);
        for v in &t {
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            assert!((len - 1.0).abs() < 1e-5 && v[1].abs() < 1e-5, "{v:?}");
        }
        assert!(split_mirrored_vertices(&uvs[..2], &mut unsplit[..0]).is_empty());
    }

    #[test]
    fn tangents_are_weighted_by_corner_angle() {
        // A fan of thin and wide triangles around one vertex: the result does not lean towards
        // whichever triangle is biggest, and it stays in the surface's plane.
        let positions = vec![
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 0.0, 0.1],
            [0.0, 0.0, 1.0],
        ];
        let normals = vec![[0.0, 1.0, 0.0]; 4];
        let uvs = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 0.1], [0.0, 1.0]];
        let indices = vec![0, 2, 1, 0, 3, 2];
        let t = generate_tangents(&positions, &normals, &uvs, &indices);
        for v in &t {
            assert!((v[0] - 1.0).abs() < 1e-4 && v[3] == 1.0, "{v:?}");
        }
    }

    #[test]
    fn optimisation_dedups_and_improves_the_cache() {
        let mesh = grid(24);
        let (out, stats) = optimize_mesh(&mesh).unwrap();
        out.validate().unwrap();
        assert_eq!(stats.vertices_in, 24 * 24 * 4);
        assert_eq!(stats.vertices_out, 25 * 25, "shared corners merge");
        assert!(stats.acmr_after < stats.acmr_before, "{stats:?}");
        assert_eq!(out.triangle_count(), mesh.triangle_count());
        // Vertices are numbered by first use.
        let mut seen = 0;
        for i in &out.indices {
            assert!(*i <= seen);
            if *i == seen {
                seen += 1;
            }
        }
        // Every triangle still covers the same positions.
        let tri = |m: &MeshIr, t: usize| {
            let mut p: Vec<[i32; 3]> = (0..3)
                .map(|k| m.positions[m.indices[t * 3 + k] as usize].map(|v| v as i32))
                .collect();
            p.sort();
            p
        };
        let mut before: Vec<_> = (0..mesh.triangle_count()).map(|t| tri(&mesh, t)).collect();
        let mut after: Vec<_> = (0..out.triangle_count()).map(|t| tri(&out, t)).collect();
        before.sort();
        after.sort();
        assert_eq!(before, after);
    }

    #[test]
    fn cooked_meshes_round_trip_within_quantisation() {
        let mut mesh = grid(3);
        mesh.colors = vec![[0.25, 0.5, 0.75, 1.0]; mesh.vertex_count()];
        mesh.joints = vec![[0, 1, 2, 3]; mesh.vertex_count()];
        mesh.weights = vec![[0.5, 0.3, 0.15, 0.05]; mesh.vertex_count()];
        let bytes = encode_cooked_mesh(&mesh).unwrap();
        let back = decode_cooked_mesh(&bytes).unwrap();
        assert_eq!(back.positions, mesh.positions);
        assert_eq!(back.uv0, mesh.uv0);
        assert_eq!(back.indices, mesh.indices);
        assert_eq!(back.submeshes, mesh.submeshes);
        let close =
            |a: &[f32], b: &[f32], tol: f32| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol);
        for (a, b) in back.normals.iter().zip(&mesh.normals) {
            assert!(close(a, b, 1.0 / 32767.0));
        }
        for (a, b) in back.colors.iter().zip(&mesh.colors) {
            assert!(close(a, b, 1.0 / 65535.0));
        }
        for w in &back.weights {
            let sum: f32 = w.iter().sum();
            assert!((sum - 1.0).abs() < 1e-6);
        }
        assert_eq!(
            encode_cooked_mesh(&back).unwrap(),
            bytes,
            "re-cooking is stable"
        );
        for cut in [0, 5, bytes.len() / 2, bytes.len() - 1] {
            assert!(decode_cooked_mesh(&bytes[..cut]).is_err());
        }
    }

    /// Two submeshes: the grid's first half and second half of its triangles.
    fn split_grid(n: usize) -> MeshIr {
        let (mut mesh, _) = optimize_mesh(&grid(n)).unwrap();
        let half = (mesh.indices.len() / 6) * 3;
        mesh.submeshes = vec![
            Submesh {
                first_index: 0,
                index_count: half as u32,
                material: Some(0),
            },
            Submesh {
                first_index: half as u32,
                index_count: (mesh.indices.len() - half) as u32,
                material: Some(1),
            },
        ];
        mesh
    }

    /// A triangle with its smallest index first, so a rotated copy compares equal.
    fn canonical(t: [u32; 3]) -> [u32; 3] {
        let k = (0..3).min_by_key(|i| t[*i]).unwrap();
        [t[k], t[(k + 1) % 3], t[(k + 2) % 3]]
    }

    #[test]
    fn meshlets_cover_every_triangle_once() {
        let mesh = split_grid(24);
        let m = build_meshlets(&mesh);
        assert!(m.meshlets.len() > 1);
        for (s, sub) in mesh.submeshes.iter().enumerate() {
            let range = sub.first_index as usize..(sub.first_index + sub.index_count) as usize;
            let mut want: Vec<[u32; 3]> = mesh.indices[range]
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| canonical(*t))
                .collect();
            let mut got: Vec<[u32; 3]> = (0..m.meshlets.len())
                .filter(|i| m.meshlets[*i].submesh == s as u32)
                .flat_map(|i| m.triangle_indices(i).collect::<Vec<_>>())
                .map(canonical)
                .collect();
            want.sort_unstable();
            got.sort_unstable();
            assert_eq!(got, want, "submesh {s}");
        }
        // Deterministic.
        assert_eq!(build_meshlets(&mesh), m);
    }

    #[test]
    fn an_index_past_the_last_vertex_gives_no_meshlets() {
        let mut mesh = split_grid(4);
        assert!(!build_meshlets(&mesh).meshlets.is_empty());
        let past = mesh.positions.len() as u32 + 1_000_000;
        mesh.indices[1] = past;
        assert!(mesh.validate().is_err());
        assert_eq!(build_meshlets(&mesh), Meshlets::default());
    }

    #[test]
    fn a_submesh_that_is_not_whole_triangles_is_skipped() {
        let mut mesh = split_grid(4);
        let n = mesh.indices.len() as u32;
        assert!(n >= 12 && n.is_multiple_of(3));
        // 4 + 2 indices at the end: the total is still whole triangles, so `validate` passes.
        mesh.submeshes = vec![
            Submesh {
                first_index: 0,
                index_count: n - 6,
                material: None,
            },
            Submesh {
                first_index: n - 6,
                index_count: 4,
                material: None,
            },
            Submesh {
                first_index: n - 2,
                index_count: 2,
                material: None,
            },
        ];
        let m = build_meshlets(&mesh);
        assert!(!m.meshlets.is_empty());
        assert!(m.meshlets.iter().all(|l| l.submesh == 0));
    }

    #[test]
    fn meshlet_limits_hold() {
        let mesh = split_grid(24);
        let m = build_meshlets(&mesh);
        for (i, l) in m.meshlets.iter().enumerate() {
            assert!(l.vertex_count as usize <= MESHLET_MAX_VERTICES);
            assert!((1..=MESHLET_MAX_TRIANGLES).contains(&(l.triangle_count as usize)));
            let verts = &m.vertices[l.vertex_offset as usize..][..l.vertex_count as usize];
            let mut unique = verts.to_vec();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(unique.len(), verts.len(), "meshlet {i} repeats a vertex");
            // The sphere holds every vertex, and the flat grid's cone is tight around +Y.
            for v in verts {
                let p = mesh.positions[*v as usize];
                let d = (0..3)
                    .map(|k| (p[k] - l.center[k]).powi(2))
                    .sum::<f32>()
                    .sqrt();
                assert!(d <= l.radius + 1e-3, "meshlet {i}: {d} > {}", l.radius);
            }
            assert!(l.cone_axis[1].abs() > 0.99, "{:?}", l.cone_axis);
            assert!(l.cone_cutoff < 0.1, "{}", l.cone_cutoff);
        }
        // They survive the cooked file.
        let bytes = encode_cooked_mesh(&mesh).unwrap();
        let (back, meshlets) = decode_cooked_mesh_with_meshlets(&bytes).unwrap();
        assert_eq!(meshlets.as_ref(), Some(&m));
        assert_eq!(back.indices, mesh.indices);
        // A meshlet that points past its own vertices is refused.
        let mut bad = m.clone();
        let t = bad.meshlets[0].triangle_offset as usize;
        bad.triangles[t] = 200;
        let bytes = encode_cooked_mesh_with(&mesh, Some(&bad)).unwrap();
        assert!(decode_cooked_mesh_with_meshlets(&bytes).is_err());
    }

    #[test]
    fn old_msh2_still_loads() {
        let (mesh, _) = optimize_mesh(&grid(4)).unwrap();
        // A version 1 file is a version 2 file without the meshlet byte.
        let mut v1 = encode_cooked_mesh_with(&mesh, None).unwrap();
        assert_eq!(v1.pop(), Some(0));
        v1[4..6].copy_from_slice(&1u16.to_le_bytes());
        let (back, meshlets) = decode_cooked_mesh_with_meshlets(&v1).unwrap();
        assert!(meshlets.is_none());
        assert_eq!(
            back,
            decode_cooked_mesh(&encode_cooked_mesh(&mesh).unwrap()).unwrap()
        );
        // A version this build does not know is refused.
        let mut v5 = v1.clone();
        v5[4..6].copy_from_slice(&5u16.to_le_bytes());
        assert!(decode_cooked_mesh(&v5).is_err());
    }

    #[test]
    fn morph_deltas_survive_cook() {
        let mut mesh = grid(3);
        let n = mesh.vertex_count();
        let lift: Vec<[f32; 3]> = mesh
            .positions
            .iter()
            .map(|p| [0.0, 0.01 * p[0] * p[2], 0.0])
            .collect();
        mesh.morph_targets = vec![
            MorphTargetIr {
                name: "lift".into(),
                normal_deltas: vec![[0.0, 0.0, -0.25]; n],
                deltas: lift,
            },
            MorphTargetIr {
                name: "still".into(),
                deltas: vec![[0.0; 3]; n],
                normal_deltas: Vec::new(),
            },
        ];
        mesh.validate().unwrap();
        let (optimised, _) = optimize_mesh(&mesh).unwrap();
        let bytes = encode_cooked_mesh(&optimised).unwrap();
        let back = decode_cooked_mesh(&bytes).unwrap();
        assert_eq!(back.morph_targets.len(), 2);
        let (lift, still) = (&back.morph_targets[0], &back.morph_targets[1]);
        assert_eq!(lift.name, "lift");
        assert_eq!(still.name, "still");
        assert!(still.normal_deltas.is_empty());
        assert!(still.deltas.iter().flatten().all(|v| *v == 0.0));
        // Each delta still belongs to its vertex, within snorm16 of the largest offset.
        let tol = 0.09 / 32767.0 + 1e-7;
        for (v, d) in lift.deltas.iter().enumerate() {
            let p = back.positions[v];
            assert!(
                (d[1] - 0.01 * p[0] * p[2]).abs() <= tol,
                "{v}: {d:?} at {p:?}"
            );
        }
        for n in &lift.normal_deltas {
            assert!((n[2] + 0.25).abs() <= 0.25 / 32767.0 + 1e-7);
        }
        assert_eq!(
            encode_cooked_mesh(&back).unwrap(),
            bytes,
            "re-cooking is stable"
        );
        for cut in [bytes.len() - 7, bytes.len() - 1] {
            assert!(decode_cooked_mesh(&bytes[..cut]).is_err());
        }
    }
}
