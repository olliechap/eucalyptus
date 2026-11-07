//! Passes over a drawn frame: long hard shadows from one sun, depth-edge outlines and rims, and
//! a cheap ambient occlusion from depth differences.

use euc_math::{det, Vec2};
use euc_reflect::settings::SettingValue;

use crate::frame::{Draw, IsoFrame, Rgba8};
use crate::projection::IsoProjection;
use crate::shade::{IsoShading, Sun};

/// `iso.edge_outlines`: darkens silhouettes and lightens rims where depth jumps between
/// neighbouring pixels.
pub const EDGE_OUTLINES: &str = "iso.edge_outlines";

/// The largest side, in pixels, of the frame the sun's view is drawn into.
pub const MAX_SHADOW_SIDE: u32 = 2048;

/// How [`IsoFrame::edges`] marks depth jumps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeStyle {
    /// Silhouettes: a pixel with a farther (or empty) neighbour beside or below it.
    pub outline: Rgba8,
    /// Rims: a pixel whose farther neighbour is above it, the top edge the light catches.
    pub rim: Rgba8,
    /// The depth jump, in metres, that counts as an edge.
    pub threshold: f32,
}

impl Default for EdgeStyle {
    fn default() -> Self {
        Self {
            outline: [24, 20, 32, 255],
            rim: [236, 228, 200, 255],
            threshold: 0.3,
        }
    }
}

impl IsoShading {
    /// Applies one of this module's settings ([`crate::DITHER`], [`EDGE_OUTLINES`]). True when
    /// the key is one of them and the value fits.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        let field = match key {
            crate::DITHER => &mut self.dither,
            EDGE_OUTLINES => &mut self.edge_outlines,
            _ => return false,
        };
        value.as_bool().is_some_and(|v| {
            *field = v;
            true
        })
    }
}

/// The orthographic view from the sun, framing `points` (world positions) at `pixels_per_metre`:
/// its "camera" looks along the sunlight, so what it sees nearest is lit. `None` for a sun at or
/// below the horizon.
pub fn sun_projection(
    sun: &Sun,
    pixels_per_metre: f32,
    points: impl Iterator<Item = euc_math::Vec3>,
) -> Option<(IsoProjection, u32, u32)> {
    let d = sun.direction.normalize_or_zero();
    if d.z <= 0.02 {
        return None;
    }
    let flat = Vec2::new(d.x, d.y);
    // `toward_camera` is (sin yaw cos pitch, cos yaw cos pitch, sin pitch).
    let yaw = if flat.length() > 1e-6 {
        det::atan2(d.x, d.y)
    } else {
        0.0
    };
    let pitch = det::atan2(d.z, flat.length());
    let mut proj = IsoProjection {
        yaw,
        pitch,
        pixels_per_metre,
        origin: Vec2::ZERO,
    };
    let basis = proj.basis();
    let (mut lo, mut hi) = (Vec2::new(f32::MAX, f32::MAX), Vec2::new(f32::MIN, f32::MIN));
    for p in points {
        let s = basis.world_to_screen(p);
        lo = lo.min(s);
        hi = hi.max(s);
    }
    if lo.x > hi.x {
        return None;
    }
    // A margin of two pixels, and a cap on the size (coarser texels past it).
    let size = hi - lo + Vec2::new(4.0, 4.0);
    let scale = (MAX_SHADOW_SIDE as f32 / size.x.max(size.y)).min(1.0);
    proj.pixels_per_metre *= scale;
    proj.origin = Vec2::new(2.0 - lo.x * scale, 2.0 - lo.y * scale).map_floor();
    let (w, h) = (
        ((size.x * scale).ceil() as u32).clamp(1, MAX_SHADOW_SIDE),
        ((size.y * scale).ceil() as u32).clamp(1, MAX_SHADOW_SIDE),
    );
    Some((proj, w, h))
}

trait MapFloor {
    fn map_floor(self) -> Self;
}

impl MapFloor for Vec2 {
    fn map_floor(self) -> Self {
        Vec2::new(self.x.floor(), self.y.floor())
    }
}

