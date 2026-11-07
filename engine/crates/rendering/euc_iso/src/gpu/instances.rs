//! Draws as GPU instances: one screen-space quad per primitive, carrying what the fragment
//! shader's ray test needs. The bounds, ray start and planes are built exactly as the CPU
//! reference builds them (`frame.rs`), so both paths trace the same rays.

use euc_math::{det, Vec2, Vec3};

use crate::frame::{Draw, Prim};
use crate::projection::IsoBasis;

/// Shape codes, as the shader reads them from [`IsoInstance::meta`]`[0]`.
pub(crate) const KIND_PLANES: u32 = 0;
pub(crate) const KIND_SPHERE: u32 = 1;
pub(crate) const KIND_CAPSULE: u32 = 2;
pub(crate) const KIND_CYLINDER: u32 = 3;

/// Bytes of one instance in the vertex buffer.
pub const INSTANCE_BYTES: usize = 144;

/// One primitive as the GPU draws it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IsoInstance {
    /// x0, y0, x1, y1 in canvas pixels, the ends exclusive, clipped to the canvas.
    pub bbox: [f32; 4],
    /// Shape code, plane count, paint code and the straight-alpha colour packed as RGBA8
    /// (red in the low byte).
    pub meta: [u32; 4],
    /// The depth each pixel's ray starts at (above the primitive), then the depth range the
    /// primitive can reach below it.
    pub extra: [f32; 4],
    /// Planes (`n.xyz`, `d`, inside where `n · p <= d`), or the shape's points and radius:
    /// a sphere's centre and radius, a capsule's `a` and radius then `b`, a cylinder's base
    /// and radius then its height in `x`.
    pub params: [[f32; 4]; 6],
}

impl IsoInstance {
    /// The instance as the vertex buffer holds it, little-endian.
    pub fn write_bytes(&self, out: &mut Vec<u8>) {
        let floats = self.bbox.iter().copied();
        out.extend(floats.flat_map(f32::to_le_bytes));
        out.extend(self.meta.iter().flat_map(|v| v.to_le_bytes()));
        out.extend(self.extra.iter().flat_map(|v| v.to_le_bytes()));
        for p in &self.params {
            out.extend(p.iter().flat_map(|v| v.to_le_bytes()));
        }
    }

    /// The lowest depth the primitive can reach: the ray never travels further than its
    /// bounding sphere's diameter past the start.
    pub fn floor_depth(&self) -> f32 {
        self.extra[0] - self.extra[1]
    }
}

/// What [`instances`] made of a list of draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IsoInstances {
    pub instances: Vec<IsoInstance>,
    /// Upright sprites, which the GPU path does not draw yet (ISO-07b).
    pub skipped_sprites: usize,
}

