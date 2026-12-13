//! Chunk baking: static scenery drawn once per world chunk into a cached raster the first time
//! the chunk comes near the view, kept under a memory budget, and composed each frame under
//! the dynamic primitives. Baked chunks may keep an under layer (ISO-08), swaying texels and
//! decals written after the bake (ISO-09), and baked ground (ISO-10).

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_math::{Vec2, Vec3};
use euc_reflect::settings::SettingValue;
use euc_tilemap::ExploreMask;

use crate::frame::{
    insert, sway_extent, world_point, world_point_at, Draw, Gust, IsoFrame, IsoImage, Paint, Rgba8,
    Sway, SwayShape, Texel,
};
use crate::ground::{grow_tufts, GroundPaint, GroundSample, Tufts};
use crate::layers::unseen;
use crate::passes::{mark_shadows, ShadowPass, ShadowReceivers, SunView};
use crate::projection::{IsoBasis, IsoProjection};
use crate::shade::{shade_rows, IsoShading, Palette, ShadeAt, StepOffset, Sun};
use crate::BAND_ROWS;

/// `iso.flutter_fps`: how many times a second baked scenery's sway steps.
pub const FLUTTER_FPS: &str = "iso.flutter_fps";

/// `ui.reduced_motion`, owned by player settings: while it is on, swaying scenery holds still
/// (ISO-28).
pub const REDUCED_MOTION: &str = "ui.reduced_motion";

/// A square chunk of the ground plane, by its index: chunk (`x`, `y`) covers
/// `[x·size, (x+1)·size) × [y·size, (y+1)·size)` metres.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChunkKey {
    pub x: i32,
    pub y: i32,
}

/// A mark written into baked chunks after the bake (ISO-09), such as a stain on the ground. It
/// paints the baked texels whose world point lies inside its shape on the ground and no higher
/// than `max_height`, in both layers, without baking again.
#[derive(Clone, Debug, PartialEq)]
pub struct Decal {
    /// Its centre on the ground, metres.
    pub center: Vec2,
    /// The highest world `z`, metres, it paints, so walls and props beside it keep their colour.
    pub max_height: f32,
    pub shape: DecalShape,
}

/// What a [`Decal`] paints.
#[derive(Clone, Debug, PartialEq)]
pub enum DecalShape {
    /// A disc of `radius` metres painted with `paint`: a ramp paint shades with the surface.
    Disc { radius: f32, paint: Paint },
    /// An image laid flat on the ground, centred, `metres_per_texel` a texel: texels with alpha
    /// of 128 or more paint their colour, unshaded.
    Image {
        image: Arc<IsoImage>,
        metres_per_texel: f32,
    },
}

impl Decal {
    /// The default highest `z` a decal paints, metres: the ground and a little above.
    pub const DEFAULT_MAX_HEIGHT: f32 = 0.05;

    /// A disc on the ground.
    pub fn disc(center: Vec2, radius: f32, paint: Paint) -> Self {
        Self {
            center,
            max_height: Self::DEFAULT_MAX_HEIGHT,
            shape: DecalShape::Disc { radius, paint },
        }
    }

    /// An image on the ground.
    pub fn image(center: Vec2, image: Arc<IsoImage>, metres_per_texel: f32) -> Self {
        Self {
            center,
            max_height: Self::DEFAULT_MAX_HEIGHT,
            shape: DecalShape::Image {
                image,
                metres_per_texel,
            },
        }
    }

    pub fn with_max_height(self, max_height: f32) -> Self {
        Self { max_height, ..self }
    }

    /// Half its extent on the ground, metres.
    pub(crate) fn half_extent(&self) -> Vec2 {
        match &self.shape {
            DecalShape::Disc { radius, .. } => Vec2::new(radius.abs(), radius.abs()),
            DecalShape::Image {
                image,
                metres_per_texel,
            } => {
                Vec2::new(image.width as f32, image.height as f32) * (metres_per_texel.abs() * 0.5)
            }
        }
    }

    /// What it paints at ground point `p`: a colour and a paint code.
    pub(crate) fn paint_at(&self, p: Vec2) -> Option<(Rgba8, u16)> {
        match &self.shape {
            DecalShape::Disc { radius, paint } => {
                ((p - self.center).length() <= radius.abs()).then(|| (paint.color(), paint.code()))
            }
            DecalShape::Image {
                image,
                metres_per_texel,
            } => {
                if metres_per_texel.is_nan() || *metres_per_texel <= 0.0 {
                    return None;
                }
                let corner = self.center - self.half_extent();
                let local = (p - corner) * (1.0 / metres_per_texel);
                let (x, y) = (local.x.floor(), local.y.floor());
                if !(x >= 0.0 && y >= 0.0 && x < image.width as f32 && y < image.height as f32) {
                    return None;
                }
                let i = (y as usize * image.width as usize + x as usize) * 4;
                let t = &image.rgba[i..i + 4];
                (t[3] >= 128).then_some(([t[0], t[1], t[2], 255], Texel::FLAT_PAINT))
            }
        }
    }
}

/// The pixels of a `width` by `height` raster whose corner is unshifted screen pixel `at` that a
/// decal may paint, as `[x0, y0, x1, y1)` in the raster's pixels: its ground square from below
/// the ground up to its highest z, widened a pixel. `None` when it reaches none. The GPU cache
/// paints the same rectangle (ISO-25).
pub(crate) fn decal_rect(
    basis: &IsoBasis,
    decal: &Decal,
    at: [i32; 2],
    width: u32,
    height: u32,
) -> Option<[i32; 4]> {
    if width == 0 || height == 0 {
        return None;
    }
    let half = decal.half_extent();
    let (mut lo, mut hi) = (Vec2::new(f32::MAX, f32::MAX), Vec2::new(f32::MIN, f32::MIN));
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        for z in [decal.max_height.min(0.0) - 1.0, decal.max_height] {
            let c = decal.center + Vec2::new(half.x * sx, half.y * sy);
            let s = basis.world_to_screen(Vec3::new(c.x, c.y, z));
            lo = lo.min(s);
            hi = hi.max(s);
        }
    }
    if !(lo.x.is_finite() && lo.y.is_finite() && hi.x.is_finite() && hi.y.is_finite()) {
        return None;
    }
    let x0 = (lo.x.floor() as i32 - at[0]).max(0);
    let y0 = (lo.y.floor() as i32 - at[1]).max(0);
    let x1 = (hi.x.ceil() as i32 + 1 - at[0]).min(width as i32);
    let y1 = (hi.y.ceil() as i32 + 1 - at[1]).min(height as i32);
    (x0 < x1 && y0 < y1).then_some([x0, y0, x1, y1])
}

