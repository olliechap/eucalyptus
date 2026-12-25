//! Physics regions as the world cook needs them (PHYS-61). A region's static batch may hang
//! only [`SEAM_MARGIN_M`] over the region's edge, or its cell fails at load. The cook knows the
//! game's region size, so it cuts a triangle mesh that reaches further along the regions'
//! edges, and refuses any other shape that does, naming its object.

use std::collections::BTreeMap;

use euc_math::{DAabb, Quat, Vec3, WorldPos};
use euc_physics_format::{
    decode, encode, CookedShape, DecodeLimits, TriMesh, MAX_REGION_SIZE_M, SEAM_MARGIN_M,
};
use euc_reflect::settings::{SettingValue, Values};
use euc_world::GridDesc;

/// The project's `physics.region_size_m`, as `PhysicsWorldDesc` reads it.
pub fn physics_region_size_m(values: &Values) -> f64 {
    values
        .get("physics.region_size_m")
        .and_then(SettingValue::as_f64)
        .filter(|v| v.is_finite())
        .map_or(2048.0, |v| v.round().clamp(256.0, MAX_REGION_SIZE_M))
}

/// Metres kept clear of the margin's end, so what the cook lets through still fits once physics
/// has measured it in `f32`.
const SLACK_M: f64 = 0.01;

/// How far each piece of a cut mesh goes on past the edge it is cut at. Physics measures each
/// piece from its own region's origin, in `f32`, so two that only met could sit up to about a
/// tenth of a millimetre apart, and a ray would fall through.
const OVERLAP_M: f64 = 0.005;

/// The regions `euc_world_physics::grid_for` lays over a world's cells: squares counted from
/// the world's low corner.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Regions {
    corner: [f64; 2],
    size: f64,
}

impl Regions {
    /// `None` when `size` is not a whole number of leaf cells, or is wider than physics takes.
    pub(crate) fn new(grid: &GridDesc, size: f64) -> Option<Regions> {
        let cells = size / grid.leaf_size_m;
        let whole = cells >= 1.0 && cells.fract() == 0.0 && cells * grid.leaf_size_m == size;
        let min = grid.world_bounds().min.0;
        (whole && size <= MAX_REGION_SIZE_M).then_some(Regions {
            corner: [min.x, min.z],
            size,
        })
    }

    /// The column (`axis` 0, along x) or row (1, along z) that holds `at`.
    fn index(&self, axis: usize, at: f64) -> i64 {
        ((at - self.corner[axis]) / self.size).floor() as i64
    }

    fn low(&self, axis: usize, index: i64) -> f64 {
        self.corner[axis] + index as f64 * self.size
    }

    /// Whether a collider with these bounds is inside the region its middle is in, margin
    /// included.
    pub(crate) fn hold(&self, bounds: &DAabb) -> bool {
        let (min, max, middle) = (bounds.min.0, bounds.max.0, bounds.center().0);
        let margin = SEAM_MARGIN_M - SLACK_M;
        [(min.x, max.x, middle.x), (min.z, max.z, middle.z)]
            .into_iter()
            .enumerate()
            .all(|(axis, (min, max, middle))| {
                let i = self.index(axis, middle);
                min >= self.low(axis, i) - margin && max <= self.low(axis, i + 1) + margin
            })
    }

    /// The mesh in `bytes`, placed at `position` turned by `rotation`, cut along the edges of
    /// the regions: a mesh for each region it is in, in order of region, turned already and
    /// measured from `position`. `None` for a shape that is not a triangle mesh.
    ///
    /// Every triangle over an edge is cut, a side two triangles share is cut at the same points
    /// in both, and neighbouring pieces overlap by [`OVERLAP_M`] each way, in the surface's own
    /// plane, so nothing falls between them.
    pub(crate) fn cut(
        &self,
        bytes: &[u8],
        position: WorldPos,
        rotation: Quat,
    ) -> Result<Option<Vec<Vec<u8>>>, String> {
        let (header, shape) = decode(bytes, &DecodeLimits::default())
            .map_err(|err| format!("is not a shape: {err}"))?;
        let CookedShape::TriMesh(mesh) = shape else {
            return Ok(None);
        };
        let points: Vec<Point> = mesh
            .vertices
            .iter()
            .map(|[x, y, z]| {
                let p = rotation.rotate(Vec3::new(*x, *y, *z));
                [p.x, p.y, p.z].map(f64::from)
            })
            .collect();
        // A side along an edge is overlapped too. A region with nothing but overlap in it needs
        // no piece.
        let mut pieces: BTreeMap<(i64, i64), Piece> = BTreeMap::new();
        for (i, triangle) in mesh.triangles.iter().enumerate() {
            let material = mesh.materials.as_ref().map(|m| m[i]);
            let whole = triangle.map(|i| points[i as usize]).to_vec();
            for (x, column, x_inside) in self.cut_axis(0, position.0.x, &whole) {
                for (z, polygon, z_inside) in self.cut_axis(1, position.0.z, &column) {
                    let piece = pieces.entry((x, z)).or_default();
                    piece.add(&polygon, material);
                    piece.inside |= x_inside && z_inside;
                }
            }
        }
        pieces
            .into_values()
            .filter(|piece| piece.inside && !piece.triangles.is_empty())
            .map(|piece| {
                let mesh = TriMesh {
                    vertices: piece.vertices,
                    triangles: piece.triangles,
                    materials: mesh.materials.is_some().then_some(piece.materials),
                };
                encode(&CookedShape::TriMesh(mesh), header.cook_fingerprint)
                    .map_err(|err| format!("cut at a physics region's edge: {err}"))
            })
            .collect::<Result<Vec<_>, String>>()
            .map(Some)
    }

