//! What actors draw: primitive meshes made here, and meshes from glTF files with their
//! materials and textures, ready for the renderer.

use std::collections::BTreeSet;
use std::f32::consts::{PI, TAU};
use std::path::Path;

use mer_asset_pipeline::ir::{MaterialIr, Pixels, TextureSource};
use mer_renderer::MeshData;

use crate::component::MeshShape;

/// Most edges kept per mesh for the wireframe overlay.
pub const MAX_EDGES: usize = 20_000;

/// A primitive one metre across (a capsule is made at its real size; see
/// [`primitive_scale`]).
pub fn primitive(shape: MeshShape, size: [f64; 3]) -> MeshData {
    match shape {
        MeshShape::Box | MeshShape::Asset => MeshData::cube(0.5),
        MeshShape::Plane => plane(),
        MeshShape::Sphere => lathe(&sphere_profile(16), 32),
        MeshShape::Cylinder => lathe(&cylinder_profile(), 32),
        MeshShape::Capsule => {
            let radius = (size[0].max(size[2]) * 0.5).max(0.005) as f32;
            let height = (size[1] as f32).max(radius * 2.0);
            lathe(&capsule_profile(radius, height, 8), 32)
        }
    }
}

/// The instance scale that turns [`primitive`] into `size` metres.
pub fn primitive_scale(shape: MeshShape, size: [f64; 3]) -> [f64; 3] {
    match shape {
        MeshShape::Capsule | MeshShape::Asset => [1.0; 3],
        MeshShape::Plane => [size[0], 1.0, size[2]],
        MeshShape::Sphere => {
            let d = size[0];
            [
                d,
                if size[1] > 0.0 { size[1] } else { d },
                if size[2] > 0.0 { size[2] } else { d },
            ]
        }
        MeshShape::Cylinder => [size[0], size[1], size[0].max(size[2])],
        MeshShape::Box => size,
    }
}

/// A cache key for a primitive: capsules differ by size, the rest share one mesh.
pub fn primitive_key(shape: MeshShape, size: [f64; 3]) -> String {
    match shape {
        MeshShape::Capsule => format!(
            "capsule:{}:{}",
            (size[0].max(size[2]) * 1000.0).round(),
            (size[1] * 1000.0).round()
        ),
        other => other.key().to_string(),
    }
}

fn plane() -> MeshData {
    let mut mesh = MeshData::default();
    for (x, z) in [(-0.5, -0.5), (-0.5, 0.5), (0.5, 0.5), (0.5, -0.5)] {
        mesh.positions.push([x, 0.0, z]);
        mesh.normals.push([0.0, 1.0, 0.0]);
        mesh.uvs.push([x + 0.5, z + 0.5]);
    }
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    mesh
}

/// Points (radius, height) from bottom to top, with the normal's (radial, up) parts.
type Profile = Vec<([f32; 2], [f32; 2])>;

fn sphere_profile(rings: u32) -> Profile {
    (0..=rings)
        .map(|i| {
            let a = -PI * 0.5 + PI * i as f32 / rings as f32;
            ([0.5 * a.cos(), 0.5 * a.sin()], [a.cos(), a.sin()])
        })
        .collect()
}

fn cylinder_profile() -> Profile {
    vec![
        ([0.0, -0.5], [0.0, -1.0]),
        ([0.5, -0.5], [0.0, -1.0]),
        ([0.5, -0.5], [1.0, 0.0]),
        ([0.5, 0.5], [1.0, 0.0]),
        ([0.5, 0.5], [0.0, 1.0]),
        ([0.0, 0.5], [0.0, 1.0]),
    ]
}

fn capsule_profile(radius: f32, height: f32, rings: u32) -> Profile {
    let half = (height * 0.5 - radius).max(0.0);
    let mut out = Vec::new();
    for i in 0..=rings {
        let a = -PI * 0.5 + PI * 0.5 * i as f32 / rings as f32;
        out.push((
            [radius * a.cos(), -half + radius * a.sin()],
            [a.cos(), a.sin()],
        ));
    }
    for i in 0..=rings {
        let a = PI * 0.5 * i as f32 / rings as f32;
        out.push((
            [radius * a.cos(), half + radius * a.sin()],
            [a.cos(), a.sin()],
        ));
    }
    out
}

