//! The ground pass (ISO-10): a plane under everything, coloured per pixel by the game, with
//! animated ground (water) recoloured each frame without tracing it again.

use euc_math::{Vec2, Vec3};

use crate::frame::{insert, world_point, IsoFrame, IsoImage, Paint, Rgba8, Texel};
use crate::projection::IsoProjection;

/// One ground pixel the game colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundSample {
    /// The ground point under the pixel's centre, metres.
    pub world: Vec2,
    /// The pixel in world-fixed screen pixels (the canvas pixel less the projection's floored
    /// origin), the same for a live frame and a baked chunk, so patterns stay fixed to the
    /// world as the camera scrolls.
    pub pixel: [i32; 2],
}

/// What a ground pixel is painted with, and whether it is animated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroundPaint {
    pub paint: Paint,
    /// Animated ground (water) is flagged [`Texel::ANIMATED`], so
    /// [`IsoFrame::repaint_animated`] recolours it each frame, baked or not.
    pub animated: bool,
}

impl GroundPaint {
    /// Ground that keeps its paint.
    pub const fn still(paint: Paint) -> Self {
        Self {
            paint,
            animated: false,
        }
    }

    /// Ground recoloured each frame.
    pub const fn animated(paint: Paint) -> Self {
        Self {
            paint,
            animated: true,
        }
    }
}

/// A world-space image laid on the ground: texel (0, 0) covers the square from `origin`
/// `metres_per_texel` along `x` and `y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundImage<'a> {
    pub image: &'a IsoImage,
    pub origin: Vec2,
    pub metres_per_texel: f32,
    /// Repeats the image across the plane; off, points outside it give `None`.
    pub wrap: bool,
}

impl GroundImage<'_> {
    /// The image's colour at ground point `world`, nearest texel.
    pub fn sample(&self, world: Vec2) -> Option<Rgba8> {
        let (w, h) = (self.image.width as i64, self.image.height as i64);
        if w == 0 || h == 0 || self.metres_per_texel.is_nan() || self.metres_per_texel <= 0.0 {
            return None;
        }
        let local = (world - self.origin) * (1.0 / self.metres_per_texel);
        if !local.x.is_finite() || !local.y.is_finite() {
            return None;
        }
        let (mut x, mut y) = (local.x.floor() as i64, local.y.floor() as i64);
        if self.wrap {
            x = x.rem_euclid(w);
            y = y.rem_euclid(h);
        } else if x < 0 || y < 0 || x >= w || y >= h {
            return None;
        }
        let i = (y as usize * w as usize + x as usize) * 4;
        let t = &self.image.rgba[i..i + 4];
        Some([t[0], t[1], t[2], t[3]])
    }
}

fn floored(proj: &IsoProjection) -> [i32; 2] {
    [proj.origin.x.floor() as i32, proj.origin.y.floor() as i32]
}

impl IsoFrame {
    /// Fills the ground plane at `height` metres under every pixel where it is nearer than what
    /// is drawn, asking `color` for each pixel's paint (`None` leaves the pixel). Ground texels
    /// face straight up, so ramp paints shade like any surface, and are flagged
    /// [`Texel::GROUND`]. Draw it first, as the floor under everything: primitives drawn after it
    /// depth-test against it. A frame with a ground layer ([`IsoFrame::with_ground_layer`]) also
    /// keeps each ground texel there.
    pub fn draw_ground(
        &mut self,
        proj: &IsoProjection,
        height: f32,
        mut color: impl FnMut(GroundSample) -> Option<GroundPaint>,
    ) {
        let basis = proj.basis();
        let origin = floored(proj);
        let w = self.width();
        if w == 0 {
            return;
        }
        let (top, mut under, mut ground) = self.all_layers_mut();
        for (i, t) in top.iter_mut().enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            let g = basis.screen_to_plane(Vec2::new(x as f32 + 0.5, y as f32 + 0.5), height);
            if !g.x.is_finite() || !g.y.is_finite() {
                continue;
            }
            let depth = basis.depth(Vec3::new(g.x, g.y, height));
            let ground_nearer = ground.as_deref().is_some_and(|gl| depth > gl[i].depth);
            if under.is_none() && depth <= t.depth && !ground_nearer {
                continue;
            }
            let sample = GroundSample {
                world: g,
                pixel: [x as i32 - origin[0], y as i32 - origin[1]],
            };
            let Some(gp) = color(sample) else { continue };
            let new = Texel {
                color: gp.paint.color(),
                depth,
                normal: [0, 0, 127],
                paint: gp.paint.code(),
                flags: Texel::GROUND | if gp.animated { Texel::ANIMATED } else { 0 },
                ..Texel::EMPTY
            };
            if let Some(gl) = ground.as_deref_mut().filter(|_| ground_nearer) {
                gl[i] = new;
            }
            if under.is_some() || depth > t.depth {
                insert(t, under.as_deref_mut().map(|u| &mut u[i]), new);
            }
        }
    }

    /// Recolours every texel flagged [`Texel::ANIMATED`], in every layer, from `color` at its
    /// ground point: water that moves, without tracing the ground again. Depth and normal stay.
    /// Call each frame after drawing (or composing) and before the shading passes. Returns the
    /// texels recoloured.
    pub fn repaint_animated(
        &mut self,
        proj: &IsoProjection,
        mut color: impl FnMut(GroundSample) -> Option<Paint>,
    ) -> u32 {
        let basis = proj.basis();
        let origin = floored(proj);
        let w = self.width();
        if w == 0 {
            return 0;
        }
        let mut count = 0;
        let (top, under, ground) = self.all_layers_mut();
        let mut layer = |texels: &mut [Texel]| {
            for (i, t) in texels.iter_mut().enumerate() {
                if t.flags & Texel::ANIMATED == 0 || t.is_empty() {
                    continue;
                }
                let (x, y) = (i as u32 % w, i as u32 / w);
                let p = world_point(&basis, x, y, t.depth);
                let sample = GroundSample {
                    world: Vec2::new(p.x, p.y),
                    pixel: [x as i32 - origin[0], y as i32 - origin[1]],
                };
                if let Some(paint) = color(sample) {
                    t.color = paint.color();
                    t.paint = paint.code();
                    count += 1;
                }
            }
        };
        layer(top);
        if let Some(u) = under {
            layer(u);
        }
        if let Some(g) = ground {
            layer(g);
        }
        count
    }
}
