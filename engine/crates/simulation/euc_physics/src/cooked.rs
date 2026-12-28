//! Cooked `.mphys` shapes (PHYS-16): decoded once, put in a world without rebuilding hulls.
//!
//! A [`CookedShapeRef`] holds the decoded shape and its canonical bytes behind an `Arc`, so
//! cloning one is cheap and two refs with the same bytes are equal. The world builds one backend
//! shape per content hash and shares it between every collider that uses it.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

use euc_physics_format::{
    self as format, ConvexHull, CookedShape, DecodeLimits, HeightField, ShapeKind,
};
use rapier3d::math::{Pose, Vector};
use rapier3d::parry::shape::{HeightFieldCellStatus, SharedShape};
use rapier3d::parry::utils::Array2;
use serde::de::{self, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::types::{PhysicsError, PhysicsMaterialId};

struct Inner {
    hash: [u8; 32],
    bytes: Box<[u8]>,
    shape: CookedShape,
    /// The cooked materials, ready to hand to a query entry: a trimesh's by triangle, a height
    /// field's by cell in the backend's order ([`cell_materials`]).
    materials: Option<Arc<[PhysicsMaterialId]>>,
}

/// A decoded `.mphys` shape. Equality and hashing go by the content hash of its bytes; serde
/// writes and reads the `.mphys` bytes.
#[derive(Clone)]
pub struct CookedShapeRef(Arc<Inner>);

impl CookedShapeRef {
    /// Decodes and checks a `.mphys` file with the default [`DecodeLimits`]. Hostile bytes are
    /// an error, never a panic.
    pub fn decode(bytes: &[u8]) -> Result<CookedShapeRef, PhysicsError> {
        let (_, shape) = format::decode(bytes, &DecodeLimits::default())
            .map_err(|err| PhysicsError::InvalidShape(format!("cooked shape: {err}")))?;
        match &shape {
            CookedShape::Convex(hull) => check_hull(hull)?,
            CookedShape::Compound(parts) => {
                if parts.is_empty() {
                    return Err(invalid("a compound with no parts"));
                }
                for hull in parts {
                    check_hull(hull)?;
                }
            }
            CookedShape::TriMesh(_) | CookedShape::HeightField(_) => {}
        }
        let materials = match &shape {
            CookedShape::TriMesh(mesh) => mesh
                .materials
                .as_ref()
                .map(|m| m.iter().map(|id| PhysicsMaterialId(*id)).collect()),
            CookedShape::HeightField(field) => cell_materials(field),
            _ => None,
        };
        Ok(CookedShapeRef(Arc::new(Inner {
            hash: *blake3::hash(bytes).as_bytes(),
            bytes: bytes.into(),
            shape,
            materials,
        })))
    }

    /// The blake3 hash of the `.mphys` bytes.
    pub fn hash(&self) -> [u8; 32] {
        self.0.hash
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0.bytes
    }

    pub fn shape(&self) -> &CookedShape {
        &self.0.shape
    }

    pub fn kind(&self) -> ShapeKind {
        self.0.shape.kind()
    }

    /// The cooked material of each triangle of a trimesh, in triangle order.
    pub fn triangle_materials(&self) -> Option<&Arc<[PhysicsMaterialId]>> {
        match &self.0.shape {
            CookedShape::TriMesh(_) => self.0.materials.as_ref(),
            _ => None,
        }
    }

    /// What a query entry of this shape reads its hits' materials from: a trimesh's by
    /// triangle, a height field's by cell (`QueryEntry::material_of`).
    pub(crate) fn entry_materials(&self) -> Option<&Arc<[PhysicsMaterialId]>> {
        self.0.materials.as_ref()
    }

    /// The hulls of `shape`, the backend's shape made from this one, each with its stored triangles.
    pub(crate) fn hull_triangles(
        &self,
        shape: &SharedShape,
    ) -> Vec<(SharedShape, Arc<[[u16; 3]]>)> {
        let triangles = |hull: &ConvexHull| Arc::from(hull.triangles.as_slice());
        match (&self.0.shape, shape.as_compound()) {
            (CookedShape::Convex(hull), _) => vec![(shape.clone(), triangles(hull))],
            (CookedShape::Compound(hulls), Some(compound)) => {
                let children = compound.shapes().iter().map(|(_, child)| child.clone());
                children.zip(hulls.iter().map(triangles)).collect()
            }
            _ => Vec::new(),
        }
    }

    pub(crate) fn triangle_count(&self) -> Option<usize> {
        match &self.0.shape {
            CookedShape::TriMesh(mesh) => Some(mesh.triangles.len()),
            _ => None,
        }
    }
}

impl PartialEq for CookedShapeRef {
    fn eq(&self, other: &Self) -> bool {
        self.0.hash == other.0.hash
    }
}

impl Eq for CookedShapeRef {}

impl Hash for CookedShapeRef {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash.hash(state);
    }
}

