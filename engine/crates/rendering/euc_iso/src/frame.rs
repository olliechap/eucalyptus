//! The CPU reference rasteriser: primitives traced analytically per pixel into a colour, depth
//! and coarse normal buffer at canvas size, with a per-pixel depth test.

use euc_kernel::JobSystem;
use euc_math::{det, Vec2, Vec3};
use euc_renderer::{Canvas2d, CanvasTexture};
#[cfg(feature = "png")]
use image::ImageEncoder;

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

impl<'a> Prim<'a> {
    /// The primitive moved by `offset` metres (ISO-38): a figure standing on a deck, a bridge or
    /// a step, drawn from the same list as on the ground.
    pub fn translated(self, offset: Vec3) -> Self {
        match self {
            Prim::Box { center, half, yaw } => Prim::Box {
                center: center + offset,
                half,
                yaw,
            },
            Prim::Sphere { center, radius } => Prim::Sphere {
                center: center + offset,
                radius,
            },
            Prim::Capsule { a, b, radius } => Prim::Capsule {
                a: a + offset,
                b: b + offset,
                radius,
            },
            Prim::Cylinder {
                base,
                radius,
                height,
            } => Prim::Cylinder {
                base: base + offset,
                radius,
                height,
            },
            Prim::Roof {
                base,
                half,
                height,
                yaw,
            } => Prim::Roof {
                base: base + offset,
                half,
                height,
                yaw,
            },
            Prim::Sprite {
                feet,
                image,
                anchor,
            } => Prim::Sprite {
                feet: feet + offset,
                image,
                anchor,
            },
        }
    }

    /// The primitive scaled by `k` about `pivot` (ISO-29): points move to `pivot + (p − pivot)
    /// × k`, and radii, halves and heights scale by `k`; yaw is kept. A sprite's feet move but
    /// the sprite keeps its size, since pixel art does not resample. A `k` of 1, or one that is
    /// not positive and finite, returns the primitive unchanged.
    pub fn scaled_about(self, pivot: Vec3, k: f32) -> Self {
        if !(k > 0.0 && k.is_finite()) || k == 1.0 {
            return self;
        }
        let at = |p: Vec3| pivot + (p - pivot) * k;
        match self {
            Prim::Box { center, half, yaw } => Prim::Box {
                center: at(center),
                half: half * k,
                yaw,
            },
            Prim::Sphere { center, radius } => Prim::Sphere {
                center: at(center),
                radius: radius * k,
            },
            Prim::Capsule { a, b, radius } => Prim::Capsule {
                a: at(a),
                b: at(b),
                radius: radius * k,
            },
            Prim::Cylinder {
                base,
                radius,
                height,
            } => Prim::Cylinder {
                base: at(base),
                radius: radius * k,
                height: height * k,
            },
            Prim::Roof {
                base,
                half,
                height,
                yaw,
            } => Prim::Roof {
                base: at(base),
                half: half * k,
                height: height * k,
                yaw,
            },
            Prim::Sprite {
                feet,
                image,
                anchor,
            } => Prim::Sprite {
                feet: at(feet),
                image,
                anchor,
            },
        }
    }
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
/// wins. Build one with [`Draw::new`] and the `with_` setters, so new options stay optional.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Draw<'a> {
    pub prim: Prim<'a>,
    pub paint: Paint,
    /// The ground point that decides whether the primitive is seen (ISO-08): every texel it
    /// draws carries it, so [`crate::reveal_anchors`] and [`crate::draw_explore_mask`] show or
    /// hide the primitive whole. `None` decides each texel by its own world point.
    pub anchor: Option<Vec2>,
    /// A sway for baked scenery (ISO-09): a [`crate::ChunkCache`] keeps the primitive's texels
    /// apart and moves them sideways each flutter step. [`IsoFrame::draw`] ignores it.
    pub sway: Option<Sway>,
    /// The paint of the primitive's upright faces (ISO-15): a box's four sides, a roof's gable
    /// ends, a cylinder's side. `None` paints every face with [`Draw::paint`]. Spheres, capsules
    /// and sprites have no upright faces and ignore it.
    pub side: Option<Paint>,
}