/// A texel of a swaying primitive, kept apart from the static raster (ISO-09).
#[derive(Clone, Copy, Debug)]
struct FlutterTexel {
    /// Its pixel in the raster.
    x: i32,
    y: i32,
    texel: Texel,
}

/// Rows `rows[0]..rows[1]` of unshifted screen pixels whose swaying texels sit at one level
/// (ISO-36).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SwayRun {
    pub(crate) rows: [i32; 2],
    pub(crate) level: u8,
}

/// How a group of swaying texels moves (ISO-36): a sway, and the level of each run of rows.
/// Each destination row takes its run's offset: a texel lands on a row of its run, from the row
/// its run's `dy` above, so the runs of one primitive never overlap nor leave a gap.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SwayMotion {
    pub(crate) sway: Sway,
    pub(crate) runs: Vec<SwayRun>,
}

impl SwayMotion {
    /// Every row at `level`.
    pub(crate) fn whole(sway: Sway, level: u8) -> Self {
        Self {
            sway,
            runs: vec![SwayRun {
                rows: [i32::MIN, i32::MAX],
                level,
            }],
        }
    }

    /// Rows by their height above `base` over the rows from `base` up to `top`
    /// ([`sway_level`]): level 0 from the base row down, the sway's amplitude from the top row
    /// up.
    pub(crate) fn by_height(sway: Sway, base: i32, top: i32) -> Self {
        let a = sway.amplitude;
        if a == 0 {
            return Self::whole(sway, 0);
        }
        let (b, h) = (base as i64, (base as i64 - top as i64).max(0));
        let clamp = |v: i64| v.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        // The least height at each level: ceil(h × (2L − 1) / 2A) for a positive height.
        let least = |l: i64| {
            if h == 0 {
                1
            } else {
                ((h * (2 * l - 1) + 2 * a as i64 - 1) / (2 * a as i64)).max(1)
            }
        };
        let mut runs = Vec::new();
        for l in (0..=a).rev() {
            // Heights least(l)..least(l + 1), rows b − height.
            let hi_h = if l == a {
                i64::MAX
            } else {
                least(l as i64 + 1)
            };
            let lo_h = if l == 0 { i64::MIN } else { least(l as i64) };
            if lo_h >= hi_h {
                continue;
            }
            let rows = [
                if hi_h == i64::MAX {
                    i32::MIN
                } else {
                    clamp(b - hi_h + 1)
                },
                if lo_h == i64::MIN {
                    i32::MAX
                } else {
                    clamp(b - lo_h + 1)
                },
            ];
            if rows[0] < rows[1] {
                runs.push(SwayRun { rows, level: l });
            }
        }
        debug_assert!(runs.windows(2).all(|w| w[0].rows[1] == w[1].rows[0]));
        Self { sway, runs }
    }

    /// The offset of each run at flutter `step`, or at rest for `None` (ISO-28).
    pub(crate) fn offsets(
        &self,
        step: Option<u32>,
    ) -> impl Iterator<Item = (SwayRun, [i32; 2])> + '_ {
        self.runs
            .iter()
            .map(move |r| (*r, step.map_or([0, 0], |s| self.sway.offset_at(s, r.level))))
    }
}

/// The swaying draws of a chunk in the groups they bake in (ISO-09, ISO-36), in the order both
/// caches bake them: the draws of one [`SwayShape::Shift`] sway together, each
/// [`SwayShape::Bend`] or [`SwayShape::Reach`] draw alone (its heights are its own), sorted by
/// phase, amplitude, shape and then draw order. With `gust`, each draw's phase starts from its
/// anchor, or its base, along the gust.
pub(crate) struct DrawGroup {
    pub(crate) motion: SwayMotion,
    pub(crate) draws: Vec<usize>,
}

