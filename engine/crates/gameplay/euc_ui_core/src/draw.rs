//! The draw list: what a UI frame asks a renderer to draw, in order.
//!
//! The UI does not depend on the renderer. A render feature (or the CPU rasteriser in
//! [`crate::raster`]) reads these commands, the glyph atlas pages and the image store.

use std::sync::Arc;

use crate::geom::{Color, Rect};
use crate::shape::mip_chain;

/// An image the UI can draw. Images live in an [`ImageStore`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ImageId(pub u32);

/// One draw command. Coordinates are physical pixels, origin top left.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawCmd {
    /// A filled axis-aligned rectangle.
    Rect {
        rect: Rect,
        color: Color,
    },
    /// A filled rectangle with rounded corners and an optional border drawn inside its edge.
    RoundedRect {
        rect: Rect,
        radius: f32,
        color: Color,
        border_width: f32,
        border_color: Color,
    },
    /// A box's soft shadow (`box-shadow`): the rounded box `rect` with corner `radius`, blurred
    /// as CSS blurs it, by a Gaussian with a standard deviation of half of `blur`
    /// ([`box_shadow_coverage`]), drawn in `color`. It covers `rect` grown by one and a half
    /// times the blur and a pixel on every side ([`box_shadow_area`]).
    BoxShadow {
        rect: Rect,
        radius: f32,
        blur: f32,
        color: Color,
    },
    /// An image, sampled over `uv` (0..1 on each axis) and multiplied by `tint`.
    Image {
        rect: Rect,
        image: ImageId,
        uv: Rect,
        tint: Color,
    },
    /// A glyph quad. `uv` is in texels of atlas page `page`; the atlas holds coverage only,
    /// so the quad is drawn in `color` with the coverage as alpha.
    Glyph {
        rect: Rect,
        page: u16,
        uv: Rect,
        color: Color,
    },
    /// A glyph's soft shadow: the coverage of the glyph at `uv` (as in [`DrawCmd::Glyph`]),
    /// placed at `rect`, blurred by `blur` pixels with a tent filter and drawn in `color`. It
    /// covers `rect` grown by the blur on every side ([`shadow_area`]).
    GlyphShadow {
        rect: Rect,
        page: u16,
        uv: Rect,
        color: Color,
        blur: f32,
    },
    /// A glyph drawn from its distance field (UI-10): `uv` is in texels of RGBA8 atlas page
    /// `page`, whose bytes hold an MTSDF covering `range` texels of distance. With `blur` 0
    /// the median of the first three channels gives the outline with one pixel of
    /// anti-aliasing at the drawn scale; above 0 it is a soft shadow, the true distance in
    /// alpha under a Gaussian edge of standard deviation half of `blur` (as
    /// [`DrawCmd::BoxShadow`]), reaching at most the field's padding past the outline. See
    /// [`field_coverage`].
    FieldGlyph {
        rect: Rect,
        page: u16,
        uv: Rect,
        color: Color,
        range: f32,
        blur: f32,
    },
    /// A circle outline or disc, used by the dead-zone view.
    Circle {
        center: (f32, f32),
        radius: f32,
        color: Color,
        /// Zero fills the disc; otherwise the ring's width.
        stroke: f32,
    },
    /// A band along a circle with round ends: `radius` to the middle of the band, `width`
    /// across it, from `start` clockwise through `sweep` radians, where 0 is 12 o'clock. A
    /// sweep of a full turn or more is a whole ring. Used by `euc_ui`'s `RingMeter`.
    Arc {
        center: (f32, f32),
        radius: f32,
        width: f32,
        start: f32,
        sweep: f32,
        color: Color,
    },
    /// A straight stroke from `from` to `to`, `width` pixels across, with round ends. Used by
    /// the crosshair, hit markers, damage indicators and map arrows.
    Line {
        from: (f32, f32),
        to: (f32, f32),
        width: f32,
        color: Color,
    },
    /// An image as in [`DrawCmd::Image`], then turned `angle` radians clockwise about `pivot`.
    /// With `mask`, only the part inside the disc `(centre, radius)` shows, with one pixel of
    /// anti-aliasing at its edge. Used by the rotating minimap.
    TurnedImage {
        rect: Rect,
        pivot: (f32, f32),
        angle: f32,
        image: ImageId,
        uv: Rect,
        tint: Color,
        mask: Option<((f32, f32), f32)>,
    },
    /// A quad drawn by a material (MAT-18): `material` is the number of a `MaterialId` a
    /// material runtime gave a Ui-domain instance, `uv` the rect of its uv laid over `rect`
    /// (0..1 on each axis for the whole material), and `tint` the colour its graph reads as
    /// the vertex colour. A renderer without materials, and the CPU rasteriser, draw `tint`
    /// over `rect`.
    Material {
        rect: Rect,
        material: u32,
        uv: Rect,
        tint: Color,
    },
    /// A rectangle, with corners of `radius`, filled from one colour to another along
    /// `direction` (`(0.0, 1.0)` is top to bottom, any length). The corners the direction points
    /// from and to get the end colours, colours mix with premultiplied alpha, both as in CSS,
    /// and a dither of half an 8-bit step hides the bands of a faint one (UI-46).
    Gradient {
        rect: Rect,
        radius: f32,
        from: Color,
        to: Color,
        direction: (f32, f32),
    },
    /// A filled polygon, convex or not, its points in order round it either way, with one pixel
    /// of anti-aliasing on its sides. Its sides must not cross (UI-46).
    Polygon {
        points: Arc<[(f32, f32)]>,
        color: Color,
    },
    /// Intersects the clip rectangle with `rect` until the matching [`DrawCmd::PopClip`].
    PushClip(Rect),
    /// As [`DrawCmd::PushClip`], with corners of `radius`, until the matching
    /// [`DrawCmd::PopClip`]. Where more than [`crate::shape::ROUND_CLIPS`] nested clips cut the
    /// same command's corners, the innermost do (UI-46).
    PushRoundedClip {
        rect: Rect,
        radius: f32,
    },
    PopClip,
    /// The commands after this belong to a point in the world until the next `Occlude`: when
    /// a renderer draws them after the 3D scene, it hides them where the scene's depth at the
    /// anchor is nearer than the point (one tap). `None` ends it. Screen-only drawing, such
    /// as [`crate::Canvas`], ignores it.
    Occlude(Option<Occluder>),
}