/// Spins a profile about +Y. Triangles face outwards whatever order the profile runs in.
fn lathe(profile: &Profile, segments: u32) -> MeshData {
    let mut mesh = MeshData::default();
    let columns = segments + 1;
    for (i, ([r, y], [nr, ny])) in profile.iter().enumerate() {
        for s in 0..columns {
            let a = TAU * s as f32 / segments as f32;
            let (sin, cos) = a.sin_cos();
            mesh.positions.push([r * cos, *y, r * sin]);
            mesh.normals.push([nr * cos, *ny, nr * sin]);
            mesh.uvs.push([
                s as f32 / segments as f32,
                i as f32 / (profile.len() - 1).max(1) as f32,
            ]);
        }
    }
    for i in 0..profile.len().saturating_sub(1) as u32 {
        for s in 0..segments {
            let a = i * columns + s;
            let b = a + 1;
            let c = a + columns;
            let d = c + 1;
            for tri in [[a, c, b], [b, c, d]] {
                push_outward(&mut mesh, tri);
            }
        }
    }
    mesh
}

fn push_outward(mesh: &mut MeshData, [a, b, c]: [u32; 3]) {
    let p = |i: u32| mesh.positions[i as usize];
    let sub = |x: [f32; 3], y: [f32; 3]| [x[0] - y[0], x[1] - y[1], x[2] - y[2]];
    let (pa, pb, pc) = (p(a), p(b), p(c));
    let (u, v) = (sub(pb, pa), sub(pc, pa));
    let n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    if n.iter().all(|c| c.abs() < 1e-12) {
        return;
    }
    let avg = [a, b, c]
        .iter()
        .map(|i| mesh.normals[*i as usize])
        .fold([0.0; 3], |s, m| [s[0] + m[0], s[1] + m[1], s[2] + m[2]]);
    let facing = n[0] * avg[0] + n[1] * avg[1] + n[2] * avg[2];
    if facing >= 0.0 {
        mesh.indices.extend([a, b, c]);
    } else {
        mesh.indices.extend([a, c, b]);
    }
}

/// The unique edges of a mesh, for the wireframe overlay; at most [`MAX_EDGES`].
pub fn edges(mesh: &MeshData) -> Vec<[[f32; 3]; 2]> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for tri in mesh.indices.as_chunks::<3>().0 {
        for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
            let (pa, pb) = (mesh.positions[a as usize], mesh.positions[b as usize]);
            let key = |p: [f32; 3]| p.map(|v| (v * 1.0e4).round() as i64);
            let (ka, kb) = (key(pa), key(pb));
            let k = if ka <= kb { (ka, kb) } else { (kb, ka) };
            if seen.insert(k) {
                out.push([pa, pb]);
                if out.len() >= MAX_EDGES {
                    return out;
                }
            }
        }
    }
    out
}

/// The local bounds of a mesh: (min, max).
pub fn bounds(mesh: &MeshData) -> ([f64; 3], [f64; 3]) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in &mesh.positions {
        for axis in 0..3 {
            lo[axis] = lo[axis].min(f64::from(p[axis]));
            hi[axis] = hi[axis].max(f64::from(p[axis]));
        }
    }
    if lo[0] > hi[0] {
        return ([0.0; 3], [0.0; 3]);
    }
    (lo, hi)
}

/// One drawable piece of a mesh file.
#[derive(Clone, Debug)]
pub struct MeshPart {
    pub mesh: MeshData,
    /// Index into [`MeshFile::materials`].
    pub material: Option<usize>,
}

/// An RGBA8 image a mesh file's materials use.
#[derive(Clone, Debug)]
pub struct MeshTexture {
    /// `<path>/texture<index>`, the name materials refer to.
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
    pub srgb: bool,
}