impl<'a> Draw<'a> {
    /// A primitive with its paint, no anchor and no sway.
    pub const fn new(prim: Prim<'a>, paint: Paint) -> Self {
        Self {
            prim,
            paint,
            anchor: None,
            sway: None,
            side: None,
        }
    }

    /// Seen or hidden whole by the ground point `anchor` (ISO-08).
    pub const fn with_anchor(self, anchor: Vec2) -> Self {
        Self {
            anchor: Some(anchor),
            ..self
        }
    }

    /// Sways sideways in a baked chunk (ISO-09).
    pub const fn with_sway(self, sway: Sway) -> Self {
        Self {
            sway: Some(sway),
            ..self
        }
    }

    /// Paints the upright faces with `side` (ISO-15): a gabled roof's ends in the wall's paint,
    /// a box's walls apart from its top.
    pub const fn with_side_paint(self, side: Paint) -> Self {
        Self {
            side: Some(side),
            ..self
        }
    }

    /// The draw moved by `offset` metres (ISO-38), as [`Prim::translated`]. The anchor, a ground
    /// point, moves by the offset's x and y; paints and sway are kept.
    pub fn translated(self, offset: Vec3) -> Self {
        Self {
            prim: self.prim.translated(offset),
            anchor: self.anchor.map(|a| a + Vec2::new(offset.x, offset.y)),
            ..self
        }
    }

    /// The draw scaled by `k` about `pivot` (ISO-29), as [`Prim::scaled_about`]: a figure or
    /// creature built as a list of draws, at another size. The anchor, a ground point, moves
    /// with the pivot's x and y. Paints and sway are kept.
    pub fn scaled_about(self, pivot: Vec3, k: f32) -> Self {
        if !(k > 0.0 && k.is_finite()) || k == 1.0 {
            return self;
        }
        let p = Vec2::new(pivot.x, pivot.y);
        Self {
            prim: self.prim.scaled_about(pivot, k),
            anchor: self.anchor.map(|a| p + (a - p) * k),
            ..self
        }
    }
}

/// How a baked primitive sways (ISO-09): its texels move sideways by
/// [`sway_offset`]`(phase, step, amplitude)` whole pixels at each flutter step, all alike or,
/// with a [`SwayShape`] other than [`SwayShape::Shift`], by their height (ISO-36).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Sway {
    /// Steps into the cycle the primitive starts at, so neighbours do not move together.
    pub phase: u8,
    /// The farthest the texels move either way, in pixels; 0 holds them still. Keep it to 63
    /// or less: a cycle is at most 256 steps, so a larger sway covers only part of its swing.
    pub amplitude: u8,
    /// How the offset spreads over the primitive's texels (ISO-36); [`SwayShape::Shift`] by
    /// default, which moves them all alike.
    pub shape: SwayShape,
}

/// How a sway's offset spreads over a primitive's texels (ISO-36).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SwayShape {
    /// Every texel moves by the whole offset, sideways (ISO-09).
    #[default]
    Shift,
    /// Bends from the base: a texel moves sideways by the offset scaled by its height above the
    /// primitive's base over the primitive's height, in whole pixels, so the base never moves
    /// and the top moves by the whole offset.
    Bend,
    /// As [`SwayShape::Bend`] sideways, with a smaller up-and-down motion a quarter period
    /// later, scaled by height too: leaves that reach round in a loop.
    Reach,
}

impl Sway {
    /// A sway that shifts every texel alike ([`SwayShape::Shift`]).
    pub const fn new(phase: u8, amplitude: u8) -> Self {
        Self {
            phase,
            amplitude,
            shape: SwayShape::Shift,
        }
    }

    /// A sway that bends from the base ([`SwayShape::Bend`]).
    pub const fn bend(phase: u8, amplitude: u8) -> Self {
        Self::new(phase, amplitude).with_shape(SwayShape::Bend)
    }

    /// A sway that bends and reaches ([`SwayShape::Reach`]).
    pub const fn reach(phase: u8, amplitude: u8) -> Self {
        Self::new(phase, amplitude).with_shape(SwayShape::Reach)
    }

