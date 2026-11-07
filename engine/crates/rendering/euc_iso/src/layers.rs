//! Passes that use a frame's two layers: revealing anchored objects by an exploration mask
//! (ISO-08), cutting away what stands in front of a point, and drawing primitives where they are
//! hidden as an x-ray (ISO-11).

use euc_math::Vec2;
use euc_reflect::settings::SettingValue;
use euc_tilemap::ExploreMask;

use crate::frame::{prepare, raster_band, world_point, Draw, IsoFrame, Rgba8, Texel};
use crate::projection::IsoProjection;
use crate::shade::bayer_threshold;

/// `iso.cut_away_density`: the share of pixels a cut-away removes inside its ellipse.
pub const CUT_AWAY_DENSITY: &str = "iso.cut_away_density";

/// `true` when an exploration mask's value at `p` falls below pixel (`x`, `y`)'s Bayer
/// threshold: the pixel is hidden, dithered across the mask's falloff.
pub(crate) fn unseen(mask: &ExploreMask, p: Vec2, x: u32, y: u32, origin: [i32; 2]) -> bool {
    (mask.value_at(p) as f32 / 255.0) < bayer_threshold(x, y, origin)
}

fn floored(proj: &IsoProjection) -> [i32; 2] {
    [proj.origin.x.floor() as i32, proj.origin.y.floor() as i32]
}

/// Reveals anchored objects by an exploration mask (TILE-08): a top texel whose
/// [`Texel::anchor`] the mask has not seen (dithered by its seen value, as
/// [`crate::draw_explore_mask`] dithers) is hidden, and the pixel falls through to the frame's
/// under layer, the nearest surface behind it that is not part of the same object. So a house
/// whose ground is unseen hides whole and the ground behind it shows. Returns the pixels that
/// fell through.
///
/// Call after drawing (and [`crate::ChunkCache::compose`]) and before the shading passes, then
/// [`crate::draw_explore_mask`] after the shading. Without an under layer, or where the under
/// texel is empty, the pixel stays and the mask fogs it. Only one layer falls through: an under
/// texel that is itself anchored and unseen is fogged by the mask, unless the frame keeps a
/// ground layer (ISO-19): then a pixel whose under texel is empty or unseen too falls through
/// to the ground there.
pub fn reveal_anchors(frame: &mut IsoFrame, proj: &IsoProjection, mask: &ExploreMask) -> u32 {
    let origin = floored(proj);
    let width = frame.width().max(1);
    let (top, under, ground) = frame.all_layers_mut();
    let Some(under) = under else {
        return 0;
    };
    let mut fell = 0;
    for (i, (t, u)) in top.iter_mut().zip(under.iter_mut()).enumerate() {
        let Some(anchor) = t.anchor else { continue };
        let (x, y) = (i as u32 % width, i as u32 / width);
        if !unseen(mask, anchor, x, y, origin) {
            continue;
        }
        let under_hidden = u.is_empty() || u.anchor.is_some_and(|a| unseen(mask, a, x, y, origin));
        match ground.as_deref().map(|g| g[i]) {
            Some(g) if under_hidden && !g.is_empty() => {
                *t = g;
                *u = Texel::EMPTY;
            }
            _ if u.is_empty() => continue,
            _ => {
                *t = *u;
                *u = Texel::EMPTY;
            }
        }
        fell += 1;
    }
    fell
}

/// A cut-away (ISO-11): inside an ellipse of canvas pixels, surfaces nearer the camera than a
/// depth and higher than a height thin to a dither, so a roof or canopy in front of a point
/// shows what is behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CutAway {
    /// The ellipse's centre, canvas pixels.
    pub center: Vec2,
    /// Its half-width and half-height, pixels.
    pub radii: Vec2,
    /// Only texels nearer than this depth (larger is nearer) are cut: the depth of what should
    /// show through, such as the player's.
    pub depth: f32,
    /// Only texels whose world point is higher than this, metres, are cut, so the ground in
    /// front of the point stays.
    pub above: f32,
    /// The share of pixels cut (`iso.cut_away_density`), by the world-fixed Bayer matrix: 0.5
    /// is a checker, 1 cuts every pixel.
    pub density: f32,
}

impl CutAway {
    /// The default height under which nothing is cut, metres.
    pub const DEFAULT_ABOVE: f32 = 0.1;
    /// The default density, a checker.
    pub const DEFAULT_DENSITY: f32 = 0.5;

    pub fn new(center: Vec2, radii: Vec2, depth: f32) -> Self {
        Self {
            center,
            radii,
            depth,
            above: Self::DEFAULT_ABOVE,
            density: Self::DEFAULT_DENSITY,
        }
    }

    /// Applies [`CUT_AWAY_DENSITY`]. True when the key is it and the value is a number.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        if key != CUT_AWAY_DENSITY {
            return false;
        }
        value.as_f64().is_some_and(|v| {
            self.density = (v as f32).clamp(0.0, 1.0);
            true
        })
    }
}