/// A world point a run of draw commands belongs to: its pixel on screen and its depth in front
/// of the camera, in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Occluder {
    pub anchor: (f32, f32),
    pub depth: f32,
}

/// Turns `v` by `angle` radians clockwise on a y-down screen.
pub fn turn(v: (f32, f32), angle: f32) -> (f32, f32) {
    let (s, c) = angle.sin_cos();
    (c * v.0 - s * v.1, s * v.0 + c * v.1)
}

/// The box a [`DrawCmd::TurnedImage`] can touch: its turned corners, cut to its mask.
pub fn turned_area(
    rect: Rect,
    pivot: (f32, f32),
    angle: f32,
    mask: Option<((f32, f32), f32)>,
) -> Rect {
    let corners = [
        (rect.x, rect.y),
        (rect.right(), rect.y),
        (rect.x, rect.bottom()),
        (rect.right(), rect.bottom()),
    ]
    .map(|(x, y)| {
        let d = turn((x - pivot.0, y - pivot.1), angle);
        (pivot.0 + d.0, pivot.1 + d.1)
    });
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (x, y) in corners {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let area = Rect::new(
        x0.floor(),
        y0.floor(),
        x1.ceil() - x0.floor(),
        y1.ceil() - y0.floor(),
    );
    match mask {
        Some((c, r)) => {
            let r = r + 1.0;
            area.intersect(Rect::new(c.0 - r, c.1 - r, 2.0 * r, 2.0 * r))
        }
        None => area,
    }
}

/// Where a pixel centre `(x, y)` reads a [`DrawCmd::TurnedImage`]: `(u, v)` in the image, or
/// `None` outside its rect; and the mask's coverage there.
pub fn turned_sample(
    rect: Rect,
    pivot: (f32, f32),
    angle: f32,
    uv: Rect,
    mask: Option<((f32, f32), f32)>,
    x: f32,
    y: f32,
) -> Option<((f32, f32), f32)> {
    let d = turn((x - pivot.0, y - pivot.1), -angle);
    let (px, py) = (pivot.0 + d.0, pivot.1 + d.1);
    if px < rect.x || py < rect.y || px >= rect.right() || py >= rect.bottom() {
        return None;
    }
    let coverage = match mask {
        Some((c, r)) => {
            let dist = ((x - c.0).powi(2) + (y - c.1).powi(2)).sqrt();
            (r - dist + 0.5).clamp(0.0, 1.0)
        }
        None => 1.0,
    };
    Some((
        (
            uv.x + (px - rect.x) / rect.w * uv.w,
            uv.y + (py - rect.y) / rect.h * uv.h,
        ),
        coverage,
    ))
}

/// A draw-time transform: a point `p` goes to `p * scale + offset`. Elements with a
/// `transform` style carry one down to everything they draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub scale: f32,
    pub offset: (f32, f32),
}

impl Placement {
    pub const IDENTITY: Placement = Placement {
        scale: 1.0,
        offset: (0.0, 0.0),
    };

    pub fn is_identity(&self) -> bool {
        *self == Self::IDENTITY
    }

    /// `inner` first, then this.
    pub fn then(self, inner: Placement) -> Placement {
        Placement {
            scale: inner.scale * self.scale,
            offset: (
                inner.offset.0 * self.scale + self.offset.0,
                inner.offset.1 * self.scale + self.offset.1,
            ),
        }
    }