    /// The sway with another shape.
    pub const fn with_shape(self, shape: SwayShape) -> Self {
        Self { shape, ..self }
    }

    /// How far, in whole pixels (x, y), a texel at `level` (0 at the base to `amplitude` at the
    /// top, see [`sway_level`]) moves at flutter `step`. [`SwayShape::Shift`] moves every level
    /// by [`sway_offset`]; [`SwayShape::Bend`] by `offset × level / amplitude`, rounded half away
    /// from zero; [`SwayShape::Reach`] as `Bend` in x, and in y by the offset a quarter period
    /// later times `level / (2 × amplitude)`, rounded toward zero. Integer only.
    pub fn offset_at(&self, step: u32, level: u8) -> [i32; 2] {
        let a = self.amplitude as i32;
        if a == 0 {
            return [0, 0];
        }
        let ox = sway_offset(self.phase, step, self.amplitude);
        let l = level.min(self.amplitude) as i32;
        match self.shape {
            SwayShape::Shift => [ox, 0],
            SwayShape::Bend => [div_round(ox * l, a), 0],
            SwayShape::Reach => {
                // A quarter period is `amplitude` steps.
                let oy = sway_offset(self.phase, step.wrapping_add(a as u32), self.amplitude);
                [div_round(ox * l, a), oy * l / (2 * a)]
            }
        }
    }
}

/// `n / d` rounded half away from zero, for `d > 0`.
fn div_round(n: i32, d: i32) -> i32 {
    n.signum() * ((2 * n.abs() + d) / (2 * d))
}

/// The level of a texel `height` pixels above its primitive's base, of a primitive `of` pixels
/// tall, for a sway of `amplitude` (ISO-36): `amplitude × height / of` rounded half up, from 0
/// at the base (and below it) to `amplitude` at the top (and above it).
pub fn sway_level(height: i32, of: i32, amplitude: u8) -> u8 {
    let a = amplitude as i64;
    if height <= 0 {
        return 0;
    }
    if of <= 0 || height >= of {
        return amplitude;
    }
    ((2 * a * height as i64 + of as i64) / (2 * of as i64)) as u8
}

/// A primitive's base ground point and the screen rows, at `basis`, of its base and its top
/// (ISO-36): the rows a [`SwayShape::Bend`] measures heights between. `None` for a primitive
/// with a point that is not finite.
pub(crate) fn sway_extent(basis: &IsoBasis, prim: &Prim<'_>) -> Option<(Vec2, i32, i32)> {
    let up = |z: f32| Vec3::new(0.0, 0.0, z);
    let (low, high) = match *prim {
        Prim::Box { center, half, .. } => (center - up(half.z.abs()), center + up(half.z.abs())),
        Prim::Sphere { center, radius } => (center - up(radius.abs()), center + up(radius.abs())),
        Prim::Capsule { a, b, radius } => {
            let (lo, hi) = if a.z <= b.z { (a, b) } else { (b, a) };
            (lo - up(radius.abs()), hi + up(radius.abs()))
        }
        Prim::Cylinder { base, height, .. } | Prim::Roof { base, height, .. } => {
            let top = base + up(height);
            if height >= 0.0 {
                (base, top)
            } else {
                (top, base)
            }
        }
        Prim::Sprite { feet, anchor, .. } => {
            if !finite(feet) {
                return None;
            }
            let row = basis.world_to_screen(feet).y.floor() as i32;
            return Some((Vec2::new(feet.x, feet.y), row, row - anchor[1].max(0)));
        }
    };
    if !finite(low) || !finite(high) {
        return None;
    }
    let (b, t) = (basis.world_to_screen(low).y, basis.world_to_screen(high).y);
    if !b.is_finite() || !t.is_finite() {
        return None;
    }
    let (b, t) = (b.floor() as i32, t.floor() as i32);
    Some((Vec2::new(low.x, low.y), b, t.min(b)))
}

