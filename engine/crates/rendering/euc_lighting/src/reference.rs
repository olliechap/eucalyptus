//! The path-traced reference (LGT-03): ground truth for lighting goldens, never on a shipping
//! path. It is behind the `reference` feature and no renderer feature calls it.
//!
//! A [`RefScene`] is triangles with materials (an albedo and an emitted radiance, Lambertian or,
//! with [`RefSpecular`], the engine's own GGX BRDF), a uniform sky radiance, an optional sun, up
//! to [`MAX_POINTS`] point lights and up to [`MAX_AREAS`] area lights. [`Bvh::build`] splits its
//! triangles on the CPU at the median of the widest centroid axis, and the same flattened nodes
//! are traced by [`trace_cpu`] and, in compute, by [`PathTracer`]. Both run the same unbiased
//! estimator: camera rays jittered in the pixel, emission counted where a path hits it, the sun
//! and the point lights by a shadow ray at every bounce (they are delta lights, so no path hits
//! them), the sky where a path escapes, cosine-weighted bounces off Lambertian surfaces and a
//! one-sample mixture of GGX and cosine sampling off GGX ones, and Russian roulette from the
//! fourth bounce. Area lights are glowing, transparent sheets that block nothing: at every
//! bounce one of them, picked uniformly, is sampled uniformly over its area by a shadow ray
//! (next-event estimation), and every path segment that crosses one on its emitting side counts
//! its radiance, the two combined by per-light multiple importance sampling (the power
//! heuristic). Camera rays see an area light only when it is `visible`. Every random number
//! comes from a PCG hash of the pixel, the sample number and the seed, so a trace is the same on
//! every run. Radiance is in the lighting module's units (nits, sun illuminance in lux).
//!
//! Positions are `f32` in the scene's own frame: put the scene near its origin.

use euc_rhi::{
    BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType, Buffer,
    BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, Device, PipelineDesc,
    PipelineHandle, ShaderLibrary, ShaderStages,
};

use crate::shaders::BRDF_WGSL;
use crate::units::{brdf_cos, SurfaceParams};
use crate::LightingError;

/// Bounces after which every path ends. Russian roulette ends almost all of them sooner.
pub const MAX_BOUNCES: u32 = 64;
/// Bounces before Russian roulette starts.
const ROULETTE_AFTER: u32 = 3;
/// Most triangles in a BVH leaf.
const LEAF_TRIANGLES: usize = 4;
/// Ray offset off a surface, in metres.
const EPSILON: f32 = 1e-4;
/// Traversal stack depth in the kernel; the build never goes deeper.
const STACK: usize = 32;
/// How far a box's exit distance is widened, so rounding never culls a hit on its face.
const SLAB_SLACK: f32 = 1.0 + 1e-5;
/// Samples per pixel in one dispatch.
const SAMPLES_PER_DISPATCH: u32 = 16;
/// Most point lights in a scene.
pub const MAX_POINTS: usize = 16;
/// Most area lights in a scene.
pub const MAX_AREAS: usize = 16;

type V3 = [f32; 3];

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V3, b: V3) -> V3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}
fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn normalize(a: V3) -> V3 {
    let len = dot(a, a).sqrt();
    if len > 0.0 {
        scale(a, 1.0 / len)
    } else {
        a
    }
}

/// The GGX part of a surface: the engine's roughness and metalness.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RefSpecular {
    /// Perceptual roughness, clamped to 0.045..=1 as the engine's BRDF does.
    pub roughness: f32,
    pub metallic: f32,
}

/// A surface: Lambertian, or the engine's BRDF when it has `specular`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RefMaterial {
    /// Linear reflectance per channel, 0 to 1; the base colour of a GGX surface.
    pub albedo: V3,
    /// Emitted radiance in nits, the same from both sides.
    pub emission: V3,
    /// `None` is Lambertian.
    pub specular: Option<RefSpecular>,
}

impl RefMaterial {
    pub fn diffuse(albedo: V3) -> Self {
        Self {
            albedo,
            emission: [0.0; 3],
            specular: None,
        }
    }

    pub fn emissive(emission: V3) -> Self {
        Self {
            albedo: [0.0; 3],
            emission,
            specular: None,
        }
    }

    /// A surface shaded with the engine's BRDF (`units::brdf_cos`).
    pub fn surface(base: V3, roughness: f32, metallic: f32) -> Self {
        Self {
            albedo: base,
            emission: [0.0; 3],
            specular: Some(RefSpecular {
                roughness,
                metallic,
            }),
        }
    }
}

/// A point light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RefPoint {
    pub position: V3,
    /// Luminous intensity per channel, in candela.
    pub intensity: V3,
}

/// The shape of a [`RefArea`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RefAreaShape {
    /// Corners at center ± u ± v; it faces u × v.
    Quad { u: V3, v: V3 },
    /// Faces the unit `normal`.
    Disc { normal: V3, radius: f32 },
}

/// A flat emitter that lights the scene without blocking anything: a glowing, transparent
/// sheet, as the raster `AreaLight` is (no geometry of its own).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RefArea {
    pub center: V3,
    pub shape: RefAreaShape,
    /// Radiance of its emitting face(s) per channel, in nits.
    pub radiance: V3,
    pub two_sided: bool,
    /// Camera rays see it.
    pub visible: bool,
}

impl RefArea {
    fn normal(&self) -> V3 {
        match self.shape {
            RefAreaShape::Quad { u, v } => normalize(cross(u, v)),
            RefAreaShape::Disc { normal, .. } => normalize(normal),
        }
    }

    fn area(&self) -> f32 {
        match self.shape {
            RefAreaShape::Quad { u, v } => 4.0 * dot(cross(u, v), cross(u, v)).sqrt(),
            RefAreaShape::Disc { radius, .. } => std::f32::consts::PI * radius * radius,
        }
    }

    /// A point spread uniformly over its area.
    fn sample(&self, u1: f32, u2: f32) -> V3 {
        match self.shape {
            RefAreaShape::Quad { u, v } => add(
                self.center,
                add(scale(u, 2.0 * u1 - 1.0), scale(v, 2.0 * u2 - 1.0)),
            ),
            RefAreaShape::Disc { normal, radius } => {
                let (t, b) = basis(normalize(normal));
                let r = radius * u1.sqrt();
                let phi = std::f32::consts::TAU * u2;
                add(
                    self.center,
                    add(scale(t, r * phi.cos()), scale(b, r * phi.sin())),
                )
            }
        }
    }