    pub fn point(&self, p: (f32, f32)) -> (f32, f32) {
        (
            p.0 * self.scale + self.offset.0,
            p.1 * self.scale + self.offset.1,
        )
    }

    pub fn rect(&self, r: Rect) -> Rect {
        let (x, y) = self.point((r.x, r.y));
        Rect::new(x, y, r.w * self.scale, r.h * self.scale)
    }
}

impl DrawCmd {
    /// This command moved and scaled by `p`. Atlas and image coordinates stay as they are.
    pub fn placed(&self, p: &Placement) -> DrawCmd {
        let s = p.scale;
        let mut cmd = self.clone();
        match &mut cmd {
            DrawCmd::Rect { rect, .. }
            | DrawCmd::Image { rect, .. }
            | DrawCmd::Material { rect, .. }
            | DrawCmd::Glyph { rect, .. }
            | DrawCmd::PushClip(rect) => *rect = p.rect(*rect),
            DrawCmd::Gradient { rect, radius, .. } | DrawCmd::PushRoundedClip { rect, radius } => {
                *rect = p.rect(*rect);
                *radius *= s;
            }
            DrawCmd::Polygon { points, .. } => {
                *points = points.iter().map(|&at| p.point(at)).collect();
            }
            DrawCmd::RoundedRect {
                rect,
                radius,
                border_width,
                ..
            } => {
                *rect = p.rect(*rect);
                *radius *= s;
                *border_width *= s;
            }
            DrawCmd::GlyphShadow { rect, blur, .. } | DrawCmd::FieldGlyph { rect, blur, .. } => {
                *rect = p.rect(*rect);
                *blur *= s;
            }
            DrawCmd::BoxShadow {
                rect, radius, blur, ..
            } => {
                *rect = p.rect(*rect);
                *radius *= s;
                *blur *= s;
            }
            DrawCmd::Circle {
                center,
                radius,
                stroke,
                ..
            } => {
                *center = p.point(*center);
                *radius *= s;
                *stroke *= s;
            }
            DrawCmd::Arc {
                center,
                radius,
                width,
                ..
            } => {
                *center = p.point(*center);
                *radius *= s;
                *width *= s;
            }
            DrawCmd::Line {
                from, to, width, ..
            } => {
                *from = p.point(*from);
                *to = p.point(*to);
                *width *= s;
            }
            DrawCmd::TurnedImage {
                rect, pivot, mask, ..
            } => {
                *rect = p.rect(*rect);
                *pivot = p.point(*pivot);
                if let Some((c, r)) = mask {
                    *c = p.point(*c);
                    *r *= s;
                }
            }
            DrawCmd::Occlude(Some(o)) => o.anchor = p.point(o.anchor),
            DrawCmd::PopClip | DrawCmd::Occlude(None) => {}
        }
        cmd
    }

    /// This command with its alpha times `k`: what an ancestor's `opacity` does to it (UI-42).
    /// Clips and occluders carry no colour and stay as they are.
    pub fn faded(mut self, k: f32) -> DrawCmd {
        match &mut self {
            DrawCmd::Rect { color, .. }
            | DrawCmd::BoxShadow { color, .. }
            | DrawCmd::Glyph { color, .. }
            | DrawCmd::GlyphShadow { color, .. }
            | DrawCmd::FieldGlyph { color, .. }
            | DrawCmd::Circle { color, .. }
            | DrawCmd::Arc { color, .. }
            | DrawCmd::Line { color, .. }
            | DrawCmd::Polygon { color, .. }
            | DrawCmd::Image { tint: color, .. }
            | DrawCmd::TurnedImage { tint: color, .. }
            | DrawCmd::Material { tint: color, .. } => *color = color.faded(k),
            DrawCmd::RoundedRect {
                color,
                border_color,
                ..
            } => {
                *color = color.faded(k);
                *border_color = border_color.faded(k);
            }
            DrawCmd::Gradient { from, to, .. } => {
                *from = from.faded(k);
                *to = to.faded(k);
            }
            DrawCmd::PushClip(_)
            | DrawCmd::PushRoundedClip { .. }
            | DrawCmd::PopClip
            | DrawCmd::Occlude(_) => {}
        }
        self
    }
}

/// The commands for one UI frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawList {
    pub cmds: Vec<DrawCmd>,
    /// The glyph atlas generation these commands refer to. A renderer re-uploads all atlas
    /// pages when it changes, and the changed pages when the atlas revision changes.
    pub atlas_generation: u64,
}

