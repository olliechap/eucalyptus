//! The CPU reference rasteriser: primitives traced analytically per pixel into a colour, depth
//! and coarse normal buffer at canvas size, with a per-pixel depth test.

use euc_kernel::JobSystem;
use euc_math::{det, Vec2, Vec3};
use euc_renderer::{Canvas2d, CanvasTexture};

use crate::projection::{IsoBasis, IsoProjection};

/// Straight-alpha sRGB colour, as the canvas takes it.
pub type Rgba8 = [u8; 4];

/// An RGBA8 image for upright sprites, row by row from the top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IsoImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl IsoImage {
    /// `None` when `rgba` is not `width × height × 4` bytes.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        (rgba.len() == width as usize * height as usize * 4).then_some(Self {
            width,
            height,
            rgba,
        })
    }

    fn texel(&self, x: i32, y: i32) -> Option<Rgba8> {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return None;
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        let t = &self.rgba[i..i + 4];
        Some([t[0], t[1], t[2], t[3]])
    }
}

/// A shape to draw, in world metres (ground `x`, `y`, `z` up). Yaws are radians about `z`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Prim<'a> {
    /// A box standing on nothing in particular: `center` is its middle.
    Box {
        center: Vec3,
        half: Vec3,
        yaw: f32,
    },
    Sphere {
        center: Vec3,
        radius: f32,
    },
    /// A segment from `a` to `b` swept by `radius`.
    Capsule {
        a: Vec3,
        b: Vec3,
        radius: f32,
    },
    /// An upright cylinder from `base` (the centre of its bottom) up by `height`.
    Cylinder {
        base: Vec3,
        radius: f32,
        height: f32,
    },
    /// A gabled prism: `base` is the centre of its bottom, `half.x` runs along the ridge and
    /// `half.y` across it, and the ridge is `height` above the base.
    Roof {
        base: Vec3,
        half: Vec2,
        height: f32,
        yaw: f32,
    },
    /// An upright sprite standing at `feet`, facing the camera: `anchor` is the texel drawn at
    /// the feet' pixel. Texels with alpha under 128 are holes. Depth rises up the sprite as if
    /// it were a vertical card, so a sprite behind a wall is hidden by it row by row.
    Sprite {
        feet: Vec3,
        image: &'a IsoImage,
        anchor: [i32; 2],
    },
}

/// What a primitive's pixels are painted with. Sprites always use their own texels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    /// One colour, unshaded.
    Flat(Rgba8),
    /// A [`Ramp`](crate::Ramp) of a [`Palette`](crate::Palette), by index: the pixel keeps its
    /// normal and [`IsoFrame::shade`] picks the ramp step from the light.
    Ramp(u16),
}

impl Paint {
    /// The paint code a texel keeps.
    pub fn code(self) -> u16 {
        match self {
            Paint::Flat(_) => Texel::FLAT_PAINT,
            Paint::Ramp(id) => Texel::RAMP_PAINT.saturating_add(id),
        }
    }

    /// The colour written when drawn: the flat colour, or opaque black until shaded.
    pub fn color(self) -> Rgba8 {
        match self {
            Paint::Flat(c) => c,
            Paint::Ramp(_) => [0, 0, 0, 255],
        }
    }
}

/// One primitive and its paint, in draw order: of two surfaces at the same depth, the earlier
/// wins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Draw<'a> {
    pub prim: Prim<'a>,
    pub paint: Paint,
}

/// One pixel of an [`IsoFrame`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Texel {
    pub color: Rgba8,
    /// Depth along the view, larger nearer; `f32::NEG_INFINITY` where nothing was drawn.
    pub depth: f32,
    /// The surface normal, each axis scaled to ±127.
    pub normal: [i8; 3],
    /// What painted the pixel: [`Texel::EMPTY_PAINT`], [`Texel::FLAT_PAINT`] (colour final),
    /// or [`Texel::RAMP_PAINT`] plus a ramp's index (coloured by [`IsoFrame::shade`]).
    pub paint: u16,
    /// Where the sun is blocked: [`IsoFrame::shade`] gives it the ambient light. ISO-04's shadow pass sets it.
    pub shadowed: bool,
    /// Ambient occlusion, 0 (open) to 255 (fully occluded), from
    /// [`IsoFrame::ambient_occlusion`]; [`IsoFrame::shade`] dims the light by it.
    pub occlusion: u8,
}

