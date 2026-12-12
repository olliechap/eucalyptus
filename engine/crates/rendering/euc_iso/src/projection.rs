//! The fixed orthographic projection and the camera that moves it in whole pixels.

use euc_math::{det, Vec2, Vec3};

/// What [`IsoCamera::clamp_to_ground_with`] keeps on the map (ISO-44).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClampMode {
    /// The view's four corners, put on the ground, stay within the map grown by `overscan_m`
    /// metres on every side (0: never past the edge). An overscan that is not positive and
    /// finite counts as 0.
    Corners { overscan_m: f32 },
    /// Only the ground point under the view's centre stays on the map, so the view follows to
    /// the edge and half a view past it, however small the map.
    Centre,
}

/// A fixed orthographic view of the world: ground plane `x`, `y` (x right and y down when `yaw`
/// is 0, as in the top-down crates), `z` up, in metres.
///
/// `yaw` turns the ground about `z` (radians, from +x toward +y). `pitch` is the camera's
/// elevation above the ground plane (radians): `π/2` looks straight down, `π/6` is the classic
/// 2:1 dimetric view. Screen pixels are canvas pixels, x right and y down, with `origin` the
/// pixel where the world origin lands.
///
/// The trigonometry goes through [`euc_math::det`], so in strict mode every result is the same
/// bits on every platform and picking can feed simulation (an aim point).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IsoProjection {
    pub yaw: f32,
    pub pitch: f32,
    pub pixels_per_metre: f32,
    pub origin: Vec2,
}

/// The projection's sines and cosines, computed once for many points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IsoBasis {
    pub cos_yaw: f32,
    pub sin_yaw: f32,
    pub cos_pitch: f32,
    pub sin_pitch: f32,
    pub pixels_per_metre: f32,
    pub origin: Vec2,
}

/// The lowest pitch `screen_to_plane` accepts: below it the ground plane is nearly edge on and a
/// pixel covers an unbounded stretch of ground.
pub const MIN_PITCH: f32 = 0.01;

impl IsoProjection {
    /// The classic 2:1 dimetric pixel-art view: the ground turned 45° and seen from 30° above,
    /// so a ground tile's diamond is twice as wide as it is tall.
    pub fn dimetric_2to1(pixels_per_metre: f32) -> Self {
        Self {
            yaw: std::f32::consts::FRAC_PI_4,
            pitch: std::f32::consts::FRAC_PI_6,
            pixels_per_metre,
            origin: Vec2::ZERO,
        }
    }

    /// A straight-down view with x right and y down, matching the top-down crates.
    pub fn top_down(pixels_per_metre: f32) -> Self {
        Self {
            yaw: 0.0,
            pitch: std::f32::consts::FRAC_PI_2,
            pixels_per_metre,
            origin: Vec2::ZERO,
        }
    }

    pub fn basis(&self) -> IsoBasis {
        IsoBasis {
            cos_yaw: det::cos(self.yaw),
            sin_yaw: det::sin(self.yaw),
            cos_pitch: det::cos(self.pitch),
            sin_pitch: det::sin(self.pitch),
            pixels_per_metre: self.pixels_per_metre,
            origin: self.origin,
        }
    }

    /// The canvas pixel `p` lands on (not rounded).
    pub fn world_to_screen(&self, p: Vec3) -> Vec2 {
        self.basis().world_to_screen(p)
    }

    /// How near `p` is to the camera, in metres along the view: larger is nearer.
    pub fn depth(&self, p: Vec3) -> f32 {
        self.basis().depth(p)
    }

    /// The ground-plane point (`x`, `y`) whose point at `height` lands on `pixel`: picking at a
    /// gun's muzzle height, not only on the ground. The pitch is clamped to at least
    /// [`MIN_PITCH`].
    pub fn screen_to_plane(&self, pixel: Vec2, height: f32) -> Vec2 {
        self.basis().screen_to_plane(pixel, height)
    }
}

