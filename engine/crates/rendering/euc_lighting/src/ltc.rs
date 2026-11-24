//! Area light shading by linearly transformed cosines (LTC): the CPU twin of `LTC_WGSL` in
//! [`crate::shaders`], term for term, so tests can predict what a pixel should hold.
//!
//! An LTC is a clamped cosine bent by a 3 × 3 matrix `M`. Its integral over a polygon is the
//! cosine's integral over the polygon mapped by `M⁻¹`: a form factor, which has a closed form.
//! [`LTC_TABLE`] holds `M⁻¹` fitted to the engine's own GGX lobe (`units::brdf_cos`) per
//! roughness and view angle, written by `examples/fit_ltc.rs` from `ltc_fit`.
//!
//! - Polygons (quads, triangles): exact horizon clipping and the edge integral, Heitz, Dupuy,
//!   Hill and Neubelt 2016, "Real-Time Polygonal-Light Shading with Linearly Transformed
//!   Cosines", with the fitted θ/sinθ of Hill and Heitz 2016, "Real-Time Area Lighting: a
//!   Journey from Research to Production".
//! - Discs: the ellipse's equivalent sphere, Heitz and Hill 2017, "Real-Time Line- and
//!   Disk-Light Shading with Linearly Transformed Cosines", clipped to the horizon in closed form
//!   (Snyder 1996, "Area Light Sources for Real-Time Graphics").
//!
//! The diffuse term is the same integral with the identity matrix: the exact Lambert form
//! factor.

use std::f32::consts::PI;

use euc_math::Vec3;

use crate::lights::{GpuLight, KIND_DISC, KIND_QUAD, KIND_TRIANGLE};
use crate::units::{brdf_cos, SurfaceParams};

pub use crate::ltc_table::{LTC_SIZE, LTC_TABLE};

/// An LTC from the table: `M⁻¹` and the Fresnel weights.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LtcLobe {
    /// Rows of M⁻¹ in the (T1, T2, n) frame.
    pub minv: [[f32; 3]; 3],
    /// (1 − F, F) weights: the lobe's albedo is `f0 · w0 + w1`.
    pub weights: [f32; 2],
}

impl LtcLobe {
    /// The identity lobe: a clamped cosine, for the diffuse term.
    pub const IDENTITY: Self = Self {
        minv: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        weights: [1.0, 0.0],
    };

    /// A table cell `[a, b, c, d, w0, w1]` with M⁻¹ = [[a, 0, b], [0, 1, 0], [c, 0, d]].
    pub fn from_cell(cell: [f32; 6]) -> Self {
        let [a, b, c, d, w0, w1] = cell;
        Self {
            minv: [[a, 0.0, b], [0.0, 1.0, 0.0], [c, 0.0, d]],
            weights: [w0, w1],
        }
    }

    pub fn apply(&self, x: Vec3) -> Vec3 {
        let row = |r: [f32; 3]| r[0] * x.x + r[1] * x.y + r[2] * x.z;
        Vec3::new(row(self.minv[0]), row(self.minv[1]), row(self.minv[2]))
    }
}

/// Where `roughness` (clamped as the BRDF clamps it) and `nv` fall in the table, as the shader's
/// `uv` scaled to texel centres: bilinear between the four nearest cells, clamp to edge.
pub fn lookup(roughness: f32, nv: f32) -> LtcLobe {
    let last = (LTC_SIZE - 1) as f32;
    let fx = (roughness.clamp(0.045, 1.0) * last).clamp(0.0, last);
    let fy = ((1.0 - nv.max(1e-4)).max(0.0).sqrt() * last).clamp(0.0, last);
    let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(LTC_SIZE - 1), (y0 + 1).min(LTC_SIZE - 1));
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let cell = |x: usize, y: usize| LTC_TABLE[y * LTC_SIZE + x];
    let mut out = [0.0; 6];
    for (k, value) in out.iter_mut().enumerate() {
        let top = cell(x0, y0)[k] * (1.0 - tx) + cell(x1, y0)[k] * tx;
        let bottom = cell(x0, y1)[k] * (1.0 - tx) + cell(x1, y1)[k] * tx;
        *value = top * (1.0 - ty) + bottom * ty;
    }
    LtcLobe::from_cell(out)
}

/// The edge's share of a polygon's form factor, as a vector whose z is the share: Hill's fitted
/// θ/sinθ, which already holds the 1/2π of Lambert's formula, times a × b (unit `a` and `b`).
pub fn edge_integral(a: Vec3, b: Vec3) -> Vec3 {
    let x = a.dot(b);
    let y = x.abs();
    let t =
        (0.854_398_5 + (0.496_515_5 + 0.014_520_6 * y) * y) / (3.417_594 + (4.161_672_4 + y) * y);
    let theta_sin = if x > 0.0 {
        t
    } else {
        0.5 / (1.0 - x * x).max(1e-7).sqrt() - t
    };
    a.cross(b) * theta_sin
}

/// Clips a polygon to z ≥ 0 (Sutherland-Hodgman). A quad gives at most five vertices, and a
/// clipped quad clipped again at most six.
fn clip(verts: &[Vec3]) -> ([Vec3; 6], usize) {
    let mut out = [Vec3::ZERO; 6];
    let mut count = 0;
    for k in 0..verts.len() {
        let (a, b) = (verts[k], verts[(k + 1) % verts.len()]);
        if a.z >= 0.0 && count < 6 {
            out[count] = a;
            count += 1;
        }
        if (a.z >= 0.0) != (b.z >= 0.0) && count < 6 {
            let t = a.z / (a.z - b.z);
            out[count] = a + (b - a) * t;
            out[count].z = 0.0;
            count += 1;
        }
    }
    (out, count)
}

/// The clamped-cosine integral over a polygon of 3 to 5 vertices (relative to the shading
/// point, in the lobe's space), clipped to z ≥ 0: a form factor in [0, 1].
pub fn polygon_integral(verts: &[Vec3]) -> f32 {
    let (clipped, count) = clip(verts);
    if count < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for k in 0..count {
        let a = clipped[k].normalize_or_zero();
        let b = clipped[(k + 1) % count].normalize_or_zero();
        sum += edge_integral(a, b).z;
    }
    sum.abs()
}