impl fmt::Debug for CookedShapeRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let short: String = self.0.hash[..8]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        f.debug_struct("CookedShapeRef")
            .field("kind", &self.kind())
            .field("hash", &short)
            .field("bytes", &self.0.bytes.len())
            .finish()
    }
}

impl Serialize for CookedShapeRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&self.0.bytes)
    }
}

impl<'de> Deserialize<'de> for CookedShapeRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct BytesVisitor;

        impl<'de> Visitor<'de> for BytesVisitor {
            type Value = Vec<u8>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("the bytes of a .mphys file")
            }

            fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<Vec<u8>, E> {
                Ok(v.to_vec())
            }

            fn visit_byte_buf<E: de::Error>(self, v: Vec<u8>) -> Result<Vec<u8>, E> {
                Ok(v)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<u8>, A::Error> {
                let limit = DecodeLimits::default().max_bytes;
                let mut out = Vec::new();
                while let Some(b) = seq.next_element::<u8>()? {
                    if out.len() as u64 >= limit {
                        return Err(de::Error::custom("cooked shape is past the byte limit"));
                    }
                    out.push(b);
                }
                Ok(out)
            }
        }

        let bytes = deserializer.deserialize_bytes(BytesVisitor)?;
        CookedShapeRef::decode(&bytes).map_err(de::Error::custom)
    }
}

fn invalid(why: &str) -> PhysicsError {
    PhysicsError::InvalidShape(format!("cooked shape: {why}"))
}

/// A hull the backend can take as is: a closed surface where every edge joins two triangles
/// running opposite ways, with every vertex on or behind every triangle's plane. Checked here
/// because the backend's convex-mesh constructor asserts on surfaces that are not.
fn check_hull(hull: &ConvexHull) -> Result<(), PhysicsError> {
    if hull.vertices.len() < 4 || hull.triangles.len() < 4 {
        return Err(invalid("a hull needs at least 4 vertices and 4 triangles"));
    }
    let mut edges = std::collections::BTreeMap::<(u16, u16), u8>::new();
    for t in &hull.triangles {
        if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
            return Err(invalid("a hull triangle repeats a vertex"));
        }
        for i in 0..3 {
            let count = edges.entry((t[i], t[(i + 1) % 3])).or_default();
            *count += 1;
            if *count > 1 {
                return Err(invalid("a hull edge is used twice the same way"));
            }
        }
    }
    if edges.keys().any(|(a, b)| !edges.contains_key(&(*b, *a))) {
        return Err(invalid("a hull is not closed"));
    }
    let p = |i: u16| {
        let v = hull.vertices[i as usize];
        [f64::from(v[0]), f64::from(v[1]), f64::from(v[2])]
    };
    let mut extent = 0.0f64;
    for v in &hull.vertices {
        for c in v {
            extent = extent.max(f64::from(*c).abs());
        }
    }
    let tolerance = 1e-4 * extent.max(1e-3);
    for t in &hull.triangles {
        let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let w = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [
            u[1] * w[2] - u[2] * w[1],
            u[2] * w[0] - u[0] * w[2],
            u[0] * w[1] - u[1] * w[0],
        ];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if len == 0.0 {
            continue;
        }
        for i in 0..hull.vertices.len() {
            let q = p(i as u16);
            let d = ((q[0] - a[0]) * n[0] + (q[1] - a[1]) * n[1] + (q[2] - a[2]) * n[2]) / len;
            if d > tolerance {
                return Err(invalid("a hull is not convex"));
            }
        }
    }
    Ok(())
}

/// A height field's materials by cell, in the order the backend numbers its triangles: cell
/// `(row, col)` is at `col * (rows - 1) + row`. The format's are row by row.
pub(crate) fn cell_materials(field: &HeightField) -> Option<Arc<[PhysicsMaterialId]>> {
    let materials = field.materials.as_ref()?;
    let (rows, cols) = (field.rows as usize - 1, field.cols as usize - 1);
    Some(
        (0..cols)
            .flat_map(|col| (0..rows).map(move |row| row * cols + col))
            .map(|cell| PhysicsMaterialId(materials[cell]))
            .collect(),
    )
}

fn hull_shape(hull: &ConvexHull) -> Option<SharedShape> {
    let points = hull
        .vertices
        .iter()
        .map(|v| Vector::new(v[0], v[1], v[2]))
        .collect();
    let indices: Vec<[u32; 3]> = hull
        .triangles
        .iter()
        .map(|t| [u32::from(t[0]), u32::from(t[1]), u32::from(t[2])])
        .collect();
    SharedShape::convex_mesh(points, &indices)
}