impl IsoBasis {
    /// The ground turned by the yaw: `x` is screen right, `y` points toward the viewer.
    #[inline]
    pub fn turn(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.cos_yaw * x - self.sin_yaw * y,
            self.sin_yaw * x + self.cos_yaw * y,
        )
    }

    /// The inverse of [`turn`](Self::turn).
    #[inline]
    pub fn unturn(&self, u: f32, v: f32) -> (f32, f32) {
        (
            self.cos_yaw * u + self.sin_yaw * v,
            -self.sin_yaw * u + self.cos_yaw * v,
        )
    }

    /// Screen position in metres before scaling and the origin: right and down.
    #[inline]
    pub fn view_xy(&self, p: Vec3) -> (f32, f32) {
        let (u, v) = self.turn(p.x, p.y);
        (u, v * self.sin_pitch - p.z * self.cos_pitch)
    }

    #[inline]
    pub fn world_to_screen(&self, p: Vec3) -> Vec2 {
        let (sx, sy) = self.view_xy(p);
        Vec2::new(
            self.origin.x + sx * self.pixels_per_metre,
            self.origin.y + sy * self.pixels_per_metre,
        )
    }

    #[inline]
    pub fn depth(&self, p: Vec3) -> f32 {
        let (_, v) = self.turn(p.x, p.y);
        v * self.cos_pitch + p.z * self.sin_pitch
    }

    /// The world direction from the scene toward the camera (unit length).
    pub fn toward_camera(&self) -> Vec3 {
        let (x, y) = self.unturn(0.0, self.cos_pitch);
        Vec3::new(x, y, self.sin_pitch)
    }

    pub fn screen_to_plane(&self, pixel: Vec2, height: f32) -> Vec2 {
        let ppm = self.pixels_per_metre;
        let sx = (pixel.x - self.origin.x) / ppm;
        let sy = (pixel.y - self.origin.y) / ppm;
        let sin_pitch = if self.sin_pitch.abs() < MIN_PITCH {
            MIN_PITCH.copysign(self.sin_pitch)
        } else {
            self.sin_pitch
        };
        let v = (sy + height * self.cos_pitch) / sin_pitch;
        let (x, y) = self.unturn(sx, v);
        Vec2::new(x, y)
    }
}

/// An [`IsoProjection`] that follows a target in screen pixels.
///
/// The follow itself is `euc_gameplay_topdown::FollowCamera2d`, which works in any unit; this
/// crate sits a layer below gameplay, so the game owns the follow camera and drives it in
/// pixels: `follow.update(cam.target_px(pos), dt)` then `cam.look_at_px(follow.center)`.
/// The origin snaps to whole pixels so dither patterns stay fixed to the world as it scrolls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IsoCamera {
    /// The projection with the world origin at the canvas origin; `origin` is ignored.
    pub projection: IsoProjection,
    /// The canvas size in pixels.
    pub view: Vec2,
    /// The screen pixel (in the unshifted projection) at the view's centre.
    pub center_px: Vec2,
}

impl IsoCamera {
    pub fn new(projection: IsoProjection, view: Vec2) -> Self {
        Self {
            projection: IsoProjection {
                origin: Vec2::ZERO,
                ..projection
            },
            view,
            center_px: Vec2::ZERO,
        }
    }

    /// The target's position in unshifted screen pixels, for the follow camera.
    pub fn target_px(&self, p: Vec3) -> Vec2 {
        IsoProjection {
            origin: Vec2::ZERO,
            ..self.projection
        }
        .world_to_screen(p)
    }

    /// Centres the view on `center` (unshifted screen pixels).
    pub fn look_at_px(&mut self, center: Vec2) {
        self.center_px = center;
    }

    /// The projection to draw and pick with: its origin puts `center_px` at the view's centre,
    /// floored to a whole pixel.
    pub fn view_projection(&self) -> IsoProjection {
        let half = self.view * 0.5;
        IsoProjection {
            origin: Vec2::new(
                (half.x - self.center_px.x).floor(),
                (half.y - self.center_px.y).floor(),
            ),
            ..self.projection
        }
    }

    /// Frames a fixed diorama (ISO-39): picks the whole pixels a metre at which the box `lo` to
    /// `hi` (a room with its walls, in metres) fills at most `fill` of the view on each axis
    /// (0.6 leaves a margin of paper), at least 1, and centres the view on the box. Returns the
    /// share of the view's area the box's projected bounds then cover, to check against a
    /// style's range. A `fill` that is not in (0, 1] counts as 1.
    pub fn fit_box(&mut self, lo: Vec3, hi: Vec3, fill: f32) -> f32 {
        let fill = if fill > 0.0 && fill <= 1.0 { fill } else { 1.0 };
        let unit = IsoProjection {
            origin: Vec2::ZERO,
            pixels_per_metre: 1.0,
            ..self.projection
        };
        let (mut a, mut b) = (Vec2::new(f32::MAX, f32::MAX), Vec2::new(f32::MIN, f32::MIN));
        for i in 0..8 {
            let p = Vec3::new(
                if i & 1 == 0 { lo.x } else { hi.x },
                if i & 2 == 0 { lo.y } else { hi.y },
                if i & 4 == 0 { lo.z } else { hi.z },
            );
            let s = unit.world_to_screen(p);
            a = a.min(s);
            b = b.max(s);
        }
        let size = b - a;
        let fit = |view: f32, extent: f32| {
            if extent > 0.0 {
                view * fill / extent
            } else {
                f32::MAX
            }
        };
        let ppm = fit(self.view.x, size.x).min(fit(self.view.y, size.y));
        let ppm = if ppm.is_finite() && ppm < f32::MAX {
            ppm.floor().max(1.0)
        } else {
            self.projection.pixels_per_metre
        };
        self.projection.pixels_per_metre = ppm;
        self.center_px = (a + b) * 0.5 * ppm;
        let area = self.view.x * self.view.y;
        if area > 0.0 {
            (size.x * ppm) * (size.y * ppm) / area
        } else {
            0.0
        }
    }

