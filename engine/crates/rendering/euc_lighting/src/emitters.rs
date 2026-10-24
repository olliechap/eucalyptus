//! Emissive-mesh lights: the emitting triangles of a mesh, merged into the quads and triangles
//! the light list packs. A caller registers a mesh once ([`crate::LightingHandle::add_emitter`]);
//! an [`crate::EmissiveMeshLight`] then poses its parts with a GPU-scene instance every frame.

use euc_math::Vec3;

use crate::LightingError;

/// Emitting triangles of a mesh in model space, counter-clockwise seen from the side that
/// emits (the renderer's front face, as `MeshData::cube` winds).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EmitterMesh {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub two_sided: bool,
}

impl EmitterMesh {
    /// Every triangle of `mesh`, emitting from its front face.
    pub fn from_mesh(mesh: &euc_renderer::MeshData) -> Self {
        Self {
            positions: mesh.positions.clone(),
            indices: mesh.indices.clone(),
            two_sided: false,
        }
    }
}

/// One flat piece of an emitter in model space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EmitterPart {
    /// A parallelogram: corners at center ± half_u ± half_v, facing half_u × half_v.
    Quad {
        center: Vec3,
        half_u: Vec3,
        half_v: Vec3,
    },
    /// The triangle a, a + edge1, a + edge2, facing edge1 × edge2.
    Triangle { a: Vec3, edge1: Vec3, edge2: Vec3 },
}

/// A registered emitter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EmitterId(pub(crate) u32);

/// Most parts an emitter may have: each is a light in every froxel it reaches.
pub const MAX_EMITTER_PARTS: usize = 32;

/// Triangles smaller than this (m²) emit nothing worth a light.
const MIN_AREA_M2: f32 = 1e-8;
/// How close two triangle normals must be to merge (cosine).
const COPLANAR_COS: f32 = 1.0 - 1e-6;
/// How far the four corners may be from a parallelogram, relative to the shared edge.
const PARALLELOGRAM_TOLERANCE: f32 = 1e-5;