/// The sideways offset, in whole pixels, of a sway at flutter `step`: a triangle wave of period
/// `4 × amplitude` steps through 0, `+amplitude`, 0, `-amplitude`, started `phase` steps in.
/// Integer only, so every platform moves the same pixels.
pub fn sway_offset(phase: u8, step: u32, amplitude: u8) -> i32 {
    let a = amplitude as u32;
    if a == 0 {
        return 0;
    }
    let s = step.wrapping_add(phase as u32) % (4 * a);
    let (s, a) = (s as i32, a as i32);
    if s <= a {
        s
    } else if s <= 3 * a {
        2 * a - s
    } else {
        s - 4 * a
    }
}

/// A gust (ISO-36): a wave of sway that rolls across the ground along `direction`, one cycle
/// every `wavelength` metres. A [`crate::ChunkCache`] with a gust starts each swaying
/// primitive's cycle (and each grass tuft's) from where its base stands along the direction,
/// at bake, so neighbours down the wind follow one another. The wave moves `wavelength` metres
/// every `4 × amplitude` flutter steps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gust {
    /// Where the wind blows toward, on the ground; need not be a unit vector.
    pub direction: Vec2,
    /// Metres from one crest to the next.
    pub wavelength: f32,
}

impl Gust {
    pub const fn new(direction: Vec2, wavelength: f32) -> Self {
        Self {
            direction,
            wavelength,
        }
    }

    /// The phase, in flutter steps, of a sway of `amplitude` whose base stands at ground point
    /// `p`: one period less the steps the wave takes to reach `p` from the line through the
    /// world's origin, so a point a wavelength further along lags a whole cycle. 0 for a gust
    /// without a direction or a positive wavelength, or no amplitude.
    pub fn phase_at(&self, p: Vec2, amplitude: u8) -> u8 {
        // A phase is a byte, so sways above 63 pixels take theirs within 256 steps.
        let period = (4 * amplitude as i64).min(256);
        let dir = self.direction.normalize_or_zero();
        if period == 0
            || dir == Vec2::ZERO
            || !(self.wavelength > 0.0 && self.wavelength.is_finite())
            || !p.x.is_finite()
            || !p.y.is_finite()
        {
            return 0;
        }
        let lag = (dir.dot(p) / self.wavelength * period as f32).floor();
        if !lag.is_finite() {
            return 0;
        }
        (-(lag as i64)).rem_euclid(period) as u8
    }

    /// `sway` started where its base `p` stands (its phase moved by [`Gust::phase_at`], within
    /// one period).
    pub fn sway_at(&self, sway: Sway, p: Vec2) -> Sway {
        let period = (4 * sway.amplitude as u32).min(256);
        if period == 0 {
            return sway;
        }
        let phase = (sway.phase as u32 + self.phase_at(p, sway.amplitude) as u32) % period;
        Sway {
            phase: phase as u8,
            ..sway
        }
    }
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
    /// [`Texel::ANIMATED`] for ground a per-frame pass recolours (ISO-10); 0 otherwise.
    pub flags: u8,
    /// The drawing primitive's [`Draw::anchor`] (ISO-08).
    pub anchor: Option<Vec2>,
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
        flags: 0,
        anchor: None,
    };
    /// A [`Texel::flags`] bit: ground [`IsoFrame::repaint_animated`] recolours each frame.
    pub const ANIMATED: u8 = 1;
    /// A [`Texel::flags`] bit: drawn by the ground pass ([`IsoFrame::draw_ground`]), so a
    /// shadow pass can keep to the ground ([`crate::ShadowReceivers::Ground`], ISO-15).
    pub const GROUND: u8 = 2;
    /// A [`Texel::flags`] bit: the colour is already the shaded one, from
    /// [`ChunkCache::shade_baked`](crate::ChunkCache::shade_baked) (ISO-22), so
    /// [`IsoFrame::shade`] leaves the texel as it is. A pass that changes what the shade reads
    /// (the shadow mark, the occlusion) clears it, so the texel is shaded again.
    pub const SHADED: u8 = 4;
    /// A [`Texel::flags`] bit: ground inside a contact mark ([`IsoFrame::contact_marks`],
    /// ISO-31), which shading darkens by the mark's tint in place of the shadow's.
    pub const CONTACT: u8 = 8;

    /// Whether the colour is already shaded ([`Texel::SHADED`]).
    pub fn is_shaded(&self) -> bool {
        self.flags & Self::SHADED != 0
    }

    /// Sets the shadow mark; a change clears [`Texel::SHADED`], so the texel is shaded again.
    #[inline]
    pub(crate) fn set_shadowed(&mut self, shadowed: bool) {
        if self.shadowed != shadowed {
            self.shadowed = shadowed;
            self.flags &= !Self::SHADED;
        }
    }

    /// Sets the occlusion; a change clears [`Texel::SHADED`], so the texel is shaded again.
    #[inline]
    pub(crate) fn set_occlusion(&mut self, occlusion: u8) {
        if self.occlusion != occlusion {
            self.occlusion = occlusion;
            self.flags &= !Self::SHADED;
        }
    }

    /// Whether the ground pass drew this texel.
    pub fn is_ground(&self) -> bool {
        self.flags & Self::GROUND != 0
    }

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

    /// Whether this texel and `other` belong to one anchored object: both carry the same
    /// anchor. Unanchored texels never do, so each unanchored draw is its own object.
    pub fn same_object(&self, other: &Texel) -> bool {
        self.anchor.is_some() && self.anchor == other.anchor
    }
}