pub(crate) fn sway_groups(
    basis: &IsoBasis,
    draws: &[Draw<'_>],
    gust: Option<&Gust>,
) -> Vec<DrawGroup> {
    // By phase, amplitude, shape and (for a draw baked alone) the draw.
    type Key = (u8, u8, SwayShape, Option<usize>);
    let mut groups: BTreeMap<Key, (SwayMotion, Vec<usize>)> = BTreeMap::new();
    for (i, d) in draws.iter().enumerate() {
        let Some(sway) = d.sway else { continue };
        let extent = sway_extent(basis, &d.prim);
        let base = d.anchor.or(extent.map(|e| e.0));
        let sway = match (gust, base) {
            (Some(g), Some(p)) => g.sway_at(sway, p),
            _ => sway,
        };
        let alone = sway.shape != SwayShape::Shift;
        let key = (sway.phase, sway.amplitude, sway.shape, alone.then_some(i));
        groups
            .entry(key)
            .or_insert_with(|| {
                let motion = match (alone, extent) {
                    (false, _) => SwayMotion::whole(sway, sway.amplitude),
                    (true, Some((_, base, top))) => SwayMotion::by_height(sway, base, top),
                    (true, None) => SwayMotion::whole(sway, 0),
                };
                (motion, Vec::new())
            })
            .1
            .push(i);
    }
    groups
        .into_values()
        .map(|(motion, draws)| DrawGroup { motion, draws })
        .collect()
}

/// A group of swaying texels baked together and composed alike (ISO-36), in row order.
#[derive(Clone, Debug)]
struct FlutterGroup {
    motion: SwayMotion,
    texels: Vec<FlutterTexel>,
}

/// One chunk's static scenery drawn at the cache's projection, in unshifted screen pixels.
#[derive(Clone, Debug)]
struct Baked {
    /// The raster's top-left corner, unshifted screen pixels.
    at: [i32; 2],
    width: u32,
    height: u32,
    texels: Vec<Texel>,
    /// The under layer, when the cache keeps one; otherwise empty.
    under: Vec<Texel>,
    /// The ground layer (ISO-19), when the cache keeps one; otherwise empty.
    ground: Vec<Texel>,
    /// Swaying texels in groups, composed with an offset each flutter step, each group's in
    /// row order (ISO-20, ISO-36).
    flutter: Vec<FlutterGroup>,
    /// The frame it was last composed in.
    used: u64,
    /// The sun and settings its ramp texels were shaded with (ISO-22), if they were.
    shaded_with: Option<(Sun, IsoShading)>,
    /// Which layers hold a texel at each pixel ([`Baked::TOP`] and the rest), so a compose
    /// reads only those (ISO-20).
    mask: Vec<u8>,
}

impl Baked {
    /// [`Baked::mask`] bits: a top texel, an under texel, a ground texel unlike the top one, and
    /// a ground texel that is the top one, which a compose then reads once.
    const TOP: u8 = 1;
    const UNDER: u8 = 2;
    const GROUND: u8 = 4;
    const GROUND_IS_TOP: u8 = 8;

    fn bytes(&self) -> usize {
        (self.texels.len() + self.under.len() + self.ground.len()) * std::mem::size_of::<Texel>()
            + self
                .flutter
                .iter()
                .map(|g| {
                    g.texels.len() * std::mem::size_of::<FlutterTexel>()
                        + g.motion.runs.len() * std::mem::size_of::<SwayRun>()
                })
                .sum::<usize>()
            + self.mask.len()
    }

    /// Fills [`Baked::mask`] from the layers. Decals and the baked shade treat a texel the
    /// same in every layer, so a ground texel equal to the top one stays equal.
    fn build_mask(&mut self) {
        self.mask = (0..self.texels.len())
            .map(|i| {
                let t = &self.texels[i];
                let mut m = if t.is_empty() { 0 } else { Self::TOP };
                if self.under.get(i).is_some_and(|u| !u.is_empty()) {
                    m |= Self::UNDER;
                }
                if let Some(g) = self.ground.get(i).filter(|g| !g.is_empty()) {
                    m |= if g == t {
                        Self::GROUND_IS_TOP
                    } else {
                        Self::GROUND
                    };
                }
                m
            })
            .collect();
    }

    /// Shades the raster's ramp texels with `sun` and `shading` (ISO-22), unless it already
    /// is. True when it shaded.
    fn shade(
        &mut self,
        cache: &IsoProjection,
        palette: &Palette,
        sun: &Sun,
        shading: &IsoShading,
        offset: Option<StepOffset<'_>>,
    ) -> bool {
        if self.shaded_with == Some((*sun, *shading)) {
            return false;
        }
        // The raster's projection: the cache's, its corner at the canvas origin.
        let proj = IsoProjection {
            origin: Vec2::new(-self.at[0] as f32, -self.at[1] as f32),
            ..*cache
        };
        let at = ShadeAt::new(&proj, palette, sun, shading, offset);
        let w = self.width as usize;
        for layer in [&mut self.texels, &mut self.under, &mut self.ground] {
            if !layer.is_empty() {
                shade_rows(layer, 0, w, &at, true);
            }
        }
        for f in self.flutter.iter_mut().flat_map(|g| &mut g.texels) {
            at.shade(&mut f.texel, f.x as u32, f.y as u32, true);
        }
        self.shaded_with = Some((*sun, *shading));
        true
    }

    /// Paints `decal` into the raster's texels. Returns the texels painted.
    fn apply_decal(&mut self, basis: &IsoBasis, decal: &Decal) -> u32 {
        let Some([x0, y0, x1, y1]) = decal_rect(basis, decal, self.at, self.width, self.height)
        else {
            return 0;
        };
        let w = self.width as usize;
        let at = self.at;
        let mut painted = 0;
        let mut layer = |texels: &mut [Texel]| {
            if texels.is_empty() {
                return;
            }
            for y in y0..y1 {
                for x in x0..x1 {
                    let t = &mut texels[y as usize * w + x as usize];
                    if t.is_empty() {
                        continue;
                    }
                    let p = world_point_at(
                        basis,
                        (at[0] + x) as f32 + 0.5,
                        (at[1] + y) as f32 + 0.5,
                        t.depth,
                    );
                    if p.z > decal.max_height {
                        continue;
                    }
                    if let Some((color, code)) = decal.paint_at(Vec2::new(p.x, p.y)) {
                        t.color = color;
                        t.paint = code;
                        t.flags &= !(Texel::ANIMATED | Texel::SHADED);
                        painted += 1;
                    }
                }
            }
        };
        layer(&mut self.texels);
        layer(&mut self.under);
        layer(&mut self.ground);
        painted
    }
}

/// What a call to [`ChunkCache::update`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BakeReport {
    /// Chunks drawn this call, in key order.
    pub baked: Vec<ChunkKey>,
    /// Chunks dropped to stay under the budget, least recently used first.
    pub evicted: Vec<ChunkKey>,
    /// Bytes the kept rasters hold after the call; above the budget only when the chunks near
    /// the view alone exceed it.
    pub bytes: usize,
}

type GroundFn<'g> = &'g mut dyn FnMut(GroundSample) -> Option<GroundPaint>;

/// Cached rasters of static scenery by chunk.
///
/// The rasters are drawn with the cache's projection with its origin at zero, so they stay
/// valid while the camera scrolls by whole pixels ([`crate::IsoCamera`] snaps to them): a frame
/// whose projection differs in anything but a whole-pixel origin needs a [`ChunkCache::clear`].
/// Each primitive belongs to the one chunk the game lists it under, and that chunk's raster
/// covers all of its pixels, so a primitive crossing a chunk edge is drawn once.
///
/// Off by default, so a cache built with [`ChunkCache::new`] alone bakes as ISO-06 did: an
/// under layer ([`ChunkCache::with_under_layer`]), baked ground
/// ([`ChunkCache::update_with_ground`]), swaying primitives ([`Draw::with_sway`]) and decals
/// ([`ChunkCache::add_decal`]).
pub struct ChunkCache {
    projection: IsoProjection,
    chunk_size: f32,
    /// The tallest scenery above the ground, metres: how far up the screen a chunk's
    /// primitives may reach, used to find the chunks near the view.
    max_height: f32,
    budget_bytes: usize,
    baked: BTreeMap<ChunkKey, Baked>,
    frame: u64,
    under_layer: bool,
    ground_height: f32,
    flutter_fps: f32,
    flutter_step: u32,
    reduced_motion: bool,
    decals: Vec<Decal>,
    ground_layer: bool,
    /// The sun and receivers of baked shadows (ISO-16), when the cache bakes them.
    shadows: Option<(Sun, ShadowReceivers)>,
    /// Grass grown from the baked ground (ISO-36).
    tufts: Option<Tufts>,
    /// The gust swaying scenery's phases start from (ISO-36).
    gust: Option<Gust>,
    /// The palette the baked chunks were last shaded with: a different one shades them all
    /// again.
    shaded_palette: Option<Palette>,
}

impl ChunkCache {
    /// The default [`FLUTTER_FPS`].
    pub const DEFAULT_FLUTTER_FPS: f32 = 8.0;

    /// A cache for `projection` (its origin is ignored) with chunks of `chunk_size` metres.
    pub fn new(
        projection: IsoProjection,
        chunk_size: f32,
        max_height: f32,
        budget_bytes: usize,
    ) -> Self {
        Self {
            projection: IsoProjection {
                origin: Vec2::ZERO,
                ..projection
            },
            chunk_size: if chunk_size > 0.0 { chunk_size } else { 1.0 },
            max_height: max_height.max(0.0),
            budget_bytes,
            baked: BTreeMap::new(),
            frame: 0,
            under_layer: false,
            ground_height: 0.0,
            flutter_fps: Self::DEFAULT_FLUTTER_FPS,
            flutter_step: 0,
            reduced_motion: false,
            decals: Vec::new(),
            ground_layer: false,
            shadows: None,
            tufts: None,
            gust: None,
            shaded_palette: None,
        }
    }