impl DrawList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.cmds.clear();
    }

    pub fn push(&mut self, cmd: DrawCmd) {
        self.cmds.push(cmd);
    }

    pub fn len(&self) -> usize {
        self.cmds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cmds.is_empty()
    }

    /// A filled box, rounded and bordered when asked. Transparent boxes add nothing.
    pub fn rounded(
        &mut self,
        rect: Rect,
        radius: f32,
        color: Color,
        border_width: f32,
        border: Color,
    ) {
        let has_border = border_width > 0.0 && border.a > 0.0;
        if color.a <= 0.0 && !has_border {
            return;
        }
        if radius <= 0.0 && !has_border {
            self.push(DrawCmd::Rect { rect, color });
        } else {
            self.push(DrawCmd::RoundedRect {
                rect,
                radius,
                color,
                border_width: if has_border { border_width } else { 0.0 },
                border_color: border,
            });
        }
    }

    /// A rectangle filled from one colour to another along `direction`: `(0.0, 1.0)` is top to
    /// bottom, `(1.0, 0.0)` left to right. Push a [`DrawCmd::Gradient`] for rounded corners.
    pub fn gradient(&mut self, rect: Rect, from: Color, to: Color, direction: (f32, f32)) {
        if from.a > 0.0 || to.a > 0.0 {
            self.push(DrawCmd::Gradient {
                rect,
                radius: 0.0,
                from,
                to,
                direction,
            });
        }
    }

    /// A filled polygon: [`DrawCmd::Polygon`].
    pub fn polygon(&mut self, points: &[(f32, f32)], color: Color) {
        if points.len() >= 3 && color.a > 0.0 {
            self.push(DrawCmd::Polygon {
                points: points.into(),
                color,
            });
        }
    }

    /// Clips what follows to `rect` with corners of `radius`, until [`DrawList::pop_clip`].
    pub fn push_clip(&mut self, rect: Rect, radius: f32) {
        self.push(if radius > 0.0 {
            DrawCmd::PushRoundedClip { rect, radius }
        } else {
            DrawCmd::PushClip(rect)
        });
    }

    pub fn pop_clip(&mut self) {
        self.push(DrawCmd::PopClip);
    }

    /// Counts commands of each kind: (shapes, glyphs and their shadows, images, clips).
    pub fn stats(&self) -> (usize, usize, usize, usize) {
        let mut out = (0, 0, 0, 0);
        for cmd in &self.cmds {
            match cmd {
                DrawCmd::Rect { .. }
                | DrawCmd::RoundedRect { .. }
                | DrawCmd::BoxShadow { .. }
                | DrawCmd::Circle { .. }
                | DrawCmd::Arc { .. }
                | DrawCmd::Line { .. }
                | DrawCmd::Gradient { .. }
                | DrawCmd::Polygon { .. }
                | DrawCmd::Material { .. } => out.0 += 1,
                DrawCmd::Glyph { .. }
                | DrawCmd::GlyphShadow { .. }
                | DrawCmd::FieldGlyph { .. } => out.1 += 1,
                DrawCmd::Image { .. } | DrawCmd::TurnedImage { .. } => out.2 += 1,
                DrawCmd::PushClip(_) | DrawCmd::PushRoundedClip { .. } => out.3 += 1,
                DrawCmd::PopClip | DrawCmd::Occlude(_) => {}
            }
        }
        out
    }
}

/// The area a [`DrawCmd::BoxShadow`] can touch: `rect` grown by one and a half times the blur
/// (three standard deviations) and a pixel.
pub fn box_shadow_area(rect: Rect, blur: f32) -> Rect {
    let grow = blur.max(0.0) * 1.5 + 1.0;
    Rect::new(
        rect.x - grow,
        rect.y - grow,
        rect.w + grow * 2.0,
        rect.h + grow * 2.0,
    )
}

/// The Gaussian's standard deviation for a CSS blur radius: half of it, as CSS says, and never
/// below the half pixel that anti-aliases a sharp box.
pub fn box_shadow_sigma(blur: f32) -> f32 {
    (blur * 0.5).max(BOX_SHADOW_MIN_SIGMA)
}

/// The smallest standard deviation [`box_shadow_sigma`] gives, in pixels.
pub const BOX_SHADOW_MIN_SIGMA: f32 = 0.5;

/// Samples along y of [`box_shadow_coverage`]'s integral. `ui.wgsl` uses the same.
const BOX_SHADOW_SAMPLES: u32 = 4;

/// The error function to about 5e-4, as a polynomial (Abramowitz and Stegun 7.1.27). The
/// shader computes the same thing in the same order.
fn erf(x: f32) -> f32 {
    let a = x.abs();
    let t = 1.0 + (0.278_393 + (0.230_389 + 0.078_108 * (a * a)) * a) * a;
    let t2 = t * t;
    let v = 1.0 - 1.0 / (t2 * t2);
    if x < 0.0 {
        -v
    } else {
        v
    }
}