/// The world point at `depth` under the centre of pixel (`x`, `y`) of `basis`'s canvas.
pub(crate) fn world_point(basis: &IsoBasis, x: u32, y: u32, depth: f32) -> Vec3 {
    world_point_at(basis, x as f32 + 0.5, y as f32 + 0.5, depth)
}

/// The world point at `depth` under canvas point (`px`, `py`).
pub(crate) fn world_point_at(basis: &IsoBasis, px: f32, py: f32, depth: f32) -> Vec3 {
    let g = basis.screen_to_plane(Vec2::new(px, py), 0.0);
    let g = Vec3::new(g.x, g.y, 0.0);
    g + basis.toward_camera() * (depth - basis.depth(g))
}

/// Adds a drawn texel to a pixel: the nearer one tops it, and when the frame keeps an under
/// layer, `under` keeps the nearest surface that is not part of the top's anchored object
/// (ISO-08). The result does not depend on the order the texels arrive in, but for ties.
#[inline]
pub(crate) fn insert(top: &mut Texel, under: Option<&mut Texel>, new: Texel) {
    let Some(under) = under else {
        if new.depth > top.depth {
            *top = new;
        }
        return;
    };
    if new.depth > top.depth {
        if !top.is_empty() && !new.same_object(top) {
            *under = *top;
        }
        *top = new;
    } else if !new.same_object(top) && new.depth > under.depth {
        *under = new;
    }
}

/// Rows a job draws at a time.
pub const BAND_ROWS: usize = 8;

/// A canvas-sized colour, depth and coarse normal buffer that primitives draw into.
pub struct IsoFrame {
    width: u32,
    height: u32,
    texels: Vec<Texel>,
    /// The under layer (ISO-08): empty when the frame keeps none, else one texel a pixel.
    under: Vec<Texel>,
    /// The ground layer (ISO-19): empty when the frame keeps none, else the ground pass's texel
    /// under each pixel, whatever stands on it.
    ground: Vec<Texel>,
    /// Scratch texels the x-ray pass draws into, kept so a frame allocates once (ISO-11).
    pub(crate) scratch: Vec<Texel>,
    rgba: Vec<u8>,
    /// The colour [`IsoFrame::rgba`] gives pixels where nothing was drawn (ISO-39).
    paper: Rgba8,
    /// The contact marks of the last [`IsoFrame::contact_marks`] (ISO-31), which shading
    /// reads for the texels flagged [`Texel::CONTACT`].
    pub(crate) contacts: Vec<crate::ContactMark>,
}

impl IsoFrame {
    pub fn new(width: u32, height: u32) -> Self {
        let n = width as usize * height as usize;
        Self {
            width,
            height,
            texels: vec![Texel::EMPTY; n],
            under: Vec::new(),
            ground: Vec::new(),
            scratch: Vec::new(),
            rgba: vec![0; n * 4],
            paper: [0; 4],
            contacts: Vec::new(),
        }
    }