    /// The parts of `polygon`, whose points are measured from `from` on this axis, by the
    /// column (or row) each is in, [`OVERLAP_M`] past its edges included; and whether the part
    /// is more than overlap.
    fn cut_axis(&self, axis: usize, from: f64, polygon: &[Point]) -> Vec<(i64, Vec<Point>, bool)> {
        let k = axis * 2;
        let min = polygon.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min);
        let max = polygon
            .iter()
            .map(|p| p[k])
            .fold(f64::NEG_INFINITY, f64::max);
        let first = self.index(axis, from + min - OVERLAP_M);
        let last = self.index(axis, from + max + OVERLAP_M);
        (first..=last)
            .filter_map(|i| {
                let (low, high) = (self.low(axis, i) - from, self.low(axis, i + 1) - from);
                let part = clip(polygon, k, low - OVERLAP_M, false);
                let part = clip(&part, k, high + OVERLAP_M, true);
                // What only touches the cut has no area on this side of it.
                (part.len() >= 3).then_some((i, part, max > low && min < high))
            })
            .collect()
    }
}

type Point = [f64; 3];

/// The part of a convex polygon below `edge` on axis `k`, or above it.
fn clip(polygon: &[Point], k: usize, edge: f64, below: bool) -> Vec<Point> {
    let mut out = Vec::with_capacity(polygon.len() + 1);
    for (i, a) in polygon.iter().enumerate() {
        let b = &polygon[(i + 1) % polygon.len()];
        if a[k] == edge || (a[k] < edge) == below {
            out.push(*a);
        }
        if (a[k] < edge && b[k] > edge) || (a[k] > edge && b[k] < edge) {
            // From the low end whichever way round the side is, so both its triangles agree.
            let (lo, hi) = if a[k] < b[k] { (a, b) } else { (b, a) };
            let t = (edge - lo[k]) / (hi[k] - lo[k]);
            let mut p = [0, 1, 2].map(|j| lo[j] + (hi[j] - lo[j]) * t);
            p[k] = edge;
            out.push(p);
        }
    }
    out
}

/// One region's part of a mesh.
#[derive(Default)]
struct Piece {
    vertices: Vec<[f32; 3]>,
    /// Each vertex by its bits.
    index: BTreeMap<[u32; 3], u32>,
    triangles: Vec<[u32; 3]>,
    materials: Vec<u16>,
    /// Whether any of it is more than overlap.
    inside: bool,
}

impl Piece {
    fn add(&mut self, polygon: &[Point], material: Option<u16>) {
        let corners: Vec<[f32; 3]> = polygon.iter().map(|p| p.map(|v| v as f32 + 0.0)).collect();
        for i in 2..corners.len() {
            let triangle = [corners[0], corners[i - 1], corners[i]];
            // Rounding can flatten a sliver, which nothing can hit.
            if is_flat(triangle) {
                continue;
            }
            self.triangles.push(triangle.map(|p| {
                *self.index.entry(p.map(f32::to_bits)).or_insert_with(|| {
                    self.vertices.push(p);
                    self.vertices.len() as u32 - 1
                })
            }));
            self.materials.extend(material);
        }
    }
}