/// The shadow's coverage along x at row `y` from the box's centre: the closed-form integral
/// of the Gaussian across the rounded box's span on that row.
fn shadow_row(x: f32, y: f32, sigma: f32, corner: f32, half: (f32, f32)) -> f32 {
    let delta = (half.1 - corner - y.abs()).min(0.0);
    let curved = half.0 - corner + (corner * corner - delta * delta).max(0.0).sqrt();
    let k = std::f32::consts::FRAC_1_SQRT_2 / sigma;
    0.5 * (erf((x + curved) * k) - erf((x - curved) * k))
}

/// A box shadow's coverage at `(x, y)`, as CSS draws one: the rounded box blurred by a
/// Gaussian with a standard deviation of half the blur ([`box_shadow_sigma`]). It is exact
/// along x and integrated along y in a few fixed samples over three standard deviations
/// (Evan Wallace's method). `ui.wgsl` computes the same in the same order.
pub fn box_shadow_coverage(rect: Rect, radius: f32, blur: f32, x: f32, y: f32) -> f32 {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return 0.0;
    }
    let sigma = box_shadow_sigma(blur);
    let corner = radius.clamp(0.0, rect.w.min(rect.h) * 0.5);
    let half = (rect.w * 0.5, rect.h * 0.5);
    let (cx, cy) = rect.center();
    let (px, py) = (x - cx, y - cy);
    let low = py - half.1;
    let high = py + half.1;
    let start = (-3.0 * sigma).clamp(low, high);
    let end = (3.0 * sigma).clamp(low, high);
    let step = (end - start) / BOX_SHADOW_SAMPLES as f32;
    let norm = 1.0 / ((2.0 * std::f32::consts::PI).sqrt() * sigma);
    let mut v = 0.0;
    for i in 0..BOX_SHADOW_SAMPLES {
        let t = start + step * (i as f32 + 0.5);
        let g = (-(t * t) / (2.0 * sigma * sigma)).exp() * norm;
        v += shadow_row(px, py - t, sigma, corner, half) * g * step;
    }
    v.clamp(0.0, 1.0)
}

/// A [`DrawCmd::FieldGlyph`]'s coverage at pixel centre `(x, y)`. The field is read bilinearly
/// in texels of the glyph's `uv` box (clamped to it), four texels by hand so the shader reads
/// the same: `a + (b - a) * t` across, then down. The distance in texels is the byte over 255
/// less a half, times `range`; times `rect.w / uv.w` it is in pixels. `ui.wgsl` computes the
/// same in the same order.
///
/// A blurred edge fades to nothing within the field's reach (UI-50), so no box shows round the
/// glyph: the Gaussian's deviation is held to half of that reach, which is a blur of about a
/// tenth of the letter's size. A wider blur looks like that one.
pub fn field_coverage(
    rect: Rect,
    uv: Rect,
    range: f32,
    blur: f32,
    x: f32,
    y: f32,
    texel: impl Fn(u32, u32) -> [u8; 4],
) -> f32 {
    if rect.w <= 0.0 || rect.h <= 0.0 || uv.w < 1.0 || uv.h < 1.0 {
        return 0.0;
    }
    let u = uv.x + (x - rect.x) / rect.w * uv.w - 0.5;
    let v = uv.y + (y - rect.y) / rect.h * uv.h - 0.5;
    let (fu, fv) = (u.floor(), v.floor());
    let (tu, tv) = (u - fu, v - fv);
    let (x0, y0) = (uv.x as i64, uv.y as i64);
    let (x1, y1) = (x0 + uv.w as i64 - 1, y0 + uv.h as i64 - 1);
    let at = |i: i64, j: i64| -> [f32; 4] {
        let t = texel(i.clamp(x0, x1) as u32, j.clamp(y0, y1) as u32);
        t.map(|c| f32::from(c) / 255.0)
    };
    let lerp = |a: [f32; 4], b: [f32; 4], t: f32| -> [f32; 4] {
        [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
            a[3] + (b[3] - a[3]) * t,
        ]
    };
    let (i, j) = (fu as i64, fv as i64);
    let top = lerp(at(i, j), at(i + 1, j), tu);
    let bottom = lerp(at(i, j + 1), at(i + 1, j + 1), tu);
    let t = lerp(top, bottom, tv);
    let scale = rect.w / uv.w;
    if blur <= 0.0 {
        let m = t[0].min(t[1]).max(t[0].max(t[1]).min(t[2]));
        let d = (m - 0.5) * range * scale;
        (d + 0.5).clamp(0.0, 1.0)
    } else {
        let d = (t[3] - 0.5) * range * scale;
        // One texel short of the field's edge, so the box's outermost texels are clear too.
        let reach = ((range * 0.5 - 1.0) * scale).max(0.0);
        let sigma = box_shadow_sigma(blur).min((reach * 0.5).max(0.01));
        let k = std::f32::consts::FRAC_1_SQRT_2 / sigma;
        let low = 0.5 - 0.5 * erf(reach * k);
        ((0.5 + 0.5 * erf(d * k) - low) / (1.0 - 2.0 * low)).clamp(0.0, 1.0)
    }
}

