//! Draws as GPU instances: one screen-space quad per primitive, carrying what the fragment
//! shader's ray test needs. The bounds, ray start and planes are built exactly as the CPU
//! reference builds them (`frame.rs`), so both paths trace the same rays.

use euc_math::{det, Vec2, Vec3};

use crate::frame::{prepare_one, Draw, IsoImage, Prim, Shape, Texel};
use crate::projection::IsoBasis;

/// Shape codes, as the shader reads them from [`IsoInstance::meta`]`[0]`.
pub(crate) const KIND_PLANES: u32 = 0;
pub(crate) const KIND_SPHERE: u32 = 1;
pub(crate) const KIND_CAPSULE: u32 = 2;
pub(crate) const KIND_CYLINDER: u32 = 3;
pub(crate) const KIND_SPRITE: u32 = 4;

/// The tallest the sprite atlas grows, in texels; sprites past it are skipped and counted.
pub const MAX_ATLAS_SIDE: u32 = 8192;

/// Bytes of one instance in the vertex buffer.
pub const INSTANCE_BYTES: usize = 160;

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
    /// and radius then its height in `x`; a sprite's corner in canvas pixels and in the atlas,
    /// then its size, feet row and feet depth, then its normal and depth rise per row.
    pub params: [[f32; 4]; 6],
    /// The paint of the upright faces (ISO-15): its code, its colour as RGBA8 (red in the low
    /// byte), 1 when the draw has one, then the draw's object id in a layered frame (ISO-23),
    /// else 0. All 0 for none in a plain frame.
    pub side: [u32; 4],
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
        out.extend(self.side.iter().flat_map(|v| v.to_le_bytes()));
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
    /// Upright sprites left out because the atlas would pass [`MAX_ATLAS_SIDE`].
    pub skipped_sprites: usize,
    /// The sprite images the instances read, stacked top to bottom.
    pub atlas: SpriteAtlas,
}

/// Sprite images packed into one texture: each distinct image (by address) once, stacked
/// top to bottom, one `u32` of RGBA8 (red in the low byte) a texel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpriteAtlas {
    pub width: u32,
    pub height: u32,
    pub texels: Vec<u32>,
}

impl SpriteAtlas {
    /// An FNV-1a hash of the size and texels, so a frame whose images did not change reuses
    /// the uploaded texture.
    pub fn hash(&self) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let words = [self.width, self.height]
            .into_iter()
            .chain(self.texels.iter().copied());
        for w in words {
            for b in w.to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        }
        h
    }
}

/// Places each distinct image of `draws` in an atlas; `None` for a draw past the size cap.
fn pack<'a>(draws: &[Draw<'a>]) -> (SpriteAtlas, Vec<Option<[u32; 2]>>) {
    let mut placed: Vec<(&'a IsoImage, u32)> = Vec::new();
    let mut spots = Vec::with_capacity(draws.len());
    let (mut width, mut height) = (0u32, 0u32);
    for d in draws {
        let Prim::Sprite { image, .. } = d.prim else {
            spots.push(None);
            continue;
        };
        if let Some((_, y)) = placed.iter().find(|(i, _)| std::ptr::eq(*i, image)) {
            spots.push(Some([0, *y]));
            continue;
        }
        if image.width > MAX_ATLAS_SIDE || height + image.height > MAX_ATLAS_SIDE {
            spots.push(None);
            continue;
        }
        placed.push((image, height));
        spots.push(Some([0, height]));
        width = width.max(image.width);
        height += image.height;
    }
    let mut atlas = SpriteAtlas {
        width: width.max(1),
        height: height.max(1),
        texels: Vec::new(),
    };
    atlas.texels = vec![0; atlas.width as usize * atlas.height as usize];
    for (image, y0) in placed {
        for y in 0..image.height {
            for x in 0..image.width {
                let i = (y * image.width + x) as usize * 4;
                let t = &image.rgba[i..i + 4];
                atlas.texels[((y0 + y) * atlas.width + x) as usize] =
                    u32::from_le_bytes([t[0], t[1], t[2], t[3]]);
            }
        }
    }
    (atlas, spots)
}

/// Builds a GPU instance for every draw that lands on a `width` by `height` canvas, in order.
pub fn gpu_instances(
    basis: &IsoBasis,
    draws: &[Draw<'_>],
    width: u32,
    height: u32,
) -> IsoInstances {
    instances_with(basis, draws, width, height, &|_| 0)
}

/// [`gpu_instances`] with each instance's fourth side word set to `object` of its draw's index:
/// a layered frame's object id (ISO-23). A plain frame's instances keep it 0.
pub(crate) fn instances_with(
    basis: &IsoBasis,
    draws: &[Draw<'_>],
    width: u32,
    height: u32,
    object: &dyn Fn(usize) -> u32,
) -> IsoInstances {
    let (atlas, spots) = pack(draws);
    let mut out = IsoInstances {
        instances: Vec::with_capacity(draws.len()),
        skipped_sprites: 0,
        atlas,
    };
    for (k, (d, spot)) in draws.iter().zip(spots).enumerate() {
        let built = if matches!(d.prim, Prim::Sprite { .. }) {
            match spot {
                Some(at) => sprite(basis, d, at, width as i32, height as i32),
                None => {
                    out.skipped_sprites += 1;
                    None
                }
            }
        } else {
            instance(basis, d, width as i32, height as i32)
        };
        if let Some(mut i) = built {
            i.side[3] = object(k);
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

/// A sprite as the CPU prepares it (`frame::prepare_one`), placed at `spot` in the atlas.
fn sprite(basis: &IsoBasis, d: &Draw<'_>, spot: [u32; 2], w: i32, h: i32) -> Option<IsoInstance> {
    let prep = prepare_one(basis, d, [0, 0, w, h])?;
    let Shape::Sprite {
        image,
        at,
        feet_row,
        feet_depth,
        rise,
        normal,
    } = prep.shape
    else {
        return None;
    };
    let mut params = [[0.0f32; 4]; 6];
    params[0] = [at[0] as f32, at[1] as f32, spot[0] as f32, spot[1] as f32];
    params[1] = [
        image.width as f32,
        image.height as f32,
        feet_row as f32,
        feet_depth,
    ];
    params[2] = [normal.x, normal.y, normal.z, rise];
    Some(IsoInstance {
        bbox: prep.bbox.map(|v| v as f32),
        meta: [
            KIND_SPRITE,
            0,
            u32::from(Texel::FLAT_PAINT),
            pack_rgba([255; 4]),
        ],
        // The card's top row is its nearest; its feet the farthest.
        extra: [prep.top, prep.top - feet_depth + 0.01, 0.0, 0.0],
        params,
        side: [0; 4],
    })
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
        // As the CPU's `hit`: any traced pixel whose normal is horizontal, which on a sphere or
        // a capsule is at most its outline.
        side: d.side.map_or([0; 4], |side| {
            [u32::from(side.code()), pack_rgba(side.color()), 1, 0]
        }),
    })
}

fn clip(b: [i32; 4], w: i32, h: i32) -> Option<[i32; 4]> {
    let c = [b[0].max(0), b[1].max(0), b[2].min(w), b[3].min(h)];
    (c[0] < c[2] && c[1] < c[3]).then_some(c)
}
