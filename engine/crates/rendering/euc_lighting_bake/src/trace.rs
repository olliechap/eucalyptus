//! The bake's CPU path tracer: a median-split BVH and an unbiased estimator of the radiance
//! arriving at a point from a direction.
//!
//! Everything here is bit-exact on every machine: only `f32` add, subtract, multiply, divide,
//! square root, min and max, each correctly rounded by IEEE 754 (Rust never fuses a multiply and
//! an add on its own), and integer hashing for random numbers. Directions are drawn by
//! rejection from a square or a cube rather than through `sin` and `cos`, whose results differ
//! between C libraries.

use crate::scene::{BakeScene, MAX_TRIANGLES, V3};
use crate::BakeError;

/// Ray offset off a surface, in metres.
pub(crate) const EPSILON: f32 = 1e-4;
/// Bounces before Russian roulette starts.
const ROULETTE_AFTER: u32 = 3;
/// Most triangles in a BVH leaf.
const LEAF_TRIANGLES: usize = 4;
/// Traversal stack depth; the build never goes deeper.
const STACK: usize = 64;
/// How far a box's exit distance is widened, so rounding never culls a hit on its face.
const SLAB_SLACK: f32 = 1.0 + 1e-5;
const INV_PI: f32 = 1.0 / std::f32::consts::PI;
const PI: f32 = std::f32::consts::PI;

