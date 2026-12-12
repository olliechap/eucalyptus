//! Passes over a drawn frame: long hard shadows from one sun, depth-edge outlines and rims, and
//! a cheap ambient occlusion from depth differences.

use euc_math::{det, Vec2, Vec3};
use euc_reflect::settings::SettingValue;

use crate::frame::{world_point, Draw, IsoFrame, Prim, Rgba8, Texel};
use crate::projection::{IsoBasis, IsoProjection};
use crate::shade::{tinted, IsoShading, Sun, MAX_SLOPE};

/// `iso.edge_outlines`: darkens silhouettes and lightens rims where depth jumps between
/// neighbouring pixels.
pub const EDGE_OUTLINES: &str = "iso.edge_outlines";

/// The largest side, in pixels, of the frame the sun's view is drawn into.
pub const MAX_SHADOW_SIDE: u32 = 2048;

/// How [`IsoFrame::edges`] changes an edge pixel's colour (ISO-33).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EdgeMode {
    /// Edge pixels take [`EdgeStyle::outline`] or [`EdgeStyle::rim`] in place of their colour.
    #[default]
    Replace,
    /// Edge pixels keep their colour, darkened or warmed: see [`EdgeStyle`]'s tint fields.
    Tint,
}

/// How [`IsoFrame::edges`] marks depth jumps.
///
/// Build one with `..EdgeStyle::default()` after the fields you set: later rounds add fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeStyle {
    /// Silhouettes: a pixel with a farther (or empty) neighbour beside or below it.
    pub outline: Rgba8,
    /// Rims: a pixel whose farther neighbour is above it, the top edge the light catches.
    pub rim: Rgba8,
    /// The depth jump, in metres, that counts as an edge.
    pub threshold: f32,
    /// Replace the edge pixel's colour (today's edges, the default) or tint it (ISO-33).
    pub mode: EdgeMode,
    /// [`EdgeMode::Tint`]: what a pixel with a farther neighbour that is ground or empty (its
    /// silhouette) is multiplied by, per channel.
    pub outline_tint: [f32; 3],
    /// [`EdgeMode::Tint`]: what a pixel just behind a nearer object (a neighbour nearer by the
    /// threshold that is not ground) is multiplied by.
    pub behind_tint: [f32; 3],
    /// [`EdgeMode::Tint`]: the colour a pixel in front of another object, at its top or left
    /// edge, is mixed toward, by [`EdgeStyle::rim_mix`] per channel.
    pub rim_toward: Rgba8,
    /// [`EdgeMode::Tint`]: how far toward [`EdgeStyle::rim_toward`], per channel (0 to 1).
    pub rim_mix: [f32; 3],
    /// Ground texels ([`Texel::GROUND`]) are never edges, in either mode.
    pub skip_ground: bool,
    /// The depth, in metres, the ground plane gains from one pixel row to the next one down
    /// ([`EdgeStyle::with_ground_slope`]): removed from the jump to the neighbours above and
    /// below, so flat ground never edges at any scale. 0 (the default) measures the raw jump.
    pub ground_slope: f32,
}

impl Default for EdgeStyle {
    fn default() -> Self {
        Self {
            outline: [24, 20, 32, 255],
            rim: [236, 228, 200, 255],
            threshold: 0.3,
            mode: EdgeMode::Replace,
            outline_tint: [0.7, 0.7, 0.7],
            behind_tint: [0.8, 0.8, 0.8],
            rim_toward: [255, 255, 255, 255],
            rim_mix: [0.25, 0.25, 0.25],
            skip_ground: false,
            ground_slope: 0.0,
        }
    }
}

impl EdgeStyle {
    /// The style in [`EdgeMode::Tint`].
    pub fn tinted(self) -> Self {
        Self {
            mode: EdgeMode::Tint,
            ..self
        }
    }

    /// The style with the ground's slope under `proj` removed from depth jumps
    /// ([`EdgeStyle::ground_slope`]): `cot(pitch) / pixels a metre` a row.
    pub fn with_ground_slope(self, proj: &IsoProjection) -> Self {
        Self {
            ground_slope: ground_slope(&proj.basis()),
            ..self
        }
    }
}