    /// Where a ray meets it, `(distance, cosine of the ray to its normal)`.
    fn hit(&self, origin: V3, dir: V3) -> Option<(f32, f32)> {
        let n = self.normal();
        let cos = dot(n, dir);
        if cos.abs() < 1e-12 {
            return None;
        }
        let t = dot(n, sub(self.center, origin)) / cos;
        if t <= EPSILON {
            return None;
        }
        let d = sub(add(origin, scale(dir, t)), self.center);
        let inside = match self.shape {
            RefAreaShape::Quad { u, v } => {
                let (uu, vv, uv) = (dot(u, u), dot(v, v), dot(u, v));
                let det = uu * vv - uv * uv;
                let (du, dv) = (dot(d, u), dot(d, v));
                let s = (vv * du - uv * dv) / det;
                let r = (uu * dv - uv * du) / det;
                s.abs() <= 1.0 && r.abs() <= 1.0
            }
            RefAreaShape::Disc { radius, .. } => dot(d, d) <= radius * radius,
        };
        inside.then_some((t, cos))
    }

    /// Whether light leaves it travelling along `dir` from a face that emits.
    fn emits_along(&self, cos_to_normal: f32) -> bool {
        self.two_sided || cos_to_normal > 0.0
    }
}

/// The power heuristic's weight for a strategy of density `a` against one of density `b`.
fn power(a: f32, b: f32) -> f32 {
    let (a2, b2) = (a * a, b * b);
    if a2 + b2 > 0.0 && (a2 + b2).is_finite() {
        a2 / (a2 + b2)
    } else if a.is_infinite() {
        1.0
    } else {
        0.0
    }
}

/// A directional light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RefSun {
    /// Unit direction toward the sun.
    pub direction: V3,
    /// Illuminance on a surface facing the sun, per channel, in lux.
    pub illuminance: V3,
}

/// What the reference traces.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RefScene {
    /// Three corners per triangle.
    pub triangles: Vec<[V3; 3]>,
    /// The material of each triangle.
    pub triangle_material: Vec<u32>,
    pub materials: Vec<RefMaterial>,
    /// Radiance of every direction a path escapes in, in nits.
    pub sky: V3,
    pub sun: Option<RefSun>,
    /// At most [`MAX_POINTS`]; the GPU tracer ignores the rest.
    pub points: Vec<RefPoint>,
    /// At most [`MAX_AREAS`]; both tracers ignore the rest.
    pub areas: Vec<RefArea>,
}

impl RefScene {
    pub fn material(&mut self, material: RefMaterial) -> u32 {
        self.materials.push(material);
        self.materials.len() as u32 - 1
    }

    pub fn triangle(&mut self, corners: [V3; 3], material: u32) {
        self.triangles.push(corners);
        self.triangle_material.push(material);
    }

    /// A quad of corners in order around its edge.
    pub fn quad(&mut self, corners: [V3; 4], material: u32) {
        let [a, b, c, d] = corners;
        self.triangle([a, b, c], material);
        self.triangle([a, c, d], material);
    }

    /// An axis-aligned box's six faces.
    pub fn cuboid(&mut self, min: V3, max: V3, material: u32) {
        let corner = |i: usize| {
            [
                if i & 1 == 0 { min[0] } else { max[0] },
                if i & 2 == 0 { min[1] } else { max[1] },
                if i & 4 == 0 { min[2] } else { max[2] },
            ]
        };
        for face in [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ] {
            self.quad(face.map(corner), material);
        }
    }

    /// A convex UV sphere of `rings` latitude bands and `2 * rings` longitude segments.
    pub fn sphere(&mut self, center: V3, radius: f32, rings: u32, material: u32) {
        let segments = rings * 2;
        let point = |ring: u32, segment: u32| {
            let theta = std::f32::consts::PI * ring as f32 / rings as f32;
            let phi = std::f32::consts::TAU * segment as f32 / segments as f32;
            add(
                center,
                scale(
                    [
                        theta.sin() * phi.cos(),
                        theta.cos(),
                        theta.sin() * phi.sin(),
                    ],
                    radius,
                ),
            )
        };
        for ring in 0..rings {
            for segment in 0..segments {
                let (a, b) = (point(ring, segment), point(ring, segment + 1));
                let (c, d) = (point(ring + 1, segment + 1), point(ring + 1, segment));
                if ring > 0 {
                    self.triangle([a, b, c], material);
                }
                if ring + 1 < rings {
                    self.triangle([a, c, d], material);
                }
            }
        }
    }

    /// The white furnace: a sphere of `albedo` alone under a sky of radiance 1. A convex
    /// Lambertian sphere reflects `albedo` of the sky, so with albedo 1 it vanishes.
    pub fn white_furnace(albedo: f32) -> Self {
        let mut scene = Self {
            sky: [1.0; 3],
            ..Self::default()
        };
        let m = scene.material(RefMaterial::diffuse([albedo; 3]));
        scene.sphere([0.0; 3], 1.0, 12, m);
        scene
    }

    /// A closed box whose walls all emit `emission` and reflect `albedo`. Radiance inside is
    /// `emission / (1 - albedo)` everywhere: every bounce of every path counts.
    pub fn closed_furnace(albedo: f32, emission: f32) -> Self {
        let mut scene = Self::default();
        let m = scene.material(RefMaterial {
            albedo: [albedo; 3],
            emission: [emission; 3],
            specular: None,
        });
        scene.cuboid([-1.0; 3], [1.0; 3], m);
        scene
    }

    /// A Cornell box, 2 m on a side with its open side toward +z, a ceiling light, and two
    /// blocks. Look at it from `cornell_camera`.
    pub fn cornell_box() -> Self {
        let mut scene = Self::default();
        let white = scene.material(RefMaterial::diffuse([0.73, 0.73, 0.73]));
        let red = scene.material(RefMaterial::diffuse([0.65, 0.05, 0.05]));
        let green = scene.material(RefMaterial::diffuse([0.12, 0.45, 0.15]));
        let light = scene.material(RefMaterial::emissive([15.0, 15.0, 15.0]));
        let (l, h) = (-1.0, 1.0);
        scene.quad([[l, l, l], [h, l, l], [h, l, h], [l, l, h]], white);
        scene.quad([[l, h, l], [l, h, h], [h, h, h], [h, h, l]], white);
        scene.quad([[l, l, l], [l, h, l], [h, h, l], [h, l, l]], white);
        scene.quad([[l, l, l], [l, l, h], [l, h, h], [l, h, l]], red);
        scene.quad([[h, l, l], [h, h, l], [h, h, h], [h, l, h]], green);
        let s = 0.25;
        let y = h - 1e-3;
        scene.quad([[-s, y, -s], [s, y, -s], [s, y, s], [-s, y, s]], light);
        scene.cuboid([-0.6, l, -0.5], [-0.05, 0.2, 0.1], white);
        scene.cuboid([0.15, l, 0.0], [0.65, -0.4, 0.5], white);
        scene
    }

    /// The camera that frames [`RefScene::cornell_box`].
    pub fn cornell_camera(width: u32, height: u32) -> RefCamera {
        RefCamera::looking_at([0.0, 0.0, 3.9], [0.0; 3], 0.7, width, height)
    }
}