/// Builds a GPU instance for every draw that lands on a `width` by `height` canvas, in order.
pub fn gpu_instances(
    basis: &IsoBasis,
    draws: &[Draw<'_>],
    width: u32,
    height: u32,
) -> IsoInstances {
    let mut out = IsoInstances {
        instances: Vec::with_capacity(draws.len()),
        skipped_sprites: 0,
    };
    for d in draws {
        if matches!(d.prim, Prim::Sprite { .. }) {
            out.skipped_sprites += 1;
            continue;
        }
        if let Some(i) = instance(basis, d, width as i32, height as i32) {
            out.instances.push(i);
        }
    }
    out
}

fn yawed(yaw: f32) -> (Vec3, Vec3) {
    let (c, s) = (det::cos(yaw), det::sin(yaw));
    (Vec3::new(c, s, 0.0), Vec3::new(-s, c, 0.0))
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn plane(n: Vec3, d: f32) -> [f32; 4] {
    [n.x, n.y, n.z, d]
}

fn point(p: Vec3, w: f32) -> [f32; 4] {
    [p.x, p.y, p.z, w]
}

fn pack_rgba(c: [u8; 4]) -> u32 {
    u32::from_le_bytes(c)
}

fn instance(basis: &IsoBasis, d: &Draw<'_>, w: i32, h: i32) -> Option<IsoInstance> {
    let ppm = basis.pixels_per_metre;
    let mut params = [[0.0f32; 4]; 6];
    let (kind, count, center, radius) = match d.prim {
        Prim::Box { center, half, yaw } => {
            let half = Vec3::new(half.x.abs(), half.y.abs(), half.z.abs());
            let (ax, ay) = yawed(yaw);
            let az = Vec3::new(0.0, 0.0, 1.0);
            for (i, (axis, e)) in [(ax, half.x), (ay, half.y), (az, half.z)]
                .into_iter()
                .enumerate()
            {
                let c = axis.dot(center);
                params[2 * i] = plane(axis, c + e);
                params[2 * i + 1] = plane(axis * -1.0, -(c - e));
            }
            (KIND_PLANES, 6, center, half.length())
        }
        Prim::Roof {
            base,
            half,
            height,
            yaw,
        } => {
            let (hx, hy, rh) = (half.x.abs(), half.y.abs(), height.abs());
            if hy <= 0.0 || rh <= 0.0 {
                return None;
            }
            let (ax, ay) = yawed(yaw);
            let az = Vec3::new(0.0, 0.0, 1.0);
            let cx = ax.dot(base);
            params[0] = plane(ax, cx + hx);
            params[1] = plane(ax * -1.0, -(cx - hx));
            params[2] = plane(az * -1.0, -base.z);
            for (i, side) in [1.0f32, -1.0].into_iter().enumerate() {
                let n = (ay * (side / hy) + az * (1.0 / rh)).normalize_or_zero();
                let k = (ay * (side / hy) + az * (1.0 / rh)).length();
                let dist = (1.0 + side * ay.dot(base) / hy + base.z / rh) / k;
                params[3 + i] = plane(n, dist);
            }
            let center = base + az * (rh * 0.5);
            let radius = Vec3::new(hx, hy, rh * 0.5).length();
            (KIND_PLANES, 5, center, radius)
        }
        Prim::Sphere { center, radius } => {
            let radius = radius.abs();
            params[0] = point(center, radius);
            (KIND_SPHERE, 0, center, radius)
        }
        Prim::Capsule { a, b, radius } => {
            let radius = radius.abs();
            params[0] = point(a, radius);
            params[1] = point(b, 0.0);
            let r = (b - a).length() * 0.5 + radius;
            (KIND_CAPSULE, 0, (a + b) * 0.5, r)
        }
        Prim::Cylinder {
            base,
            radius,
            height,
        } => {
            let (radius, height) = (radius.abs(), height.abs());
            params[0] = point(base, radius);
            params[1] = [height, 0.0, 0.0, 0.0];
            let center = base + Vec3::new(0.0, 0.0, height * 0.5);
            (
                KIND_CYLINDER,
                0,
                center,
                Vec2::new(radius, height * 0.5).length(),
            )
        }
        Prim::Sprite { .. } => return None,
    };
    if !finite(center) || !radius.is_finite() || radius <= 0.0 || !ppm.is_finite() || ppm <= 0.0 {
        return None;
    }
    let s = basis.world_to_screen(center);
    let r = radius * ppm;
    let bbox = clip(
        [
            (s.x - r).floor() as i32,
            (s.y - r).floor() as i32,
            (s.x + r).ceil() as i32 + 1,
            (s.y + r).ceil() as i32 + 1,
        ],
        w,
        h,
    )?;
    let top = basis.depth(center) + radius + 0.01;
    Some(IsoInstance {
        bbox: bbox.map(|v| v as f32),
        meta: [
            kind,
            count,
            u32::from(d.paint.code()),
            pack_rgba(d.paint.color()),
        ],
        extra: [top, 2.0 * radius + 0.01, 0.0, 0.0],
        params,
    })
}

fn clip(b: [i32; 4], w: i32, h: i32) -> Option<[i32; 4]> {
    let c = [b[0].max(0), b[1].max(0), b[2].min(w), b[3].min(h)];
    (c[0] < c[2] && c[1] < c[3]).then_some(c)
}