    /// The colour [`IsoFrame::rgba`] (and so [`IsoFrame::upload`]) gives pixels where nothing
    /// was drawn (ISO-39): white paper round a diorama room, a sky. Transparent by default. The
    /// texels stay empty, so picking, edges and every pass still see nothing there.
    pub fn set_paper(&mut self, paper: Rgba8) {
        self.paper = paper;
    }

    /// The colour empty pixels take in [`IsoFrame::rgba`].
    pub fn paper(&self) -> Rgba8 {
        self.paper
    }

    /// A frame that also keeps an under layer (ISO-08): under each pixel's top texel, the
    /// nearest surface that is not part of the top's anchored object, which
    /// [`crate::reveal_anchors`] and [`IsoFrame::cut_near`] fall through to.
    pub fn with_under_layer(width: u32, height: u32) -> Self {
        let mut f = Self::new(width, height);
        f.under = vec![Texel::EMPTY; f.texels.len()];
        f
    }

    /// Whether the frame keeps an under layer.
    pub fn has_under_layer(&self) -> bool {
        !self.texels.is_empty() && self.under.len() == self.texels.len()
    }

    /// The under layer, row by row, when the frame keeps one.
    pub fn under(&self) -> Option<&[Texel]> {
        self.has_under_layer().then_some(&self.under[..])
    }

    /// Also keeps a ground layer (ISO-19): the ground pass's texel under every pixel, kept
    /// apart from the top and under layers, so [`crate::reveal_anchors`] and
    /// [`IsoFrame::cut_away`] always have ground to fall through to when the under layer has
    /// nothing seen. Only [`IsoFrame::draw_ground`] writes it.
    pub fn with_ground_layer(mut self) -> Self {
        self.ground = vec![Texel::EMPTY; self.texels.len()];
        self
    }

    /// Whether the frame keeps a ground layer.
    pub fn has_ground_layer(&self) -> bool {
        !self.texels.is_empty() && self.ground.len() == self.texels.len()
    }

    /// The ground layer, row by row, when the frame keeps one.
    pub fn ground(&self) -> Option<&[Texel]> {
        self.has_ground_layer().then_some(&self.ground[..])
    }

    /// The top, under and ground layers (the last two empty when the frame keeps none).
    pub(crate) fn into_all_layers(self) -> [Vec<Texel>; 3] {
        [self.texels, self.under, self.ground]
    }

    /// Every layer the frame keeps: the top, then the under and ground layers when kept.
    pub(crate) fn all_layers_mut(
        &mut self,
    ) -> (&mut [Texel], Option<&mut [Texel]>, Option<&mut [Texel]>) {
        let (layered, grounded) = (self.has_under_layer(), self.has_ground_layer());
        (
            &mut self.texels,
            layered.then_some(&mut self.under[..]),
            grounded.then_some(&mut self.ground[..]),
        )
    }

    /// The top and under layers together; the under layer is `None` when the frame keeps none.
    pub fn layers_mut(&mut self) -> (&mut [Texel], Option<&mut [Texel]>) {
        let layered = self.has_under_layer();
        (&mut self.texels, layered.then_some(&mut self.under[..]))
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
        Some(world_point(basis, x, y, t.depth))
    }

    /// Empties every pixel, in every layer.
    pub fn clear(&mut self) {
        self.texels.fill(Texel::EMPTY);
        self.under.fill(Texel::EMPTY);
        self.ground.fill(Texel::EMPTY);
    }