/// A pinhole camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RefCamera {
    pub position: V3,
    /// Unit view direction.
    pub forward: V3,
    /// Unit up, at right angles to `forward`.
    pub up: V3,
    /// Vertical field of view in radians.
    pub fov_y: f32,
    pub width: u32,
    pub height: u32,
}

impl RefCamera {
    pub fn looking_at(position: V3, target: V3, fov_y: f32, width: u32, height: u32) -> Self {
        let forward = normalize(sub(target, position));
        let world_up = if forward[1].abs() > 0.99 {
            [0.0, 0.0, -1.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let right = normalize(cross(forward, world_up));
        Self {
            position,
            forward,
            up: cross(right, forward),
            fov_y,
            width,
            height,
        }
    }

    /// `(right, up)` scaled to the image plane at distance 1.
    fn plane(&self) -> (V3, V3) {
        let tan = (self.fov_y * 0.5).tan();
        let aspect = self.width as f32 / self.height as f32;
        let right = normalize(cross(self.forward, self.up));
        (scale(right, tan * aspect), scale(self.up, tan))
    }
}

/// One flattened BVH node: an inner node's left child follows it and `next` is its right child;
/// a leaf's triangles are `next..next + count` in [`Bvh::triangles`] order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BvhNode {
    pub min: V3,
    pub max: V3,
    pub next: u32,
    /// Triangles in a leaf, 0 for an inner node.
    pub count: u32,
}

/// A bounding volume hierarchy over a scene's triangles.
#[derive(Clone, Debug, PartialEq)]
pub struct Bvh {
    pub nodes: Vec<BvhNode>,
    /// Scene triangle indices in leaf order.
    pub triangles: Vec<u32>,
}

impl Bvh {
    /// Splits at the median of the widest centroid axis down to [`LEAF_TRIANGLES`]. Ties keep
    /// index order, so a scene always builds the same tree.
    pub fn build(scene: &RefScene) -> Self {
        let mut bvh = Self {
            nodes: Vec::new(),
            triangles: (0..scene.triangles.len() as u32).collect(),
        };
        if !scene.triangles.is_empty() {
            let n = bvh.triangles.len();
            bvh.split(scene, 0, n, 0);
        }
        bvh
    }