    /// Keeps the view on the map (ISO-34): moves `center_px` so the view's four corners, put on
    /// the ground at `height`, lie inside the ground rectangle `lo` to `hi` (the map's bounds in
    /// metres). On screen that rectangle is a diamond under an iso projection, so a box clamp in
    /// screen pixels would show past the map's corners. The ground point under the view's
    /// centre is clamped on each ground axis; on an axis where the view is wider than the map
    /// it is centred. Call it after the follow camera's `look_at_px` and before drawing.
    pub fn clamp_to_ground(&mut self, lo: Vec2, hi: Vec2, height: f32) {
        self.clamp_to_ground_with(lo, hi, height, ClampMode::Corners { overscan_m: 0.0 });
    }

    /// [`IsoCamera::clamp_to_ground`] with a choice of what stays on the map (ISO-44).
    /// [`ClampMode::Corners`] keeps the four corners inside `lo` to `hi` grown by `overscan_m`
    /// metres on every side, so a game lets the view pass the map's edge on purpose (and a map
    /// smaller than the view's ground footprint is followed, not centred, once the overscan
    /// makes room); [`ClampMode::Centre`] keeps only the ground point under the view's centre
    /// inside `lo` to `hi`. `Corners { overscan_m: 0.0 }` is [`IsoCamera::clamp_to_ground`].
    pub fn clamp_to_ground_with(&mut self, lo: Vec2, hi: Vec2, height: f32, mode: ClampMode) {
        let unshifted = IsoProjection {
            origin: Vec2::ZERO,
            ..self.projection
        };
        let at = |p: Vec2| unshifted.screen_to_plane(p, height);
        let (lo, hi, reach) = match mode {
            ClampMode::Corners { overscan_m } => {
                let o = if overscan_m.is_finite() && overscan_m > 0.0 {
                    overscan_m
                } else {
                    0.0
                };
                let g0 = at(Vec2::ZERO);
                let (gx, gy) = (at(Vec2::new(1.0, 0.0)) - g0, at(Vec2::new(0.0, 1.0)) - g0);
                let half = self.view * 0.5;
                // How far the view's corners reach from its centre on each ground axis.
                let reach = Vec2::new(
                    gx.x.abs() * half.x + gy.x.abs() * half.y,
                    gx.y.abs() * half.x + gy.y.abs() * half.y,
                );
                (lo - Vec2::splat(o), hi + Vec2::splat(o), reach)
            }
            ClampMode::Centre => (lo, hi, Vec2::ZERO),
        };
        let centre = at(self.center_px);
        let fit = |c: f32, lo: f32, hi: f32, r: f32| {
            if hi - lo <= 2.0 * r {
                (lo + hi) * 0.5
            } else {
                c.clamp(lo + r, hi - r)
            }
        };
        let clamped = Vec2::new(
            fit(centre.x, lo.x, hi.x, reach.x),
            fit(centre.y, lo.y, hi.y, reach.y),
        );
        if clamped != centre && clamped.x.is_finite() && clamped.y.is_finite() {
            self.center_px = unshifted.world_to_screen(Vec3::new(clamped.x, clamped.y, height));
        }
    }

    /// The map's ground rectangle `lo` to `hi` at `height` in unshifted screen pixels, corner by
    /// corner (`lo`, then x, then both, then y): the diamond [`IsoCamera::clamp_to_ground`]
    /// keeps the view inside, for drawing or checking it.
    pub fn ground_bounds_px(&self, lo: Vec2, hi: Vec2, height: f32) -> [Vec2; 4] {
        let unshifted = IsoProjection {
            origin: Vec2::ZERO,
            ..self.projection
        };
        [
            Vec2::new(lo.x, lo.y),
            Vec2::new(hi.x, lo.y),
            Vec2::new(hi.x, hi.y),
            Vec2::new(lo.x, hi.y),
        ]
        .map(|g| unshifted.world_to_screen(Vec3::new(g.x, g.y, height)))
    }

    /// The view's top-left corner in whole unshifted screen pixels.
    pub fn origin_px(&self) -> [i32; 2] {
        let o = self.view_projection().origin;
        [-o.x as i32, -o.y as i32]
    }
}