/// The three real roots of `x³ + c2 x² + c1 x + c0`, smallest first: the largest in magnitude by
/// the trigonometric form, the other two from Vieta's formulas (LGT-18).
fn cubic_roots(c2: f32, c1: f32, c0: f32) -> [f32; 3] {
    let shift = c2 / 3.0;
    let p = c1 - c2 * shift;
    let q = 2.0 * shift * shift * shift - shift * c1 + c0;
    let m = (-p / 3.0).max(0.0).sqrt();
    if m <= 1e-12 {
        let r = -q.cbrt() - shift;
        return [r; 3];
    }
    let arg = (-q / (2.0 * m * m * m)).clamp(-1.0, 1.0);
    let phi = arg.acos() / 3.0;
    let r0 = 2.0 * m * phi.cos() - shift;
    let r1 = 2.0 * m * (phi - 2.0 * PI / 3.0).cos() - shift;
    let r2 = 2.0 * m * (phi + 2.0 * PI / 3.0).cos() - shift;
    // phi in [0, π/3]: r0 ≥ r1 ≥ r2.
    // The trigonometric form loses the small roots to cancellation against `shift`. Keep the
    // root of largest magnitude and take the other two from Vieta's products: their product
    // −c0/R and their sum (c1 − product)/R, solved stably.
    let big = if r0.abs() >= r2.abs() { r0 } else { r2 };
    if big == 0.0 {
        return [r2, r1, r0];
    }
    let prod = -c0 / big;
    let sum = (c1 - prod) / big;
    let disc = (sum * sum - 4.0 * prod).max(0.0).sqrt();
    let t = 0.5 * (sum + if sum >= 0.0 { disc } else { -disc });
    let (s1, s2) = if t == 0.0 { (0.0, 0.0) } else { (t, prod / t) };
    let (lo, hi) = (s1.min(s2), s1.max(s2));
    if big <= lo {
        [big, lo, hi]
    } else if big <= hi {
        [lo, big, hi]
    } else {
        [lo, hi, big]
    }
}

/// The same over the ellipse center ± axis1, center ± axis2 (in the lobe's space): the form
/// factor of its equivalent sphere, clipped to the horizon.
pub fn disc_integral(center: Vec3, axis1: Vec3, axis2: Vec3) -> f32 {
    let (d11, d22, d12) = (axis1.dot(axis1), axis2.dot(axis2), axis1.dot(axis2));
    let (mut a, mut b, v1, v2);
    if d12.abs() / (d11 * d22).max(1e-30).sqrt() > 1e-4 {
        // The ellipse's principal axes: eigenvectors of the axes' Gram matrix.
        let tr = d11 + d22;
        let det = (d11 * d22 - d12 * d12).max(0.0).sqrt();
        let u = 0.5 * (tr - 2.0 * det).max(0.0).sqrt();
        let v = 0.5 * (tr + 2.0 * det).sqrt();
        let (e_max, e_min) = ((u + v) * (u + v), (u - v) * (u - v));
        let (p1, p2) = if d11 > d22 {
            (
                axis1 * d12 + axis2 * (e_max - d11),
                axis1 * d12 + axis2 * (e_min - d11),
            )
        } else {
            (
                axis2 * d12 + axis1 * (e_max - d22),
                axis2 * d12 + axis1 * (e_min - d22),
            )
        };
        a = 1.0 / e_max;
        b = 1.0 / e_min.max(1e-30);
        v1 = p1.normalize_or_zero();
        v2 = p2.normalize_or_zero();
    } else {
        a = 1.0 / d11.max(1e-30);
        b = 1.0 / d22.max(1e-30);
        v1 = axis1 * a.sqrt();
        v2 = axis2 * b.sqrt();
    }
    let mut v3 = v1.cross(v2);
    if center.dot(v3) < 0.0 {
        v3 *= -1.0;
    }
    let l = v3.dot(center);
    if l.abs() < 1e-12 {
        return 0.0;
    }
    let x0 = v1.dot(center) / l;
    let y0 = v2.dot(center) / l;
    a *= l * l;
    b *= l * l;
    // The cone through the ellipse, as the eigen-system of its quadratic form: one negative
    // eigenvalue (its axis) and two positive ones (its two half-angles).
    let c0 = a * b;
    let c1 = a * b * (1.0 + x0 * x0 + y0 * y0) - a - b;
    let c2 = 1.0 - a * (1.0 + x0 * x0) - b * (1.0 + y0 * y0);
    let [e2, e1, e3] = cubic_roots(c2, c1, c0);
    let avg = (v1 * (a * x0 / (a - e2)) + v2 * (b * y0 / (b - e2)) + v3).normalize_or_zero();
    let l1 = (-e2 / e3).max(0.0).sqrt();
    let l2 = (-e2 / e1).max(0.0).sqrt();
    let ff = l1 * l2 / ((1.0 + l1 * l1) * (1.0 + l2 * l2)).sqrt();
    sphere_horizon_clip(ff, avg.z)
}

/// The cosine-weighted share of a spherical cap of `form_factor` (sin² of its half-angle) whose
/// centre is at `cos_elevation` from the normal, with the part below the horizon cut off
/// (Snyder 1996).
pub fn sphere_horizon_clip(form_factor: f32, cos_elevation: f32) -> f32 {
    let s = form_factor.clamp(0.0, 1.0);
    let z = cos_elevation.clamp(-1.0, 1.0);
    if s <= 0.0 {
        return 0.0;
    }
    let sigma = s.sqrt().asin();
    let omega = z.acos();
    if omega >= PI / 2.0 + sigma {
        return 0.0;
    }
    let e = s * z;
    if omega < PI / 2.0 - sigma {
        return e;
    }
    let sin2_omega = 1.0 - z * z;
    let cos2_sigma = 1.0 - s;
    let sin_g = (cos2_sigma / sin2_omega.max(1e-12)).clamp(0.0, 1.0).sqrt();
    let cos_g = (1.0 - sin_g * sin_g).max(0.0).sqrt();
    let gamma = sin_g.asin();
    let g = (-2.0 * (sin2_omega * cos2_sigma).sqrt() + sin_g) * cos_g + (PI / 2.0 - gamma);
    let h = z
        * (cos_g * (s - cos_g * cos_g).clamp(0.0, 1.0).sqrt()
            + s * (cos_g / s.sqrt()).clamp(0.0, 1.0).asin());
    if omega < PI / 2.0 {
        (e + (g - h) / PI).clamp(0.0, 1.0)
    } else {
        ((g + h) / PI).clamp(0.0, 1.0)
    }
}