/// A field's heights in metres before `scale[1]`, row by row.
pub(crate) fn field_heights(field: &HeightField) -> Vec<f32> {
    let height = |q: &u16| field.height_min + f32::from(*q) * field.height_step;
    field.heights.iter().map(height).collect()
}

/// The backend's shape of a field whose [`field_heights`] are `heights`.
pub(crate) fn field_shape(field: &HeightField, heights: &[f32]) -> SharedShape {
    let (rows, cols) = (field.rows as usize, field.cols as usize);
    // Column-major for the backend, as `ShapeRef::HeightField`.
    let mut data = vec![0.0; rows * cols];
    for (r, row) in heights.chunks_exact(cols).enumerate() {
        for (c, height) in row.iter().enumerate() {
            data[r + c * rows] = *height;
        }
    }
    let [sx, sy, sz] = field.scale;
    let mut shape = rapier3d::parry::shape::HeightField::new(
        Array2::new(rows, cols, data),
        Vector::new(sx, sy, sz),
    );
    if field.holes.is_some() {
        for r in 0..field.rows - 1 {
            for c in 0..field.cols - 1 {
                if field.is_hole(r, c) {
                    let status = HeightFieldCellStatus::CELL_REMOVED;
                    shape.set_cell_status(r as usize, c as usize, status);
                }
            }
        }
    }
    SharedShape(Arc::new(shape))
}