    fn split(&mut self, scene: &RefScene, first: usize, end: usize, depth: usize) {
        let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
        let (mut cmin, mut cmax) = ([f32::MAX; 3], [f32::MIN; 3]);
        for &t in &self.triangles[first..end] {
            let tri = scene.triangles[t as usize];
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
        self.nodes.push(BvhNode {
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
        self.triangles[first..end].sort_by(|&a, &b| {
            centroid(&scene.triangles[a as usize])[axis]
                .total_cmp(&centroid(&scene.triangles[b as usize])[axis])
                .then(a.cmp(&b))
        });
        let mid = first + (end - first) / 2;
        self.nodes[index].count = 0;
        self.split(scene, first, mid, depth + 1);
        self.nodes[index].next = self.nodes.len() as u32;
        self.split(scene, mid, end, depth + 1);
    }

    /// The nearest hit along a ray: `(distance, scene triangle)`.
    pub fn intersect(
        &self,
        scene: &RefScene,
        origin: V3,
        dir: V3,
        t_max: f32,
    ) -> Option<(f32, u32)> {
        let inv = dir.map(|d| 1.0 / d);
        let mut best: Option<(f32, u32)> = None;
        let mut stack = [0u32; STACK];
        let mut top = 0;
        if self.nodes.is_empty() {
            return None;
        }
        stack[0] = 0;
        top += 1;
        while top > 0 {
            top -= 1;
            let at = stack[top];
            let node = self.nodes[at as usize];
            let limit = best.map_or(t_max, |b| b.0);
            if !slab(&node, origin, inv, limit) {
                continue;
            }
            if node.count > 0 {
                for i in node.next..node.next + node.count {
                    let t = self.triangles[i as usize];
                    if let Some(d) = hit(&scene.triangles[t as usize], origin, dir)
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

fn centroid(tri: &[V3; 3]) -> V3 {
    scale(add(add(tri[0], tri[1]), tri[2]), 1.0 / 3.0)
}

fn slab(node: &BvhNode, origin: V3, inv: V3, t_max: f32) -> bool {
    let (mut near, mut far) = (0.0f32, t_max);
    for k in 0..3 {
        let a = (node.min[k] - origin[k]) * inv[k];
        let b = (node.max[k] - origin[k]) * inv[k];
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    // Widened so a hit on the box's own face is not lost to rounding.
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

/// The PCG hash, as the kernel has it.
fn pcg(v: u32) -> u32 {
    let state = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

struct Rng(u32);

impl Rng {
    fn new(pixel: u32, sample: u32, seed: u32) -> Self {
        Self(pcg(pixel ^ pcg(sample.wrapping_add(pcg(seed)))))
    }

    fn next(&mut self) -> f32 {
        self.0 = pcg(self.0);
        (self.0 >> 8) as f32 * (1.0 / 16_777_216.0)
    }
}

/// A traced image: linear radiance per pixel, rows from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct RefImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<V3>,
}

impl RefImage {
    pub fn pixel(&self, x: u32, y: u32) -> V3 {
        self.pixels[(y * self.width + x) as usize]
    }

    /// Mean radiance over a rectangle `[x0, x1) × [y0, y1)`.
    pub fn mean_in(&self, x0: u32, y0: u32, x1: u32, y1: u32) -> V3 {
        let mut sum = [0.0f64; 3];
        for y in y0..y1 {
            for x in x0..x1 {
                let p = self.pixel(x, y);
                for k in 0..3 {
                    sum[k] += p[k] as f64;
                }
            }
        }
        let n = ((x1 - x0) * (y1 - y0)).max(1) as f64;
        sum.map(|s| (s / n) as f32)
    }

    pub fn mean(&self) -> V3 {
        self.mean_in(0, 0, self.width, self.height)
    }

    /// Root mean square difference from a constant radiance, over every channel.
    pub fn rms_from(&self, value: f32) -> f32 {
        let sum: f64 = self
            .pixels
            .iter()
            .flat_map(|p| p.iter())
            .map(|c| ((c - value) as f64).powi(2))
            .sum();
        (sum / (self.pixels.len() * 3).max(1) as f64).sqrt() as f32
    }
}

/// One path through pixel `(x, y)`.
fn trace_path(
    scene: &RefScene,
    bvh: &Bvh,
    camera: &RefCamera,
    x: u32,
    y: u32,
    rng: &mut Rng,
) -> V3 {
    let (right, up) = camera.plane();
    let nx = (x as f32 + rng.next()) / camera.width as f32 * 2.0 - 1.0;
    let ny = 1.0 - (y as f32 + rng.next()) / camera.height as f32 * 2.0;
    let mut origin = camera.position;
    let mut dir = normalize(add(camera.forward, add(scale(right, nx), scale(up, ny))));
    let mut throughput = [1.0f32; 3];
    let mut radiance = [0.0f32; 3];
    let areas = &scene.areas[..scene.areas.len().min(MAX_AREAS)];
    let count = areas.len() as f32;
    // The density the last bounce chose `dir` with; none for the camera ray.
    let mut prev_pdf: Option<f32> = None;
    for bounce in 0..MAX_BOUNCES {
        let found = bvh.intersect(scene, origin, dir, f32::MAX);
        // Area lights this segment crosses before its hit, on a face that emits towards it.
        let end = found.map_or(f32::MAX, |(t, _)| t);
        for area in areas {
            let Some((t, cos)) = area.hit(origin, dir) else {
                continue;
            };
            if t >= end || !area.emits_along(-cos) {
                continue;
            }
            let weight = match prev_pdf {
                None if area.visible => 1.0,
                None => 0.0,
                Some(p_b) => power(p_b, t * t / (count * area.area() * cos.abs())),
            };
            radiance = add(radiance, scale(mul(throughput, area.radiance), weight));
        }
        let Some((t, tri)) = found else {
            radiance = add(radiance, mul(throughput, scene.sky));
            break;
        };
        let material = scene.materials[scene.triangle_material[tri as usize] as usize];
        radiance = add(radiance, mul(throughput, material.emission));
        let corners = scene.triangles[tri as usize];
        let mut n = normalize(cross(
            sub(corners[1], corners[0]),
            sub(corners[2], corners[0]),
        ));
        if dot(n, dir) > 0.0 {
            n = scale(n, -1.0);
        }
        let point = add(add(origin, scale(dir, t)), scale(n, EPSILON));
        let v = scale(dir, -1.0);
        // Outgoing radiance per unit of light arriving along `l`, times n·l.
        let shade = |l: V3, light: V3, cos: f32| match material.specular {
            None => scale(mul(material.albedo, light), cos / std::f32::consts::PI),
            Some(spec) => mul(bsdf_cos(&material, spec, n, v, l), light),
        };
        if let Some(sun) = scene.sun {
            let cos = dot(n, sun.direction);
            if cos > 0.0
                && bvh
                    .intersect(scene, point, sun.direction, f32::MAX)
                    .is_none()
            {
                radiance = add(
                    radiance,
                    mul(throughput, shade(sun.direction, sun.illuminance, cos)),
                );
            }
        }
        for light in scene.points.iter().take(MAX_POINTS) {
            let to = sub(light.position, point);
            let d2 = dot(to, to);
            let dist = d2.sqrt();
            let l = scale(to, 1.0 / dist.max(1e-12));
            let cos = dot(n, l);
            if cos > 0.0 && bvh.intersect(scene, point, l, dist).is_none() {
                let arriving = scale(light.intensity, 1.0 / d2.max(1e-12));
                radiance = add(radiance, mul(throughput, shade(l, arriving, cos)));
            }
        }
        if !areas.is_empty() {
            let (u_light, u1, u2) = (rng.next(), rng.next(), rng.next());
            let area = &areas[((u_light * count) as usize).min(areas.len() - 1)];
            let to = sub(area.sample(u1, u2), point);
            let d2 = dot(to, to);
            let dist = d2.sqrt();
            let l = scale(to, 1.0 / dist.max(1e-12));
            let cos_l = -dot(area.normal(), l);
            let cos = dot(n, l);
            if cos > 0.0
                && area.emits_along(cos_l)
                && cos_l != 0.0
                && bvh.intersect(scene, point, l, dist).is_none()
            {
                let p_l = d2 / (count * area.area() * cos_l.abs());
                let p_b = match material.specular {
                    None => cos / std::f32::consts::PI,
                    Some(spec) => surface_pdf(spec, n, v, l),
                };
                let lit = shade(l, area.radiance, cos);
                radiance = add(radiance, scale(mul(throughput, lit), power(p_l, p_b) / p_l));
            }
        }
        let mut next = None;
        match material.specular {
            None => throughput = mul(throughput, material.albedo),
            Some(spec) => {
                let (u0, u1, u2) = (rng.next(), rng.next(), rng.next());
                let Some((l, weight, pdf)) = sample_surface(&material, spec, n, v, u0, u1, u2)
                else {
                    break;
                };
                throughput = mul(throughput, weight);
                next = Some((l, pdf));
            }
        }
        if bounce >= ROULETTE_AFTER {
            let keep = throughput[0].max(throughput[1]).max(throughput[2]).min(1.0);
            if rng.next() >= keep {
                break;
            }
            throughput = scale(throughput, 1.0 / keep);
        }
        if throughput == [0.0; 3] {
            break;
        }
        origin = point;
        (dir, prev_pdf) = match next {
            Some((l, pdf)) => (l, Some(pdf)),
            None => {
                let l = cosine_sample(n, rng.next(), rng.next());
                (l, Some(dot(n, l).max(0.0) / std::f32::consts::PI))
            }
        };
    }
    radiance
}

fn v3(a: V3) -> euc_math::Vec3 {
    euc_math::Vec3::new(a[0], a[1], a[2])
}

/// The engine's BRDF times n·l for a GGX material.
fn bsdf_cos(material: &RefMaterial, spec: RefSpecular, n: V3, v: V3, l: V3) -> V3 {
    brdf_cos(
        v3(n),
        v3(v),
        v3(l),
        &SurfaceParams {
            base_color: material.albedo,
            roughness: spec.roughness,
            metallic: spec.metallic,
        },
    )
}

/// The odds of sampling the GGX lobe rather than the cosine one.
fn specular_odds(spec: RefSpecular) -> f32 {
    if spec.metallic >= 1.0 {
        1.0
    } else {
        0.5
    }
}

/// The density of `l` under [`sample_surface`]'s mixture.
fn surface_pdf(spec: RefSpecular, n: V3, v: V3, l: V3) -> f32 {
    let alpha = spec.roughness.clamp(0.045, 1.0).powi(2);
    let odds = specular_odds(spec);
    odds * ggx_pdf(n, v, l, alpha) + (1.0 - odds) * dot(n, l).max(0.0) / std::f32::consts::PI
}

/// A bounce off a GGX material: the lobe by `u0`, the direction by `u1` and `u2`. Returns the
/// new direction, the throughput weight `bsdf_cos / pdf` and the pdf, or `None` when the path
/// ends.
fn sample_surface(
    material: &RefMaterial,
    spec: RefSpecular,
    n: V3,
    v: V3,
    u0: f32,
    u1: f32,
    u2: f32,
) -> Option<(V3, V3, f32)> {
    let alpha = spec.roughness.clamp(0.045, 1.0).powi(2);
    let odds = specular_odds(spec);
    let l = if u0 < odds {
        let h = ggx_sample(n, alpha, u1, u2);
        sub(scale(h, 2.0 * dot(v, h)), v)
    } else {
        cosine_sample(n, u1, u2)
    };
    let nl = dot(n, l);
    if nl <= 0.0 {
        return None;
    }
    let pdf = odds * ggx_pdf(n, v, l, alpha) + (1.0 - odds) * nl / std::f32::consts::PI;
    if pdf <= 0.0 || !pdf.is_finite() {
        return None;
    }
    Some((l, scale(bsdf_cos(material, spec, n, v, l), 1.0 / pdf), pdf))
}

/// A GGX half vector around `n` by its distribution (Walter et al. 2007).
pub(crate) fn ggx_sample(n: V3, alpha: f32, u1: f32, u2: f32) -> V3 {
    let a2 = alpha * alpha;
    let cos_t = ((1.0 - u1) / (1.0 + (a2 - 1.0) * u1)).max(0.0).sqrt();
    let sin_t = (1.0 - cos_t * cos_t).max(0.0).sqrt();
    let phi = std::f32::consts::TAU * u2;
    let (t, b) = basis(n);
    normalize(add(
        add(scale(t, sin_t * phi.cos()), scale(b, sin_t * phi.sin())),
        scale(n, cos_t),
    ))
}

/// The density of `l` under GGX half-vector sampling: `D(h)(n·h) / (4(v·h))`.
pub(crate) fn ggx_pdf(n: V3, v: V3, l: V3, alpha: f32) -> f32 {
    let h = normalize(add(v, l));
    let nh = dot(n, h).clamp(0.0, 1.0);
    let vh = dot(v, h);
    if vh <= 0.0 {
        return 0.0;
    }
    let a2 = alpha * alpha;
    let f = (nh * a2 - nh) * nh + 1.0;
    let d = a2 / (std::f32::consts::PI * f * f);
    d * nh / (4.0 * vh)
}

/// Two unit vectors at right angles to `n` and each other.
fn basis(n: V3) -> (V3, V3) {
    let a = if n[0].abs() > 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let t = normalize(cross(a, n));
    (t, cross(n, t))
}

/// A cosine-weighted direction around `n`.
fn cosine_sample(n: V3, u1: f32, u2: f32) -> V3 {
    let r = u1.sqrt();
    let phi = std::f32::consts::TAU * u2;
    let (tx, ty) = (r * phi.cos(), r * phi.sin());
    let tz = (1.0 - u1).max(0.0).sqrt();
    let (t, b) = basis(n);
    normalize(add(add(scale(t, tx), scale(b, ty)), scale(n, tz)))
}

/// Traces `samples` paths per pixel on the CPU: the oracle the GPU tracer is checked against.
pub fn trace_cpu(
    scene: &RefScene,
    bvh: &Bvh,
    camera: &RefCamera,
    samples: u32,
    seed: u32,
) -> RefImage {
    let mut pixels = Vec::with_capacity((camera.width * camera.height) as usize);
    for y in 0..camera.height {
        for x in 0..camera.width {
            let mut sum = [0.0f32; 3];
            for s in 0..samples {
                let mut rng = Rng::new(y * camera.width + x, s, seed);
                sum = add(sum, trace_path(scene, bvh, camera, x, y, &mut rng));
            }
            pixels.push(scale(sum, 1.0 / samples.max(1) as f32));
        }
    }
    RefImage {
        width: camera.width,
        height: camera.height,
        pixels,
    }
}

const TRACE_WGSL: &str = r#"
struct Params {
    origin: vec4<f32>,
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    sky: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_e: vec4<f32>,
    // width, height, first sample, samples
    a: vec4<u32>,
    // max bounces, has sun, seed, roulette after
    b: vec4<u32>,
    // point lights, area lights, 0, 0
    c: vec4<u32>,
};
@group(0) @binding(0) var<uniform> params: Params;
// Three vec4 per triangle in leaf order: corners in xyz, the material in the first w.
@group(0) @binding(1) var<storage, read> tris: array<vec4<f32>>;
// Two vec4 per node: min and `next` in w, max and `count` in w (bit casts).
@group(0) @binding(2) var<storage, read> nodes: array<vec4<f32>>;
// Three vec4 per material: albedo, emission, (roughness, metallic, 1 for GGX, 0).
@group(0) @binding(3) var<storage, read> materials: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> accum: array<vec4<f32>>;
// Two vec4 per point light: position, intensity in candela.
@group(0) @binding(5) var<storage, read> points: array<vec4<f32>>;
// Four vec4 per area light: (centre, kind 0 quad / 1 disc), (u or normal, radius),
// (v, two-sided), (radiance in nits, visible).
@group(0) @binding(6) var<storage, read> areas: array<vec4<f32>>;

const EPSILON: f32 = 1e-4;
const BIG: f32 = 3.4e38;

fn pcg(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

var<private> rng_state: u32;
fn rnd() -> f32 {
    rng_state = pcg(rng_state);
    return f32(rng_state >> 8u) * (1.0 / 16777216.0);
}

fn slab(i: u32, o: vec3<f32>, inv: vec3<f32>, t_max: f32) -> bool {
    let a = (nodes[i * 2u].xyz - o) * inv;
    let b = (nodes[i * 2u + 1u].xyz - o) * inv;
    let near = max(max(max(min(a.x, b.x), min(a.y, b.y)), min(a.z, b.z)), 0.0);
    let far = min(min(min(max(a.x, b.x), max(a.y, b.y)), max(a.z, b.z)), t_max);
    return near <= far * 1.00001;
}

fn hit(t: u32, o: vec3<f32>, d: vec3<f32>) -> f32 {
    let p0 = tris[t * 3u].xyz;
    let e1 = tris[t * 3u + 1u].xyz - p0;
    let e2 = tris[t * 3u + 2u].xyz - p0;
    let p = cross(d, e2);
    let det = dot(e1, p);
    if (abs(det) < 1e-12) { return -1.0; }
    let inv = 1.0 / det;
    let s = o - p0;
    let u = dot(s, p) * inv;
    if (u < 0.0 || u > 1.0) { return -1.0; }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if (v < 0.0 || u + v > 1.0) { return -1.0; }
    let dist = dot(e2, q) * inv;
    if (dist > EPSILON) { return dist; }
    return -1.0;
}

struct Hit {
    // Negative for none.
    dist: f32,
    // In leaf order.
    tri: u32,
};

fn intersect(o: vec3<f32>, d: vec3<f32>) -> Hit {
    let inv = 1.0 / d;
    var best = BIG;
    var best_tri = 0u;
    var found = false;
    var stack: array<u32, 32>;
    var top = 1u;
    stack[0] = 0u;
    loop {
        if (top == 0u) { break; }
        top -= 1u;
        let at = stack[top];
        if (!slab(at, o, inv, best)) { continue; }
        let next = bitcast<u32>(nodes[at * 2u].w);
        let count = bitcast<u32>(nodes[at * 2u + 1u].w);
        if (count > 0u) {
            for (var i = next; i < next + count; i++) {
                let dist = hit(i, o, d);
                if (dist > 0.0 && dist < best) {
                    best = dist;
                    best_tri = i;
                    found = true;
                }
            }
        } else {
            stack[top] = next;
            stack[top + 1u] = at + 1u;
            top += 2u;
        }
    }
    if (!found) { return Hit(-1.0, 0u); }
    return Hit(best, best_tri);
}

fn basis_t(n: vec3<f32>) -> vec3<f32> {
    var a = vec3<f32>(1.0, 0.0, 0.0);
    if (abs(n.x) > 0.9) { a = vec3<f32>(0.0, 1.0, 0.0); }
    return normalize(cross(a, n));
}

fn cosine_sample(n: vec3<f32>, u1: f32, u2: f32) -> vec3<f32> {
    let r = sqrt(u1);
    let phi = 6.28318530717958647692 * u2;
    let tz = sqrt(max(1.0 - u1, 0.0));
    let t = basis_t(n);
    let b = cross(n, t);
    return normalize(t * (r * cos(phi)) + b * (r * sin(phi)) + n * tz);
}

fn ggx_sample(n: vec3<f32>, alpha: f32, u1: f32, u2: f32) -> vec3<f32> {
    let a2 = alpha * alpha;
    let cos_t = sqrt(max((1.0 - u1) / (1.0 + (a2 - 1.0) * u1), 0.0));
    let sin_t = sqrt(max(1.0 - cos_t * cos_t, 0.0));
    let phi = 6.28318530717958647692 * u2;
    let t = basis_t(n);
    let b = cross(n, t);
    return normalize(t * (sin_t * cos(phi)) + b * (sin_t * sin(phi)) + n * cos_t);
}

fn ggx_pdf(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, alpha: f32) -> f32 {
    let h = normalize(v + l);
    let nh = clamp(dot(n, h), 0.0, 1.0);
    let vh = dot(v, h);
    if (vh <= 0.0) { return 0.0; }
    let a2 = alpha * alpha;
    let f = (nh * a2 - nh) * nh + 1.0;
    let d = a2 / (3.14159265358979323846 * f * f);
    return d * nh / (4.0 * vh);
}

fn area_normal(i: u32) -> vec3<f32> {
    let a = areas[i * 4u + 1u].xyz;
    if (areas[i * 4u].w < 0.5) {
        return normalize(cross(a, areas[i * 4u + 2u].xyz));
    }
    return normalize(a);
}

fn area_size(i: u32) -> f32 {
    if (areas[i * 4u].w < 0.5) {
        return 4.0 * length(cross(areas[i * 4u + 1u].xyz, areas[i * 4u + 2u].xyz));
    }
    let r = areas[i * 4u + 1u].w;
    return 3.14159265358979323846 * r * r;
}

fn area_sample(i: u32, u1: f32, u2: f32) -> vec3<f32> {
    let c = areas[i * 4u].xyz;
    if (areas[i * 4u].w < 0.5) {
        return c + areas[i * 4u + 1u].xyz * (2.0 * u1 - 1.0) + areas[i * 4u + 2u].xyz * (2.0 * u2 - 1.0);
    }
    let n = normalize(areas[i * 4u + 1u].xyz);
    let t = basis_t(n);
    let b = cross(n, t);
    let r = areas[i * 4u + 1u].w * sqrt(u1);
    let phi = 6.28318530717958647692 * u2;
    return c + t * (r * cos(phi)) + b * (r * sin(phi));
}

// Where a ray meets area light `i`: (distance, cosine of the ray to its normal); a negative
// distance for none.
fn area_hit(i: u32, o: vec3<f32>, d: vec3<f32>) -> vec2<f32> {
    let n = area_normal(i);
    let cos_d = dot(n, d);
    if (abs(cos_d) < 1e-12) { return vec2<f32>(-1.0, 0.0); }
    let c = areas[i * 4u].xyz;
    let t = dot(n, c - o) / cos_d;
    if (t <= EPSILON) { return vec2<f32>(-1.0, 0.0); }
    let x = o + d * t - c;
    var inside = false;
    if (areas[i * 4u].w < 0.5) {
        let u = areas[i * 4u + 1u].xyz;
        let v = areas[i * 4u + 2u].xyz;
        let uu = dot(u, u);
        let vv = dot(v, v);
        let uv = dot(u, v);
        let det = uu * vv - uv * uv;
        let du = dot(x, u);
        let dv = dot(x, v);
        let s = (vv * du - uv * dv) / det;
        let r = (uu * dv - uv * du) / det;
        inside = abs(s) <= 1.0 && abs(r) <= 1.0;
    } else {
        let r = areas[i * 4u + 1u].w;
        inside = dot(x, x) <= r * r;
    }
    if (!inside) { return vec2<f32>(-1.0, 0.0); }
    return vec2<f32>(t, cos_d);
}

fn emits_along(i: u32, cos_to_normal: f32) -> bool {
    return areas[i * 4u + 2u].w > 0.5 || cos_to_normal > 0.0;
}

fn power(a: f32, b: f32) -> f32 {
    let a2 = a * a;
    let b2 = b * b;
    if (a2 + b2 > 0.0 && a2 + b2 <= BIG) { return a2 / (a2 + b2); }
    if (a > BIG) { return 1.0; }
    return 0.0;
}

// The density of `l` under the GGX material's sampling mixture.
fn surface_pdf(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, roughness: f32, metallic: f32) -> f32 {
    let alpha = pow(clamp(roughness, 0.045, 1.0), 2.0);
    var odds = 0.5;
    if (metallic >= 1.0) { odds = 1.0; }
    return odds * ggx_pdf(n, v, l, alpha) + (1.0 - odds) * max(dot(n, l), 0.0) / 3.14159265358979323846;
}

// Outgoing radiance per unit of `light` arriving along `l` (n.l is `cos`).
fn shade(m: u32, n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, light: vec3<f32>, cos: f32) -> vec3<f32> {
    let albedo = materials[m * 3u].xyz;
    let spec = materials[m * 3u + 2u];
    if (spec.z < 0.5) {
        return albedo * light * (cos / 3.14159265358979323846);
    }
    return brdf_cos(n, v, l, albedo, spec.x, spec.y) * light;
}

fn trace(x: u32, y: u32) -> vec3<f32> {
    let w = params.a.x;
    let h = params.a.y;
    let nx = (f32(x) + rnd()) / f32(w) * 2.0 - 1.0;
    let ny = 1.0 - (f32(y) + rnd()) / f32(h) * 2.0;
    var o = params.origin.xyz;
    var d = normalize(params.forward.xyz + params.right.xyz * nx + params.up.xyz * ny);
    var throughput = vec3<f32>(1.0);
    var radiance = vec3<f32>(0.0);
    let area_count = params.c.y;
    let count = f32(area_count);
    // The density the last bounce chose `d` with; negative for the camera ray.
    var prev_pdf = -1.0;
    for (var bounce = 0u; bounce < params.b.x; bounce++) {
        let found = intersect(o, d);
        var end = BIG;
        if (found.dist >= 0.0) { end = found.dist; }
        for (var i = 0u; i < area_count; i++) {
            let h = area_hit(i, o, d);
            if (h.x < 0.0 || h.x >= end || !emits_along(i, -h.y)) { continue; }
            var weight = 0.0;
            if (prev_pdf < 0.0) {
                if (areas[i * 4u + 3u].w > 0.5) { weight = 1.0; }
            } else {
                weight = power(prev_pdf, h.x * h.x / (count * area_size(i) * abs(h.y)));
            }
            radiance += throughput * areas[i * 4u + 3u].xyz * weight;
        }
        if (found.dist < 0.0) {
            radiance += throughput * params.sky.xyz;
            break;
        }
        let t = found.tri;
        let m = u32(tris[t * 3u].w);
        let albedo = materials[m * 3u].xyz;
        let spec = materials[m * 3u + 2u];
        radiance += throughput * materials[m * 3u + 1u].xyz;
        let p0 = tris[t * 3u].xyz;
        var n = normalize(cross(tris[t * 3u + 1u].xyz - p0, tris[t * 3u + 2u].xyz - p0));
        if (dot(n, d) > 0.0) { n = -n; }
        let point = o + d * found.dist + n * EPSILON;
        let v = -d;
        if (params.b.y != 0u) {
            let cos_sun = dot(n, params.sun_dir.xyz);
            if (cos_sun > 0.0 && intersect(point, params.sun_dir.xyz).dist < 0.0) {
                radiance += throughput * shade(m, n, v, params.sun_dir.xyz, params.sun_e.xyz, cos_sun);
            }
        }
        for (var i = 0u; i < params.c.x; i++) {
            let to = points[i * 2u].xyz - point;
            let d2 = dot(to, to);
            let dist = sqrt(d2);
            let l = to / max(dist, 1e-12);
            let cos_l = dot(n, l);
            if (cos_l > 0.0) {
                let blocker = intersect(point, l);
                if (blocker.dist < 0.0 || blocker.dist >= dist) {
                    let arriving = points[i * 2u + 1u].xyz / max(d2, 1e-12);
                    radiance += throughput * shade(m, n, v, l, arriving, cos_l);
                }
            }
        }
        if (area_count > 0u) {
            let u_light = rnd();
            let u1 = rnd();
            let u2 = rnd();
            let k = min(u32(u_light * count), area_count - 1u);
            let to = area_sample(k, u1, u2) - point;
            let d2 = dot(to, to);
            let dist = sqrt(d2);
            let l = to / max(dist, 1e-12);
            let cos_l = -dot(area_normal(k), l);
            let cos_n = dot(n, l);
            if (cos_n > 0.0 && emits_along(k, cos_l) && cos_l != 0.0) {
                let blocker = intersect(point, l);
                if (blocker.dist < 0.0 || blocker.dist >= dist) {
                    let p_l = d2 / (count * area_size(k) * abs(cos_l));
                    var p_b = cos_n / 3.14159265358979323846;
                    if (spec.z >= 0.5) { p_b = surface_pdf(n, v, l, spec.x, spec.y); }
                    let lit = shade(m, n, v, l, areas[k * 4u + 3u].xyz, cos_n);
                    radiance += throughput * lit * (power(p_l, p_b) / p_l);
                }
            }
        }
        var next = vec3<f32>(0.0);
        var sampled = false;
        var next_pdf = 0.0;
        if (spec.z < 0.5) {
            throughput *= albedo;
        } else {
            let alpha = pow(clamp(spec.x, 0.045, 1.0), 2.0);
            var odds = 0.5;
            if (spec.y >= 1.0) { odds = 1.0; }
            let u0 = rnd();
            let u1 = rnd();
            let u2 = rnd();
            var l = vec3<f32>(0.0);
            if (u0 < odds) {
                let h = ggx_sample(n, alpha, u1, u2);
                l = h * (2.0 * dot(v, h)) - v;
            } else {
                l = cosine_sample(n, u1, u2);
            }
            let nl = dot(n, l);
            if (nl <= 0.0) { break; }
            let pdf = odds * ggx_pdf(n, v, l, alpha) + (1.0 - odds) * nl / 3.14159265358979323846;
            if (!(pdf > 0.0) || pdf > BIG) { break; }
            throughput *= brdf_cos(n, v, l, albedo, spec.x, spec.y) / pdf;
            next = l;
            next_pdf = pdf;
            sampled = true;
        }
        if (bounce >= params.b.w) {
            let keep = min(max(max(throughput.x, throughput.y), throughput.z), 1.0);
            if (rnd() >= keep) { break; }
            throughput *= 1.0 / keep;
        }
        if (all(throughput == vec3<f32>(0.0))) { break; }
        o = point;
        if (sampled) {
            d = next;
            prev_pdf = next_pdf;
        } else {
            let u1 = rnd();
            let u2 = rnd();
            d = cosine_sample(n, u1, u2);
            prev_pdf = max(dot(n, d), 0.0) / 3.14159265358979323846;
        }
    }
    return radiance;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let w = params.a.x;
    if (id.x >= w || id.y >= params.a.y) { return; }
    let pixel = id.y * w + id.x;
    var sum = vec3<f32>(0.0);
    for (var s = 0u; s < params.a.w; s++) {
        rng_state = pcg(pixel ^ pcg((params.a.z + s) + pcg(params.b.z)));
        sum += trace(id.x, id.y);
    }
    accum[pixel] += vec4<f32>(sum, 0.0);
}
"#;

/// The compute path tracer over one scene. Each [`PathTracer::render`] traces from nothing and
/// waits for the GPU: it is for tests and offline captures, not frames.
pub struct PathTracer {
    device: Device,
    scene: RefScene,
    pipeline: PipelineHandle,
    layout: euc_rhi::BindGroupLayout,
    params: Buffer,
    tris: Buffer,
    nodes: Buffer,
    materials: Buffer,
    points: Buffer,
    areas: Buffer,
}

fn bytes_f32(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

impl PathTracer {
    /// Builds the scene's BVH and uploads it.
    pub fn new(device: &Device, scene: &RefScene) -> Result<Self, LightingError> {
        let bvh = Bvh::build(scene);
        let mut tris = Vec::with_capacity(bvh.triangles.len() * 12);
        for &t in &bvh.triangles {
            let corners = scene.triangles[t as usize];
            for (k, c) in corners.iter().enumerate() {
                let w = if k == 0 {
                    scene.triangle_material[t as usize] as f32
                } else {
                    0.0
                };
                tris.extend_from_slice(&[c[0], c[1], c[2], w]);
            }
        }
        let mut nodes = Vec::with_capacity(bvh.nodes.len() * 8);
        for n in &bvh.nodes {
            nodes.extend_from_slice(&[n.min[0], n.min[1], n.min[2], f32::from_bits(n.next)]);
            nodes.extend_from_slice(&[n.max[0], n.max[1], n.max[2], f32::from_bits(n.count)]);
        }
        let mut materials = Vec::with_capacity(scene.materials.len() * 12);
        for m in &scene.materials {
            materials.extend_from_slice(&[m.albedo[0], m.albedo[1], m.albedo[2], 0.0]);
            materials.extend_from_slice(&[m.emission[0], m.emission[1], m.emission[2], 0.0]);
            materials.extend_from_slice(&match m.specular {
                Some(s) => [s.roughness, s.metallic, 1.0, 0.0],
                None => [0.0; 4],
            });
        }
        let mut points = Vec::with_capacity(MAX_POINTS * 8);
        for p in scene.points.iter().take(MAX_POINTS) {
            points.extend_from_slice(&[p.position[0], p.position[1], p.position[2], 0.0]);
            points.extend_from_slice(&[p.intensity[0], p.intensity[1], p.intensity[2], 0.0]);
        }
        let mut areas = Vec::with_capacity(MAX_AREAS * 16);
        for a in scene.areas.iter().take(MAX_AREAS) {
            let (kind, first, second) = match a.shape {
                RefAreaShape::Quad { u, v } => (0.0, [u[0], u[1], u[2], 0.0], v),
                RefAreaShape::Disc { normal, radius } => {
                    (1.0, [normal[0], normal[1], normal[2], radius], [0.0; 3])
                }
            };
            areas.extend_from_slice(&[a.center[0], a.center[1], a.center[2], kind]);
            areas.extend_from_slice(&first);
            areas.extend_from_slice(&[second[0], second[1], second[2], a.two_sided as u32 as f32]);
            areas.extend_from_slice(&[
                a.radiance[0],
                a.radiance[1],
                a.radiance[2],
                a.visible as u32 as f32,
            ]);
        }
        // Empty scenes still bind something.
        for v in [
            &mut tris,
            &mut nodes,
            &mut materials,
            &mut points,
            &mut areas,
        ] {
            if v.is_empty() {
                v.extend_from_slice(&[0.0; 8]);
            }
        }
        let storage = |label: &str, data: &[f32]| {
            device.create_buffer_init(
                &BufferDesc::new(label, data.len() as u64 * 4, BufferUsage::STORAGE),
                &bytes_f32(data),
            )
        };
        let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "lighting.reference",
            [
                BindingType::UniformBuffer,
                BindingType::STORAGE_READ,
                BindingType::STORAGE_READ,
                BindingType::STORAGE_READ,
                BindingType::STORAGE_RW,
                BindingType::STORAGE_READ,
                BindingType::STORAGE_READ,
            ]
            .into_iter()
            .enumerate()
            .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, ShaderStages::COMPUTE, ty))
            .collect(),
        ))?;
        let library = ShaderLibrary::new();
        let source = format!("{BRDF_WGSL}{TRACE_WGSL}");
        let pipeline = device.pipeline_cache().get_or_create_blocking(
            &PipelineDesc::Compute(ComputePipelineDesc {
                label: "lighting.reference".into(),
                shader: library.stage(&source, "main"),
                layouts: vec![layout],
                push_constant_bytes: 0,
            }),
            &library,
        );
        Ok(Self {
            device: device.clone(),
            scene: scene.clone(),
            pipeline,
            layout,
            params: device.create_buffer(&BufferDesc::new(
                "lighting.reference.params",
                160,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))?,
            tris: storage("lighting.reference.triangles", &tris)?,
            nodes: storage("lighting.reference.nodes", &nodes)?,
            materials: storage("lighting.reference.materials", &materials)?,
            points: storage("lighting.reference.points", &points)?,
            areas: storage("lighting.reference.areas", &areas)?,
        })
    }

    /// Traces `samples` paths per pixel and reads the image back.
    pub fn render(
        &self,
        camera: &RefCamera,
        samples: u32,
        seed: u32,
    ) -> Result<RefImage, LightingError> {
        let device = &self.device;
        let pixels = (camera.width * camera.height) as u64;
        let accum = device.create_buffer_init(
            &BufferDesc::new(
                "lighting.reference.accum",
                pixels * 16,
                BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST,
            ),
            &vec![0; pixels as usize * 16],
        )?;
        let group = device.create_bind_group(&BindGroupDesc::sequential(
            "lighting.reference",
            self.layout,
            vec![
                BindingResource::buffer(self.params),
                BindingResource::buffer(self.tris),
                BindingResource::buffer(self.nodes),
                BindingResource::buffer(self.materials),
                BindingResource::buffer(accum),
                BindingResource::buffer(self.points),
                BindingResource::buffer(self.areas),
            ],
        ))?;
        let (right, up) = camera.plane();
        let sun = self.scene.sun;
        let mut first = 0;
        while first < samples {
            let count = SAMPLES_PER_DISPATCH.min(samples - first);
            let mut bytes = bytes_f32(&[
                camera.position[0],
                camera.position[1],
                camera.position[2],
                0.0,
                camera.forward[0],
                camera.forward[1],
                camera.forward[2],
                0.0,
                right[0],
                right[1],
                right[2],
                0.0,
                up[0],
                up[1],
                up[2],
                0.0,
                self.scene.sky[0],
                self.scene.sky[1],
                self.scene.sky[2],
                0.0,
            ]);
            let (dir, e) = sun.map_or(([0.0; 3], [0.0; 3]), |s| (s.direction, s.illuminance));
            bytes.extend(bytes_f32(&[
                dir[0], dir[1], dir[2], 0.0, e[0], e[1], e[2], 0.0,
            ]));
            for v in [
                camera.width,
                camera.height,
                first,
                count,
                MAX_BOUNCES,
                sun.is_some() as u32,
                seed,
                ROULETTE_AFTER,
                self.scene.points.len().min(MAX_POINTS) as u32,
                self.scene.areas.len().min(MAX_AREAS) as u32,
                0,
                0,
            ] {
                bytes.extend(v.to_le_bytes());
            }
            device.write_buffer(self.params, 0, &bytes)?;
            device.submit_with("lighting.reference", |encoder| {
                encoder.begin_compute_pass(&ComputePassDesc::new("lighting.reference"));
                encoder.set_pipeline(self.pipeline);
                encoder.set_bind_group(0, group);
                encoder.dispatch(camera.width.div_ceil(8), camera.height.div_ceil(8), 1);
                encoder.end_compute_pass();
            });
            first += count;
        }
        let data = device.read_buffer(accum, 0, pixels * 16)?;
        let inv = 1.0 / samples.max(1) as f32;
        let pixels = data
            .as_chunks::<16>()
            .0
            .iter()
            .map(|c| {
                let f = |i: usize| f32::from_le_bytes([c[i], c[i + 1], c[i + 2], c[i + 3]]) * inv;
                [f(0), f(4), f(8)]
            })
            .collect();
        Ok(RefImage {
            width: camera.width,
            height: camera.height,
            pixels,
        })
    }
}