fn axis(v: [f32; 4]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

/// A disc gives 0 at points closer than this to its plane (metres), as `DISC_PLANE_GUARD_M` in
/// the shaders.
pub const DISC_PLANE_GUARD_M: f32 = 1e-5;

/// The emitter's shape relative to the scene origin.
enum Shape {
    Polygon([Vec3; 4], usize),
    Disc(Vec3, Vec3, Vec3),
}

fn shape(light: &GpuLight) -> Option<Shape> {
    let c = light.position();
    match light.kind_code() {
        KIND_QUAD => {
            let (u, v) = (axis(light.cone), axis(light.dir_kind));
            Some(Shape::Polygon(
                [c - u - v, c + u - v, c + u + v, c - u + v],
                4,
            ))
        }
        KIND_TRIANGLE => {
            let (e1, e2) = (axis(light.dir_kind), axis(light.cone));
            Some(Shape::Polygon([c, c + e1, c + e2, c], 3))
        }
        KIND_DISC => {
            let n = light.face_normal()?;
            let (t, b) = tangent_frame(n);
            let r = light.cone[0];
            Some(Shape::Disc(c, t * r, b * r))
        }
        _ => None,
    }
}

/// An orthonormal frame with `n` as its third axis (Duff et al. 2017), as `tangent_frame` in
/// the shaders builds it.
pub fn tangent_frame(n: Vec3) -> (Vec3, Vec3) {
    let s = if n.z >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    (
        Vec3::new(1.0 + s * n.x * n.x * a, s * b, -s * n.x),
        Vec3::new(b, s + n.y * n.y * a, -n.y),
    )
}

/// The light's falloff at `p`: 1 near the emitter, 0 at its bounding sphere.
fn window(light: &GpuLight, p: Vec3) -> f32 {
    let (c, e) = light.center_extent();
    let range = light.range();
    let d = ((p - c).length() - e).max(0.0);
    let ratio = d * d / (range * range).max(1e-8);
    let w = (1.0 - ratio * ratio).clamp(0.0, 1.0);
    w * w
}

/// Whether `p` is on the side of a one-sided light that it lights (always for two-sided ones).
fn faces(light: &GpuLight, p: Vec3) -> bool {
    light.two_sided()
        || light
            .face_normal()
            .is_some_and(|n| n.dot(p - light.position()) > 0.0)
}

/// The form factor of the light's shape seen from `p` through `lobe`, in the frame `frame`.
///
/// A polygon is clipped to the shading horizon before `lobe` maps it and again after, unlike
/// Heitz et al. 2016, who clip once in the lobe's space: at grazing views the lobe's own
/// hemisphere reaches below the surface and would pick up light from behind it. A disc wholly
/// below the horizon gives 0; one that straddles it keeps the single clip.
fn integral(shape: &Shape, p: Vec3, frame: (Vec3, Vec3, Vec3), lobe: &LtcLobe) -> f32 {
    let local = |x: Vec3| Vec3::new(frame.0.dot(x), frame.1.dot(x), frame.2.dot(x));
    match shape {
        Shape::Polygon(verts, count) => {
            let in_frame: Vec<Vec3> = verts[..*count].iter().map(|v| local(*v - p)).collect();
            let (clipped, n) = clip(&in_frame);
            if n < 3 {
                return 0.0;
            }
            let mapped: Vec<Vec3> = clipped[..n].iter().map(|v| lobe.apply(*v)).collect();
            polygon_integral(&mapped)
        }
        Shape::Disc(c, a1, a2) => {
            let n_l = a1.cross(*a2).normalize_or_zero();
            // A point in the disc's plane sees it edge-on: the design's guard.
            if n_l.dot(p - *c).abs() < DISC_PLANE_GUARD_M {
                return 0.0;
            }
            let r = a1.length();
            let n = frame.2;
            let top = n.dot(*c - p) + r * (1.0 - n.dot(n_l).powi(2)).max(0.0).sqrt();
            if top <= 0.0 {
                return 0.0;
            }
            disc_integral(
                lobe.apply(local(*c - p)),
                lobe.apply(local(*a1)),
                lobe.apply(local(*a2)),
            )
        }
    }
}

/// The frame the table's lobe lives in: T1 towards the view in the tangent plane, T2 = n × T1.
pub fn view_frame(n: Vec3, v: Vec3) -> (Vec3, Vec3, Vec3) {
    let along = v - n * n.dot(v);
    let t1 = if along.length() < 1e-4 {
        tangent_frame(n).0
    } else {
        along.normalize_or_zero()
    };
    (t1, n.cross(t1), n)
}

/// What a packed area light sends towards `v` from `p` (relative to the scene origin, normal
/// `n`, on `surface`): Lambert plus GGX by LTC, times the window, without shadows.
pub fn area_radiance(
    light: &GpuLight,
    p: Vec3,
    n: Vec3,
    v: Vec3,
    surface: &SurfaceParams,
) -> [f32; 3] {
    let Some(shape) = shape(light) else {
        return [0.0; 3];
    };
    if !faces(light, p) {
        return [0.0; 3];
    }
    let w = window(light, p);
    if w <= 0.0 {
        return [0.0; 3];
    }
    let nv = n.dot(v).max(1e-4);
    let lobe = lookup(surface.roughness, nv);
    let frame = view_frame(n, v);
    let fd = integral(&shape, p, frame, &LtcLobe::IDENTITY);
    let fs = integral(&shape, p, frame, &lobe);
    let m = surface.metallic;
    [0, 1, 2].map(|i| {
        let base = surface.base_color[i];
        let f0 = 0.04 * (1.0 - m) + base * m;
        let spec = f0 * lobe.weights[0] + lobe.weights[1];
        light.color[i] * w * (base * (1.0 - m) * fd + spec * fs)
    })
}

/// The same light as `r.light.area_shading = point` shades it: a cosine-lobed point at its
/// centre of `L·A` candela on axis.
pub fn area_radiance_point(
    light: &GpuLight,
    p: Vec3,
    n: Vec3,
    v: Vec3,
    surface: &SurfaceParams,
) -> [f32; 3] {
    let Some(n_l) = light.face_normal() else {
        return [0.0; 3];
    };
    let w = window(light, p);
    let (c, _) = light.center_extent();
    let to = c - p;
    let d2 = to.dot(to).max(1e-8);
    let l = to * (1.0 / d2.sqrt());
    let cos_l = -n_l.dot(l);
    let cos_l = if light.two_sided() {
        cos_l.abs()
    } else {
        cos_l.max(0.0)
    };
    let intensity = area_m2(light) * cos_l * w / d2;
    let brdf = brdf_cos(n, v, l, surface);
    [0, 1, 2].map(|i| brdf[i] * light.color[i] * intensity)
}

/// One face's area of a packed area light.
pub fn area_m2(light: &GpuLight) -> f32 {
    match light.kind_code() {
        KIND_QUAD => 4.0 * axis(light.cone).cross(axis(light.dir_kind)).length(),
        KIND_DISC => PI * light.cone[0] * light.cone[0],
        KIND_TRIANGLE => 0.5 * axis(light.dir_kind).cross(axis(light.cone)).length(),
        _ => 0.0,
    }
}

/// The resolve's test for a pixel on a drawn emitter part: within `tolerance_m` of the part's
/// plane and inside it with a margin of `tolerance_m`.
pub fn on_emitter(light: &GpuLight, p: Vec3, tolerance_m: f32) -> bool {
    let Some(n) = light.face_normal() else {
        return false;
    };
    let d = p - light.position();
    if n.dot(d).abs() > tolerance_m {
        return false;
    }
    let (a, b) = match light.kind_code() {
        KIND_QUAD => (axis(light.cone), axis(light.dir_kind)),
        KIND_TRIANGLE => (axis(light.dir_kind), axis(light.cone)),
        _ => {
            let r = light.cone[0];
            let radial = d - n * n.dot(d);
            return radial.length() <= r + tolerance_m;
        }
    };
    let (aa, bb, ab) = (a.dot(a), b.dot(b), a.dot(b));
    let det = (aa * bb - ab * ab).max(1e-20);
    let (da, db) = (d.dot(a), d.dot(b));
    let s = (bb * da - ab * db) / det;
    let t = (aa * db - ab * da) / det;
    if light.kind_code() == KIND_QUAD {
        s.abs() <= 1.0 + tolerance_m / aa.sqrt() && t.abs() <= 1.0 + tolerance_m / bb.sqrt()
    } else {
        let longest = aa.max(bb).max((a - b).dot(a - b)).sqrt();
        let m = -tolerance_m / longest.max(1e-12);
        s >= m && t >= m && 1.0 - s - t >= m
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::LightDesc;
    use euc_math::WorldPos;

    /// The clamped cosine over a polygon (vertices relative to the point), by quadrature over
    /// the hemisphere: 1/π ∫ cos over the directions whose ray meets the polygon.
    fn quadrature_polygon(verts: &[Vec3], steps: usize) -> f32 {
        let n = (verts[1] - verts[0])
            .cross(verts[2] - verts[0])
            .normalize_or_zero();
        let inside = |dir: Vec3| -> bool {
            let denom = n.dot(dir);
            if denom.abs() < 1e-12 {
                return false;
            }
            let t = n.dot(verts[0]) / denom;
            if t <= 0.0 {
                return false;
            }
            let x = dir * t;
            let mut sign = 0.0f32;
            for k in 0..verts.len() {
                let (a, b) = (verts[k], verts[(k + 1) % verts.len()]);
                let s = (b - a).cross(x - a).dot(n);
                if sign == 0.0 {
                    sign = s.signum();
                } else if s * sign < 0.0 {
                    return false;
                }
            }
            true
        };
        hemisphere(steps, |d| if inside(d) { 1.0 } else { 0.0 })
    }

    /// 1/π ∫ f(ω) cos θ dω over the upper hemisphere, by a midpoint rule in (cos²θ, φ): the
    /// cosine-weighted measure is uniform in u = sin²θ.
    fn hemisphere(steps: usize, f: impl Fn(Vec3) -> f32) -> f32 {
        let mut sum = 0.0f64;
        for i in 0..steps {
            let u = (i as f64 + 0.5) / steps as f64;
            let sin_t = u.sqrt();
            let cos_t = (1.0 - u).sqrt();
            for j in 0..steps {
                let phi = (j as f64 + 0.5) / steps as f64 * std::f64::consts::TAU;
                let d = Vec3::new(
                    (sin_t * phi.cos()) as f32,
                    (sin_t * phi.sin()) as f32,
                    cos_t as f32,
                );
                sum += f(d) as f64;
            }
        }
        (sum / (steps * steps) as f64) as f32
    }

    fn polygon_cases() -> Vec<Vec<Vec3>> {
        let mut cases = Vec::new();
        let rect = |c: Vec3, u: Vec3, v: Vec3| vec![c - u - v, c + u - v, c + u + v, c - u + v];
        for (k, height) in [1.0f32, 0.3, 0.0, -0.2, -0.6, 2.0].iter().enumerate() {
            let tilt = k as f32 * 0.4;
            let u = Vec3::new(0.6, 0.0, 0.2 * tilt);
            let v = Vec3::new(0.0, 0.5 * tilt.cos(), 0.5 * tilt.sin());
            let c = Vec3::new(0.3 * k as f32 - 0.5, 0.2, *height);
            cases.push(rect(c, u, v));
            cases.push(rect(c + Vec3::new(1.5, 0.0, 0.0), v, u));
            cases.push(vec![c, c + u * 2.0, c + v * 2.0]);
            cases.push(vec![c - u, c + v * 2.0, c + u + v]);
            cases.push(rect(Vec3::new(0.0, 0.0, *height + 0.5), u * 3.0, v * 3.0));
            cases.push(vec![
                Vec3::new(-1.0, -1.0, *height),
                Vec3::new(1.0, -0.5, *height + 1.0),
                Vec3::new(0.0, 1.0, *height + 0.5),
            ]);
        }
        cases
    }

    #[test]
    fn polygon_integral_matches_quadrature() {
        let cases = polygon_cases();
        assert_eq!(cases.len(), 36);
        for (k, verts) in cases.iter().enumerate() {
            let exact = quadrature_polygon(verts, 512);
            let ltc = polygon_integral(verts);
            let err = (ltc - exact).abs();
            assert!(
                err <= 1e-4 || err <= 0.005 * exact,
                "case {k}: ltc {ltc} quadrature {exact}"
            );
            // Winding does not matter.
            let reversed: Vec<Vec3> = verts.iter().rev().copied().collect();
            assert!((polygon_integral(&reversed) - ltc).abs() < 1e-6);
        }
    }

    #[test]
    fn sphere_clip_matches_quadrature() {
        for sigma_deg in [5.0f32, 20.0, 45.0, 70.0] {
            let sigma = sigma_deg.to_radians();
            let cos_s = sigma.cos();
            let s = sigma.sin().powi(2);
            for k in 0..=10 {
                let omega = (PI / 2.0 + sigma) * k as f32 / 10.0;
                let axis = Vec3::new(omega.sin(), 0.0, omega.cos());
                let exact = hemisphere(1024, |d| if d.dot(axis) >= cos_s { 1.0 } else { 0.0 });
                let clip = sphere_horizon_clip(s, omega.cos());
                assert!(
                    (clip - exact).abs() <= 1e-3,
                    "σ {sigma_deg}° ω {omega}: {clip} vs {exact}"
                );
            }
        }
    }

    #[test]
    fn disc_integral_matches_quadrature() {
        for (k, (center, normal, radius)) in [
            (Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, -1.0), 0.5),
            (Vec3::new(0.4, -0.3, 1.2), Vec3::new(0.3, 0.2, -1.0), 0.8),
            (Vec3::new(1.0, 0.5, 0.6), Vec3::new(-0.7, 0.1, -0.5), 0.3),
            (Vec3::new(0.0, 1.0, 0.3), Vec3::new(0.0, -1.0, 0.0), 0.6),
            (Vec3::new(0.2, 0.0, 0.1), Vec3::new(0.2, 0.3, -1.0), 0.5),
            (Vec3::new(-1.0, 0.0, 0.2), Vec3::new(1.0, 0.0, -0.2), 0.5),
        ]
        .into_iter()
        .enumerate()
        {
            let n = normal.normalize_or_zero();
            let (t, b) = tangent_frame(n);
            let (a1, a2) = (t * radius, b * radius);
            let ltc = disc_integral(center, a1, a2);
            let inside = |d: Vec3| {
                let denom = n.dot(d);
                if denom.abs() < 1e-12 {
                    return 0.0;
                }
                let s = n.dot(center) / denom;
                if s <= 0.0 {
                    return 0.0;
                }
                if (d * s - center).length() <= radius {
                    1.0
                } else {
                    0.0
                }
            };
            let exact = hemisphere(1024, inside);
            // Fully above the horizon unless the disc reaches below z = 0.
            let reach = radius * (1.0 - n.z * n.z).max(0.0).sqrt();
            let above = center.z - reach > 0.0;
            let tolerance = if above { 0.005 } else { 0.02 };
            assert!(
                (ltc - exact).abs() <= tolerance * exact.max(1e-3),
                "case {k}: ltc {ltc} quadrature {exact} above {above}"
            );
        }
    }

    #[test]
    fn table_is_well_formed() {
        assert_eq!(LTC_TABLE.len(), LTC_SIZE * LTC_SIZE);
        for (k, cell) in LTC_TABLE.iter().enumerate() {
            let [a, b, c, d, w0, w1] = *cell;
            assert!(cell.iter().all(|v| v.is_finite()), "cell {k}");
            assert!(w0 + w1 > 0.0 && w0 + w1 <= 1.0, "cell {k}: {w0} {w1}");
            assert!(w1 <= w0 + w1, "cell {k}");
            assert!(a * d - b * c > 0.0, "cell {k}");
        }
    }

    /// The specular term (base 1, metallic 1) of `light` at the origin (normal +y) towards
    /// `v`, by a midpoint rule over the rect's area: Σ brdf_cos · L · cos_l / d² · dA.
    fn quadrature_specular(light: &GpuLight, v: Vec3, surface: &SurfaceParams) -> f32 {
        const STEPS: usize = 256;
        let (c, u, w) = (light.position(), axis(light.cone), axis(light.dir_kind));
        let n_l = light.face_normal().unwrap();
        let da = area_m2(light) / (STEPS * STEPS) as f32;
        let mut sum = 0.0f64;
        for i in 0..STEPS {
            for j in 0..STEPS {
                let s = (i as f32 + 0.5) / STEPS as f32 * 2.0 - 1.0;
                let t = (j as f32 + 0.5) / STEPS as f32 * 2.0 - 1.0;
                let y = c + u * s + w * t;
                let d2 = y.dot(y);
                let l = y * (1.0 / d2.sqrt());
                let cos_l = -n_l.dot(l);
                if cos_l <= 0.0 || l.y <= 0.0 {
                    continue;
                }
                let f = brdf_cos(Vec3::Y, v, l, surface)[0];
                sum += (f * light.color[0] * cos_l / d2 * da) as f64;
            }
        }
        sum as f32
    }

    /// The lobe's albedo with Fresnel 1 seen from `v` (normal +y): ∫ brdf_cos over the
    /// hemisphere, by 256² stratified GGX half-vector samples.
    #[cfg(feature = "reference")]
    fn lobe_albedo(v: Vec3, surface: &SurfaceParams) -> f64 {
        use crate::reference::{ggx_pdf, ggx_sample};
        const N: usize = 256;
        let alpha = surface.roughness.clamp(0.045, 1.0).powi(2);
        let vv = [v.x, v.y, v.z];
        let mut sum = 0.0f64;
        for a in 0..N {
            for b in 0..N {
                let u1 = (a as f32 + 0.5) / N as f32;
                let u2 = (b as f32 + 0.5) / N as f32;
                let h = ggx_sample([0.0, 1.0, 0.0], alpha, u1, u2);
                let h = Vec3::new(h[0], h[1], h[2]);
                let l = h * (2.0 * v.dot(h)) - v;
                let pdf = ggx_pdf([0.0, 1.0, 0.0], vv, [l.x, l.y, l.z], alpha);
                if pdf <= 0.0 || !pdf.is_finite() {
                    continue;
                }
                let w = (brdf_cos(Vec3::Y, v, l, surface)[0] / pdf) as f64;
                if w.is_finite() {
                    sum += w;
                }
            }
        }
        sum / (N * N) as f64
    }

    /// LTC's GGX against quadrature of `brdf_cos` (lgt05-ltc-accuracy review): the error as a
    /// share of the lobe's albedo over the whole grid, and the relative error near normal view
    /// where the light holds a real share of the lobe. Relative error on lights far off a
    /// grazing lobe is the single-lobe LTC's limit, so it is printed, not asserted.
    #[cfg(feature = "reference")]
    #[test]
    fn ltc_specular_tracks_the_brdf() {
        let rects = [
            // Overhead, 1 m up, facing down.
            (Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
            // Tilted 45° on the reflection side.
            (Vec3::new(-0.6, 0.8, 0.0), Vec3::new(1.0, -1.0, 0.0)),
            // Upright, its lower half below the horizon.
            (Vec3::new(-1.0, 0.0, 0.0), Vec3::X),
        ];
        let (mut count, mut near_count) = (0, 0);
        let (mut energy_sum, mut energy_max) = (0.0f64, 0.0f64);
        let (mut near_sum, mut near_max) = (0.0f64, 0.0f64);
        let mut by_theta = std::collections::BTreeMap::<u32, (f64, f64, u32)>::new();
        for roughness in [0.2, 0.35, 0.5, 0.75, 1.0] {
            let surface = SurfaceParams {
                base_color: [1.0; 3],
                roughness,
                metallic: 1.0,
            };
            for theta in [0.0f32, 30.0, 60.0, 75.0] {
                let t = theta.to_radians();
                let v = Vec3::new(t.sin(), t.cos(), 0.0);
                let albedo = lobe_albedo(v, &surface);
                for (k, (c, n)) in rects.iter().enumerate() {
                    let light = LightDesc::rect(
                        WorldPos::ORIGIN.offset(*c),
                        *n,
                        Vec3::Z,
                        1.0,
                        1.0,
                        1.0,
                        1.0e6,
                    );
                    let packed = GpuLight::pack(&light, WorldPos::ORIGIN).unwrap();
                    let q = quadrature_specular(&packed, v, &surface) as f64;
                    if q <= 1e-3 {
                        continue;
                    }
                    let ltc = area_radiance(&packed, Vec3::ZERO, Vec3::Y, v, &surface)[0] as f64;
                    let rel = (ltc - q).abs() / q;
                    let energy = (ltc - q).abs() / albedo;
                    let near = theta <= 30.0 && q >= 0.1 * albedo;
                    eprintln!(
                        "r {roughness} θ {theta} rect {k}: ltc {ltc:.5} quadrature {q:.5} \
                         albedo {albedo:.4} relative {rel:.4} energy {energy:.4}{}",
                        if near { " near" } else { "" }
                    );
                    count += 1;
                    energy_sum += energy;
                    energy_max = energy_max.max(energy);
                    if near {
                        near_count += 1;
                        near_sum += rel;
                        near_max = near_max.max(rel);
                    }
                    let row = by_theta.entry(theta as u32).or_default();
                    row.0 += rel;
                    row.1 = row.1.max(rel);
                    row.2 += 1;
                }
            }
        }
        let (all_rel, all_max, _) = by_theta.values().fold((0.0, 0.0f64, 0), |a, r| {
            (a.0 + r.0, a.1.max(r.1), a.2 + r.2)
        });
        eprintln!(
            "relative, all: mean {:.4}, max {all_max:.4}",
            all_rel / count as f64
        );
        for (theta, (sum, max, n)) in &by_theta {
            eprintln!(
                "relative, θ {theta}: mean {:.4}, max {max:.4}",
                sum / *n as f64
            );
        }
        let energy_mean = energy_sum / count as f64;
        let near_mean = near_sum / near_count as f64;
        eprintln!(
            "energy: mean {energy_mean:.4}, max {energy_max:.4}; near normal: mean \
             {near_mean:.4}, max {near_max:.4}"
        );
        assert_eq!(count, 59);
        assert_eq!(near_count, 19);
        // Measured: energy mean 0.0125, max 0.1013; near normal mean 0.0103, max 0.0338. The
        // bounds are 1.3× those, under hard ceilings of 2.5%, 15%, 2% and 5%. All-grid relative
        // error, printed only: mean 0.0976, max 0.6153 (θ 75°: mean 0.2058).
        assert!(energy_mean <= 0.017, "{energy_mean}");
        assert!(energy_max <= 0.132, "{energy_max}");
        assert!(near_mean <= 0.014, "{near_mean}");
        assert!(near_max <= 0.044, "{near_max}");
    }

    #[test]
    fn specular_ignores_light_below_the_horizon() {
        let below = LightDesc::rect(
            WorldPos::ORIGIN.offset(Vec3::new(-1.0, -0.3, 0.0)),
            Vec3::X,
            Vec3::Z,
            1.0,
            0.4,
            1.0,
            1.0e6,
        );
        let packed = GpuLight::pack(&below, WorldPos::ORIGIN).unwrap();
        let corners = match shape(&packed) {
            Some(Shape::Polygon(verts, 4)) => verts,
            _ => unreachable!(),
        };
        for roughness in [0.35, 0.5, 0.75] {
            let surface = SurfaceParams {
                base_color: [1.0; 3],
                roughness,
                metallic: 1.0,
            };
            for theta in [60.0f32, 75.0] {
                let t = theta.to_radians();
                let v = Vec3::new(t.sin(), t.cos(), 0.0);
                let got = area_radiance(&packed, Vec3::ZERO, Vec3::Y, v, &surface)[0];
                assert_eq!(got, 0.0, "r {roughness} θ {theta}");
                // A single clip in the lobe's space would let this light through.
                let lobe = lookup(roughness, v.y);
                let frame = view_frame(Vec3::Y, v);
                let leak = polygon_integral(&corners.map(|x| {
                    lobe.apply(Vec3::new(frame.0.dot(x), frame.1.dot(x), frame.2.dot(x)))
                }));
                assert!(
                    leak > 1e-3,
                    "r {roughness} θ {theta}: no leak to stop ({leak})"
                );
            }
        }
        let disc = LightDesc::disc(
            WorldPos::ORIGIN.offset(Vec3::new(-1.0, -0.4, 0.0)),
            Vec3::X,
            0.2,
            1.0,
            1.0e6,
        );
        let packed = GpuLight::pack(&disc, WorldPos::ORIGIN).unwrap();
        let t = 75f32.to_radians();
        let surface = SurfaceParams {
            base_color: [1.0; 3],
            roughness: 0.5,
            metallic: 1.0,
        };
        let v = Vec3::new(t.sin(), t.cos(), 0.0);
        assert_eq!(
            area_radiance(&packed, Vec3::ZERO, Vec3::Y, v, &surface)[0],
            0.0
        );
    }

    #[test]
    fn point_mode_is_a_cosine_lobed_point() {
        let surface = SurfaceParams {
            base_color: [0.5, 0.4, 0.3],
            roughness: 0.4,
            metallic: 0.2,
        };
        let light = LightDesc::rect(
            WorldPos::ORIGIN.offset(Vec3::new(0.3, 2.0, -0.5)),
            Vec3::new(0.2, -1.0, 0.1),
            Vec3::X,
            1.5,
            0.7,
            300.0,
            1.0e4,
        );
        let packed = GpuLight::pack(&light, WorldPos::ORIGIN).unwrap();
        let (p, n) = (Vec3::new(0.5, 0.0, 0.2), Vec3::Y);
        let v = Vec3::new(0.0, 0.6, 0.8);
        let got = area_radiance_point(&packed, p, n, v, &surface);
        let to = packed.position() - p;
        let d2 = to.dot(to);
        let l = to.normalize_or_zero();
        let cos_l = -packed.face_normal().unwrap().dot(l);
        let brdf = brdf_cos(n, v, l, &surface);
        for i in 0..3 {
            let want = brdf[i] * packed.color[i] * light.area_m2() * cos_l / d2;
            assert!(
                (got[i] - want).abs() <= 1e-5 * want,
                "{i}: {} {want}",
                got[i]
            );
        }
    }

    #[test]
    fn on_emitter_finds_the_part_and_nothing_beside_it() {
        let quad = LightDesc::quad(
            WorldPos::ORIGIN,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.5, 0.0),
            1.0,
            10.0,
        );
        let q = GpuLight::pack(&quad, WorldPos::ORIGIN).unwrap();
        assert!(on_emitter(&q, Vec3::new(0.9, 0.4, 0.005), 0.01));
        assert!(on_emitter(&q, Vec3::new(1.005, 0.0, 0.0), 0.01));
        assert!(!on_emitter(&q, Vec3::new(1.05, 0.0, 0.0), 0.01));
        assert!(!on_emitter(&q, Vec3::new(0.0, 0.0, 0.05), 0.01));
        let tri = LightDesc::triangle(WorldPos::ORIGIN, Vec3::X, Vec3::Y, 1.0, 10.0);
        let t = GpuLight::pack(&tri, WorldPos::ORIGIN).unwrap();
        assert!(on_emitter(&t, Vec3::new(0.2, 0.2, 0.0), 0.01));
        assert!(!on_emitter(&t, Vec3::new(0.6, 0.6, 0.0), 0.01));
    }

    /// The disc's integral in f64, term for term with `integral`'s disc branch and
    /// `disc_integral`, for measuring the f32 error near a disc's plane.
    mod f64_twin {
        use std::f64::consts::PI;

        #[derive(Clone, Copy, Debug)]
        pub struct D3(pub f64, pub f64, pub f64);

        impl D3 {
            pub fn of(v: super::Vec3) -> Self {
                Self(v.x as f64, v.y as f64, v.z as f64)
            }
            pub fn dot(self, o: Self) -> f64 {
                self.0 * o.0 + self.1 * o.1 + self.2 * o.2
            }
            pub fn cross(self, o: Self) -> Self {
                Self(
                    self.1 * o.2 - self.2 * o.1,
                    self.2 * o.0 - self.0 * o.2,
                    self.0 * o.1 - self.1 * o.0,
                )
            }
            pub fn scale(self, k: f64) -> Self {
                Self(self.0 * k, self.1 * k, self.2 * k)
            }
            pub fn add(self, o: Self) -> Self {
                Self(self.0 + o.0, self.1 + o.1, self.2 + o.2)
            }
            pub fn sub(self, o: Self) -> Self {
                self.add(o.scale(-1.0))
            }
            pub fn length(self) -> f64 {
                self.dot(self).sqrt()
            }
            pub fn normalize_or_zero(self) -> Self {
                let l = self.length();
                if l > 0.0 && l.is_finite() {
                    self.scale(1.0 / l)
                } else {
                    Self(0.0, 0.0, 0.0)
                }
            }
        }

        fn cubic_roots(c2: f64, c1: f64, c0: f64) -> [f64; 3] {
            let shift = c2 / 3.0;
            let p = c1 - c2 * shift;
            let q = 2.0 * shift * shift * shift - shift * c1 + c0;
            let m = (-p / 3.0).max(0.0).sqrt();
            if m <= 1e-300 {
                let r = -q.cbrt() - shift;
                return [r; 3];
            }
            let arg = (-q / (2.0 * m * m * m)).clamp(-1.0, 1.0);
            let phi = arg.acos() / 3.0;
            let r0 = 2.0 * m * phi.cos() - shift;
            let r1 = 2.0 * m * (phi - 2.0 * PI / 3.0).cos() - shift;
            let r2 = 2.0 * m * (phi + 2.0 * PI / 3.0).cos() - shift;
            let big = if r0.abs() >= r2.abs() { r0 } else { r2 };
            if big == 0.0 {
                return [r2, r1, r0];
            }
            let prod = -c0 / big;
            let sum = (c1 - prod) / big;
            let disc = (sum * sum - 4.0 * prod).max(0.0).sqrt();
            let t = 0.5 * (sum + if sum >= 0.0 { disc } else { -disc });
            let (s1, s2) = if t == 0.0 { (0.0, 0.0) } else { (t, prod / t) };
            let mut roots = [big, s1, s2];
            roots.sort_by(f64::total_cmp);
            roots
        }

        fn sphere_horizon_clip(form_factor: f64, cos_elevation: f64) -> f64 {
            let s = form_factor.clamp(0.0, 1.0);
            let z = cos_elevation.clamp(-1.0, 1.0);
            if s <= 0.0 {
                return 0.0;
            }
            let sigma = s.sqrt().asin();
            let omega = z.acos();
            if omega >= PI / 2.0 + sigma {
                return 0.0;
            }
            let e = s * z;
            if omega < PI / 2.0 - sigma {
                return e;
            }
            let sin2_omega = 1.0 - z * z;
            let cos2_sigma = 1.0 - s;
            let sin_g = (cos2_sigma / sin2_omega.max(1e-300)).clamp(0.0, 1.0).sqrt();
            let cos_g = (1.0 - sin_g * sin_g).max(0.0).sqrt();
            let gamma = sin_g.asin();
            let g = (-2.0 * (sin2_omega * cos2_sigma).sqrt() + sin_g) * cos_g + (PI / 2.0 - gamma);
            let h = z
                * (cos_g * (s - cos_g * cos_g).clamp(0.0, 1.0).sqrt()
                    + s * (cos_g / s.sqrt()).clamp(0.0, 1.0).asin());
            if omega < PI / 2.0 {
                (e + (g - h) / PI).clamp(0.0, 1.0)
            } else {
                ((g + h) / PI).clamp(0.0, 1.0)
            }
        }

        fn disc_integral(center: D3, axis1: D3, axis2: D3) -> f64 {
            let (d11, d22, d12) = (axis1.dot(axis1), axis2.dot(axis2), axis1.dot(axis2));
            let (mut a, mut b, v1, v2);
            if d12.abs() / (d11 * d22).max(1e-300).sqrt() > 1e-4 {
                let tr = d11 + d22;
                let det = (d11 * d22 - d12 * d12).max(0.0).sqrt();
                let u = 0.5 * (tr - 2.0 * det).max(0.0).sqrt();
                let v = 0.5 * (tr + 2.0 * det).sqrt();
                let (e_max, e_min) = ((u + v) * (u + v), (u - v) * (u - v));
                let (p1, p2) = if d11 > d22 {
                    (
                        axis1.scale(d12).add(axis2.scale(e_max - d11)),
                        axis1.scale(d12).add(axis2.scale(e_min - d11)),
                    )
                } else {
                    (
                        axis2.scale(d12).add(axis1.scale(e_max - d22)),
                        axis2.scale(d12).add(axis1.scale(e_min - d22)),
                    )
                };
                a = 1.0 / e_max;
                b = 1.0 / e_min.max(1e-300);
                v1 = p1.normalize_or_zero();
                v2 = p2.normalize_or_zero();
            } else {
                a = 1.0 / d11.max(1e-300);
                b = 1.0 / d22.max(1e-300);
                v1 = axis1.scale(a.sqrt());
                v2 = axis2.scale(b.sqrt());
            }
            let mut v3 = v1.cross(v2);
            if center.dot(v3) < 0.0 {
                v3 = v3.scale(-1.0);
            }
            let l = v3.dot(center);
            if l == 0.0 {
                return 0.0;
            }
            let x0 = v1.dot(center) / l;
            let y0 = v2.dot(center) / l;
            a *= l * l;
            b *= l * l;
            let c0 = a * b;
            let c1 = a * b * (1.0 + x0 * x0 + y0 * y0) - a - b;
            let c2 = 1.0 - a * (1.0 + x0 * x0) - b * (1.0 + y0 * y0);
            let [e2, e1, e3] = cubic_roots(c2, c1, c0);
            let avg = v1
                .scale(a * x0 / (a - e2))
                .add(v2.scale(b * y0 / (b - e2)))
                .add(v3)
                .normalize_or_zero();
            let l1 = (-e2 / e3).max(0.0).sqrt();
            let l2 = (-e2 / e1).max(0.0).sqrt();
            let ff = l1 * l2 / ((1.0 + l1 * l1) * (1.0 + l2 * l2)).sqrt();
            sphere_horizon_clip(ff, avg.2)
        }

        /// `integral`'s disc branch: the f64 answer for the same f32 inputs.
        pub fn disc(
            c: super::Vec3,
            a1: super::Vec3,
            a2: super::Vec3,
            p: super::Vec3,
            frame: (super::Vec3, super::Vec3, super::Vec3),
            lobe: &super::LtcLobe,
        ) -> f64 {
            let (c, a1, a2, p) = (D3::of(c), D3::of(a1), D3::of(a2), D3::of(p));
            let f = (D3::of(frame.0), D3::of(frame.1), D3::of(frame.2));
            let m = lobe.minv.map(|r| D3(r[0] as f64, r[1] as f64, r[2] as f64));
            let apply = |x: D3| {
                let x = D3(f.0.dot(x), f.1.dot(x), f.2.dot(x));
                D3(m[0].dot(x), m[1].dot(x), m[2].dot(x))
            };
            let n_l = a1.cross(a2).normalize_or_zero();
            if n_l.dot(p.sub(c)).abs() < super::DISC_PLANE_GUARD_M as f64 {
                return 0.0;
            }
            let r = a1.length();
            let n = f.2;
            let top = n.dot(c.sub(p)) + r * (1.0 - n.dot(n_l).powi(2)).max(0.0).sqrt();
            if top <= 0.0 {
                return 0.0;
            }
            disc_integral(apply(c.sub(p)), apply(a1), apply(a2))
        }
    }

    /// A small deterministic generator for the near-plane sweep.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 40) as f32) / (1u64 << 24) as f32
        }
        fn unit(&mut self) -> Vec3 {
            loop {
                let v = Vec3::new(
                    self.next() * 2.0 - 1.0,
                    self.next() * 2.0 - 1.0,
                    self.next() * 2.0 - 1.0,
                );
                let l = v.length();
                if l > 0.1 && l <= 1.0 {
                    return v / l;
                }
            }
        }
    }

    /// One near-plane case: a disc, a receiver at `offset` metres from its plane, the
    /// receiver's frame and a lobe (the identity or a table lobe).
    struct NearPlane {
        c: Vec3,
        a1: Vec3,
        a2: Vec3,
        p: Vec3,
        frame: (Vec3, Vec3, Vec3),
        lobe: LtcLobe,
    }

    /// N2's sweep: random disc orientations, radii 0.1 to 1 m, centres about 3 m from the
    /// origin, receivers 1.05 to 6 radii from the centre in the disc's plane plus `offset`
    /// along either side of its normal, random receiver normals and views, the diffuse lobe
    /// and a table lobe.
    fn near_plane_cases(offset: f32, count: usize) -> Vec<NearPlane> {
        let mut rng = Lcg(0x5eed_0000 ^ offset.to_bits() as u64);
        (0..count)
            .map(|k| {
                let n_l = rng.unit();
                let (t, b) = tangent_frame(n_l);
                let r = 0.1 + 0.9 * rng.next();
                let c = rng.unit() * (2.5 + rng.next());
                let phi = rng.next() * std::f32::consts::TAU;
                let rho = r * (1.05 + 4.95 * rng.next());
                let side = if rng.next() < 0.5 { -1.0 } else { 1.0 };
                let p = c + (t * phi.cos() + b * phi.sin()) * rho + n_l * (offset * side);
                let n = rng.unit();
                let mut v = rng.unit();
                if v.dot(n) < 0.05 {
                    v = (v - n * (v.dot(n) - 0.05 - rng.next() * 0.9)).normalize_or_zero();
                }
                let frame = view_frame(n, v);
                let lobe = if k % 2 == 0 {
                    LtcLobe::IDENTITY
                } else {
                    lookup(0.05 + 0.95 * rng.next(), n.dot(v).max(1e-4))
                };
                NearPlane {
                    c,
                    a1: t * r,
                    a2: b * r,
                    p,
                    frame,
                    lobe,
                }
            })
            .collect()
    }

    /// The largest |f32 − f64| over N2's sweep at `offset`, and how many f32 results are not
    /// finite.
    fn near_plane_band(offset: f32) -> (f64, usize) {
        let (mut worst, mut bad) = (0.0f64, 0);
        for case in near_plane_cases(offset, 20_000) {
            let shape = Shape::Disc(case.c, case.a1, case.a2);
            let got = integral(&shape, case.p, case.frame, &case.lobe);
            let want = f64_twin::disc(case.c, case.a1, case.a2, case.p, case.frame, &case.lobe);
            if got.is_finite() {
                worst = worst.max((got as f64 - want).abs());
            } else {
                bad += 1;
            }
        }
        (worst, bad)
    }

    /// LGT-18's measured band: each offset from the plane (metres) with the largest f32 error
    /// against the f64 twin over N2's sweep, on this code. The bound is the measurement × 1.3.
    /// Before LGT-18's root solver the same sweep measured 8.6e-3 to 4.8e-2 at every offset.
    const NEAR_PLANE_BAND: [(f32, f64); 8] = [
        (1e-6, 0.0),
        (3e-6, 0.0),
        (3e-5, 1.72e-6),
        (1e-4, 1.27e-6),
        (3e-4, 2.77e-6),
        (1e-3, 9.26e-6),
        (3e-3, 5.88e-4),
        (1e-2, 6.45e-5),
    ];

    #[test]
    fn disc_near_its_plane_tracks_f64() {
        for (offset, measured) in NEAR_PLANE_BAND {
            let (worst, bad) = near_plane_band(offset);
            assert_eq!(bad, 0, "offset {offset:e}: {bad} results are not finite");
            assert!(
                worst <= measured * 1.3,
                "offset {offset:e}: |f32 - f64| reaches {worst:.3e}, measured {measured:.3e}"
            );
        }
    }

    #[test]
    #[ignore = "measurement: prints LGT-18's band for NEAR_PLANE_BAND"]
    fn measure_disc_near_plane_band() {
        // Alone in this process for the whole bench (VER-26).
        let _alone = euc_verify_harness::bench::exclusive();
        for offset in [0.0f32, 1e-6, 3e-6, 1e-5, 3e-5, 1e-4, 3e-4, 1e-3, 3e-3, 1e-2] {
            let (worst, bad) = near_plane_band(offset);
            println!("offset {offset:e}: max |f32 - f64| {worst:.4e}, non-finite {bad}");
        }
    }

    #[test]
    fn disc_in_its_plane_gives_zero() {
        let n_l = Vec3::new(0.3, -0.8, 0.52).normalize_or_zero();
        let (t, b) = tangent_frame(n_l);
        let centre = Vec3::new(0.4, 1.2, -0.3);
        let surface = SurfaceParams {
            base_color: [0.6; 3],
            roughness: 0.3,
            metallic: 0.2,
        };
        let mut rng = Lcg(18);
        for two_sided in [false, true] {
            let desc = LightDesc::disc(
                WorldPos(euc_math::DVec3::new(0.4, 1.2, -0.3)),
                n_l,
                0.5,
                2000.0,
                20.0,
            )
            .with_two_sided(two_sided);
            let light = GpuLight::pack(&desc, WorldPos::ORIGIN).unwrap();
            let mut checked = 0;
            for k in 0..400 {
                let offset = [0.0f32, 1e-6, -1e-6, 5e-6, -5e-6, 9e-6, -9e-6][k % 7];
                let phi = rng.next() * std::f32::consts::TAU;
                let rho = 0.5 * (1.02 + 5.0 * rng.next());
                let p = centre + (t * phi.cos() + b * phi.sin()) * rho + n_l * offset;
                if n_l.dot(p - centre).abs() >= DISC_PLANE_GUARD_M {
                    continue;
                }
                let n = rng.unit();
                let v = (n + rng.unit() * 0.5).normalize_or_zero();
                if n.dot(v) <= 0.05 {
                    continue;
                }
                assert_eq!(
                    area_radiance(&light, p, n, v, &surface),
                    [0.0; 3],
                    "two-sided {two_sided}, offset {offset:e}, point {p:?}"
                );
                checked += 1;
            }
            assert!(checked > 200, "only {checked} points checked");
        }
    }
}