/// The depth the ground plane gains from one pixel row to the next one down under `basis`, with
/// the pitch clamped as [`IsoBasis::screen_to_plane`] clamps it.
pub(crate) fn ground_slope(basis: &IsoBasis) -> f32 {
    let sin_pitch = if basis.sin_pitch.abs() < crate::MIN_PITCH {
        crate::MIN_PITCH.copysign(basis.sin_pitch)
    } else {
        basis.sin_pitch
    };
    let slope = basis.cos_pitch / (sin_pitch * basis.pixels_per_metre);
    if slope.is_finite() {
        slope
    } else {
        0.0
    }
}

/// A colour mixed toward `toward` by `mix` per channel, each rounded half away from zero and
/// clamped to a byte; alpha kept. A mix that is not finite counts as 0.
pub(crate) fn mixed(c: Rgba8, toward: Rgba8, mix: [f32; 3]) -> Rgba8 {
    let ch = |i: usize| {
        let m = if mix[i].is_finite() { mix[i] } else { 0.0 };
        let v = f32::from(c[i]);
        (v + (f32::from(toward[i]) - v) * m)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [ch(0), ch(1), ch(2), c[3]]
}

impl IsoShading {
    /// Applies one of this module's settings ([`crate::DITHER`], [`crate::DITHER_AMOUNT`],
    /// [`EDGE_OUTLINES`]). True when the key is one of them and the value fits.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        if key == crate::DITHER_AMOUNT {
            return match value.as_f64() {
                Some(v) if v.is_finite() => {
                    self.dither_amount = (v as f32).clamp(0.0, 1.0);
                    true
                }
                _ => false,
            };
        }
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
/// its "camera" looks along the sunlight shadows are cast by ([`Sun::shadow_direction`],
/// ISO-31), so what it sees nearest is lit. `None` for a sun at or below the horizon.
pub fn sun_projection(
    sun: &Sun,
    pixels_per_metre: f32,
    points: impl Iterator<Item = euc_math::Vec3>,
) -> Option<(IsoProjection, u32, u32)> {
    let d = sun.shadow_direction().normalize_or_zero();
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

/// The sun's view framed on the corners of the casters' bounds (ISO-15), shared by the CPU's
/// [`SunView`] and the GPU's `shadows_with` (ISO-13). `None` without casters, or for a sun at
/// or below the horizon.
pub(crate) fn caster_projection(
    sun: &Sun,
    pixels_per_metre: f32,
    casters: &[Draw<'_>],
) -> Option<(IsoProjection, u32, u32)> {
    let mut corners = Vec::with_capacity(casters.len() * 8);
    for d in casters {
        if let Some((c, r)) = world_bounds(&d.prim, pixels_per_metre) {
            for k in 0..8u32 {
                let s = |bit: u32| if k & bit == 0 { -r } else { r };
                corners.push(c + Vec3::new(s(1), s(2), s(4)));
            }
        }
    }
    if corners.is_empty() {
        return None;
    }
    sun_projection(sun, pixels_per_metre, corners.into_iter())
}

/// `tan θ` for the slope-scaled shadow bias (ISO-40): θ the angle between a surface's
/// `normal` (any length) and `toward_sun` (unit), capped at [`MAX_SLOPE`]. A surface facing
/// away from the sun takes the cap; one without a normal (a sprite) takes 0.
pub(crate) fn slope_tan(normal: Vec3, toward_sun: Vec3) -> f32 {
    if normal == Vec3::ZERO {
        return 0.0;
    }
    let c = normal.dot(toward_sun);
    if c.is_nan() || c <= 0.0 {
        return MAX_SLOPE;
    }
    (normal.cross(toward_sun).length() / c).min(MAX_SLOPE)
}

/// The shadow bias in metres along the sun (ISO-40): two sun texels, plus `slope_bias × tan θ`
/// texels when the sun has a slope bias, θ between the sun and `normal`, the normal of the
/// blocker the sun view holds. Where a surface would shadow itself the blocker is that
/// surface, so the bias grows on grazing walls; where another caster blocks, its sunlit face
/// has a small θ, so the shadow still meets the caster's foot. `basis` is the sun view's, which
/// looks along the sunlight the shadows are cast by.
pub(crate) fn shadow_bias(basis: &IsoBasis, slope_bias: f32, normal: Vec3) -> f32 {
    let ppm = basis.pixels_per_metre;
    let mut bias = 2.0 / ppm;
    if slope_bias > 0.0 {
        bias += slope_bias * slope_tan(normal, basis.toward_camera()) / ppm;
    }
    bias
}

/// Casters drawn from the sun, framed on their own bounds (ISO-15).
pub(crate) struct SunView {
    basis: IsoBasis,
    view: IsoFrame,
    /// [`Sun::slope_bias`] (ISO-40).
    slope_bias: f32,
}

impl SunView {
    /// `None` without casters, or for a sun at or below the horizon.
    pub(crate) fn of(sun: &Sun, pixels_per_metre: f32, casters: &[Draw<'_>]) -> Option<Self> {
        let (proj, w, h) = caster_projection(sun, pixels_per_metre, casters)?;
        let mut view = IsoFrame::new(w, h);
        view.draw(&proj, casters);
        Some(Self {
            basis: proj.basis(),
            view,
            slope_bias: sun.slope_bias,
        })
    }

    /// Whether a caster is nearer the sun than world point `p`, with [`shadow_bias`] of slack
    /// so a surface does not shadow itself.
    pub(crate) fn blocks(&self, p: Vec3) -> bool {
        let s = self.basis.world_to_screen(p);
        let (sx, sy) = (s.x.floor(), s.y.floor());
        if !(sx >= 0.0 && sy >= 0.0) {
            return false;
        }
        let Some(blocker) = self.view.texel(sx as u32, sy as u32) else {
            return false;
        };
        !blocker.is_empty()
            && blocker.depth
                > self.basis.depth(p) + shadow_bias(&self.basis, self.slope_bias, blocker.normal())
    }
}

/// Marks one layer of a frame `width` pixels wide, drawn at `basis`, by `pass`. Returns the
/// layer's texels in shadow after the pass.
pub(crate) fn mark_shadows(
    texels: &mut [Texel],
    width: u32,
    basis: &IsoBasis,
    view: Option<&SunView>,
    pass: &ShadowPass,
) -> u32 {
    let w = width.max(1);
    let mut in_shadow = 0;
    for (i, t) in texels.iter_mut().enumerate() {
        if t.is_empty() {
            continue;
        }
        if pass.receivers.receives(t) {
            let blocked = view.is_some_and(|v| {
                let (x, y) = (i as u32 % w, i as u32 / w);
                v.blocks(world_point(basis, x, y, t.depth))
            });
            let keep = pass.keep && t.shadowed;
            t.set_shadowed(blocked || keep);
        } else if !pass.keep {
            t.set_shadowed(false);
        }
        in_shadow += u32::from(t.shadowed);
    }
    in_shadow
}

trait MapFloor {
    fn map_floor(self) -> Self;
}

impl MapFloor for Vec2 {
    fn map_floor(self) -> Self {
        Vec2::new(self.x.floor(), self.y.floor())
    }
}

/// Which texels a shadow pass marks (ISO-15). The rest keep their mark when the pass
/// [`ShadowPass::keep`]s marks, and are cleared otherwise.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ShadowReceivers {
    /// Every drawn texel.
    #[default]
    All,
    /// Only the ground pass's texels ([`Texel::GROUND`]), so rough casters never shade the
    /// faces of the props they stand in for.
    Ground,
    /// Only texels painted with one of these paint codes ([`crate::Paint::code`]).
    Paints(Vec<u16>),
}

impl ShadowReceivers {
    /// Whether a shadow falls on `texel`.
    pub fn receives(&self, texel: &Texel) -> bool {
        match self {
            ShadowReceivers::All => !texel.is_empty(),
            ShadowReceivers::Ground => texel.is_ground(),
            ShadowReceivers::Paints(codes) => !texel.is_empty() && codes.contains(&texel.paint),
        }
    }
}

/// How [`IsoFrame::shadows_with`] marks shadows (ISO-15).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShadowPass {
    /// The texels the pass marks.
    pub receivers: ShadowReceivers,
    /// Keeps marks already on the texels (from a [`crate::ChunkCache`] that bakes its scenery's
    /// shadows, ISO-16) and only adds this pass's: moving casters drawn over baked shadows.
    pub keep: bool,
}

impl ShadowPass {
    /// A pass that marks `receivers` and clears every other texel's mark.
    pub fn new(receivers: ShadowReceivers) -> Self {
        Self {
            receivers,
            keep: false,
        }
    }

    /// Keeps the marks already on the texels and adds this pass's.
    pub fn keeping(self) -> Self {
        Self { keep: true, ..self }
    }
}

/// A small dark ellipse on the ground under a caster's base, apart from its cast shadow
/// (ISO-31): [`IsoFrame::contact_marks`] lays it, and shading multiplies the ground inside it by
/// `tint` in place of the shadow's tint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContactMark {
    /// The ellipse's centre, on the ground the caster stands on.
    pub base: Vec3,
    /// The ellipse's half extents along world x and y, in metres.
    pub half: Vec2,
    /// What the ground inside is multiplied by, per channel.
    pub tint: [f32; 3],
}

impl ContactMark {
    pub fn new(base: Vec3, half: Vec2, tint: [f32; 3]) -> Self {
        Self { base, half, tint }
    }

    /// Whether ground at world point `p`, facing `normal`, lies inside the mark: within a
    /// pixel (at `pixels_per_metre`) of the mark's height, facing up, and inside the ellipse.
    pub(crate) fn covers(&self, p: Vec3, normal: Vec3, pixels_per_metre: f32) -> bool {
        if !(self.half.x > 0.0 && self.half.y > 0.0) || normal.z < 0.7 * normal.length() {
            return false;
        }
        if (p.z - self.base.z).abs() > 1.0 / pixels_per_metre {
            return false;
        }
        let u = (p.x - self.base.x) / self.half.x;
        let v = (p.y - self.base.y) / self.half.y;
        u * u + v * v <= 1.0
    }
}

/// The tint of the first of `marks` covering texel `t` at pixel (`x`, `y`) of `basis`'s canvas
/// (ISO-31).
pub(crate) fn contact_tint(
    marks: &[ContactMark],
    basis: &IsoBasis,
    t: &Texel,
    x: u32,
    y: u32,
) -> Option<[f32; 3]> {
    let p = world_point(basis, x, y, t.depth);
    let n = t.normal();
    marks
        .iter()
        .find(|m| m.covers(p, n, basis.pixels_per_metre))
        .map(|m| m.tint)
}

/// A sphere holding everything `prim` draws, in world metres, at `pixels_per_metre` (sprites
/// are sized in pixels). `None` for a primitive that draws nothing.
fn world_bounds(prim: &Prim<'_>, pixels_per_metre: f32) -> Option<(Vec3, f32)> {
    let up = Vec3::new(0.0, 0.0, 1.0);
    let (c, r) = match *prim {
        Prim::Box { center, half, .. } => (center, half.length()),
        Prim::Sphere { center, radius } => (center, radius.abs()),
        Prim::Capsule { a, b, radius } => ((a + b) * 0.5, (b - a).length() * 0.5 + radius.abs()),
        Prim::Cylinder {
            base,
            radius,
            height,
        } => (
            base + up * (height * 0.5),
            Vec2::new(radius, height * 0.5).length(),
        ),
        Prim::Roof {
            base, half, height, ..
        } => (
            base + up * (height.abs() * 0.5),
            Vec3::new(half.x, half.y, height * 0.5).length(),
        ),
        Prim::Sprite { feet, image, .. } => {
            if pixels_per_metre <= 0.0 {
                return None;
            }
            let side = image.width.max(image.height) as f32 / pixels_per_metre;
            (feet + up * (side * 0.5), side)
        }
    };
    let ok = c.x.is_finite() && c.y.is_finite() && c.z.is_finite() && r.is_finite() && r > 0.0;
    ok.then_some((c, r))
}

impl IsoFrame {
    /// Marks shadows from `casters` on the texels `pass` names, in every layer the frame keeps
    /// (ISO-15). Unlike [`IsoFrame::shadows`], the sun's view is framed on the casters rather
    /// than on the whole frame, so a few moving casters cost little; with
    /// [`ShadowPass::keep`] the pass adds to shadows already marked, such as a
    /// [`crate::ChunkCache`]'s baked ones. Call before [`IsoFrame::shade`]. Returns the top
    /// layer's texels in shadow after the pass.
    pub fn shadows_with(
        &mut self,
        proj: &IsoProjection,
        sun: &Sun,
        casters: &[Draw<'_>],
        pass: &ShadowPass,
    ) -> u32 {
        let view = SunView::of(sun, proj.pixels_per_metre, casters);
        let basis = proj.basis();
        let w = self.width();
        let (top, under, ground) = self.all_layers_mut();
        let in_shadow = mark_shadows(top, w, &basis, view.as_ref(), pass);
        for layer in [under, ground].into_iter().flatten() {
            mark_shadows(layer, w, &basis, view.as_ref(), pass);
        }
        in_shadow
    }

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
                let i = (y * w + x) as usize;
                // Two sun texels of slack and the slope's (ISO-40), so a surface does not
                // shadow itself.
                let bias = shadow_bias(&sun_basis, sun.slope_bias, blocker.normal());
                let shadowed = !blocker.is_empty() && blocker.depth > sun_basis.depth(p) + bias;
                self.texels_mut()[i].set_shadowed(shadowed);
            }
        }
    }

    /// Lays contact marks on the ground (ISO-31): each texel of every layer that faces up within
    /// a pixel of a mark's height and inside its ellipse is flagged [`Texel::CONTACT`], and
    /// [`IsoFrame::shade`] then multiplies it by the first such mark's tint once, in place of
    /// the shadow's: a ramp texel takes the ambient level as in shadow, then the tint; a flat
    /// texel takes the tint whatever the sun's [`crate::ShadowTint`]. Marks never stack on each
    /// other or on a cast shadow. Call after the shadow passes and before the shade; each call
    /// replaces the frame's marks.
    pub fn contact_marks(&mut self, proj: &IsoProjection, marks: &[ContactMark]) {
        let basis = proj.basis();
        let w = self.width();
        let (top, under, ground) = self.all_layers_mut();
        for layer in [Some(top), under, ground].into_iter().flatten() {
            for (i, t) in layer.iter_mut().enumerate() {
                let inside = !t.is_empty()
                    && contact_tint(marks, &basis, t, i as u32 % w, i as u32 / w).is_some();
                let was = t.flags & Texel::CONTACT != 0;
                if inside != was {
                    t.flags ^= Texel::CONTACT;
                    t.flags &= !Texel::SHADED;
                }
            }
        }
        self.contacts = marks.to_vec();
    }

    /// Outlines silhouettes and lights rims where depth jumps by more than `style.threshold`
    /// between neighbouring pixels, when `shading.edge_outlines` is on. Call after
    /// [`IsoFrame::shade`]: it recolours the edge pixels of the nearer surface.
    ///
    /// In [`EdgeMode::Tint`] (ISO-33) a pixel keeps its colour, changed by the first that holds
    /// of: a farther neighbour that is ground or empty multiplies it by `outline_tint`; a
    /// neighbour nearer by the threshold that is not ground (it stands just behind an object)
    /// by `behind_tint`; a farther object above or to the left mixes it toward `rim_toward`.
    /// With `skip_ground`, ground texels are never edges; `ground_slope` removes the ground's
    /// own slope from the jumps up and down.
    pub fn edges(&mut self, shading: &IsoShading, style: &EdgeStyle) {
        if !shading.edge_outlines {
            return;
        }
        let (w, h) = (self.width() as i32, self.height() as i32);
        let texel = |f: &IsoFrame, x: i32, y: i32| -> Option<Texel> {
            if x < 0 || y < 0 || x >= w || y >= h {
                return None;
            }
            let t = f.texels()[(y * w + x) as usize];
            (!t.is_empty()).then_some(t)
        };
        let g = style.ground_slope;
        // The neighbours up, left, right and down, and the ground's own jump to each.
        let around = [(0, -1, g), (-1, 0, 0.0), (1, 0, 0.0), (0, 1, -g)];
        let mut marks = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let Some(t) = texel(self, x, y) else {
                    continue;
                };
                if style.skip_ground && t.is_ground() {
                    continue;
                }
                // The jump to each neighbour, the ground's slope removed: +∞ when empty.
                let jump = around.map(|(dx, dy, slope)| {
                    let n = texel(self, x + dx, y + dy);
                    (n.map_or(f32::INFINITY, |n| t.depth - n.depth - slope), n)
                });
                let far = |k: usize| jump[k].0 > style.threshold;
                let colour = match style.mode {
                    EdgeMode::Replace => {
                        if far(0) {
                            Some(style.rim)
                        } else if far(1) || far(2) || far(3) {
                            Some(style.outline)
                        } else {
                            None
                        }
                    }
                    EdgeMode::Tint => {
                        let open = |k: usize| far(k) && jump[k].1.is_none_or(|n| n.is_ground());
                        let behind = |k: usize| {
                            -jump[k].0 > style.threshold
                                && jump[k].1.is_some_and(|n| !n.is_ground())
                        };
                        let object = |k: usize| far(k) && !open(k);
                        if (0..4).any(open) {
                            Some(tinted(t.color, style.outline_tint))
                        } else if (0..4).any(behind) {
                            Some(tinted(t.color, style.behind_tint))
                        } else if object(0) || object(1) {
                            Some(mixed(t.color, style.rim_toward, style.rim_mix))
                        } else {
                            None
                        }
                    }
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
            t.set_occlusion(o);
        }
    }
}