/// Builds the backend shape: hulls as convex meshes (no hull computation), a compound of those
/// at identity, the trimesh as stored, and the heightfield dequantised with holes as removed
/// cells.
pub(crate) fn backend_shape(cooked: &CookedShapeRef) -> Result<SharedShape, PhysicsError> {
    let built = catch_unwind(AssertUnwindSafe(|| match cooked.shape() {
        CookedShape::Convex(hull) => hull_shape(hull),
        CookedShape::Compound(parts) => parts
            .iter()
            .map(|h| hull_shape(h).map(|s| (Pose::IDENTITY, s)))
            .collect::<Option<Vec<_>>>()
            .map(SharedShape::compound),
        CookedShape::TriMesh(mesh) => {
            let vertices = mesh
                .vertices
                .iter()
                .map(|v| Vector::new(v[0], v[1], v[2]))
                .collect();
            SharedShape::trimesh(vertices, mesh.triangles.clone()).ok()
        }
        CookedShape::HeightField(field) => Some(field_shape(field, &field_heights(field))),
    }));
    match built {
        Ok(Some(shape)) => Ok(shape),
        Ok(None) | Err(_) => Err(invalid("the backend refused the shape")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_physics_cook::{cook_convex, ConvexMode, CookBudgets, MeshInput};
    use rapier3d::parry::shape::ConvexPolyhedron;

    #[test]
    fn cooked_convex_loads_without_hull_recompute() {
        let positions = [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        ];
        let triangles = [
            [0, 2, 4],
            [2, 1, 4],
            [1, 3, 4],
            [3, 0, 4],
            [2, 0, 5],
            [1, 2, 5],
            [3, 1, 5],
            [0, 3, 5],
        ];
        let input = MeshInput {
            positions: &positions,
            triangles: &triangles,
            materials: None,
        };
        let cooked = cook_convex(&input, &ConvexMode::Hull, &CookBudgets::default()).unwrap();
        let shape = CookedShapeRef::decode(&cooked.bytes).unwrap();
        let CookedShape::Convex(hull) = shape.shape() else {
            panic!("expected a convex shape");
        };
        let backend = backend_shape(&shape).unwrap();
        let poly = backend
            .as_shape::<ConvexPolyhedron>()
            .expect("a convex polyhedron");
        // The backend keeps the cooked vertices in the cooked order: nothing was recomputed.
        let points: Vec<[f32; 3]> = poly.points().iter().map(|p| [p.x, p.y, p.z]).collect();
        assert_eq!(points, hull.vertices);
    }

    #[test]
    fn open_or_concave_hulls_are_refused() {
        let tetra = ConvexHull {
            vertices: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
            ],
            triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        };
        check_hull(&tetra).unwrap();
        let mut open = tetra.clone();
        open.triangles[3] = [1, 3, 2];
        assert!(check_hull(&open).is_err());
        let mut dented = tetra.clone();
        dented.vertices.push([0.2, 0.2, 0.2]);
        dented.triangles = vec![
            [0, 2, 1],
            [0, 1, 3],
            [0, 3, 2],
            [1, 2, 4],
            [2, 3, 4],
            [3, 1, 4],
        ];
        assert!(check_hull(&dented).is_err());
    }

    #[test]
    fn no_cooked_shape_becomes_a_half_space_or_a_lone_triangle() {
        // PHYS-29's D19(c) and Amendment 3: parry's contact with a half-space second takes the
        // pose the wrong way round, and a lone triangle is not rebased; neither is reachable.
        // Every cooked kind is built here and its backend shape, and every part of it, checked.
        use euc_physics_format::{encode, TriMesh};
        use rapier3d::parry::shape::TypedShape as T;
        let cube = |o: f32| ConvexHull {
            vertices: vec![
                [o, 0.0, 0.0],
                [o + 1.0, 0.0, 0.0],
                [o + 1.0, 1.0, 0.0],
                [o, 1.0, 0.0],
                [o, 0.0, 1.0],
                [o + 1.0, 0.0, 1.0],
                [o + 1.0, 1.0, 1.0],
                [o, 1.0, 1.0],
            ],
            triangles: vec![
                [0, 2, 1],
                [0, 3, 2],
                [4, 5, 6],
                [4, 6, 7],
                [0, 1, 5],
                [0, 5, 4],
                [2, 3, 7],
                [2, 7, 6],
                [1, 2, 6],
                [1, 6, 5],
                [0, 4, 7],
                [0, 7, 3],
            ],
        };
        let shapes = [
            CookedShape::Convex(cube(0.0)),
            CookedShape::Compound(vec![cube(0.0), cube(2.0)]),
            CookedShape::TriMesh(TriMesh {
                vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
                triangles: vec![[0, 2, 1]],
                materials: None,
            }),
            CookedShape::HeightField(HeightField {
                rows: 3,
                cols: 3,
                scale: [4.0, 1.0, 4.0],
                height_min: 0.0,
                height_step: 0.5,
                heights: vec![0; 9],
                holes: None,
                materials: None,
            }),
        ];
        let neither = |s: &dyn rapier3d::parry::shape::Shape| {
            !matches!(
                s.as_typed_shape(),
                T::HalfSpace(_) | T::Triangle(_) | T::RoundTriangle(_)
            )
        };
        for shape in &shapes {
            let bytes = encode(shape, [0; 16]).unwrap();
            let built = backend_shape(&CookedShapeRef::decode(&bytes).unwrap()).unwrap();
            assert!(neither(&*built), "{shape:?}");
            if let Some(c) = built.as_compound() {
                assert!(c.shapes().iter().all(|(_, p)| neither(&**p)), "{shape:?}");
            }
        }
    }

    #[test]
    fn the_cooker_splits_a_height_field_cell_as_the_backend_does() {
        // #466's F3: the cook's triangle cap (`euc_physics_format::cell_triangles`) and
        // registration's (the backend's `triangles_at`) must see the same two triangles in every
        // cell. A seeded non-planar field; each backend vertex is mapped back to its (row, col)
        // and height, and the cell's two triangles compared as sets of corners.
        use euc_physics_format::{cell_triangles, encode, HeightField};
        let (rows, cols) = (6u32, 7u32);
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let heights = (0..rows * cols)
            .map(|_| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (seed >> 52) as u16
            })
            .collect();
        let field = HeightField {
            rows,
            cols,
            scale: [12.0, 1.0, 10.0],
            height_min: -1.0,
            height_step: 0.01,
            heights,
            holes: None,
            materials: None,
        };
        let (dx, dz) = (12.0 / (cols - 1) as f32, 10.0 / (rows - 1) as f32);
        let bytes = encode(&CookedShape::HeightField(field.clone()), [0; 16]).unwrap();
        let built = backend_shape(&CookedShapeRef::decode(&bytes).unwrap()).unwrap();
        let backend = built.as_heightfield().unwrap();
        let corner_of = |v: Vector| {
            let c = ((v.x + 6.0) / dx).round() as u32;
            let r = ((v.z + 5.0) / dz).round() as u32;
            assert!(
                (v.y - field.height(r, c)).abs() <= 1e-5,
                "{v:?} at ({r}, {c})"
            );
            (r, c)
        };
        let set = |t: [(u32, u32); 3]| {
            let mut t = t;
            t.sort_unstable();
            t
        };
        for row in 0..rows - 1 {
            for col in 0..cols - 1 {
                let (a, b) = backend.triangles_at(row as usize, col as usize);
                let mut got: Vec<_> = [a, b]
                    .into_iter()
                    .flatten()
                    .map(|t| set([t.a, t.b, t.c].map(corner_of)))
                    .collect();
                // The cook's corners, encoding (row, col) in x and z.
                let mut want: Vec<_> = cell_triangles(row, col, |r, c| [c as f32, 0.0, r as f32])
                    .into_iter()
                    .map(|t| set(t.map(|p| (p[2] as u32, p[0] as u32))))
                    .collect();
                got.sort_unstable();
                want.sort_unstable();
                assert_eq!(got, want, "cell ({row}, {col})");
            }
        }
    }
}
