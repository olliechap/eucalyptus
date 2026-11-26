//! Baking on the CPU at load time: per-vertex ambient occlusion for static meshes, written into
//! [`MeshData::colors`]' alpha, which the standard materials apply to ambient light only.
//!
//! The bake casts a fixed, seeded set of cosine-weighted rays from each vertex against the
//! mesh's own triangles (and any extra occluders, such as the ground it stands on) through a
//! bounding volume hierarchy, so the same mesh and options give the same bytes on every run.

use std::ops::{Add, Mul, Sub};

use crate::mesh::MeshData;

/// A small 3-vector for the bake's ray work.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

impl Vec3 {
    const ZERO: Self = Self::new(0.0, 0.0, 0.0);
    const X: Self = Self::new(1.0, 0.0, 0.0);
    const Y: Self = Self::new(0.0, 1.0, 0.0);

    const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    const fn splat(v: f32) -> Self {
        Self::new(v, v, v)
    }

    fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    fn normalize_or_zero(self) -> Self {
        let len = self.dot(self).sqrt();
        if len > 1e-12 && len.is_finite() {
            self * (1.0 / len)
        } else {
            Self::ZERO
        }
    }

    fn min(self, o: Self) -> Self {
        Self::new(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }

    fn max(self, o: Self) -> Self {
        Self::new(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }

    fn scale(self, o: Self) -> Self {
        Self::new(self.x * o.x, self.y * o.y, self.z * o.z)
    }
}

impl Add for Vec3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f32> for Vec3 {
    type Output = Self;
    fn mul(self, k: f32) -> Self {
        Self::new(self.x * k, self.y * k, self.z * k)
    }
}

/// How [`ambient_occlusion`] bakes.
#[derive(Clone, Debug, PartialEq)]
pub struct AoBakeOptions {
    /// Rays per vertex over the hemisphere around its normal.
    pub rays: u32,
    /// Hits farther than this, in mesh units, do not occlude.
    pub max_distance: f32,
    /// How far along the normal a ray starts, so a face does not shadow itself.
    pub bias: f32,
    /// Seeds the ray directions; the same seed gives the same bake.
    pub seed: u64,
    /// Extra occluding triangles in the mesh's space, such as a ground plane at its base for
    /// contact shadows. They occlude but are not baked.
    pub occluders: Vec<[[f32; 3]; 3]>,
    /// How strong the result is: 0 leaves every vertex at 1, 1 is the full bake.
    pub strength: f32,
}

impl Default for AoBakeOptions {
    fn default() -> Self {
        Self {
            rays: 64,
            max_distance: 1.0,
            bias: 1e-3,
            seed: 0x5eed,
            occluders: Vec::new(),
            strength: 1.0,
        }
    }
}

impl AoBakeOptions {
    /// Adds a square ground occluder at height `y`, `half` either side of the origin. Put it a
    /// hair below a mesh that stands on it (`base - 1e-3`), so rays from the base start above it.
    pub fn with_ground(mut self, y: f32, half: f32) -> Self {
        let (a, b, c, d) = (
            [-half, y, -half],
            [half, y, -half],
            [half, y, half],
            [-half, y, half],
        );
        self.occluders.push([a, c, b]);
        self.occluders.push([a, d, c]);
        self
    }
}

#[derive(Clone, Copy)]
struct Tri {
    a: Vec3,
    e1: Vec3,
    e2: Vec3,
}

#[derive(Clone, Copy)]
struct Aabb {
    min: Vec3,
    max: Vec3,
}

impl Aabb {
    fn empty() -> Self {
        Self {
            min: Vec3::splat(f32::INFINITY),
            max: Vec3::splat(f32::NEG_INFINITY),
        }
    }

    fn grow(&mut self, p: Vec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    /// The entry distance of a ray, if it enters before `t_max`.
    fn hit(&self, origin: Vec3, inv: Vec3, t_max: f32) -> bool {
        let t0 = (self.min - origin).scale(inv);
        let t1 = (self.max - origin).scale(inv);
        let near = t0.min(t1);
        let far = t0.max(t1);
        let enter = near.x.max(near.y).max(near.z).max(0.0);
        let exit = far.x.min(far.y).min(far.z).min(t_max);
        enter <= exit
    }
}

enum Node {
    Leaf {
        bounds: Aabb,
        first: u32,
        count: u32,
    },
    Inner {
        bounds: Aabb,
        left: u32,
        right: u32,
    },
}

/// A median-split bounding volume hierarchy over triangles.
struct Bvh {
    tris: Vec<Tri>,
    nodes: Vec<Node>,
}

const LEAF_TRIS: usize = 4;

impl Bvh {
    fn new(mut tris: Vec<Tri>) -> Self {
        let mut nodes = Vec::new();
        if !tris.is_empty() {
            let n = tris.len();
            Self::build(&mut tris, 0, n, &mut nodes);
        }
        Self { tris, nodes }
    }

    fn bounds(tris: &[Tri]) -> Aabb {
        let mut b = Aabb::empty();
        for t in tris {
            b.grow(t.a);
            b.grow(t.a + t.e1);
            b.grow(t.a + t.e2);
        }
        b
    }

    fn build(tris: &mut [Tri], start: usize, end: usize, nodes: &mut Vec<Node>) -> u32 {
        let bounds = Self::bounds(&tris[start..end]);
        let index = nodes.len() as u32;
        if end - start <= LEAF_TRIS {
            nodes.push(Node::Leaf {
                bounds,
                first: start as u32,
                count: (end - start) as u32,
            });
            return index;
        }
        nodes.push(Node::Leaf {
            bounds,
            first: 0,
            count: 0,
        });
        let size = bounds.max - bounds.min;
        let axis = if size.x >= size.y && size.x >= size.z {
            0
        } else if size.y >= size.z {
            1
        } else {
            2
        };
        let centre = |t: &Tri| {
            let c = t.a * 3.0 + t.e1 + t.e2;
            [c.x, c.y, c.z][axis]
        };
        tris[start..end].sort_by(|a, b| centre(a).total_cmp(&centre(b)));
        let mid = (start + end) / 2;
        let left = Self::build(tris, start, mid, nodes);
        let right = Self::build(tris, mid, end, nodes);
        nodes[index as usize] = Node::Inner {
            bounds,
            left,
            right,
        };
        index
    }

    /// Whether a ray from `origin` along unit `dir` hits a triangle closer than `t_max`.
    /// `stack` is scratch space, reused across rays.
    fn occluded(&self, origin: Vec3, dir: Vec3, t_max: f32, stack: &mut Vec<u32>) -> bool {
        if self.nodes.is_empty() {
            return false;
        }
        let inv = Vec3::new(1.0 / dir.x, 1.0 / dir.y, 1.0 / dir.z);
        stack.clear();
        stack.push(0);
        while let Some(i) = stack.pop() {
            match &self.nodes[i as usize] {
                Node::Leaf {
                    bounds,
                    first,
                    count,
                } => {
                    if !bounds.hit(origin, inv, t_max) {
                        continue;
                    }
                    for t in &self.tris[*first as usize..(*first + *count) as usize] {
                        if hit_triangle(t, origin, dir, t_max) {
                            return true;
                        }
                    }
                }
                Node::Inner {
                    bounds,
                    left,
                    right,
                } => {
                    if bounds.hit(origin, inv, t_max) {
                        stack.push(*left);
                        stack.push(*right);
                    }
                }
            }
        }
        false
    }
}

/// Möller–Trumbore, two-sided.
fn hit_triangle(t: &Tri, origin: Vec3, dir: Vec3, t_max: f32) -> bool {
    let p = dir.cross(t.e2);
    let det = t.e1.dot(p);
    if det.abs() < 1e-12 {
        return false;
    }
    let inv = 1.0 / det;
    let s = origin - t.a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let q = s.cross(t.e1);
    let v = dir.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    let d = t.e2.dot(q) * inv;
    d > 0.0 && d < t_max
}

/// SplitMix64, for seeded ray rotations.
fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn unit(bits: u64) -> f32 {
    (bits >> 40) as f32 / (1u64 << 24) as f32
}

/// An orthonormal basis around unit `n`.
fn basis(n: Vec3) -> (Vec3, Vec3) {
    let helper = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let t = helper.cross(n).normalize_or_zero();
    (t, n.cross(t))
}

/// `sin` and `cos` of `turns` whole turns from `+ * /`, `floor` and constants alone, so a bake
/// is the same bits on every platform (the standard library's `sin` and `cos` are not):
/// reduced to the nearest quarter turn, then Taylor series to the ninth power on
/// `[-pi/4, pi/4]`, within 4e-7 of the true values.
fn sin_cos_turns(turns: f32) -> (f32, f32) {
    let t = turns - turns.floor();
    let quarter = (t * 4.0 + 0.5).floor();
    let x = (t - quarter * 0.25) * std::f32::consts::TAU;
    let x2 = x * x;
    let s = x * (1.0 - x2 / 6.0 * (1.0 - x2 / 20.0 * (1.0 - x2 / 42.0 * (1.0 - x2 / 72.0))));
    let c = 1.0 - x2 / 2.0 * (1.0 - x2 / 12.0 * (1.0 - x2 / 30.0 * (1.0 - x2 / 56.0)));
    match quarter as i32 & 3 {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

/// Per-vertex ambient occlusion of a static mesh: for each vertex, the share of its cosine-
/// weighted hemisphere that is open within `max_distance`, 0 fully occluded to 1 open. Write it
/// into the mesh with [`MeshData::set_occlusion`]. The bake runs on this thread
/// ([`ambient_occlusion_on`] spreads it over the job pool) and uses only basic float arithmetic
/// and square roots (no `sin` or `cos`), so a mesh and options bake to the same bits on every
/// platform. Fails for a mesh [`MeshData::validate`] refuses.
pub fn ambient_occlusion(
    mesh: &MeshData,
    options: &AoBakeOptions,
) -> Result<Vec<f32>, crate::RenderError> {
    bake_occlusion(mesh, options, None)
}

/// [`ambient_occlusion`] with its vertices split into jobs on `jobs`. Each vertex depends only
/// on its own index and the seed, so the result has the same bits as the one-thread bake.
pub fn ambient_occlusion_on(
    jobs: &euc_kernel::JobSystem,
    mesh: &MeshData,
    options: &AoBakeOptions,
) -> Result<Vec<f32>, crate::RenderError> {
    bake_occlusion(mesh, options, Some(jobs))
}

fn bake_occlusion(
    mesh: &MeshData,
    options: &AoBakeOptions,
    jobs: Option<&euc_kernel::JobSystem>,
) -> Result<Vec<f32>, crate::RenderError> {
    mesh.validate()?;
    let v = |p: [f32; 3]| Vec3::new(p[0], p[1], p[2]);
    let mut tris = Vec::with_capacity(mesh.indices.len() / 3 + options.occluders.len());
    for tri in mesh.indices.as_chunks::<3>().0 {
        let [a, b, c] = tri.map(|i| v(mesh.positions[i as usize]));
        tris.push(Tri {
            a,
            e1: b - a,
            e2: c - a,
        });
    }
    for [a, b, c] in &options.occluders {
        let (a, b, c) = (v(*a), v(*b), v(*c));
        tris.push(Tri {
            a,
            e1: b - a,
            e2: c - a,
        });
    }
    let bvh = Bvh::new(tris);
    let normals = if mesh.normals.len() == mesh.positions.len() {
        mesh.normals.clone()
    } else {
        mesh.computed_normals()
    };
    let rays = options.rays.max(1);
    let strength = options.strength.clamp(0.0, 1.0);
    let max_distance = options.max_distance.max(0.0);
    // A stratified cosine-weighted set, rotated per vertex.
    let side = (rays as f32).sqrt().ceil() as u32;
    let bake_vertex = |i: usize, stack: &mut Vec<u32>| -> f32 {
        let p = mesh.positions[i];
        let n = v(normals[i]).normalize_or_zero();
        if n == Vec3::ZERO || max_distance == 0.0 {
            return 1.0;
        }
        let (t, b) = basis(n);
        let origin = v(p) + n * options.bias;
        let mut rng = splitmix(options.seed ^ (i as u64).wrapping_mul(0x2545_f491_4f6c_dd1d));
        let spin = unit(rng);
        let mut open = 0u32;
        for k in 0..rays {
            rng = splitmix(rng);
            let (cell_u, cell_v) = (k % side, (k / side) % side);
            let ju = unit(rng);
            let jv = unit(splitmix(rng));
            let u1 = (cell_u as f32 + ju) / side as f32;
            let u2 = (cell_v as f32 + jv) / side as f32;
            let r = u1.sqrt();
            let (sin, cos) = sin_cos_turns(u2 + spin);
            let local = Vec3::new(r * cos, r * sin, (1.0 - u1).max(0.0).sqrt());
            let dir = (t * local.x + b * local.y + n * local.z).normalize_or_zero();
            if !bvh.occluded(origin, dir, max_distance, stack) {
                open += 1;
            }
        }
        let ao = open as f32 / rays as f32;
        1.0 - strength * (1.0 - ao)
    };
    let mut out = vec![1.0f32; mesh.positions.len()];
    let bake_part = |offset: usize, part: &mut [f32]| {
        let mut stack = Vec::with_capacity(64);
        for (k, ao) in part.iter_mut().enumerate() {
            *ao = bake_vertex(offset + k, &mut stack);
        }
    };
    match jobs {
        // Jobs of 64 vertices: enough rays each to outweigh a job's cost.
        Some(jobs) => jobs.parallel_chunks_mut(&mut out, 64, bake_part),
        None => bake_part(0, &mut out),
    }
    Ok(out)
}

impl MeshData {
    /// Writes per-vertex ambient occlusion (one value a vertex, 0 to 1, such as
    /// [`ambient_occlusion`]'s) into the alpha of [`MeshData::colors`], filling them with white
    /// first when the mesh has none.
    pub fn set_occlusion(&mut self, occlusion: &[f32]) {
        if self.colors.len() != self.positions.len() {
            self.colors = vec![[1.0; 4]; self.positions.len()];
        }
        for (color, ao) in self.colors.iter_mut().zip(occlusion) {
            color[3] = ao.clamp(0.0, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An L of two unit quads meeting at a right angle along the z axis: a floor on +x and a
    /// wall on +y, facing into the corner. Each quad is split into a 4 × 4 grid.
    fn l_shape() -> MeshData {
        let mut mesh = MeshData::default();
        let n = 4;
        for (normal, map) in [
            (
                [0.0, 1.0, 0.0],
                (|a: f32, b: f32| [a, 0.0, b]) as fn(f32, f32) -> [f32; 3],
            ),
            ([1.0, 0.0, 0.0], |a: f32, b: f32| [0.0, a, b]),
        ] {
            let base = mesh.positions.len() as u32;
            for j in 0..=n {
                for i in 0..=n {
                    mesh.positions
                        .push(map(i as f32 / n as f32, j as f32 / n as f32));
                    mesh.normals.push(normal);
                }
            }
            for j in 0..n {
                for i in 0..n {
                    let a = base + j * (n + 1) + i;
                    let (b, c, d) = (a + 1, a + n + 2, a + n + 1);
                    mesh.indices.extend([a, b, c, a, c, d]);
                }
            }
        }
        mesh
    }

    #[test]
    fn an_l_shapes_inner_corner_bakes_darker_than_its_open_edge() {
        let mesh = l_shape();
        let options = AoBakeOptions {
            max_distance: 2.0,
            ..AoBakeOptions::default()
        };
        let ao = ambient_occlusion(&mesh, &options).unwrap();
        // Floor vertices at x = 0 (in the corner) and x = 1 (the open edge), mid-depth.
        let at = |x: f32, z: f32| {
            let i = mesh
                .positions
                .iter()
                .zip(&mesh.normals)
                .position(|(p, n)| {
                    n[1] == 1.0 && (p[0] - x).abs() < 1e-6 && (p[2] - z).abs() < 1e-6
                })
                .unwrap();
            ao[i]
        };
        let (corner, edge) = (at(0.25, 0.5), at(1.0, 0.5));
        assert!(corner < 0.85, "corner {corner}");
        assert!(edge > corner + 0.15, "edge {edge} corner {corner}");
        assert!(ao.iter().all(|a| (0.0..=1.0).contains(a)));
        // A lone quad is open everywhere.
        let mut floor = l_shape();
        floor.indices.truncate(floor.indices.len() / 2);
        let open = ambient_occlusion(&floor, &options).unwrap();
        assert!(open[..25].iter().all(|a| *a == 1.0), "{open:?}");
        // Strength 0 leaves every vertex at 1.
        let none = ambient_occlusion(
            &mesh,
            &AoBakeOptions {
                strength: 0.0,
                ..options.clone()
            },
        )
        .unwrap();
        assert!(none.iter().all(|a| *a == 1.0));
    }

    #[test]
    fn sin_and_cos_without_the_platform() {
        for k in 0..1000 {
            let turns = k as f32 / 997.0 - 0.3;
            let (s, c) = sin_cos_turns(turns);
            let a = f64::from(turns) * std::f64::consts::TAU;
            assert!((f64::from(s) - a.sin()).abs() < 4e-7, "{turns}");
            assert!((f64::from(c) - a.cos()).abs() < 4e-7, "{turns}");
        }
        // Bad meshes are refused, not indexed out of range.
        let mut bad = MeshData::cube(0.5);
        bad.indices[0] = 999;
        assert!(ambient_occlusion(&bad, &AoBakeOptions::default()).is_err());
    }

    #[test]
    fn bakes_are_deterministic_and_seeded() {
        let mesh = l_shape();
        let options = AoBakeOptions::default().with_ground(-0.01, 4.0);
        let a = ambient_occlusion(&mesh, &options).unwrap();
        let b = ambient_occlusion(&mesh, &options).unwrap();
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&a), bits(&b));
        let other = ambient_occlusion(&mesh, &AoBakeOptions { seed: 7, ..options }).unwrap();
        assert_ne!(bits(&a), bits(&other));
    }

    #[test]
    fn a_ground_occluder_darkens_a_boxs_lower_edges() {
        let cube = MeshData::cube(0.5);
        let plain = ambient_occlusion(&cube, &AoBakeOptions::default()).unwrap();
        // A box on its own: every vertex of a convex shape is open.
        assert!(plain.iter().all(|a| *a == 1.0));
        let grounded =
            ambient_occlusion(&cube, &AoBakeOptions::default().with_ground(-0.501, 5.0)).unwrap();
        // Side-face vertices at the bottom see the ground; those at the top see less of it.
        let side = |y: f32| {
            let (sum, n) = cube
                .positions
                .iter()
                .zip(&cube.normals)
                .zip(&grounded)
                .filter(|((p, nrm), _)| nrm[1] == 0.0 && (p[1] - y).abs() < 1e-6)
                .fold((0.0, 0.0), |(s, n), (_, a)| (s + a, n + 1.0));
            sum / n
        };
        assert!(side(-0.5) < 0.75 && side(0.5) > side(-0.5) + 0.15);
        let mut baked = cube.clone();
        baked.set_occlusion(&grounded);
        assert_eq!(baked.colors.len(), cube.positions.len());
        assert!(baked.colors.iter().all(|c| c[0] == 1.0));
        assert!(baked.validate().is_ok());
    }

    #[test]
    fn five_thousand_triangles_bake_in_a_reasonable_time() {
        // A 50 x 50 grid of quads (5,000 triangles) with a wall.
        let mut mesh = MeshData::default();
        let n = 50u32;
        for j in 0..=n {
            for i in 0..=n {
                let (x, z) = (i as f32 / n as f32 * 10.0, j as f32 / n as f32 * 10.0);
                let y = (x * 1.3).sin() * 0.3 + (z * 0.7).cos() * 0.3;
                mesh.positions.push([x, y, z]);
            }
        }
        for j in 0..n {
            for i in 0..n {
                let a = j * (n + 1) + i;
                mesh.indices
                    .extend([a, a + n + 2, a + 1, a, a + n + 1, a + n + 2]);
            }
        }
        let start = std::time::Instant::now();
        let ao = ambient_occlusion(&mesh, &AoBakeOptions::default()).unwrap();
        let one = start.elapsed();
        let jobs = euc_kernel::JobSystem::new(4);
        let start = std::time::Instant::now();
        let pooled = ambient_occlusion_on(&jobs, &mesh, &AoBakeOptions::default()).unwrap();
        let four = start.elapsed();
        // Measured in REND-35's terms: `cargo test --release -p euc_renderer --lib
        // five_thousand -- --nocapture` prints it.
        println!(
            "5,000 triangles, {} vertices, 64 rays: {:.1} ms on this thread, {:.1} ms on 4 workers",
            mesh.positions.len(),
            one.as_secs_f64() * 1e3,
            four.as_secs_f64() * 1e3
        );
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(
            bits(&ao),
            bits(&pooled),
            "the job bake matches the one-thread bake"
        );
        assert_eq!(ao.len(), mesh.positions.len());
        // Hollows are darker than crests.
        let min = ao.iter().copied().fold(1.0, f32::min);
        assert!(min < 1.0);
    }
}