/// Whether a triangle has no area, as the physics cook counts it.
fn is_flat([a, b, c]: [[f32; 3]; 3]) -> bool {
    let from_a = |p: [f32; 3]| Vec3::new(p[0] - a[0], p[1] - a[1], p[2] - a[2]);
    from_a(b).cross(from_a(c)) == Vec3::ZERO
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;
    use euc_physics_format::read_header;

    const SIZE: f64 = 256.0;

    fn regions() -> Regions {
        Regions::new(&GridDesc::default(), SIZE).unwrap()
    }

    /// A strip of hills 700 m long and 500 m wide, in triangles of about 100 m, a material each.
    fn hills() -> TriMesh {
        let (columns, rows) = (8u32, 6u32);
        let mut mesh = TriMesh {
            vertices: Vec::new(),
            triangles: Vec::new(),
            materials: Some(Vec::new()),
        };
        for z in 0..rows {
            for x in 0..columns {
                let height = ((x * 7 + z * 13) % 5) as f32 * 3.7;
                mesh.vertices
                    .push([(x as f32 - 3.5) * 100.0, height, (z as f32 - 2.5) * 100.0]);
                if x + 1 < columns && z + 1 < rows {
                    let i = z * columns + x;
                    mesh.triangles.push([i, i + columns, i + 1]);
                    mesh.triangles.push([i + 1, i + columns, i + columns + 1]);
                }
            }
        }
        mesh.materials = Some((0..mesh.triangles.len() as u16).collect());
        mesh
    }

    fn area([a, b, c]: [Point; 3]) -> f64 {
        let from_a = |p: Point| DVec3::new(p[0] - a[0], p[1] - a[1], p[2] - a[2]);
        let (u, v) = (from_a(b), from_a(c));
        let n = [
            u.y * v.z - u.z * v.y,
            u.z * v.x - u.x * v.z,
            u.x * v.y - u.y * v.x,
        ];
        n.iter().map(|v| v * v).sum::<f64>().sqrt() * 0.5
    }

    /// Each material's area over a mesh's triangles.
    fn areas(mesh: &TriMesh, into: &mut BTreeMap<u16, f64>) {
        for (t, material) in mesh.triangles.iter().zip(mesh.materials.as_ref().unwrap()) {
            let corners = t.map(|i| mesh.vertices[i as usize].map(f64::from));
            *into.entry(*material).or_default() += area(corners);
        }
    }

    #[test]
    fn a_cut_mesh_is_the_same_surface_with_no_gaps() {
        let mesh = hills();
        let bytes = encode(&CookedShape::TriMesh(mesh.clone()), [3; 16]).unwrap();
        // Far out, off every edge, and turned so no side runs along an edge.
        let position = WorldPos(DVec3::new(30_011.3, 40.0, -20_007.9));
        let half = 0.3_f32;
        let turn = Quat {
            x: 0.0,
            y: half.sin(),
            z: 0.0,
            w: half.cos(),
        };
        let pieces = regions().cut(&bytes, position, turn).unwrap().unwrap();
        assert!(pieces.len() >= 6, "{}", pieces.len());
        let (mut before, mut after) = (BTreeMap::new(), BTreeMap::new());
        areas(&mesh, &mut before);
        // Sides on one triangle only: a piece's own cut lines, or the strip's rim.
        let mut rim = 0.0;
        for piece in &pieces {
            let header = read_header(piece).unwrap();
            assert_eq!(header.cook_fingerprint, [3; 16]);
            let (min, max) = (header.aabb_min, header.aabb_max);
            let from = [position.0.x, 0.0, position.0.z];
            let mut lines = Vec::new();
            for (axis, k) in [(0, 0), (1, 2)] {
                let at = |v: f32| from[k] + f64::from(v);
                let i = regions().index(axis, (at(min[k]) + at(max[k])) / 2.0);
                let ends = [
                    regions().low(axis, i) - OVERLAP_M,
                    regions().low(axis, i + 1) + OVERLAP_M,
                ];
                assert!(at(min[k]) >= ends[0] - 1e-4 && at(max[k]) <= ends[1] + 1e-4);
                lines.extend(ends.map(|end| (k, end - from[k])));
            }
            let (_, CookedShape::TriMesh(piece)) = decode(piece, &DecodeLimits::default()).unwrap()
            else {
                panic!("a mesh is cut into meshes")
            };
            areas(&piece, &mut after);
            let mut sides: BTreeMap<[[u32; 3]; 2], u32> = BTreeMap::new();
            for t in &piece.triangles {
                let p = t.map(|i| piece.vertices[i as usize].map(f32::to_bits));
                for (a, b) in [(p[0], p[1]), (p[1], p[2]), (p[2], p[0])] {
                    *sides.entry([a.min(b), a.max(b)]).or_default() += 1;
                }
            }
            for ([a, b], n) in sides {
                let [a, b] = [a, b].map(|p| p.map(|v| f64::from(f32::from_bits(v))));
                let on =
                    |(k, at): &(usize, f64)| (a[*k] - at).abs() < 1e-4 && (b[*k] - at).abs() < 1e-4;
                if n == 1 && !lines.iter().any(on) {
                    rim += ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
                }
                assert!(n <= 2);
            }
        }
        assert_eq!(before.len(), after.len());
        // No less than all of it, and no more than the overlap besides.
        for (material, area) in &before {
            let cut = after[material];
            assert!(
                cut > area * (1.0 - 1e-6) && cut < area + 5.0,
                "{material}: {cut} {area}"
            );
        }
        // The rim is 2 x (700 + 500) m; a crack inside a piece would add to it.
        assert!((2_400.0 - 0.01..2_400.5).contains(&rim), "{rim}");
    }

    #[test]
    fn the_region_size_is_the_games() {
        let size = |text: &str| physics_region_size_m(&Values::from_ron(text).unwrap());
        assert_eq!(size("{}"), 2048.0);
        assert_eq!(size("{\"physics.region_size_m\": 512}"), 512.0);
        assert_eq!(size("{\"physics.region_size_m\": 9000}"), 2816.0);
        assert_eq!(size("{\"physics.region_size_m\": 10}"), 256.0);
        for bad in [200.0, 64.0, 0.0, f64::NAN, 2944.0] {
            assert!(Regions::new(&GridDesc::default(), bad).is_none(), "{bad}");
        }
    }
}