/// An x-ray (ISO-11): primitives drawn only where something nearer hides them, in one colour on
/// a world-fixed dither, so a figure behind a wall shows as a silhouette.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct XRay {
    pub color: Rgba8,
    /// The share of hidden pixels coloured, by the Bayer matrix: 0.5 is a checker.
    pub density: f32,
    /// How much nearer, metres, the frame's surface must be than the primitive's to hide it,
    /// so a primitive's own pixels are never marked.
    pub slack: f32,
}

impl XRay {
    pub fn new(color: Rgba8) -> Self {
        Self {
            color,
            density: 0.5,
            slack: 1e-3,
        }
    }
}

impl IsoFrame {
    /// Cuts away the surfaces in front of a point (see [`CutAway`]) with the defaults: a checker
    /// inside the ellipse of `radii` pixels around canvas point `center`, of texels nearer than
    /// `depth` and higher than [`CutAway::DEFAULT_ABOVE`]. Returns the pixels cut.
    pub fn cut_near(&mut self, proj: &IsoProjection, center: Vec2, radii: Vec2, depth: f32) -> u32 {
        self.cut_away(proj, &CutAway::new(center, radii, depth))
    }

    /// Cuts away the surfaces `cut` describes: each cut pixel falls through to the under layer
    /// (and that becomes empty), or empties when the frame keeps none. Where the under texel is
    /// empty and the frame keeps a ground layer (ISO-19), it falls through to the ground. Call after drawing and
    /// before the shading passes. Returns the pixels cut.
    pub fn cut_away(&mut self, proj: &IsoProjection, cut: &CutAway) -> u32 {
        let (w, h) = (self.width(), self.height());
        if cut.radii.x <= 0.0 || cut.radii.y <= 0.0 || cut.density <= 0.0 || w == 0 {
            return 0;
        }
        let origin = floored(proj);
        let basis = proj.basis();
        let x0 = ((cut.center.x - cut.radii.x).floor().max(0.0) as u32).min(w);
        let x1 = ((cut.center.x + cut.radii.x).ceil().max(0.0) as u32).min(w);
        let y0 = ((cut.center.y - cut.radii.y).floor().max(0.0) as u32).min(h);
        let y1 = ((cut.center.y + cut.radii.y).ceil().max(0.0) as u32).min(h);
        let (top, mut under, ground) = self.all_layers_mut();
        let mut cut_count = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                let dx = (x as f32 + 0.5 - cut.center.x) / cut.radii.x;
                let dy = (y as f32 + 0.5 - cut.center.y) / cut.radii.y;
                if dx * dx + dy * dy > 1.0 || bayer_threshold(x, y, origin) >= cut.density {
                    continue;
                }
                let i = (y * w + x) as usize;
                let t = &mut top[i];
                if t.is_empty() || t.depth <= cut.depth {
                    continue;
                }
                if world_point(&basis, x, y, t.depth).z <= cut.above {
                    continue;
                }
                let g = ground.as_deref().map_or(Texel::EMPTY, |g| g[i]);
                match under.as_deref_mut() {
                    Some(u) if !u[i].is_empty() || g.is_empty() => {
                        *t = u[i];
                        u[i] = Texel::EMPTY;
                    }
                    _ => *t = g,
                }
                cut_count += 1;
            }
        }
        cut_count
    }

    /// Draws `draws` as an x-ray: where one of them is hidden behind a nearer surface of the
    /// frame, the pixel takes `xray.color` on the dither. Their visible pixels, and the frame's
    /// depth, stay as they are. Call after the shading passes, on a frame the same `draws` were
    /// drawn into. The scratch buffer it draws into is kept, so a frame allocates it once.
    /// Returns the pixels coloured.
    pub fn xray(&mut self, proj: &IsoProjection, draws: &[Draw<'_>], xray: &XRay) -> u32 {
        let (w, h) = (self.width(), self.height());
        let n = w as usize * h as usize;
        if n == 0 || draws.is_empty() {
            return 0;
        }
        let (basis, preps) = prepare(proj, draws, w, h);
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        scratch.resize(n, Texel::EMPTY);
        raster_band(&mut scratch, None, 0, w as usize, &basis, &preps);
        let origin = floored(proj);
        let mut marked = 0;
        for (i, (t, s)) in self.texels_mut().iter_mut().zip(&scratch).enumerate() {
            if s.is_empty() || t.is_empty() || t.depth <= s.depth + xray.slack {
                continue;
            }
            let (x, y) = (i as u32 % w, i as u32 / w);
            if bayer_threshold(x, y, origin) < xray.density {
                t.color = xray.color;
                marked += 1;
            }
        }
        self.scratch = scratch;
        marked
    }
}