    /// Grows `tufts` from the ground of every chunk baked with
    /// [`ChunkCache::update_with_ground`] (ISO-36): short blades that bend with the flutter
    /// step from their foot. Drops what is baked.
    pub fn with_tufts(mut self, tufts: Tufts) -> Self {
        self.set_tufts(Some(tufts));
        self
    }

    pub(crate) fn set_tufts(&mut self, tufts: Option<Tufts>) {
        self.tufts = tufts;
        self.baked.clear();
    }

    /// The grass grown from baked ground, if any.
    pub fn tufts(&self) -> Option<&Tufts> {
        self.tufts.as_ref()
    }

    /// Starts each swaying primitive's and tuft's phase from where its base stands along
    /// `gust` (ISO-36), so a wave rolls across the scenery; `None` keeps each sway's own phase.
    /// Phases are fixed at bake, so a different gust drops what is baked: set it once, or
    /// rarely, rather than each frame.
    pub fn set_gust(&mut self, gust: Option<Gust>) {
        if self.gust != gust {
            self.gust = gust;
            self.baked.clear();
        }
    }

    /// The gust phases start from, if any.
    pub fn gust(&self) -> Option<Gust> {
        self.gust
    }

    /// Bakes a ground layer with every chunk (ISO-19): the ground pass's texels kept apart,
    /// composed into frames that keep one ([`IsoFrame::with_ground_layer`]), so a fall-through
    /// always ends on ground. Only [`ChunkCache::update_with_ground`] fills it. Drops what is
    /// baked.
    pub fn with_ground_layer(mut self) -> Self {
        self.ground_layer = true;
        self.baked.clear();
        self
    }

    pub fn has_ground_layer(&self) -> bool {
        self.ground_layer
    }

    /// Bakes each chunk's shadows from `sun` with it (ISO-16): the chunk's own static
    /// primitives and those of the chunks round it, as far as a shadow of
    /// [`ChunkCache::max_height`] reaches, cast on the chunk's texels that `receivers` names, in
    /// every layer. Composed frames then carry them, and only moving casters need a pass each
    /// frame: [`IsoFrame::shadows_with`] with [`ShadowPass::keep`]. Drops what is baked.
    ///
    /// A baked shadow falls only on baked texels: a moving receiver (a figure in a house's
    /// shadow) is not shaded by static casters unless the frame's pass lists them too.
    pub fn with_baked_shadows(mut self, sun: Sun, receivers: ShadowReceivers) -> Self {
        self.shadows = Some((sun, receivers));
        self.baked.clear();
        self
    }

    /// The sun and receivers the cache bakes shadows with, when it does.
    pub fn baked_shadows(&self) -> Option<(&Sun, &ShadowReceivers)> {
        self.shadows.as_ref().map(|(s, r)| (s, r))
    }

    /// How many chunks away a caster's baked shadow may fall: a shadow of the tallest scenery
    /// reaches `max_height × horizontal / vertical` of the sun's shadow direction
    /// ([`Sun::shadow_direction`], ISO-31). 0 without baked shadows.
    pub fn shadow_reach(&self) -> u32 {
        let Some((sun, _)) = &self.shadows else {
            return 0;
        };
        let d = sun.shadow_direction().normalize_or_zero();
        if d.z <= 0.02 {
            return 0;
        }
        let reach = self.max_height * Vec2::new(d.x, d.y).length() / d.z;
        let chunks = (reach / self.chunk_size).ceil();
        if chunks.is_finite() {
            chunks.clamp(0.0, 64.0) as u32
        } else {
            0
        }
    }

    /// Bakes an under layer with every chunk (ISO-08), composed into frames that keep one, so
    /// [`crate::reveal_anchors`] and [`IsoFrame::cut_near`] can fall through baked scenery. It
    /// doubles a raster's bytes. Drops what is baked.
    pub fn with_under_layer(mut self) -> Self {
        self.under_layer = true;
        self.baked.clear();
        self
    }

    /// The height of the ground [`ChunkCache::update_with_ground`] bakes, metres (0 unless set).
    pub fn with_ground_height(mut self, height: f32) -> Self {
        self.ground_height = if height.is_finite() { height } else { 0.0 };
        self.baked.clear();
        self
    }

    pub fn has_under_layer(&self) -> bool {
        self.under_layer
    }

    pub fn chunk_size(&self) -> f32 {
        self.chunk_size
    }

    /// The tallest scenery above the ground, metres.
    pub fn max_height(&self) -> f32 {
        self.max_height
    }

    /// The chunk holding ground point `p`.
    pub fn chunk_of(&self, p: Vec2) -> ChunkKey {
        ChunkKey {
            x: (p.x / self.chunk_size).floor() as i32,
            y: (p.y / self.chunk_size).floor() as i32,
        }
    }

    /// Bytes the kept rasters hold.
    pub fn bytes(&self) -> usize {
        self.baked.values().map(Baked::bytes).sum()
    }

    pub fn is_baked(&self, key: ChunkKey) -> bool {
        self.baked.contains_key(&key)
    }

