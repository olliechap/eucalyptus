//! Mesh processing: generated normals and tangents, vertex deduplication, meshoptimizer
//! vertex-cache and overdraw ordering, vertex-fetch ordering, and the cooked `MSH2` format.

use std::collections::HashMap;

use crate::codec::{Reader, Writer};
use crate::ir::{MeshIr, Submesh};
use crate::AssetError;

/// The mesh processor's version. Bump it on any change to cooked mesh bytes.
pub const MESH_PROCESSOR_VERSION: u32 = 1;

const MSH2_MAGIC: &[u8; 4] = b"MSH2";
const MSH2_VERSION: u16 = 1;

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

/// Tangents from UV derivatives, orthogonalised against the normal. `w` is the bitangent sign.
pub fn generate_tangents(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    uvs: &[[f32; 2]],
    indices: &[u32],
) -> Vec<[f32; 4]> {
    let n = positions.len();
    let mut tan = vec![[0.0f32; 3]; n];
    let mut bit = vec![[0.0f32; 3]; n];
    if normals.len() != n || uvs.len() != n {
        return vec![[1.0, 0.0, 0.0, 1.0]; n];
    }
    for tri in indices.as_chunks::<3>().0 {
        let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| i as usize);
        if a >= n || b >= n || c >= n {
            continue;
        }
        let e1 = sub(positions[b], positions[a]);
        let e2 = sub(positions[c], positions[a]);
        let (du1, dv1) = (uvs[b][0] - uvs[a][0], uvs[b][1] - uvs[a][1]);
        let (du2, dv2) = (uvs[c][0] - uvs[a][0], uvs[c][1] - uvs[a][1]);
        let det = du1 * dv2 - du2 * dv1;
        if det.abs() < 1e-12 || !det.is_finite() {
            continue;
        }
        let r = 1.0 / det;
        let sdir = scale(sub(scale(e1, dv2), scale(e2, dv1)), r);
        let tdir = scale(sub(scale(e2, du1), scale(e1, du2)), r);
        for v in [a, b, c] {
            tan[v] = add(tan[v], sdir);
            bit[v] = add(bit[v], tdir);
        }
    }
    (0..n)
        .map(|v| {
            let normal = normals[v];
            let t = sub(tan[v], scale(normal, dot(normal, tan[v])));
            let t = normalize(t).unwrap_or_else(|| any_perpendicular(normal));
            let w = if dot(cross(normal, t), bit[v]) < 0.0 {
                -1.0
            } else {
                1.0
            };
            [t[0], t[1], t[2], w]
        })
        .collect()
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
pub fn optimize_mesh(mesh: &MeshIr) -> Result<(MeshIr, MeshStats), AssetError> {
    mesh.validate()?;
    let vertices_in = mesh.vertex_count();
    let acmr_before = acmr(&mesh.indices, vertices_in);

    // Deduplicate on the exact bits of every stream.
    let mut first: HashMap<Vec<u32>, u32> = HashMap::new();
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
    let stats = MeshStats {
        vertices_in,
        vertices_out: out.vertex_count(),
        acmr_before,
        acmr_after: acmr(&out.indices, out.vertex_count()),
    };
    Ok((out, stats))
}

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
}

/// Average cache miss ratio with a 16-entry FIFO cache.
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
/// colours and weights, u16 joints, and u16 indices when they fit.
pub fn encode_cooked_mesh(mesh: &MeshIr) -> Result<Vec<u8>, AssetError> {
    mesh.validate()?;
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
    ] {
        if has {
            flags |= flag;
        }
    }
    let mut w = Writer::with_magic(MSH2_MAGIC, MSH2_VERSION);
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
        // Quantise so the four weights still sum to exactly 65535.
        let mut q = wt.map(unorm16);
        let sum: i32 = q.iter().map(|v| i32::from(*v)).sum();
        let (big, _) = q
            .iter()
            .enumerate()
            .max_by_key(|(_, v)| **v)
            .unwrap_or((0, &0));
        q[big] = (i32::from(q[big]) + 65535 - sum).clamp(0, 65535) as u16;
        w.put(&q);
    }
    for i in &mesh.indices {
        if flags & WIDE_INDICES != 0 {
            w.u32(*i);
        } else {
            w.u16(*i as u16);
        }
    }
    Ok(w.finish())
}

/// Reads a cooked mesh back into [`MeshIr`] with dequantised streams.
pub fn decode_cooked_mesh(bytes: &[u8]) -> Result<MeshIr, AssetError> {
    let (mut r, _) = Reader::with_magic(bytes, MSH2_MAGIC, MSH2_VERSION, "cooked mesh")?;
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
        return Err(r.err("index count past the end"));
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
    r.end()?;
    mesh.validate()?;
    Ok(mesh)
}

#[cfg(test)]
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
}