/// Taps on each side of the centre of a glyph shadow's tent filter, at most.
pub const SHADOW_TAPS: u32 = 4;

/// The area a [`DrawCmd::GlyphShadow`] covers: its rect grown by the blur, rounded up.
pub fn shadow_area(rect: Rect, blur: f32) -> Rect {
    let r = blur.max(0.0).ceil();
    Rect::new(rect.x - r, rect.y - r, rect.w + 2.0 * r, rect.h + 2.0 * r)
}

/// Added to a shadow tap's atlas position before it picks its texel.
///
/// Taps often land exactly on a texel edge: a pixel centre at `.5` plus a tap offset of
/// `2.5` (blur 2.5, three taps) is a whole number. There the texel picked depends on the last
/// bit of the sum, and GPUs differ from the CPU in that bit (WGSL division is not correctly
/// rounded, and shader compilers fuse multiply-adds), so one renderer read the texel either
/// side of the edge and shadows came out up to 6 levels apart on some GPUs. Moving every tap
/// by this small amount keeps exact sums off the edges, so both renderers pick the same texel.
pub const SHADOW_TAP_BIAS: f32 = 1.0 / 128.0;

/// A glyph shadow's coverage at pixel centre `(px, py)`: the glyph's atlas coverage around the
/// matching texel, weighted by a tent `blur` pixels wide on each side. `k` taps either side
/// (at most [`SHADOW_TAPS`]) are spaced `blur / k` apart; taps outside the glyph's `uv` box
/// read 0. `coverage(x, y)` reads one atlas texel. The GPU shader does the same sums.
pub fn shadow_coverage(
    rect: Rect,
    uv: Rect,
    blur: f32,
    px: f32,
    py: f32,
    coverage: impl Fn(u32, u32) -> u8,
) -> f32 {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return 0.0;
    }
    let u = uv.x + (px - rect.x) / rect.w * uv.w;
    let v = uv.y + (py - rect.y) / rect.h * uv.h;
    let tap = |x: f32, y: f32| -> f32 {
        let (tx, ty) = ((x + SHADOW_TAP_BIAS).floor(), (y + SHADOW_TAP_BIAS).floor());
        if tx < uv.x || ty < uv.y || tx >= uv.x + uv.w || ty >= uv.y + uv.h {
            0.0
        } else {
            f32::from(coverage(tx as u32, ty as u32)) / 255.0
        }
    };
    if blur <= 0.0 {
        return tap(u, v);
    }
    let k = (blur.ceil() as i32).clamp(1, SHADOW_TAPS as i32);
    let step = blur / k as f32;
    let mut sum = 0.0;
    for j in -k..=k {
        let wy = (k + 1 - j.abs()) as f32;
        for i in -k..=k {
            let wx = (k + 1 - i.abs()) as f32;
            sum += wx * wy * tap(u + i as f32 * step, v + j as f32 * step);
        }
    }
    let norm = ((k + 1) * (k + 1)) as f32;
    sum / (norm * norm)
}

/// The parts of an arc the shaders need: the sine and cosine of its middle angle and of half
/// its sweep, and whether it is a whole ring. Both renderers compute them once per arc.
pub fn arc_frame(start: f32, sweep: f32) -> ([f32; 4], bool) {
    let full = sweep >= std::f32::consts::TAU - 1.0e-4;
    let half = (sweep * 0.5).clamp(0.0, std::f32::consts::PI);
    let mid = start + half;
    ([mid.sin(), mid.cos(), half.sin(), half.cos()], full)
}

/// Signed distance from `(dx, dy)` (relative to the centre, y down) to an arc band with round
/// ends: negative inside. `frame` comes from [`arc_frame`].
pub fn arc_distance(dx: f32, dy: f32, radius: f32, width: f32, frame: [f32; 4], full: bool) -> f32 {
    let half_width = width * 0.5;
    if full {
        return ((dx * dx + dy * dy).sqrt() - radius).abs() - half_width;
    }
    let [ms, mc, hs, hc] = frame;
    // Turn the point so the arc's middle points along +y and the arc is symmetric about it.
    let qy = dx * ms - dy * mc;
    let qx = (dx * mc + dy * ms).abs();
    if hc * qx > hs * qy {
        let (ex, ey) = (qx - hs * radius, qy - hc * radius);
        (ex * ex + ey * ey).sqrt() - half_width
    } else {
        ((qx * qx + qy * qy).sqrt() - radius).abs() - half_width
    }
}