/// A mesh file flattened for drawing: its parts in the file's own coordinates.
#[derive(Clone, Debug, Default)]
pub struct MeshFile {
    pub parts: Vec<MeshPart>,
    pub materials: Vec<MaterialIr>,
    pub textures: Vec<Option<MeshTexture>>,
    pub warnings: Vec<String>,
}

impl MeshFile {
    pub fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for part in &self.parts {
            let (a, b) = bounds(&part.mesh);
            for axis in 0..3 {
                lo[axis] = lo[axis].min(a[axis]);
                hi[axis] = hi[axis].max(b[axis]);
            }
        }
        if lo[0] > hi[0] {
            return ([0.0; 3], [0.0; 3]);
        }
        (lo, hi)
    }
}

/// Reads a glTF or GLB file under `root`: every node's mesh, placed by the node transforms,
/// split by material, with the images the materials use.
pub fn load_mesh_file(root: &Path, path: &str) -> Result<MeshFile, String> {
    if Path::new(path).is_absolute() || path.split('/').any(|s| s == "..") {
        return Err(format!("{path} is not inside the project"));
    }
    let bytes = std::fs::read(root.join(path)).map_err(|e| format!("{path}: {e}"))?;
    let dir = Path::new(path)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let mut read = |rel: &str| {
        let full = root.join(&dir).join(rel);
        std::fs::read(&full)
            .map_err(|e| mer_asset_pipeline::AssetError::Gltf(format!("{rel}: {e}")))
    };
    let scene = mer_asset_pipeline::import_gltf_scene(path, &bytes, &mut read)
        .map_err(|e| format!("{path}: {e}"))?;
    let mut file = MeshFile {
        materials: scene.materials.clone(),
        warnings: scene.warnings.clone(),
        ..MeshFile::default()
    };
    // World matrices of nodes, parents first.
    let mut worlds: Vec<Option<[[f32; 4]; 4]>> = vec![None; scene.nodes.len()];
    let mut stack: Vec<(u32, [[f32; 4]; 4])> =
        scene.roots.iter().rev().map(|r| (*r, IDENTITY)).collect();
    let mut guard = 0;
    while let Some((index, parent)) = stack.pop() {
        guard += 1;
        if guard > 100_000 {
            break;
        }
        let Some(node) = scene.nodes.get(index as usize) else {
            continue;
        };
        if worlds[index as usize].is_some() {
            continue;
        }
        let world = mul(&parent, &node.transform.to_matrix());
        worlds[index as usize] = Some(world);
        for child in node.children.iter().rev() {
            stack.push((*child, world));
        }
    }
    let mut placed: Vec<(u32, [[f32; 4]; 4])> = Vec::new();
    for (node, world) in scene.nodes.iter().zip(&worlds) {
        if let (Some(mesh), Some(world)) = (node.mesh, world) {
            if node.skin.is_some() {
                file.warnings.push(format!(
                    "{}: skinned meshes draw in their bind pose",
                    node.name
                ));
            }
            placed.push((mesh, *world));
        }
    }
    if placed.is_empty() {
        // A file with meshes but no nodes: draw each mesh where it is.
        placed = (0..scene.meshes.len() as u32)
            .map(|m| (m, IDENTITY))
            .collect();
    }
    for (mesh_index, world) in &placed {
        let Some(ir) = scene.meshes.get(*mesh_index as usize) else {
            continue;
        };
        let positions: Vec<[f32; 3]> = ir.positions.iter().map(|p| point(world, *p)).collect();
        let normals: Vec<[f32; 3]> = ir.normals.iter().map(|n| normal(world, *n)).collect();
        let submeshes = if ir.submeshes.is_empty() {
            vec![(0u32, ir.indices.len() as u32, None)]
        } else {
            ir.submeshes
                .iter()
                .map(|s| (s.first_index, s.index_count, s.material))
                .collect()
        };
        for (first, count, material) in submeshes {
            let range = first as usize..(first as usize + count as usize).min(ir.indices.len());
            let mut mesh = MeshData::new(positions.clone(), ir.indices[range].to_vec());
            mesh.normals = if normals.len() == positions.len() {
                normals.clone()
            } else {
                mesh.computed_normals()
            };
            if ir.uv0.len() == positions.len() {
                mesh.uvs = ir.uv0.clone();
            }
            file.parts.push(MeshPart {
                mesh,
                material: material.map(|m| m as usize),
            });
        }
    }
    for (index, texture) in scene.textures.iter().enumerate() {
        let image = match &texture.source {
            TextureSource::Embedded(image) => Some(image.clone()),
            TextureSource::External(rel) => {
                let full = root.join(&dir).join(rel);
                match std::fs::read(&full)
                    .map_err(|e| e.to_string())
                    .and_then(|b| {
                        mer_asset_pipeline::decode_png_texture(&b).map_err(|e| e.to_string())
                    }) {
                    Ok(image) => Some(image),
                    Err(error) => {
                        file.warnings.push(format!("{rel}: {error}"));
                        None
                    }
                }
            }
        };
        file.textures.push(image.map(|image| {
            let rgba8 = match image.pixels {
                Pixels::Rgba8(bytes) => bytes,
                Pixels::RgbaF32(values) => values
                    .iter()
                    .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
                    .collect(),
            };
            MeshTexture {
                name: format!("{path}/texture{index}"),
                width: image.width,
                height: image.height,
                rgba8,
                srgb: image.srgb,
            }
        }));
    }
    if file.parts.is_empty() {
        return Err(format!("{path} holds no meshes"));
    }
    Ok(file)
}