    /// Draws `draws` in order on this thread.
    pub fn draw(&mut self, proj: &IsoProjection, draws: &[Draw<'_>]) {
        let (basis, preps) = prepare(proj, draws, self.width, self.height);
        let width = self.width as usize;
        let (top, under) = self.layers_mut();
        raster_band(top, under, 0, width, &basis, &preps);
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
        let band = width * BAND_ROWS;
        match self.layers_mut() {
            (top, None) => jobs.parallel_chunks_mut(top, band, |offset, band| {
                raster_band(band, None, offset / width, width, basis, preps);
            }),
            (top, Some(under)) => {
                let mut bands: Vec<(&mut [Texel], &mut [Texel])> =
                    top.chunks_mut(band).zip(under.chunks_mut(band)).collect();
                jobs.parallel_chunks_mut(&mut bands, 1, |i, b| {
                    for (k, (t, u)) in b.iter_mut().enumerate() {
                        raster_band(t, Some(u), (i + k) * BAND_ROWS, width, basis, preps);
                    }
                });
            }
        }
    }

    /// The pixels as RGBA8 rows (the [`IsoFrame::paper`] colour, transparent by default, where
    /// nothing was drawn), in a buffer the frame keeps, so a frame allocates nothing after the
    /// first.
    pub fn rgba(&mut self) -> &[u8] {
        let paper = self.paper;
        for (out, t) in self
            .rgba
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(&self.texels)
        {
            *out = if t.is_empty() { paper } else { t.color };
        }
        &self.rgba
    }

    /// The frame as a PNG (ISO-37): [`IsoFrame::rgba`] scaled up `scale` times (1 to 8) by
    /// repeating pixels, for checking a frame with no GPU, window or browser. Needs the `png`
    /// feature.
    #[cfg(feature = "png")]
    pub fn to_png(&mut self, scale: u32) -> Vec<u8> {
        let k = scale.clamp(1, 8) as usize;
        let (w, h) = (self.width as usize, self.height as usize);
        if w == 0 || h == 0 {
            // PNG has no empty image: an empty frame is one pixel of paper.
            let mut png = Vec::new();
            image::codecs::png::PngEncoder::new(&mut png)
                .write_image(&self.paper, 1, 1, image::ExtendedColorType::Rgba8)
                .expect("encoding one RGBA8 pixel into memory does not fail");
            return png;
        }
        let src = self.rgba();
        let mut out = Vec::with_capacity(w * h * k * k * 4);
        for row in src.chunks_exact(w.max(1) * 4).take(h) {
            let mut line = Vec::with_capacity(w * k * 4);
            for px in row.as_chunks::<4>().0 {
                for _ in 0..k {
                    line.extend_from_slice(px);
                }
            }
            for _ in 0..k {
                out.extend_from_slice(&line);
            }
        }
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                &out,
                (w * k) as u32,
                (h * k) as u32,
                image::ExtendedColorType::Rgba8,
            )
            .expect("encoding RGBA8 into memory does not fail");
        png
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
    pub(crate) side: Option<Paint>,
    pub(crate) anchor: Option<Vec2>,
}

pub(crate) fn prepare<'a>(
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
                side: None,
                anchor: d.anchor,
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
        side: d.side,
        anchor: d.anchor,
    })
}

/// The pixels `prim` may cover at `basis`, as x0, y0, x1, y1 with the ends exclusive, or `None`
/// for a primitive that draws nothing.
pub(crate) fn screen_bounds(basis: &IsoBasis, prim: &Prim<'_>) -> Option<[i32; 4]> {
    let d = Draw::new(*prim, Paint::Flat([0; 4]));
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

/// Draws `preps` into a band of rows starting at frame row `y0`: the top layer `texels` and,
/// when the frame keeps one, the under layer of the same rows.
pub(crate) fn raster_band(
    texels: &mut [Texel],
    mut under: Option<&mut [Texel]>,
    y0: usize,
    width: usize,
    basis: &IsoBasis,
    preps: &[Prep],
) {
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
                let i = row + x as usize;
                let t = &mut texels[i];
                // Without an under layer only a nearer texel changes anything.
                if under.is_none() && depth <= t.depth {
                    continue;
                }
                let new = Texel {
                    color,
                    depth,
                    normal: pack_normal(normal),
                    paint,
                    shadowed: false,
                    occlusion: 0,
                    flags: 0,
                    anchor: prep.anchor,
                };
                insert(t, under.as_deref_mut().map(|u| &mut u[i]), new);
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
    let n = n.normalize_or_zero();
    // Upright faces (a box's sides, a roof's gable ends, a cylinder's side) take the side paint.
    let paint = match prep.side {
        Some(side) if n.z.abs() < 1e-3 => side,
        _ => prep.paint,
    };
    Some((prep.top - s, n, paint.color(), paint.code()))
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