    /// The chunks baked, in key order.
    pub fn keys(&self) -> impl Iterator<Item = ChunkKey> + '_ {
        self.baked.keys().copied()
    }

    /// Drops every raster (after a change of yaw, pitch or scale, or of static scenery).
    pub fn clear(&mut self) {
        self.baked.clear();
    }

    /// Drops one chunk's raster, so the next update redraws it. With baked shadows, the chunks
    /// its scenery may shade ([`ChunkCache::shadow_reach`]) are dropped too.
    pub fn invalidate(&mut self, key: ChunkKey) {
        let r = self.shadow_reach() as i32;
        for y in key.y - r..=key.y + r {
            for x in key.x - r..=key.x + r {
                self.baked.remove(&ChunkKey { x, y });
            }
        }
    }

    /// Applies [`FLUTTER_FPS`] (a positive number) or [`REDUCED_MOTION`] (a toggle). True when
    /// the key is one of them and the value fits.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        if key == REDUCED_MOTION {
            return value.as_bool().is_some_and(|on| {
                self.set_reduced_motion(on);
                true
            });
        }
        if key != FLUTTER_FPS {
            return false;
        }
        match value.as_f64() {
            Some(v) if v.is_finite() && v > 0.0 => {
                self.flutter_fps = v as f32;
                true
            }
            _ => false,
        }
    }

    /// How many times a second the sway steps.
    pub fn flutter_fps(&self) -> f32 {
        self.flutter_fps
    }

    /// The flutter step [`ChunkCache::compose`] moves swaying texels by.
    pub fn flutter_step(&self) -> u32 {
        self.flutter_step
    }

    /// Holds swaying scenery still at rest while `on` (ISO-28): every swaying texel composes at
    /// its rest position (offset 0, whatever its phase), the flutter step stays 0 until it is
    /// turned off, and the next [`ChunkCache::set_flutter_time`] resumes from the clock.
    pub fn set_reduced_motion(&mut self, on: bool) {
        self.reduced_motion = on;
        if on {
            self.flutter_step = 0;
        }
    }

    /// The step swaying texels move by, or `None` while reduced motion holds them at rest
    /// (offset 0, whatever their phase).
    pub(crate) fn sway_step(&self) -> Option<u32> {
        (!self.reduced_motion).then_some(self.flutter_step)
    }

    /// Whether swaying scenery is held still ([`REDUCED_MOTION`]).
    pub fn reduced_motion(&self) -> bool {
        self.reduced_motion
    }

    /// Sets the flutter step directly; 0 while [`ChunkCache::reduced_motion`] is on.
    pub fn set_flutter_step(&mut self, step: u32) {
        self.flutter_step = if self.reduced_motion { 0 } else { step };
    }

    /// Sets the flutter step from the frame clock: `floor(time_s × flutter_fps)`; 0 while
    /// [`ChunkCache::reduced_motion`] is on.
    pub fn set_flutter_time(&mut self, time_s: f64) {
        let step = (time_s * self.flutter_fps as f64).floor();
        self.flutter_step = if self.reduced_motion {
            0
        } else if step.is_finite() && step > 0.0 {
            (step as u64 % (u32::MAX as u64 + 1)) as u32
        } else {
            0
        };
    }

    /// Writes `decal` into every baked chunk it covers and keeps it, so a chunk baked later (or
    /// again after eviction) gets it too. Returns the texels painted now.
    pub fn add_decal(&mut self, decal: Decal) -> u32 {
        let basis = self.projection.basis();
        let painted = self
            .baked
            .values_mut()
            .map(|b| b.apply_decal(&basis, &decal))
            .sum();
        self.decals.push(decal);
        painted
    }

    /// The decals kept, in the order they were added.
    pub fn decals(&self) -> &[Decal] {
        &self.decals
    }

    /// Forgets the decals. Baked rasters keep what they were painted with until they are
    /// baked again ([`ChunkCache::clear`], [`ChunkCache::invalidate`]).
    pub fn clear_decals(&mut self) {
        self.decals.clear();
    }

    /// Shades the baked chunks' ramp texels once, in every layer, swaying texels included
    /// (ISO-22): each texel is coloured as [`IsoFrame::shade`] would colour it in a composed
    /// frame, with its baked shadow and grain, and flagged [`Texel::SHADED`], so
    /// [`IsoFrame::shade`] after [`ChunkCache::compose`] only shades what was drawn this frame.
    /// Call it after every [`ChunkCache::update`]: it shades the chunks baked since, and all of
    /// them again when `sun`, `shading` or `palette` differ from last time (ISO-42). Returns
    /// the chunks shaded.
    ///
    /// A ramp texel whose ramp `palette` does not hold yet is left for the frame's shade. A
    /// swaying texel keeps the shade of where it rests, so its grain and dither move with it.
    /// A changed `palette` reshades every baked chunk by itself; [`ChunkCache::unshade_baked`]
    /// is for a changed [`ChunkCache::shade_baked_with`] offset.
    pub fn shade_baked(&mut self, palette: &Palette, sun: &Sun, shading: &IsoShading) -> u32 {
        self.shade_baked_inner(palette, sun, shading, None)
    }

    /// [`ChunkCache::shade_baked`], with `offset` adding the game's own step offset to every
    /// ramp texel as [`IsoFrame::shade_with`] does (ISO-26). The offset cannot be compared, so
    /// a chunk shaded once is shaded again only for a new sun or setting, or after
    /// [`ChunkCache::unshade_baked`]: call that after changing what the offset returns.
    pub fn shade_baked_with(
        &mut self,
        palette: &Palette,
        sun: &Sun,
        shading: &IsoShading,
        offset: StepOffset<'_>,
    ) -> u32 {
        self.shade_baked_inner(palette, sun, shading, Some(offset))
    }

    fn shade_baked_inner(
        &mut self,
        palette: &Palette,
        sun: &Sun,
        shading: &IsoShading,
        offset: Option<StepOffset<'_>>,
    ) -> u32 {
        self.note_palette(palette);
        let proj = &self.projection;
        let mut shaded = 0;
        for b in self.baked.values_mut() {
            if b.shade(proj, palette, sun, shading, offset) {
                shaded += 1;
            }
        }
        shaded
    }

    /// [`ChunkCache::shade_baked`] with the chunks to shade split over `jobs`, one chunk a job.
    pub fn shade_baked_parallel(
        &mut self,
        jobs: &JobSystem,
        palette: &Palette,
        sun: &Sun,
        shading: &IsoShading,
    ) -> u32 {
        self.shade_baked_parallel_inner(jobs, palette, sun, shading, None)
    }

    /// [`ChunkCache::shade_baked_with`] over `jobs`, as [`ChunkCache::shade_baked_parallel`].
    pub fn shade_baked_with_parallel(
        &mut self,
        jobs: &JobSystem,
        palette: &Palette,
        sun: &Sun,
        shading: &IsoShading,
        offset: StepOffset<'_>,
    ) -> u32 {
        self.shade_baked_parallel_inner(jobs, palette, sun, shading, Some(offset))
    }

    fn shade_baked_parallel_inner(
        &mut self,
        jobs: &JobSystem,
        palette: &Palette,
        sun: &Sun,
        shading: &IsoShading,
        offset: Option<StepOffset<'_>>,
    ) -> u32 {
        self.note_palette(palette);
        let proj = &self.projection;
        let mut todo: Vec<&mut Baked> = self
            .baked
            .values_mut()
            .filter(|b| b.shaded_with != Some((*sun, *shading)))
            .collect();
        let shaded = todo.len() as u32;
        jobs.parallel_chunks_mut(&mut todo, 1, |_, part| {
            for b in part {
                b.shade(proj, palette, sun, shading, offset);
            }
        });
        shaded
    }

    /// Unshades every baked chunk when `palette` is not the one they were last shaded with, so
    /// a changed palette (a season, a night grade) shows without clearing the cache. One
    /// comparison of the ramps a call; the palette is copied only when it changes.
    fn note_palette(&mut self, palette: &Palette) {
        if self.shaded_palette.as_ref() != Some(palette) {
            self.unshade_baked();
            self.shaded_palette = Some(palette.clone());
        }
    }

    /// Forgets which chunks are shaded, so the next [`ChunkCache::shade_baked`] shades them
    /// all again. A changed palette does this by itself; call it after changing what a
    /// [`ChunkCache::shade_baked_with`] offset returns.
    pub fn unshade_baked(&mut self) {
        for b in self.baked.values_mut() {
            b.shaded_with = None;
        }
    }

    /// The chunks whose scenery may show in a `view` of canvas pixels drawn with `proj` (whose
    /// origin is whole pixels), widened by `margin` chunks, in key order.
    pub fn chunks_near(&self, proj: &IsoProjection, view: [u32; 2], margin: u32) -> Vec<ChunkKey> {
        let basis = proj.basis();
        let (w, h) = (view[0] as f32, view[1] as f32);
        let corners = [
            Vec2::new(0.0, 0.0),
            Vec2::new(w, 0.0),
            Vec2::new(0.0, h),
            Vec2::new(w, h),
        ];
        let (mut lo, mut hi) = (Vec2::new(f32::MAX, f32::MAX), Vec2::new(f32::MIN, f32::MIN));
        // Scenery up to `max_height` shows above its ground point, so the ground under the
        // view's bottom edge reaches up to that height.
        for c in corners {
            for z in [0.0, self.max_height] {
                let g = basis.screen_to_plane(c, z);
                lo = lo.min(g);
                hi = hi.max(g);
            }
        }
        let (a, b) = (self.chunk_of(lo), self.chunk_of(hi));
        let m = margin as i32;
        let mut out = Vec::new();
        for y in a.y - m..=b.y + m {
            for x in a.x - m..=b.x + m {
                out.push(ChunkKey { x, y });
            }
        }
        out.sort();
        out
    }

    /// Bakes the chunks near the view that are not baked yet, asking `scenery` for each one's
    /// static primitives, then evicts the least recently used chunks not near the view while the
    /// cache is over its budget.
    pub fn update<'s>(
        &mut self,
        proj: &IsoProjection,
        view: [u32; 2],
        margin: u32,
        scenery: impl FnMut(ChunkKey, &mut Vec<Draw<'s>>),
    ) -> BakeReport {
        self.update_inner(proj, view, margin, scenery, None)
    }

    /// [`ChunkCache::update`], with each new chunk's ground baked first (ISO-10): the plane at
    /// the cache's ground height over the chunk's square, coloured per pixel by `ground` as
    /// [`IsoFrame::draw_ground`] colours it. Animated ground keeps its flag in the raster, so
    /// [`IsoFrame::repaint_animated`] recolours it each frame after [`ChunkCache::compose`].
    pub fn update_with_ground<'s>(
        &mut self,
        proj: &IsoProjection,
        view: [u32; 2],
        margin: u32,
        scenery: impl FnMut(ChunkKey, &mut Vec<Draw<'s>>),
        mut ground: impl FnMut(GroundSample) -> Option<GroundPaint>,
    ) -> BakeReport {
        self.update_inner(proj, view, margin, scenery, Some(&mut ground))
    }

    fn update_inner<'s>(
        &mut self,
        proj: &IsoProjection,
        view: [u32; 2],
        margin: u32,
        mut scenery: impl FnMut(ChunkKey, &mut Vec<Draw<'s>>),
        mut ground: Option<GroundFn<'_>>,
    ) -> BakeReport {
        self.frame += 1;
        let near = self.chunks_near(proj, view, margin);
        let mut report = BakeReport::default();
        let mut draws: Vec<Draw<'s>> = Vec::new();
        let mut casters: Vec<Draw<'s>> = Vec::new();
        for &key in &near {
            if let Some(b) = self.baked.get_mut(&key) {
                b.used = self.frame;
                continue;
            }
            draws.clear();
            scenery(key, &mut draws);
            if self.shadows.is_some() {
                casters.clear();
                casters.extend_from_slice(&draws);
                let r = self.shadow_reach() as i32;
                for y in key.y - r..=key.y + r {
                    for x in key.x - r..=key.x + r {
                        if (x, y) != (key.x, key.y) {
                            scenery(ChunkKey { x, y }, &mut casters);
                        }
                    }
                }
            }
            let baked = self.bake(
                key,
                &draws,
                &casters,
                ground.as_mut().map(|g| &mut **g as GroundFn<'_>),
            );
            self.baked.insert(key, baked);
            report.baked.push(key);
        }
        let mut total = self.bytes();
        if total > self.budget_bytes {
            let mut old: Vec<(u64, ChunkKey)> = self
                .baked
                .iter()
                .filter(|(k, _)| near.binary_search(k).is_err())
                .map(|(k, b)| (b.used, *k))
                .collect();
            old.sort();
            for (_, key) in old {
                if total <= self.budget_bytes {
                    break;
                }
                if let Some(b) = self.baked.remove(&key) {
                    total -= b.bytes();
                    report.evicted.push(key);
                }
            }
        }
        report.bytes = total;
        report
    }

    fn bake(
        &self,
        key: ChunkKey,
        draws: &[Draw<'_>],
        casters: &[Draw<'_>],
        ground: Option<GroundFn<'_>>,
    ) -> Baked {
        // A raster covering every pixel the primitives, and the chunk's ground, reach.
        let basis = self.projection.basis();
        let (mut lo, mut hi) = ([i32::MAX; 2], [i32::MIN; 2]);
        for d in draws {
            if let Some([x0, y0, x1, y1]) = crate::frame::screen_bounds(&basis, &d.prim) {
                lo = [lo[0].min(x0), lo[1].min(y0)];
                hi = [hi[0].max(x1), hi[1].max(y1)];
            }
        }
        if ground.is_some() {
            let s = self.chunk_size;
            let base = Vec2::new(key.x as f32 * s, key.y as f32 * s);
            // Tufts stand up to their tallest above the ground (ISO-36).
            let blades = self
                .tufts
                .map_or(0, |t| t.height[0].max(t.height[1]) as i32);
            for c in [(0.0, 0.0), (s, 0.0), (0.0, s), (s, s)] {
                let p = basis.world_to_screen(Vec3::new(
                    base.x + c.0,
                    base.y + c.1,
                    self.ground_height,
                ));
                if p.x.is_finite() && p.y.is_finite() {
                    lo = [
                        lo[0].min(p.x.floor() as i32),
                        lo[1].min(p.y.floor() as i32 - blades),
                    ];
                    hi = [
                        hi[0].max(p.x.ceil() as i32 + 1),
                        hi[1].max(p.y.ceil() as i32 + 1),
                    ];
                }
            }
        }
        if lo[0] >= hi[0] || lo[1] >= hi[1] {
            return Baked {
                at: [0, 0],
                width: 0,
                height: 0,
                texels: Vec::new(),
                under: Vec::new(),
                ground: Vec::new(),
                flutter: Vec::new(),
                used: self.frame,
                shaded_with: None,
                mask: Vec::new(),
            };
        }
        let (w, h) = ((hi[0] - lo[0]) as u32, (hi[1] - lo[1]) as u32);
        let mut frame = if self.under_layer {
            IsoFrame::with_under_layer(w, h)
        } else {
            IsoFrame::new(w, h)
        };
        if self.ground_layer {
            frame = frame.with_ground_layer();
        }
        let proj = IsoProjection {
            origin: Vec2::new(-lo[0] as f32, -lo[1] as f32),
            ..self.projection
        };
        // The world-fixed pixels of the chunk's ground, which tufts grow from (ISO-36).
        let mut roots = Vec::new();
        if let Some(ground) = ground {
            let tufts = self.tufts.is_some();
            frame.draw_ground(&proj, self.ground_height, |g| {
                let paint = (self.chunk_of(g.world) == key).then(|| ground(g)).flatten();
                if tufts && paint.is_some() {
                    roots.push(g.pixel);
                }
                paint
            });
        }
        let swaying = draws.iter().any(|d| d.sway.is_some()) || !roots.is_empty();
        if swaying {
            let still: Vec<Draw<'_>> = draws.iter().filter(|d| d.sway.is_none()).copied().collect();
            frame.draw(&proj, &still);
        } else {
            frame.draw(&proj, draws);
        }
        let shadows = self.shadows.as_ref().map(|(sun, receivers)| {
            (
                SunView::of(sun, proj.pixels_per_metre, casters),
                ShadowPass::new(receivers.clone()),
            )
        });
        let basis_at = proj.basis();
        let shade = |texels: &mut [Texel]| {
            if let Some((view, pass)) = &shadows {
                mark_shadows(texels, w, &basis_at, view.as_ref(), pass);
            }
        };
        let flutter = if swaying {
            self.bake_flutter(&proj, draws, &mut roots, lo, w, h, &shade)
        } else {
            Vec::new()
        };
        let [mut texels, mut under, mut ground_layer] = frame.into_all_layers();
        for layer in [&mut texels, &mut under, &mut ground_layer] {
            shade(layer);
        }
        let mut baked = Baked {
            at: lo,
            width: w,
            height: h,
            texels,
            under,
            ground: ground_layer,
            flutter,
            used: self.frame,
            shaded_with: None,
            mask: Vec::new(),
        };
        for decal in &self.decals {
            baked.apply_decal(&basis, decal);
        }
        baked.build_mask();
        baked
    }

    /// The texels of the swaying primitives, drawn a group at a time so each keeps its own
    /// ([`sway_groups`]), then the tufts grown from the ground at `roots` ([`grow_tufts`]), with
    /// their baked shadows marked by `shade`. The raster's corner is `at`.
    #[allow(clippy::too_many_arguments)]
    fn bake_flutter(
        &self,
        proj: &IsoProjection,
        draws: &[Draw<'_>],
        roots: &mut Vec<[i32; 2]>,
        at: [i32; 2],
        w: u32,
        h: u32,
        shade: &dyn Fn(&mut [Texel]),
    ) -> Vec<FlutterGroup> {
        let mut frame = IsoFrame::new(w, h);
        let mut group = Vec::new();
        let mut out = Vec::new();
        let mut keep = |frame: &IsoFrame, motion: SwayMotion| {
            let texels = frame
                .texels()
                .iter()
                .enumerate()
                .filter(|(_, t)| !t.is_empty())
                .map(|(i, t)| FlutterTexel {
                    x: (i as u32 % w) as i32,
                    y: (i as u32 / w) as i32,
                    texel: *t,
                })
                .collect();
            out.push(FlutterGroup { motion, texels });
        };
        let basis = self.projection.basis();
        for g in sway_groups(&basis, draws, self.gust.as_ref()) {
            frame.clear();
            group.clear();
            group.extend(g.draws.iter().map(|&i| draws[i]));
            frame.draw(proj, &group);
            shade(frame.texels_mut());
            keep(&frame, g.motion);
        }
        if let Some(tufts) = &self.tufts {
            let groups = grow_tufts(
                tufts,
                self.gust.as_ref(),
                &self.projection,
                self.ground_height,
                roots,
            );
            for g in groups {
                frame.clear();
                let texels = frame.texels_mut();
                for ([x, y], t) in g.texels {
                    let (x, y) = (x - at[0], y - at[1]);
                    if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
                        texels[y as usize * w as usize + x as usize] = t;
                    }
                }
                shade(frame.texels_mut());
                keep(&frame, g.motion);
            }
        }
        out
    }

    /// Empties `frame` and copies every baked chunk into it with a depth test, in key order,
    /// for a frame drawn with `proj` (the cache's projection with a whole-pixel origin). Draw
    /// the dynamic primitives over it with [`IsoFrame::draw`]: the result is the frame a full
    /// redraw of the same chunks' scenery (in key order) and the dynamic primitives gives.
    ///
    /// A frame with an under layer gets the chunks' under layers too, and one with a ground
    /// layer their ground layers (ISO-19). Swaying texels are added after the rasters, moved
    /// sideways by [`sway_offset`](crate::sway_offset) at the cache's flutter step.
    pub fn compose(&mut self, frame: &mut IsoFrame, proj: &IsoProjection) {
        self.touch();
        let at = ComposeAt::new(frame, proj, self.sway_step());
        let (top, under, ground) = frame.all_layers_mut();
        compose_rows(&self.baked, &at, 0, top, under, ground);
    }

    /// [`ChunkCache::compose`] with the frame's rows split into bands of [`BAND_ROWS`] over
    /// `jobs` (ISO-17). Each band empties its rows and composes the chunks that reach them in
    /// key order (ISO-20), so the frame is the same as [`ChunkCache::compose`]'s, texel for
    /// texel, in every kernel mode.
    pub fn compose_parallel(
        &mut self,
        jobs: &JobSystem,
        frame: &mut IsoFrame,
        proj: &IsoProjection,
    ) {
        self.touch();
        let width = frame.width() as usize;
        if width == 0 {
            return;
        }
        let at = &ComposeAt::new(frame, proj, self.sway_step());
        let baked = &self.baked;
        match frame.all_layers_mut() {
            (top, None, None) => jobs.parallel_rows(width, BAND_ROWS, top, |row, t| {
                compose_rows(baked, at, row, t, None, None)
            }),
            (top, Some(under), None) => {
                jobs.parallel_rows(width, BAND_ROWS, (top, under), |row, (t, u)| {
                    compose_rows(baked, at, row, t, Some(u), None)
                })
            }
            (top, None, Some(ground)) => {
                jobs.parallel_rows(width, BAND_ROWS, (top, ground), |row, (t, g)| {
                    compose_rows(baked, at, row, t, None, Some(g))
                })
            }
            (top, Some(under), Some(ground)) => {
                jobs.parallel_rows(width, BAND_ROWS, (top, under, ground), |row, (t, u, g)| {
                    compose_rows(baked, at, row, t, Some(u), Some(g))
                })
            }
        }
    }

    /// Marks every chunk used in this frame.
    fn touch(&mut self) {
        for b in self.baked.values_mut() {
            b.used = self.frame;
        }
    }
}

/// Where a compose writes: the frame's size, the floored origin and the flutter step.
struct ComposeAt {
    width: usize,
    fw: i32,
    fh: i32,
    origin: [i32; 2],
    /// The flutter step, or `None` to hold every swaying texel at rest (ISO-28).
    step: Option<u32>,
}

impl ComposeAt {
    fn new(frame: &IsoFrame, proj: &IsoProjection, step: Option<u32>) -> Self {
        Self {
            width: frame.width() as usize,
            fw: frame.width() as i32,
            fh: frame.height() as i32,
            origin: [proj.origin.x.floor() as i32, proj.origin.y.floor() as i32],
            step,
        }
    }
}

/// Empties a band of a frame's rows starting at frame row `y0` and composes every baked chunk
/// into it, in key order: the top layer and, when the frame keeps them, the under and ground
/// layers.
fn compose_rows(
    baked: &BTreeMap<ChunkKey, Baked>,
    at: &ComposeAt,
    y0: usize,
    top: &mut [Texel],
    mut under: Option<&mut [Texel]>,
    mut ground: Option<&mut [Texel]>,
) {
    top.fill(Texel::EMPTY);
    for layer in [under.as_deref_mut(), ground.as_deref_mut()]
        .into_iter()
        .flatten()
    {
        layer.fill(Texel::EMPTY);
    }
    let width = at.width;
    if width == 0 {
        return;
    }
    let (band_lo, band_hi) = (y0 as i32, (y0 + top.len() / width) as i32);
    let [ox, oy] = at.origin;
    for b in baked.values() {
        // The raster's corner in the frame's pixels.
        let (bx, by) = (b.at[0] + ox, b.at[1] + oy);
        let x0 = bx.max(0);
        let x1 = (bx + b.width as i32).min(at.fw);
        let y_lo = by.max(0).max(band_lo);
        let y_hi = (by + b.height as i32).min(at.fh).min(band_hi);
        if x0 < x1 && y_lo < y_hi {
            // Only the layers the mask names are read: most pixels hold a top texel that is
            // also the ground texel, and no under texel (ISO-20).
            for y in y_lo..y_hi {
                let src = ((y - by) as usize) * b.width as usize;
                let dst = (y - band_lo) as usize * width;
                for x in x0..x1 {
                    let si = src + (x - bx) as usize;
                    let di = dst + x as usize;
                    let m = b.mask[si];
                    if m == 0 {
                        continue;
                    }
                    if m & Baked::TOP != 0 {
                        let s = &b.texels[si];
                        insert(&mut top[di], under.as_deref_mut().map(|u| &mut u[di]), *s);
                        if m & Baked::GROUND_IS_TOP != 0
                            && let Some(g) = ground.as_deref_mut()
                            && s.depth > g[di].depth
                        {
                            g[di] = *s;
                        }
                    }
                    if m & Baked::UNDER != 0
                        && let Some(u) = under.as_deref_mut()
                    {
                        insert(&mut top[di], Some(&mut u[di]), b.under[si]);
                    }
                    if m & Baked::GROUND != 0
                        && let Some(g) = ground.as_deref_mut()
                        && b.ground[si].depth > g[di].depth
                    {
                        g[di] = b.ground[si];
                    }
                }
            }
        }
        // The swaying texels, a group at a time and a run at a time: each destination row of
        // the band takes its run's offset, from the source rows that offset away; a group's
        // texels are in row order (ISO-20, ISO-36).
        let band_hi = band_hi.min(at.fh);
        for g in &b.flutter {
            if g.texels.is_empty() {
                continue;
            }
            for (run, [dx, dy]) in g.motion.offsets(at.step) {
                let d0 = run.rows[0].saturating_add(oy).max(band_lo);
                let d1 = run.rows[1].saturating_add(oy).min(band_hi);
                if d0 >= d1 {
                    continue;
                }
                // The raster rows that land on frame rows d0..d1.
                let (s0, s1) = (d0 - dy - by, d1 - dy - by);
                let first = g.texels.partition_point(|f| f.y < s0);
                let last = first + g.texels[first..].partition_point(|f| f.y < s1);
                for f in &g.texels[first..last] {
                    let x = bx + f.x + dx;
                    if x < 0 || x >= at.fw {
                        continue;
                    }
                    let di = (by + f.y + dy - band_lo) as usize * width + x as usize;
                    insert(
                        &mut top[di],
                        under.as_deref_mut().map(|u| &mut u[di]),
                        f.texel,
                    );
                }
            }
        }
    }
}

/// Draws an exploration mask (TILE-08) over a drawn frame as a dither: a pixel whose seen
/// value (0 to 255) is below its Bayer threshold turns to `fog`. The value is read at the
/// texel's [`Texel::anchor`] when it has one (ISO-08), so an anchored object fogs whole, and at
/// its ground point otherwise. Unseen ground is hidden, seen ground shows, and the edge between
/// them dithers. Call after the shading.
pub fn draw_explore_mask(
    frame: &mut IsoFrame,
    proj: &IsoProjection,
    mask: &ExploreMask,
    fog: Rgba8,
) {
    let basis = proj.basis();
    let origin = [proj.origin.x.floor() as i32, proj.origin.y.floor() as i32];
    let w = frame.width().max(1);
    for (i, t) in frame.texels_mut().iter_mut().enumerate() {
        if t.is_empty() {
            continue;
        }
        let (x, y) = (i as u32 % w, i as u32 / w);
        let p = match t.anchor {
            Some(a) => a,
            None => {
                let p = world_point(&basis, x, y, t.depth);
                Vec2::new(p.x, p.y)
            }
        };
        if unseen(mask, p, x, y, origin) {
            t.color = fog;
        }
    }
}