fn v(p: [f32; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// The parts of an emitter, in the order of their first triangle. Coplanar triangle pairs that
/// share an edge and form a parallelogram become quads; every other triangle stays one.
pub fn decompose(mesh: &EmitterMesh) -> Result<Vec<EmitterPart>, LightingError> {
    let bad = |why: String| Err(LightingError::BadEmitter(why));
    if !mesh.indices.len().is_multiple_of(3) {
        return bad(format!(
            "{} indices is not a whole number of triangles",
            mesh.indices.len()
        ));
    }
    if let Some(i) = mesh
        .indices
        .iter()
        .find(|&&i| i as usize >= mesh.positions.len())
    {
        return bad(format!(
            "index {i} is past the {} positions",
            mesh.positions.len()
        ));
    }
    if mesh.positions.iter().flatten().any(|c| !c.is_finite()) {
        return bad("a position is not finite".into());
    }
    let tris: Vec<[[f32; 3]; 3]> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| t.map(|i| mesh.positions[i as usize]))
        .filter(|t| 0.5 * (v(t[1]) - v(t[0])).cross(v(t[2]) - v(t[0])).length() >= MIN_AREA_M2)
        .collect();
    if tris.is_empty() {
        return bad("no triangle has any area".into());
    }
    let normal = |t: &[[f32; 3]; 3]| {
        (v(t[1]) - v(t[0]))
            .cross(v(t[2]) - v(t[0]))
            .normalize_or_zero()
    };
    let mut paired = vec![false; tris.len()];
    let mut parts = Vec::new();
    for i in 0..tris.len() {
        if paired[i] {
            continue;
        }
        paired[i] = true;
        let ni = normal(&tris[i]);
        let quad = (i + 1..tris.len())
            .filter(|&j| !paired[j] && ni.dot(normal(&tris[j])) >= COPLANAR_COS)
            .find_map(|j| parallelogram(&tris[i], &tris[j], ni).map(|q| (j, q)));
        match quad {
            Some((j, part)) => {
                paired[j] = true;
                parts.push(part);
            }
            None => {
                let [a, b, c] = tris[i].map(v);
                parts.push(EmitterPart::Triangle {
                    a,
                    edge1: b - a,
                    edge2: c - a,
                });
            }
        }
    }
    if parts.len() > MAX_EMITTER_PARTS {
        return bad(format!(
            "{} parts, at most {MAX_EMITTER_PARTS}: register a simpler emitter mesh",
            parts.len()
        ));
    }
    Ok(parts)
}

/// The quad two triangles make when they share an edge `a–b` (bit-equal corners) and their
/// unshared corners `c` and `d` complete a parallelogram split along it.
fn parallelogram(ti: &[[f32; 3]; 3], tj: &[[f32; 3]; 3], n: Vec3) -> Option<EmitterPart> {
    for k in 0..3 {
        let (pa, pb, pc) = (ti[k], ti[(k + 1) % 3], ti[(k + 2) % 3]);
        let Some(pd) = tj.iter().find(|p| **p != pa && **p != pb) else {
            continue;
        };
        if !(tj.contains(&pa) && tj.contains(&pb)) {
            continue;
        }
        let (a, b, c, d) = (v(pa), v(pb), v(pc), v(*pd));
        if (c + d - a - b).length() > PARALLELOGRAM_TOLERANCE * (a - b).length() {
            continue;
        }
        let (mut half_u, mut half_v) = ((c - a) * 0.5, (d - a) * 0.5);
        if half_u.cross(half_v).dot(n) < 0.0 {
            std::mem::swap(&mut half_u, &mut half_v);
        }
        return Some(EmitterPart::Quad {
            center: (a + b) * 0.5,
            half_u,
            half_v,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_renderer::MeshData;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-6
    }

    #[test]
    fn cube_becomes_six_outward_quads() {
        let parts = decompose(&EmitterMesh::from_mesh(&MeshData::cube(0.5))).unwrap();
        assert_eq!(parts.len(), 6);
        for part in parts {
            let EmitterPart::Quad {
                center,
                half_u,
                half_v,
            } = part
            else {
                panic!("{part:?}");
            };
            let n = half_u.cross(half_v).normalize_or_zero();
            assert!((center.length() - 0.5).abs() < 1e-6, "{center:?}");
            assert!(close(n, center * 2.0), "faces out: {n:?} at {center:?}");
            assert!((4.0 * half_u.cross(half_v).length() - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn skewed_pairs_stay_triangles() {
        // A flat quad whose corners are not a parallelogram.
        let kite = EmitterMesh {
            positions: vec![
                [0.0, 0.0, 0.0],
                [2.0, 0.0, 0.0],
                [2.5, 1.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            two_sided: false,
        };
        let parts = decompose(&kite).unwrap();
        assert_eq!(parts.len(), 2);
        assert!(parts
            .iter()
            .all(|p| matches!(p, EmitterPart::Triangle { .. })));
        // A hexagon as a fan of six triangles about its centre. A regular one pairs into rhombi,
        // so its corners alternate between two radii: no pair is a parallelogram.
        let mut positions = vec![[0.0, 0.0, 0.0]];
        let mut indices = Vec::new();
        for k in 0..6 {
            let a = k as f32 * std::f32::consts::TAU / 6.0;
            let r = if k % 2 == 0 { 1.0 } else { 0.7 };
            positions.push([r * a.cos(), r * a.sin(), 0.0]);
            indices.extend([0, 1 + k, 1 + (k + 1) % 6]);
        }
        let fan = EmitterMesh {
            positions,
            indices,
            two_sided: false,
        };
        let parts = decompose(&fan).unwrap();
        assert_eq!(parts.len(), 6);
        for part in parts {
            let EmitterPart::Triangle { edge1, edge2, .. } = part else {
                panic!("{part:?}");
            };
            assert!(edge1.cross(edge2).z > 0.0, "keeps its winding");
        }
    }

    #[test]
    fn degenerate_triangles_are_dropped() {
        let mesh = EmitterMesh {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2, 0, 1, 3],
            two_sided: false,
        };
        assert_eq!(decompose(&mesh).unwrap().len(), 1);
        let flat = EmitterMesh {
            indices: vec![0, 1, 2],
            ..mesh
        };
        assert!(matches!(
            decompose(&flat),
            Err(LightingError::BadEmitter(_))
        ));
    }

    #[test]
    fn too_many_parts_is_an_error() {
        let mut mesh = EmitterMesh::default();
        for k in 0..33 {
            let x = k as f32 * 2.0;
            let base = mesh.positions.len() as u32;
            mesh.positions
                .extend([[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]]);
            mesh.indices.extend([base, base + 1, base + 2]);
        }
        let err = decompose(&mesh).unwrap_err().to_string();
        assert!(err.contains("33 parts"), "{err}");
        mesh.indices.truncate(32 * 3);
        assert_eq!(decompose(&mesh).unwrap().len(), 32);
    }

    #[test]
    fn bad_indices_are_an_error() {
        let mesh = EmitterMesh {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 3],
            two_sided: false,
        };
        assert!(decompose(&mesh).is_err());
        let short = EmitterMesh {
            indices: vec![0, 1],
            ..mesh.clone()
        };
        assert!(decompose(&short).is_err());
        let nan = EmitterMesh {
            positions: vec![[0.0; 3], [f32::NAN, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            two_sided: false,
        };
        assert!(decompose(&nan).is_err());
    }

    #[test]
    fn decomposition_is_deterministic() {
        let mesh = EmitterMesh::from_mesh(&MeshData::cube(0.3));
        let a = decompose(&mesh).unwrap();
        let b = decompose(&mesh).unwrap();
        let bits = |parts: &[EmitterPart]| format!("{parts:?}");
        assert_eq!(bits(&a), bits(&b));
        assert_eq!(a, b);
    }
}