impl Texel {
    pub const EMPTY_PAINT: u16 = 0;
    pub const FLAT_PAINT: u16 = 1;
    pub const RAMP_PAINT: u16 = 2;
    pub const EMPTY: Texel = Texel {
        color: [0; 4],
        depth: f32::NEG_INFINITY,
        normal: [0; 3],
        paint: Texel::EMPTY_PAINT,
        shadowed: false,
        occlusion: 0,
    };

    pub fn is_empty(&self) -> bool {
        self.paint == Self::EMPTY_PAINT
    }

    /// The ramp that paints this pixel, if one does.
    pub fn ramp(&self) -> Option<u16> {
        self.paint.checked_sub(Self::RAMP_PAINT)
    }

    pub fn normal(&self) -> Vec3 {
        let [x, y, z] = self.normal;
        Vec3::new(x as f32, y as f32, z as f32) * (1.0 / 127.0)
    }
}

/// Rows a job draws at a time.
pub const BAND_ROWS: usize = 8;

/// A canvas-sized colour, depth and coarse normal buffer that primitives draw into.
pub struct IsoFrame {
    width: u32,
    height: u32,
    texels: Vec<Texel>,
    rgba: Vec<u8>,
}

impl IsoFrame {
    pub fn new(width: u32, height: u32) -> Self {
        let n = width as usize * height as usize;
        Self {
            width,
            height,
            texels: vec![Texel::EMPTY; n],
            rgba: vec![0; n * 4],
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn texels(&self) -> &[Texel] {
        &self.texels
    }

    pub fn texels_mut(&mut self) -> &mut [Texel] {
        &mut self.texels
    }

    pub fn texel(&self, x: u32, y: u32) -> Option<&Texel> {
        (x < self.width && y < self.height)
            .then(|| &self.texels[y as usize * self.width as usize + x as usize])
    }

    /// The world point a drawn pixel shows (its centre at its depth), or `None` where nothing
    /// was drawn.
    pub fn world_at(&self, basis: &IsoBasis, x: u32, y: u32) -> Option<Vec3> {
        let t = self.texel(x, y)?;
        if t.is_empty() {
            return None;
        }
        let g = basis.screen_to_plane(Vec2::new(x as f32 + 0.5, y as f32 + 0.5), 0.0);
        let g = Vec3::new(g.x, g.y, 0.0);
        Some(g + basis.toward_camera() * (t.depth - basis.depth(g)))
    }

    /// Empties every pixel.
    pub fn clear(&mut self) {
        self.texels.fill(Texel::EMPTY);
    }

    /// Draws `draws` in order on this thread.
    pub fn draw(&mut self, proj: &IsoProjection, draws: &[Draw<'_>]) {
        let (basis, preps) = prepare(proj, draws, self.width, self.height);
        raster_band(&mut self.texels, 0, self.width as usize, &basis, &preps);
    }

    /// Draws `draws` with the frame's rows split into bands of [`BAND_ROWS`] over `jobs`. Every
    /// band draws the primitives in order, so the result is the same in every kernel mode.
    pub fn draw_parallel(&mut self, jobs: &JobSystem, proj: &IsoProjection, draws: &[Draw<'_>]) {
        let (basis, preps) = prepare(proj, draws, self.width, self.height);
        let width = self.width as usize;
        if width == 0 {
            return;
        }
        let (basis, preps) = (&basis, &preps);
        jobs.parallel_chunks_mut(&mut self.texels, width * BAND_ROWS, |offset, band| {
            raster_band(band, offset / width, width, basis, preps);
        });
    }

    /// The pixels as RGBA8 rows (transparent where nothing was drawn), in a buffer the frame
    /// keeps, so a frame allocates nothing after the first.
    pub fn rgba(&mut self) -> &[u8] {
        for (out, t) in self
            .rgba
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(&self.texels)
        {
            *out = t.color;
        }
        &self.rgba
    }

    /// Writes the pixels into a streaming canvas texture of the frame's size (REND-27).
    pub fn upload(&mut self, canvas: &Canvas2d, texture: CanvasTexture) -> Result<(), String> {
        if canvas.texture_size(texture) != Some((self.width, self.height)) {
            return Err(format!(
                "canvas texture {} is not {}x{}",
                texture.0, self.width, self.height
            ));
        }
        let rgba = self.rgba();
        canvas.write_texture(texture, rgba)
    }
}

pub(crate) enum Shape<'a> {
    /// A convex polyhedron: `n · p <= d` inside every plane.
    Planes {
        planes: [(Vec3, f32); 6],
        count: usize,
    },
    Sphere {
        center: Vec3,
        radius: f32,
    },
    Capsule {
        a: Vec3,
        b: Vec3,
        radius: f32,
    },
    Cylinder {
        base: Vec3,
        radius: f32,
        height: f32,
    },
    Sprite {
        image: &'a IsoImage,
        at: [i32; 2],
        feet_row: i32,
        feet_depth: f32,
        rise: f32,
        normal: Vec3,
    },
}

pub(crate) struct Prep<'a> {
    /// x0, y0, x1, y1 in pixels, the ends exclusive, clipped to the frame.
    pub(crate) bbox: [i32; 4],
    /// A depth above the primitive, where each pixel's ray starts.
    pub(crate) top: f32,
    pub(crate) shape: Shape<'a>,
    pub(crate) paint: Paint,
}

fn prepare<'a>(
    proj: &IsoProjection,
    draws: &[Draw<'a>],
    width: u32,
    height: u32,
) -> (IsoBasis, Vec<Prep<'a>>) {
    let basis = proj.basis();
    let mut preps = Vec::with_capacity(draws.len());
    for d in draws {
        if let Some(p) = prepare_one(&basis, d, [0, 0, width as i32, height as i32]) {
            preps.push(p);
        }
    }
    (basis, preps)
}

fn yawed(yaw: f32) -> (Vec3, Vec3) {
    let (c, s) = (det::cos(yaw), det::sin(yaw));
    (Vec3::new(c, s, 0.0), Vec3::new(-s, c, 0.0))
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

pub(crate) fn prepare_one<'a>(
    basis: &IsoBasis,
    d: &Draw<'a>,
    bounds: [i32; 4],
) -> Option<Prep<'a>> {
    let ppm = basis.pixels_per_metre;
    let (shape, center, radius) = match d.prim {
        Prim::Box { center, half, yaw } => {
            let half = Vec3::new(half.x.abs(), half.y.abs(), half.z.abs());
            let (ax, ay) = yawed(yaw);
            let az = Vec3::new(0.0, 0.0, 1.0);
            let mut planes = [(Vec3::ZERO, 0.0); 6];
            for (i, (axis, e)) in [(ax, half.x), (ay, half.y), (az, half.z)]
                .into_iter()
                .enumerate()
            {
                let c = axis.dot(center);
                planes[2 * i] = (axis, c + e);
                planes[2 * i + 1] = (axis * -1.0, -(c - e));
            }
            (Shape::Planes { planes, count: 6 }, center, half.length())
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
            let mut planes = [(Vec3::ZERO, 0.0); 6];
            let cx = ax.dot(base);
            planes[0] = (ax, cx + hx);
            planes[1] = (ax * -1.0, -(cx - hx));
            planes[2] = (az * -1.0, -base.z);
            // |y| / hy + (z - base) / h <= 1, for each side of the ridge.
            for (i, side) in [1.0f32, -1.0].into_iter().enumerate() {
                let n = (ay * (side / hy) + az * (1.0 / rh)).normalize_or_zero();
                let k = (ay * (side / hy) + az * (1.0 / rh)).length();
                let dist = (1.0 + side * ay.dot(base) / hy + base.z / rh) / k;
                planes[3 + i] = (n, dist);
            }
            let center = base + az * (rh * 0.5);
            let radius = Vec3::new(hx, hy, rh * 0.5).length();
            (Shape::Planes { planes, count: 5 }, center, radius)
        }
        Prim::Sphere { center, radius } => {
            let radius = radius.abs();
            (Shape::Sphere { center, radius }, center, radius)
        }
        Prim::Capsule { a, b, radius } => {
            let radius = radius.abs();
            let center = (a + b) * 0.5;
            let r = (b - a).length() * 0.5 + radius;
            (Shape::Capsule { a, b, radius }, center, r)
        }
        Prim::Cylinder {
            base,
            radius,
            height,
        } => {
            let (radius, height) = (radius.abs(), height.abs());
            let center = base + Vec3::new(0.0, 0.0, height * 0.5);
            let r = Vec2::new(radius, height * 0.5).length();
            (
                Shape::Cylinder {
                    base,
                    radius,
                    height,
                },
                center,
                r,
            )
        }
        Prim::Sprite {
            feet,
            image,
            anchor,
        } => {
            if !finite(feet) {
                return None;
            }
            let s = basis.world_to_screen(feet);
            let at = [
                s.x.floor() as i32 - anchor[0],
                s.y.floor() as i32 - anchor[1],
            ];
            let bbox = clip(
                [
                    at[0],
                    at[1],
                    at[0] + image.width as i32,
                    at[1] + image.height as i32,
                ],
                bounds,
            )?;
            let feet_depth = basis.depth(feet);
            // A vertical card: a pixel up the screen is 1 / (ppm cos pitch) metres up and
            // sin / (ppm cos) nearer. Seen from straight above it lies flat.
            let rise = if basis.cos_pitch > 0.01 {
                basis.sin_pitch / (ppm * basis.cos_pitch)
            } else {
                0.0
            };
            let toward = basis.toward_camera();
            let flat = Vec3::new(toward.x, toward.y, 0.0);
            let normal = if flat.length() > 1e-3 {
                flat.normalize_or_zero()
            } else {
                Vec3::new(0.0, 0.0, 1.0)
            };
            let feet_row = s.y.floor() as i32;
            return Some(Prep {
                bbox,
                top: feet_depth + rise * (feet_row - bbox[1]).max(0) as f32,
                shape: Shape::Sprite {
                    image,
                    at,
                    feet_row,
                    feet_depth,
                    rise,
                    normal,
                },
                paint: d.paint,
            });
        }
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
        bounds,
    )?;
    Some(Prep {
        bbox,
        top: basis.depth(center) + radius + 0.01,
        shape,
        paint: d.paint,
    })
}

/// The pixels `prim` may cover at `basis`, as x0, y0, x1, y1 with the ends exclusive, or `None`
/// for a primitive that draws nothing.
pub(crate) fn screen_bounds(basis: &IsoBasis, prim: &Prim<'_>) -> Option<[i32; 4]> {
    let d = Draw {
        prim: *prim,
        paint: Paint::Flat([0; 4]),
    };
    let wide = 1 << 28;
    prepare_one(basis, &d, [-wide, -wide, wide, wide]).map(|p| p.bbox)
}

fn clip(b: [i32; 4], bounds: [i32; 4]) -> Option<[i32; 4]> {
    let c = [
        b[0].max(bounds[0]),
        b[1].max(bounds[1]),
        b[2].min(bounds[2]),
        b[3].min(bounds[3]),
    ];
    (c[0] < c[2] && c[1] < c[3]).then_some(c)
}

fn raster_band(texels: &mut [Texel], y0: usize, width: usize, basis: &IsoBasis, preps: &[Prep]) {
    if width == 0 {
        return;
    }
    let rows = texels.len() / width;
    let (band_lo, band_hi) = (y0 as i32, (y0 + rows) as i32);
    let toward = basis.toward_camera();
    let down = toward * -1.0;
    for prep in preps {
        let [x0, by0, x1, by1] = prep.bbox;
        let (ya, yb) = (by0.max(band_lo), by1.min(band_hi));
        for y in ya..yb {
            let row = (y - band_lo) as usize * width;
            for x in x0..x1 {
                let Some((depth, normal, color, paint)) = hit(prep, basis, toward, down, x, y)
                else {
                    continue;
                };
                let t = &mut texels[row + x as usize];
                if depth > t.depth {
                    *t = Texel {
                        color,
                        depth,
                        normal: pack_normal(normal),
                        paint,
                        shadowed: false,
                        occlusion: 0,
                    };
                }
            }
        }
    }
}

fn pack_normal(n: Vec3) -> [i8; 3] {
    let q = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
    [q(n.x), q(n.y), q(n.z)]
}

/// The nearest surface of `prep` under pixel (`x`, `y`): its depth, normal and colour.
fn hit(
    prep: &Prep,
    basis: &IsoBasis,
    toward: Vec3,
    down: Vec3,
    x: i32,
    y: i32,
) -> Option<(f32, Vec3, Rgba8, u16)> {
    let color = prep.paint.color();
    if let Shape::Sprite {
        image,
        at,
        feet_row,
        feet_depth,
        rise,
        normal,
    } = prep.shape
    {
        let texel = image.texel(x - at[0], y - at[1])?;
        if texel[3] < 128 {
            return None;
        }
        let up = (feet_row - y).max(0) as f32;
        return Some((
            feet_depth + rise * up,
            normal,
            [texel[0], texel[1], texel[2], 255],
            Texel::FLAT_PAINT,
        ));
    }
    // The ray from above the primitive down the view through the pixel's centre.
    let ground = basis.screen_to_plane(Vec2::new(x as f32 + 0.5, y as f32 + 0.5), 0.0);
    let g = Vec3::new(ground.x, ground.y, 0.0);
    let start = prep.top - basis.depth(g);
    let o = g + toward * start;
    let (s, n) = match prep.shape {
        Shape::Planes { planes, count } => planes_hit(&planes[..count], o, down)?,
        Shape::Sphere { center, radius } => {
            let s = sphere_hit(center, radius, o, down)?;
            (s, ((o + down * s) - center) * (1.0 / radius))
        }
        Shape::Capsule { a, b, radius } => capsule_hit(a, b, radius, o, down)?,
        Shape::Cylinder {
            base,
            radius,
            height,
        } => cylinder_hit(base, radius, height, o, down)?,
        Shape::Sprite { .. } => return None,
    };
    Some((
        prep.top - s,
        n.normalize_or_zero(),
        color,
        prep.paint.code(),
    ))
}

fn planes_hit(planes: &[(Vec3, f32)], o: Vec3, u: Vec3) -> Option<(f32, Vec3)> {
    let (mut enter, mut exit) = (0.0f32, f32::INFINITY);
    let mut normal = Vec3::ZERO;
    for &(n, d) in planes {
        let denom = n.dot(u);
        let dist = d - n.dot(o);
        if denom.abs() < 1e-7 {
            if dist < 0.0 {
                return None;
            }
            continue;
        }
        let t = dist / denom;
        if denom < 0.0 {
            if t > enter {
                enter = t;
                normal = n;
            }
        } else if t < exit {
            exit = t;
        }
    }
    (enter <= exit && normal != Vec3::ZERO).then_some((enter, normal))
}

fn sphere_hit(c: Vec3, r: f32, o: Vec3, u: Vec3) -> Option<f32> {
    let oc = o - c;
    let b = oc.dot(u);
    let k = oc.dot(oc) - r * r;
    let h = b * b - k;
    if h < 0.0 {
        return None;
    }
    let s = -b - h.sqrt();
    (s >= 0.0).then_some(s)
}

fn capsule_hit(a: Vec3, b: Vec3, r: f32, o: Vec3, u: Vec3) -> Option<(f32, Vec3)> {
    let ba = b - a;
    let oa = o - a;
    let baba = ba.dot(ba);
    let mut best: Option<f32> = None;
    let mut keep = |s: f32| {
        if s >= 0.0 && best.is_none_or(|b| s < b) {
            best = Some(s);
        }
    };
    if baba > 1e-12 {
        let bard = ba.dot(u);
        let baoa = ba.dot(oa);
        let rdoa = u.dot(oa);
        let oaoa = oa.dot(oa);
        let qa = baba - bard * bard;
        let qb = baba * rdoa - baoa * bard;
        let qc = baba * oaoa - baoa * baoa - r * r * baba;
        let h = qb * qb - qa * qc;
        if qa > 1e-9 * baba && h >= 0.0 {
            let s = (-qb - h.sqrt()) / qa;
            let y = baoa + s * bard;
            if y > 0.0 && y < baba {
                keep(s);
            }
        }
    }
    for c in [a, b] {
        if let Some(s) = sphere_hit(c, r, o, u) {
            keep(s);
        }
    }
    let s = best?;
    let p = o + u * s;
    let t = if baba > 1e-12 {
        ((p - a).dot(ba) / baba).clamp(0.0, 1.0)
    } else {
        0.0
    };
    Some((s, p - (a + ba * t)))
}

fn cylinder_hit(base: Vec3, r: f32, h: f32, o: Vec3, u: Vec3) -> Option<(f32, Vec3)> {
    let (ox, oy) = (o.x - base.x, o.y - base.y);
    let a = u.x * u.x + u.y * u.y;
    let (s0, s1) = if a > 1e-9 {
        let b = ox * u.x + oy * u.y;
        let c = ox * ox + oy * oy - r * r;
        let disc = b * b - a * c;
        if disc < 0.0 {
            return None;
        }
        let q = disc.sqrt();
        ((-b - q) / a, (-b + q) / a)
    } else if ox * ox + oy * oy > r * r {
        return None;
    } else {
        (f32::NEG_INFINITY, f32::INFINITY)
    };
    let (z0, z1) = if u.z.abs() > 1e-9 {
        let lo = (base.z - o.z) / u.z;
        let hi = (base.z + h - o.z) / u.z;
        (lo.min(hi), lo.max(hi))
    } else if o.z < base.z || o.z > base.z + h {
        return None;
    } else {
        (f32::NEG_INFINITY, f32::INFINITY)
    };
    let enter = s0.max(z0);
    let exit = s1.min(z1);
    if enter > exit || enter < 0.0 {
        return None;
    }
    let p = o + u * enter;
    let n = if s0 >= z0 {
        Vec3::new(p.x - base.x, p.y - base.y, 0.0)
    } else {
        Vec3::new(0.0, 0.0, -u.z.signum())
    };
    Some((enter, n))
}