pub(crate) fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub(crate) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn mul(a: V3, b: V3) -> V3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}
pub(crate) fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub(crate) fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(crate) fn normalize(a: V3) -> V3 {
    let len = dot(a, a).sqrt();
    if len > 0.0 {
        scale(a, 1.0 / len)
    } else {
        a
    }
}
pub(crate) fn luminance(c: V3) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The PCG hash (the reference's).
fn pcg(v: u32) -> u32 {
    let state = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

/// The random numbers of one ray: a PCG chain from the probe, the ray and the seed.
pub(crate) struct Rng(u32);

impl Rng {
    pub(crate) fn new(item: u32, ray: u32, seed: u32) -> Self {
        Self(pcg(item ^ pcg(ray.wrapping_add(pcg(seed)))))
    }

    /// Uniform in `[0, 1)`.
    pub(crate) fn next(&mut self) -> f32 {
        self.0 = pcg(self.0);
        (self.0 >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    /// Uniform in `(-1, 1)`.
    fn signed(&mut self) -> f32 {
        self.next() * 2.0 - 1.0
    }

    /// A point uniform in the unit disc, by rejection from its square.
    fn disc(&mut self) -> (f32, f32) {
        loop {
            let (x, y) = (self.signed(), self.signed());
            if x * x + y * y < 1.0 {
                return (x, y);
            }
        }
    }

    /// A direction uniform on the sphere: a point uniform in the unit ball, by rejection from
    /// its cube, normalised.
    pub(crate) fn sphere(&mut self) -> V3 {
        loop {
            let p = [self.signed(), self.signed(), self.signed()];
            let len2 = dot(p, p);
            if len2 < 1.0 && len2 > 1e-6 {
                return scale(p, 1.0 / len2.sqrt());
            }
        }
    }
}

/// Two unit vectors at right angles to unit `n` and to each other; `t × b = n`.
pub(crate) fn basis(n: V3) -> (V3, V3) {
    let a = if n[0].abs() > 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let t = normalize(cross(a, n));
    (t, cross(n, t))
}

/// A cosine-distributed direction about `n` (Malley's method: a disc point lifted to the
/// hemisphere). Its density is `n·l / π`.
fn cosine_sample(n: V3, rng: &mut Rng) -> V3 {
    let (x, y) = rng.disc();
    let z = (1.0 - x * x - y * y).max(0.0).sqrt();
    let (t, b) = basis(n);
    normalize(add(add(scale(t, x), scale(b, y)), scale(n, z)))
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Node {
    min: V3,
    max: V3,
    /// A leaf's first triangle in `order`, or an inner node's right child.
    next: u32,
    /// Triangles in a leaf, 0 for an inner node (whose left child follows it).
    count: u32,
}

/// A bounding volume hierarchy over a scene's triangles, split at the median of the widest
/// centroid axis; ties keep index order, so a scene always builds the same tree.
pub(crate) struct Bvh {
    nodes: Vec<Node>,
    order: Vec<u32>,
}

fn centroid(tri: &[V3; 3]) -> V3 {
    scale(add(add(tri[0], tri[1]), tri[2]), 1.0 / 3.0)
}

impl Bvh {
    pub(crate) fn build(triangles: &[[V3; 3]]) -> Self {
        let mut bvh = Self {
            nodes: Vec::new(),
            order: (0..triangles.len() as u32).collect(),
        };
        if !triangles.is_empty() {
            bvh.split(triangles, 0, triangles.len(), 0);
        }
        bvh
    }

    fn split(&mut self, triangles: &[[V3; 3]], first: usize, end: usize, depth: usize) {
        let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
        let (mut cmin, mut cmax) = ([f32::MAX; 3], [f32::MIN; 3]);
        for &t in &self.order[first..end] {
            let tri = triangles[t as usize];
            let c = centroid(&tri);
            for k in 0..3 {
                for p in tri {
                    min[k] = min[k].min(p[k]);
                    max[k] = max[k].max(p[k]);
                }
                cmin[k] = cmin[k].min(c[k]);
                cmax[k] = cmax[k].max(c[k]);
            }
        }
        let index = self.nodes.len();
        self.nodes.push(Node {
            min,
            max,
            next: first as u32,
            count: (end - first) as u32,
        });
        if end - first <= LEAF_TRIANGLES || depth + 2 >= STACK {
            return;
        }
        let axis = (0..3)
            .max_by(|&a, &b| (cmax[a] - cmin[a]).total_cmp(&(cmax[b] - cmin[b])))
            .unwrap_or(0);
        self.order[first..end].sort_by(|&a, &b| {
            centroid(&triangles[a as usize])[axis]
                .total_cmp(&centroid(&triangles[b as usize])[axis])
                .then(a.cmp(&b))
        });
        let mid = first + (end - first) / 2;
        self.nodes[index].count = 0;
        self.split(triangles, first, mid, depth + 1);
        self.nodes[index].next = self.nodes.len() as u32;
        self.split(triangles, mid, end, depth + 1);
    }

    /// The nearest hit closer than `t_max`: `(distance, triangle)`.
    pub(crate) fn intersect(
        &self,
        triangles: &[[V3; 3]],
        origin: V3,
        dir: V3,
        t_max: f32,
    ) -> Option<(f32, u32)> {
        if self.nodes.is_empty() {
            return None;
        }
        let inv = dir.map(|d| 1.0 / d);
        let mut best: Option<(f32, u32)> = None;
        let mut stack = [0u32; STACK];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let at = stack[top];
            let node = self.nodes[at as usize];
            if !slab(&node, origin, inv, best.map_or(t_max, |b| b.0)) {
                continue;
            }
            if node.count > 0 {
                for i in node.next..node.next + node.count {
                    let t = self.order[i as usize];
                    if let Some(d) = hit(&triangles[t as usize], origin, dir)
                        && d < best.map_or(t_max, |b| b.0)
                    {
                        best = Some((d, t));
                    }
                }
            } else {
                stack[top] = node.next;
                stack[top + 1] = at + 1;
                top += 2;
            }
        }
        best
    }
}

impl Bvh {
    /// The nearest triangle to `p` closer than `sqrt(max_d2)`: `(squared distance, triangle)`.
    /// Children are walked nearer box first; ties keep the lower triangle index, so the answer
    /// never depends on the walk (LGT-08).
    pub(crate) fn closest(&self, triangles: &[[V3; 3]], p: V3, max_d2: f32) -> Option<(f32, u32)> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut best: Option<(f32, u32)> = None;
        let bound = |best: &Option<(f32, u32)>| best.map_or(max_d2, |b| b.0);
        let mut stack = [0u32; STACK];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let at = stack[top];
            let node = self.nodes[at as usize];
            if box_d2(&node, p) > bound(&best) {
                continue;
            }
            if node.count > 0 {
                for i in node.next..node.next + node.count {
                    let t = self.order[i as usize];
                    let d2 = point_triangle_d2(p, &triangles[t as usize]);
                    let better = match best {
                        None => d2 <= max_d2,
                        Some((b, bt)) => d2 < b || (d2 == b && t < bt),
                    };
                    if better {
                        best = Some((d2, t));
                    }
                }
            } else {
                let (left, right) = (at + 1, node.next);
                let (dl, dr) = (
                    box_d2(&self.nodes[left as usize], p),
                    box_d2(&self.nodes[right as usize], p),
                );
                // The nearer child is popped first.
                let (first, second) = if dr < dl {
                    (right, left)
                } else {
                    (left, right)
                };
                stack[top] = second;
                stack[top + 1] = first;
                top += 2;
            }
        }
        best
    }
}

/// The squared distance from `p` to a node's box, 0 inside it.
fn box_d2(node: &Node, p: V3) -> f32 {
    let mut d2 = 0.0f32;
    for (k, v) in p.iter().enumerate() {
        let d = (node.min[k] - v).max(v - node.max[k]).max(0.0);
        d2 += d * d;
    }
    d2
}

/// The point of a triangle nearest `p` (Ericson, "Real-Time Collision Detection", 5.1.5), by
/// the Voronoi region of `p`; a degenerate triangle falls to its nearest edge or corner.
pub(crate) fn closest_on_triangle(p: V3, tri: &[V3; 3]) -> V3 {
    let [a, b, c] = *tri;
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(p, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 && d1 - d3 > 0.0 {
        return add(a, scale(ab, d1 / (d1 - d3)));
    }
    let cp = sub(p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 && d2 - d6 > 0.0 {
        return add(a, scale(ac, d2 / (d2 - d6)));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 && (d4 - d3) + (d5 - d6) > 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return add(b, scale(sub(c, b), w));
    }
    let sum = va + vb + vc;
    if sum > 0.0 {
        let v = vb / sum;
        let w = vc / sum;
        return add(a, add(scale(ab, v), scale(ac, w)));
    }
    // Degenerate: the nearest of the three edges.
    let mut best = a;
    let mut best_d2 = f32::MAX;
    for (s, e) in [(a, b), (b, c), (c, a)] {
        let q = closest_on_segment(p, s, e);
        let d = sub(p, q);
        if dot(d, d) < best_d2 {
            best_d2 = dot(d, d);
            best = q;
        }
    }
    best
}

fn closest_on_segment(p: V3, a: V3, b: V3) -> V3 {
    let ab = sub(b, a);
    let len2 = dot(ab, ab);
    if len2 <= 0.0 {
        return a;
    }
    let t = (dot(sub(p, a), ab) / len2).clamp(0.0, 1.0);
    add(a, scale(ab, t))
}

/// The squared distance from `p` to a triangle.
pub(crate) fn point_triangle_d2(p: V3, tri: &[V3; 3]) -> f32 {
    let d = sub(p, closest_on_triangle(p, tri));
    dot(d, d)
}

fn slab(node: &Node, origin: V3, inv: V3, t_max: f32) -> bool {
    let (mut near, mut far) = (0.0f32, t_max);
    for k in 0..3 {
        let a = (node.min[k] - origin[k]) * inv[k];
        let b = (node.max[k] - origin[k]) * inv[k];
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    near <= far * SLAB_SLACK
}

/// Möller–Trumbore, both sides.
fn hit(tri: &[V3; 3], origin: V3, dir: V3) -> Option<f32> {
    let e1 = sub(tri[1], tri[0]);
    let e2 = sub(tri[2], tri[0]);
    let p = cross(dir, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(origin, tri[0]);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(dir, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = dot(e2, q) * inv;
    (t > EPSILON).then_some(t)
}

/// The power heuristic for one sample from each of two strategies.
fn power(a: f32, b: f32) -> f32 {
    let (a2, b2) = (a * a, b * b);
    if a2 + b2 > 0.0 {
        a2 / (a2 + b2)
    } else {
        0.0
    }
}

/// The emissive triangles, picked by area times emitted luminance.
struct Emitters {
    triangles: Vec<u32>,
    /// Running sum of the weights, ending at 1.
    cdf: Vec<f32>,
    /// The chance of picking each scene triangle; 0 for one that does not emit.
    chance: Vec<f32>,
}

impl Emitters {
    fn new(scene: &BakeScene) -> Self {
        let mut triangles = Vec::new();
        let mut weights = Vec::new();
        for (i, (tri, m)) in scene
            .triangles
            .iter()
            .zip(&scene.triangle_material)
            .enumerate()
        {
            let w = area(tri) * luminance(scene.materials[*m as usize].emission);
            if w > 0.0 {
                triangles.push(i as u32);
                weights.push(w);
            }
        }
        // Summed in f64 in index order, so the weights are the same on every machine.
        let total: f64 = weights.iter().map(|w| f64::from(*w)).sum();
        let mut chance = vec![0.0f32; scene.triangles.len()];
        let mut cdf = Vec::with_capacity(weights.len());
        let mut running = 0.0f64;
        for (t, w) in triangles.iter().zip(&weights) {
            running += f64::from(*w);
            cdf.push((running / total) as f32);
            chance[*t as usize] = (f64::from(*w) / total) as f32;
        }
        if let Some(last) = cdf.last_mut() {
            *last = 1.0;
        }
        Self {
            triangles,
            cdf,
            chance,
        }
    }

    fn pick(&self, u: f32) -> u32 {
        let i = self.cdf.partition_point(|c| *c <= u);
        self.triangles[i.min(self.triangles.len() - 1)]
    }
}

/// The triangles of an indexed triangle list, checked: at least one triangle, at most
/// [`MAX_TRIANGLES`], finite positions and indices in range (LGT-08, LGT-29).
pub(crate) fn triangle_list(
    positions: &[[f32; 3]],
    indices: &[u32],
) -> Result<Vec<[V3; 3]>, BakeError> {
    let bad = |why: String| Err(BakeError::BadMesh(why));
    if indices.is_empty() || !indices.len().is_multiple_of(3) {
        return bad("a triangle list with a triangle in it is needed".into());
    }
    if indices.len() / 3 > MAX_TRIANGLES as usize {
        return bad(format!("at most {MAX_TRIANGLES} triangles"));
    }
    if positions.iter().flatten().any(|v| !v.is_finite()) {
        return bad("a position is not finite".into());
    }
    let mut triangles = Vec::with_capacity(indices.len() / 3);
    for t in indices.as_chunks::<3>().0 {
        let mut tri = [[0.0f32; 3]; 3];
        for (corner, i) in tri.iter_mut().zip(t) {
            *corner = *positions
                .get(*i as usize)
                .ok_or_else(|| BakeError::BadMesh("an index is out of range".into()))?;
        }
        triangles.push(tri);
    }
    Ok(triangles)
}

pub(crate) fn area(tri: &[V3; 3]) -> f32 {
    let c = cross(sub(tri[1], tri[0]), sub(tri[2], tri[0]));
    0.5 * dot(c, c).sqrt()
}

/// The unit normal of a triangle's front (counter-clockwise) face.
pub(crate) fn normal(tri: &[V3; 3]) -> V3 {
    normalize(cross(sub(tri[1], tri[0]), sub(tri[2], tri[0])))
}

/// A scene ready to trace.
pub(crate) struct Tracer<'a> {
    scene: &'a BakeScene,
    bvh: Bvh,
    emitters: Emitters,
    pub(crate) max_bounces: u32,
}

/// One sample of [`Tracer::irradiance`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct IrradianceSample {
    /// Irradiance about the normal, in lux.
    pub(crate) irradiance: V3,
    /// The sample's directions weighted by the luminance each brought.
    pub(crate) toward: V3,
    /// What the bounce's first segment hit.
    pub(crate) first: Option<FirstHit>,
}

/// What the first segment of a path hit, for probe validity.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FirstHit {
    pub(crate) distance: f32,
    /// The ray hit the back of a one-sided surface.
    pub(crate) inside: bool,
}

impl<'a> Tracer<'a> {
    pub(crate) fn new(scene: &'a BakeScene, max_bounces: u32) -> Self {
        Self {
            scene,
            bvh: Bvh::build(&scene.triangles),
            emitters: Emitters::new(scene),
            max_bounces,
        }
    }

    fn sky(&self, dir: V3) -> V3 {
        if dir[1] >= 0.0 {
            self.scene.sky_upper
        } else {
            self.scene.sky_lower
        }
    }

    pub(crate) fn occluded(&self, from: V3, dir: V3, t_max: f32) -> bool {
        self.bvh
            .intersect(&self.scene.triangles, from, dir, t_max)
            .is_some()
    }

    /// The radiance arriving at `origin` from direction `dir` (unit): one path, with the sun,
    /// the point lights and one emissive triangle sampled at every bounce by shadow rays, the
    /// emitters' two strategies weighted by the power heuristic, and Russian roulette from the
    /// fourth bounce. Delta lights are never seen directly, so the result is what a probe at
    /// `origin` holds: everything but the direct sun and point lights.
    pub(crate) fn radiance(&self, origin: V3, dir: V3, rng: &mut Rng) -> (V3, Option<FirstHit>) {
        self.path(origin, dir, None, rng)
    }

    /// One sample of the irradiance arriving at `point` on a surface facing unit `n`, about
    /// `n` (LGT-20's lightmap texels): one emissive triangle by a shadow ray, weighted against
    /// the cosine bounce that would find it, then that bounce's path, as at every bounce of
    /// [`Self::radiance`]. Like a probe, it leaves out the direct sun and point lights.
    pub(crate) fn irradiance(&self, point: V3, n: V3, rng: &mut Rng) -> IrradianceSample {
        let mut irradiance = [0.0f32; 3];
        let mut toward = [0.0f32; 3];
        if let Some((emission, weight, l)) = self.sample_emitter(point, n, rng) {
            let e = scale(emission, weight);
            irradiance = add(irradiance, e);
            toward = add(toward, scale(l, luminance(e)));
        }
        let dir = cosine_sample(n, rng);
        let pdf = dot(n, dir).max(0.0) * INV_PI;
        let (radiance, first) = self.path(point, dir, Some(pdf), rng);
        let e = scale(radiance, PI);
        irradiance = add(irradiance, e);
        toward = add(toward, scale(dir, luminance(e)));
        IrradianceSample {
            irradiance,
            toward,
            first,
        }
    }

    /// One emissive triangle sampled from `point` on a surface facing `n` by a shadow ray:
    /// `(emission, weight, direction)`, where `emission × weight` is that sample's irradiance,
    /// already weighted against the cosine bounce by the power heuristic. Draws three random
    /// numbers whenever the scene has emitters.
    fn sample_emitter(&self, point: V3, n: V3, rng: &mut Rng) -> Option<(V3, f32, V3)> {
        if self.emitters.triangles.is_empty() {
            return None;
        }
        let scene = self.scene;
        let tris = &scene.triangles;
        let pick = self.emitters.pick(rng.next());
        let lt = &tris[pick as usize];
        let (r1, r2) = (rng.next(), rng.next());
        let s = r1.sqrt();
        let (u, v) = (1.0 - s, r2 * s);
        let target = add(
            add(lt[0], scale(sub(lt[1], lt[0]), u)),
            scale(sub(lt[2], lt[0]), v),
        );
        let to = sub(target, point);
        let d2 = dot(to, to);
        let dist = d2.sqrt();
        let l = scale(to, 1.0 / dist.max(1e-12));
        let cos = dot(n, l);
        let cos_l = dot(normal(lt), l).abs();
        if cos > 0.0 && cos_l > 0.0 && !self.occluded(point, l, dist * (1.0 - 1e-4) - EPSILON) {
            let emission =
                scene.materials[scene.triangle_material[pick as usize] as usize].emission;
            let p_l = self.emitters.chance[pick as usize] * d2 / (area(lt) * cos_l);
            let p_b = cos * INV_PI;
            let w = power(p_l, p_b) * cos / p_l;
            return Some((emission, w, l));
        }
        None
    }

    /// The path loop of [`Self::radiance`]; `prev_pdf` is the density the first direction was
    /// drawn with by a cosine bounce, or none for a probe's ray.
    fn path(
        &self,
        origin: V3,
        dir: V3,
        prev_pdf: Option<f32>,
        rng: &mut Rng,
    ) -> (V3, Option<FirstHit>) {
        let mut sink = Plain::default();
        let first = self.path_into(origin, dir, prev_pdf, rng, &mut sink);
        (sink.radiance, first)
    }

    /// [`Self::radiance`] split by source (LGT-31): the radiance, then what the path owes to
    /// each source at unit strength, in `terms`: the static sources (emitters and point
    /// lights, as they are), the upper sky and the lower sky (per nit), then the sun at each
    /// of `keys` (unit directions toward it, per lux). The path draws the same random numbers
    /// as [`Self::radiance`], so the radiance is its result bit for bit. `terms` holds
    /// `3 + keys.len()` values and is added to.
    pub(crate) fn radiance_terms(
        &self,
        origin: V3,
        dir: V3,
        keys: &[V3],
        rng: &mut Rng,
        terms: &mut [V3],
    ) -> V3 {
        let mut sink = Split {
            plain: Plain::default(),
            keys,
            terms,
        };
        self.path_into(origin, dir, None, rng, &mut sink);
        sink.plain.radiance
    }

    /// The path loop, handing the light it finds to `sink` in the order it finds it.
    fn path_into<S: PathSink>(
        &self,
        origin: V3,
        dir: V3,
        prev_pdf: Option<f32>,
        rng: &mut Rng,
        sink: &mut S,
    ) -> Option<FirstHit> {
        let scene = self.scene;
        let tris = &scene.triangles;
        let mut origin = origin;
        let mut dir = dir;
        let mut throughput = [1.0f32; 3];
        let mut first = None;
        // The density the last bounce chose `dir` with, per solid angle; none for a probe's ray.
        let mut prev_pdf = prev_pdf;
        for bounce in 0..self.max_bounces.max(1) {
            let Some((t, tri)) = self.bvh.intersect(tris, origin, dir, f32::MAX) else {
                sink.sky(self, throughput, dir);
                break;
            };
            let corners = &tris[tri as usize];
            let material = scene.materials[scene.triangle_material[tri as usize] as usize];
            let front = normal(corners);
            let cos_hit = dot(front, dir);
            if bounce == 0 {
                first = Some(FirstHit {
                    distance: t,
                    inside: material.one_sided && cos_hit > 0.0,
                });
            }
            let n = if cos_hit > 0.0 {
                scale(front, -1.0)
            } else {
                front
            };
            let chance = self.emitters.chance[tri as usize];
            if chance > 0.0 {
                let weight = match prev_pdf {
                    None => 1.0,
                    Some(p_b) => {
                        let p_l = chance * t * t / (area(corners) * cos_hit.abs().max(1e-12));
                        power(p_b, p_l)
                    }
                };
                sink.other(scale(mul(throughput, material.emission), weight));
            }
            if material.albedo == [0.0; 3] {
                break;
            }
            let point = add(add(origin, scale(dir, t)), scale(n, EPSILON));
            let diffuse = mul(throughput, scale(material.albedo, INV_PI));
            sink.sun(self, point, n, diffuse);
            for light in &scene.points {
                let to = sub(light.position, point);
                let d2 = dot(to, to);
                let dist = d2.sqrt();
                let l = scale(to, 1.0 / dist.max(1e-12));
                let cos = dot(n, l);
                if cos > 0.0 && !self.occluded(point, l, dist) {
                    let arriving = scale(light.intensity, cos / d2.max(1e-12));
                    sink.other(mul(diffuse, arriving));
                }
            }
            if let Some((emission, w, _)) = self.sample_emitter(point, n, rng) {
                sink.other(scale(mul(diffuse, emission), w));
            }
            throughput = mul(throughput, material.albedo);
            if bounce >= ROULETTE_AFTER {
                let keep = throughput[0].max(throughput[1]).max(throughput[2]).min(1.0);
                if rng.next() >= keep {
                    break;
                }
                throughput = scale(throughput, 1.0 / keep);
            }
            origin = point;
            dir = cosine_sample(n, rng);
            prev_pdf = Some(dot(n, dir).max(0.0) * INV_PI);
        }
        first
    }
}

/// Where a path's light goes, in the order the path finds it.
trait PathSink {
    /// The path left the scene along `dir` carrying `throughput`.
    fn sky(&mut self, tracer: &Tracer<'_>, throughput: V3, dir: V3);
    /// Light from an emitter or a point light, already weighted.
    fn other(&mut self, light: V3);
    /// A bounce at `point` facing `n` whose diffuse factor is `diffuse`: the sun's shadow ray.
    fn sun(&mut self, tracer: &Tracer<'_>, point: V3, n: V3, diffuse: V3);
}

/// The radiance of the scene as it is.
#[derive(Default)]
struct Plain {
    radiance: V3,
}

impl PathSink for Plain {
    fn sky(&mut self, tracer: &Tracer<'_>, throughput: V3, dir: V3) {
        self.radiance = add(self.radiance, mul(throughput, tracer.sky(dir)));
    }

    fn other(&mut self, light: V3) {
        self.radiance = add(self.radiance, light);
    }

    fn sun(&mut self, tracer: &Tracer<'_>, point: V3, n: V3, diffuse: V3) {
        if let Some(sun) = tracer.scene.sun {
            let cos = dot(n, sun.direction);
            if cos > 0.0 && !tracer.occluded(point, sun.direction, f32::MAX) {
                self.radiance = add(self.radiance, scale(mul(diffuse, sun.illuminance), cos));
            }
        }
    }
}

/// The radiance, and the same light split by source at unit strength (LGT-31).
struct Split<'k, 't> {
    plain: Plain,
    keys: &'k [V3],
    terms: &'t mut [V3],
}

impl PathSink for Split<'_, '_> {
    fn sky(&mut self, tracer: &Tracer<'_>, throughput: V3, dir: V3) {
        self.plain.sky(tracer, throughput, dir);
        let k = if dir[1] >= 0.0 { 1 } else { 2 };
        self.terms[k] = add(self.terms[k], throughput);
    }

    fn other(&mut self, light: V3) {
        self.plain.other(light);
        self.terms[0] = add(self.terms[0], light);
    }

    fn sun(&mut self, tracer: &Tracer<'_>, point: V3, n: V3, diffuse: V3) {
        self.plain.sun(tracer, point, n, diffuse);
        for (k, key) in self.keys.iter().enumerate() {
            let cos = dot(n, *key);
            if cos > 0.0 && !tracer.occluded(point, *key, f32::MAX) {
                self.terms[3 + k] = add(self.terms[3 + k], scale(diffuse, cos));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_directions_are_unit_and_spread_evenly() {
        let mut rng = Rng::new(3, 5, 7);
        let mut mean = [0.0f32; 3];
        let n = 20_000;
        for _ in 0..n {
            let d = rng.sphere();
            assert!((dot(d, d) - 1.0).abs() < 1e-5);
            mean = add(mean, scale(d, 1.0 / n as f32));
        }
        assert!(dot(mean, mean).sqrt() < 0.02, "{mean:?}");
        // Cosine samples: the mean of n·l is 2/3.
        let up = normalize([0.3, 0.8, -0.2]);
        let mut cos = 0.0;
        for _ in 0..n {
            let l = cosine_sample(up, &mut rng);
            assert!(dot(l, up) >= 0.0);
            cos += dot(l, up) / n as f32;
        }
        assert!((cos - 2.0 / 3.0).abs() < 0.01, "{cos}");
    }

    #[test]
    fn the_bvh_finds_the_nearest_hit_as_brute_force_does() {
        let mut scene = BakeScene::default();
        let m = scene.material(crate::BakeMaterial::diffuse([0.5; 3]));
        let mut rng = Rng::new(1, 2, 3);
        for _ in 0..200 {
            let c = [rng.signed() * 4.0, rng.signed() * 4.0, rng.signed() * 4.0];
            let a = add(c, scale(rng.sphere(), 0.4));
            let b = add(c, scale(rng.sphere(), 0.4));
            scene.triangle([c, a, b], m);
        }
        let bvh = Bvh::build(&scene.triangles);
        for _ in 0..500 {
            let o = scale(rng.sphere(), 6.0 * rng.next());
            let d = rng.sphere();
            let brute = scene
                .triangles
                .iter()
                .enumerate()
                .filter_map(|(i, t)| hit(t, o, d).map(|h| (h, i as u32)))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            assert_eq!(bvh.intersect(&scene.triangles, o, d, f32::MAX), brute);
        }
    }
}