const IDENTITY: [[f32; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// Column-major `a · b`.
fn mul(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut out = [[0.0; 4]; 4];
    for (c, column) in out.iter_mut().enumerate() {
        for (r, cell) in column.iter_mut().enumerate() {
            *cell = (0..4).map(|k| a[k][r] * b[c][k]).sum();
        }
    }
    out
}

fn point(m: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r])
}

fn normal(m: &[[f32; 4]; 4], n: [f32; 3]) -> [f32; 3] {
    // Good for rotations and uniform scale; normalised after.
    let v = [0, 1, 2].map(|r| m[0][r] * n[0] + m[1][r] * n[1] + m[2][r] * n[2]);
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-12 {
        v.map(|c| c / len)
    } else {
        [0.0, 1.0, 0.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outward(mesh: &MeshData) -> bool {
        mesh.indices.as_chunks::<3>().0.iter().all(|t| {
            let p = |i: u32| mesh.positions[i as usize];
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let n = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let centre = [
                (a[0] + b[0] + c[0]) / 3.0,
                (a[1] + b[1] + c[1]) / 3.0,
                (a[2] + b[2] + c[2]) / 3.0,
            ];
            n[0] * centre[0] + n[1] * centre[1] + n[2] * centre[2] >= -1e-6
        })
    }

    #[test]
    fn primitives_face_outwards_and_fit_their_size() {
        for shape in [MeshShape::Sphere, MeshShape::Cylinder, MeshShape::Capsule] {
            let mesh = primitive(shape, [1.0, 2.0, 1.0]);
            assert!(mesh.validate().is_ok(), "{shape:?}");
            assert!(outward(&mesh), "{shape:?}");
        }
        let capsule = primitive(MeshShape::Capsule, [0.6, 1.8, 0.6]);
        let (lo, hi) = bounds(&capsule);
        assert!((hi[1] - lo[1] - 1.8).abs() < 1e-5);
        assert!((hi[0] - lo[0] - 0.6).abs() < 1e-5);
        assert_eq!(edges(&MeshData::cube(0.5)).len(), 18);
    }

    #[test]
    fn the_sample_box_file_loads() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(4)
            .unwrap();
        let file = load_mesh_file(root, "engine/content/meshes/box.gltf").unwrap();
        assert!(!file.parts.is_empty());
        let (lo, hi) = file.bounds();
        assert!(hi[0] > lo[0]);
    }
}