impl IsoFrame {
    /// Marks every drawn pixel the sun cannot see as shadowed. `casters` are drawn from the
    /// sun's view into a depth frame at this frame's pixels a metre; a pixel is in shadow when
    /// that frame has something nearer the sun than the pixel's world point. Shadows fall on the
    /// ground and on other primitives alike, as long as the sun is low. Call before
    /// [`IsoFrame::shade`].
    pub fn shadows(&mut self, proj: &IsoProjection, sun: &Sun, casters: &[Draw<'_>]) {
        let basis = proj.basis();
        let (w, h) = (self.width(), self.height());
        let points = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .filter_map(|(x, y)| self.world_at(&basis, x, y));
        let Some((sun_proj, sw, sh)) = sun_projection(sun, proj.pixels_per_metre, points) else {
            return;
        };
        let mut view = IsoFrame::new(sw, sh);
        view.draw(&sun_proj, casters);
        let sun_basis = sun_proj.basis();
        // Two sun texels of slack, so a surface does not shadow itself.
        let bias = 2.0 / sun_proj.pixels_per_metre;
        for y in 0..h {
            for x in 0..w {
                let Some(p) = self.world_at(&basis, x, y) else {
                    continue;
                };
                let s = sun_basis.world_to_screen(p);
                let (sx, sy) = (s.x.floor(), s.y.floor());
                if sx < 0.0 || sy < 0.0 {
                    continue;
                }
                let Some(blocker) = view.texel(sx as u32, sy as u32) else {
                    continue;
                };
                let shadowed = !blocker.is_empty() && blocker.depth > sun_basis.depth(p) + bias;
                let i = (y * w + x) as usize;
                self.texels_mut()[i].shadowed = shadowed;
            }
        }
    }

    /// Outlines silhouettes and lights rims where depth jumps by more than `style.threshold`
    /// between neighbouring pixels, when `shading.edge_outlines` is on. Call after
    /// [`IsoFrame::shade`]: it recolours the edge pixels of the nearer surface.
    pub fn edges(&mut self, shading: &IsoShading, style: &EdgeStyle) {
        if !shading.edge_outlines {
            return;
        }
        let (w, h) = (self.width() as i32, self.height() as i32);
        let depth = |f: &IsoFrame, x: i32, y: i32| -> f32 {
            if x < 0 || y < 0 || x >= w || y >= h {
                return f32::NEG_INFINITY;
            }
            f.texels()[(y * w + x) as usize].depth
        };
        let mut marks = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let d = depth(self, x, y);
                if d == f32::NEG_INFINITY {
                    continue;
                }
                let far = |nx: i32, ny: i32| d - depth(self, nx, ny) > style.threshold;
                let colour = if far(x, y - 1) {
                    Some(style.rim)
                } else if far(x - 1, y) || far(x + 1, y) || far(x, y + 1) {
                    Some(style.outline)
                } else {
                    None
                };
                if let Some(c) = colour {
                    marks.push(((y * w + x) as usize, c));
                }
            }
        }
        let texels = self.texels_mut();
        for (i, c) in marks {
            texels[i].color = c;
        }
    }

    /// A cheap ambient occlusion: each drawn pixel looks at the pixels `radius` (in pixels) away
    /// in eight directions and rebuilds their world points; one that rises above this pixel's
    /// surface (along its normal), within `range` metres, occludes it by how steeply it rises
    /// and how near it is.
    /// The ground at a wall's foot and the inside of a corner darken; open ground does not. Sets
    /// each pixel's `occlusion`; call before [`IsoFrame::shade`].
    pub fn ambient_occlusion(&mut self, proj: &IsoProjection, radius: u32, range: f32) {
        let basis = proj.basis();
        let (w, h) = (self.width() as i32, self.height() as i32);
        let r = radius.max(1) as i32;
        let range = if range > 0.0 { range } else { 1.0 };
        let dirs = [
            (r, 0),
            (-r, 0),
            (0, r),
            (0, -r),
            (r, r),
            (-r, r),
            (r, -r),
            (-r, -r),
        ];
        let mut out = vec![0u8; self.texels().len()];
        for y in 0..h {
            for x in 0..w {
                let Some(p) = self.world_at(&basis, x as u32, y as u32) else {
                    continue;
                };
                let n = self.texels()[(y * w + x) as usize].normal();
                let mut sum = 0.0f32;
                for (dx, dy) in dirs {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w || ny >= h {
                        continue;
                    }
                    let Some(q) = self.world_at(&basis, nx as u32, ny as u32) else {
                        continue;
                    };
                    let v = q - p;
                    let dist = v.length();
                    if dist <= 1e-4 || dist > range {
                        continue;
                    }
                    let rise = (n.dot(v) / dist).max(0.0);
                    sum += rise * (1.0 - dist / range);
                }
                // Foreshortened, a wall beside a pixel rises in two or three of the directions.
                out[(y * w + x) as usize] = ((sum / 2.0).min(1.0) * 255.0).round() as u8;
            }
        }
        for (t, o) in self.texels_mut().iter_mut().zip(out) {
            t.occlusion = o;
        }
    }
}