/// Signed distance from `(px, py)` to a stroke from `a` to `b`, `width` across with round ends:
/// negative inside. Both renderers use it for [`DrawCmd::Line`].
pub fn line_distance(px: f32, py: f32, a: (f32, f32), b: (f32, f32), width: f32) -> f32 {
    let (ex, ey) = (b.0 - a.0, b.1 - a.1);
    let (wx, wy) = (px - a.0, py - a.1);
    let len2 = ex * ex + ey * ey;
    let t = if len2 > 0.0 {
        ((wx * ex + wy * ey) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (dx, dy) = (wx - ex * t, wy - ey * t);
    (dx * dx + dy * dy).sqrt() - width * 0.5
}

/// The box a [`DrawCmd::Line`] can touch: its ends grown by half its width and one pixel.
pub fn line_area(a: (f32, f32), b: (f32, f32), width: f32) -> Rect {
    let r = width * 0.5 + 1.0;
    let (x0, y0) = (a.0.min(b.0) - r, a.1.min(b.1) - r);
    let (x1, y1) = (a.0.max(b.0) + r, a.1.max(b.1) + r);
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// An RGBA8 image held for the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiImage {
    pub width: u32,
    pub height: u32,
    /// Row-major RGBA8, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
    /// Its smaller versions, each half the last down to one pixel, when it was added with
    /// [`ImageStore::add_mipped`]; empty otherwise.
    pub mips: Vec<Vec<u8>>,
}

impl UiImage {
    fn new(width: u32, height: u32, rgba: Vec<u8>, mipped: bool) -> Self {
        let mips = if mipped {
            mip_chain(width, height, &rgba)
        } else {
            Vec::new()
        };
        Self {
            width,
            height,
            rgba,
            mips,
        }
    }

    /// Its versions, the full one included.
    pub fn levels(&self) -> u32 {
        self.mips.len() as u32 + 1
    }

    /// The width, height and pixels of a version, 0 being the full one and the last standing
    /// in for any past it.
    pub fn level(&self, level: usize) -> (u32, u32, &[u8]) {
        let level = level.min(self.mips.len());
        let pixels = match level {
            0 => &self.rgba,
            n => &self.mips[n - 1],
        };
        (
            (self.width >> level).max(1),
            (self.height >> level).max(1),
            pixels,
        )
    }

    /// The texel at `(x, y)`, clamped to the edge.
    pub fn texel(&self, x: i64, y: i64) -> [u8; 4] {
        if self.width == 0 || self.height == 0 {
            return [0; 4];
        }
        let x = x.clamp(0, i64::from(self.width) - 1) as usize;
        let y = y.clamp(0, i64::from(self.height) - 1) as usize;
        let i = (y * self.width as usize + x) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
}

/// Images by id. Content loading fills it; widgets refer to images by [`ImageId`].
///
/// Every change bumps a revision, so a renderer uploads only the images that changed.
#[derive(Clone, Debug, Default)]
pub struct ImageStore {
    images: Vec<UiImage>,
    revisions: Vec<u64>,
    revision: u64,
}

impl ImageStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an image. Returns `None` when the pixel data does not match the size.
    pub fn add(&mut self, width: u32, height: u32, rgba: Vec<u8>) -> Option<ImageId> {
        self.insert(width, height, rgba, false)
    }

    /// Adds an image with smaller versions of itself, which smooth it when it is drawn below
    /// its own size (an icon painted at 256 pixels and shown at 40) and read it bilinearly at
    /// every size. It takes a third more memory. Leave pixel art on [`ImageStore::add`]. An
    /// image drawn in parts (`uv`) blends across the parts' edges as it shrinks, so keep a gap
    /// between them (UI-46).
    pub fn add_mipped(&mut self, width: u32, height: u32, rgba: Vec<u8>) -> Option<ImageId> {
        self.insert(width, height, rgba, true)
    }

    fn insert(&mut self, width: u32, height: u32, rgba: Vec<u8>, mipped: bool) -> Option<ImageId> {
        if rgba.len() != width as usize * height as usize * 4 {
            return None;
        }
        // An image with no pixels has no smaller versions.
        let mipped = mipped && !rgba.is_empty();
        self.images.push(UiImage::new(width, height, rgba, mipped));
        self.revision += 1;
        self.revisions.push(self.revision);
        Some(ImageId(self.images.len() as u32 - 1))
    }

    /// Replaces an image's pixels (and size), with smaller versions if it had them. Returns false for an unknown id or pixel data
    /// that does not match the size.
    pub fn set(&mut self, id: ImageId, width: u32, height: u32, rgba: Vec<u8>) -> bool {
        let i = id.0 as usize;
        if i >= self.images.len() || rgba.len() != width as usize * height as usize * 4 {
            return false;
        }
        let mipped = !self.images[i].mips.is_empty() && !rgba.is_empty();
        self.images[i] = UiImage::new(width, height, rgba, mipped);
        self.revision += 1;
        self.revisions[i] = self.revision;
        true
    }

    pub fn get(&self, id: ImageId) -> Option<&UiImage> {
        self.images.get(id.0 as usize)
    }

    pub fn len(&self) -> usize {
        self.images.len()
    }

    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    /// Bumps whenever any image is added or replaced.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The revision at which `id` last changed, or `None` for an unknown id.
    pub fn image_revision(&self, id: ImageId) -> Option<u64> {
        self.revisions.get(id.0 as usize).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faded_reaches_every_colour_and_leaves_the_rest() {
        let rect = Rect::new(1.0, 2.0, 3.0, 4.0);
        let color = Color::rgba(0.1, 0.2, 0.3, 0.8);
        let image = ImageId(0);
        let cmds = |color: Color| {
            vec![
                DrawCmd::Rect { rect, color },
                DrawCmd::RoundedRect {
                    rect,
                    radius: 1.0,
                    color,
                    border_width: 1.0,
                    border_color: color,
                },
                DrawCmd::BoxShadow {
                    rect,
                    radius: 1.0,
                    blur: 1.0,
                    color,
                },
                DrawCmd::Image {
                    rect,
                    image,
                    uv: rect,
                    tint: color,
                },
                DrawCmd::Glyph {
                    rect,
                    page: 0,
                    uv: rect,
                    color,
                },
                DrawCmd::GlyphShadow {
                    rect,
                    page: 0,
                    uv: rect,
                    color,
                    blur: 1.0,
                },
                DrawCmd::FieldGlyph {
                    rect,
                    page: 0,
                    uv: rect,
                    color,
                    range: 4.0,
                    blur: 0.0,
                },
                DrawCmd::Circle {
                    center: (0.0, 0.0),
                    radius: 1.0,
                    color,
                    stroke: 0.0,
                },
                DrawCmd::Arc {
                    center: (0.0, 0.0),
                    radius: 1.0,
                    width: 1.0,
                    start: 0.0,
                    sweep: 1.0,
                    color,
                },
                DrawCmd::Line {
                    from: (0.0, 0.0),
                    to: (1.0, 1.0),
                    width: 1.0,
                    color,
                },
                DrawCmd::TurnedImage {
                    rect,
                    pivot: (0.0, 0.0),
                    angle: 0.0,
                    image,
                    uv: rect,
                    tint: color,
                    mask: None,
                },
                DrawCmd::Material {
                    rect,
                    material: 0,
                    uv: rect,
                    tint: color,
                },
                DrawCmd::Gradient {
                    rect,
                    radius: 1.0,
                    from: color,
                    to: color,
                    direction: (0.0, 1.0),
                },
                DrawCmd::Polygon {
                    points: Arc::from([(0.0, 0.0), (4.0, 0.0), (0.0, 4.0)]),
                    color,
                },
                DrawCmd::PushClip(rect),
                DrawCmd::PushRoundedClip { rect, radius: 1.0 },
                DrawCmd::PopClip,
                DrawCmd::Occlude(None),
            ]
        };
        let half: Vec<DrawCmd> = cmds(color).into_iter().map(|c| c.faded(0.5)).collect();
        assert_eq!(half, cmds(color.with_alpha(0.4)));
        let same: Vec<DrawCmd> = cmds(color).into_iter().map(|c| c.faded(1.0)).collect();
        assert_eq!(same, cmds(color));
    }

    #[test]
    fn box_shadow_blurs_like_css() {
        // A wide box: across its left edge the shadow is a Gaussian step with sigma = blur / 2.
        let rect = Rect::new(100.0, 0.0, 400.0, 400.0);
        let blur = 20.0;
        let at = |dx: f32| box_shadow_coverage(rect, 0.0, blur, rect.x + dx, 200.0);
        assert!(
            (at(0.0) - 0.5).abs() < 0.01,
            "half at the edge: {}",
            at(0.0)
        );
        // One blur outside is two standard deviations: about 2.3 %.
        assert!((at(-blur) - 0.0228).abs() < 0.005, "{}", at(-blur));
        assert!((at(blur) - 0.9772).abs() < 0.005, "{}", at(blur));
        // It is nothing past the area it is drawn in.
        let area = box_shadow_area(rect, blur);
        assert!(box_shadow_coverage(rect, 0.0, blur, area.x, 200.0) < 0.002);
        // A blur larger than the box stays smooth and symmetric: no crease on the diagonal.
        let small = Rect::new(0.0, 0.0, 10.0, 10.0);
        let c = |x: f32, y: f32| box_shadow_coverage(small, 4.0, 40.0, x, y);
        assert!((c(2.0, 7.0) - c(7.0, 2.0)).abs() < 1e-4);
        assert!(c(5.0, 5.0) > c(2.0, 2.0) && c(2.0, 2.0) > c(-5.0, -5.0));
    }
}
