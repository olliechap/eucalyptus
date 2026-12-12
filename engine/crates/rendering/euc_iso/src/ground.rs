//! The ground pass (ISO-10): a plane under everything, coloured per pixel by the game, with
//! animated ground (water) recoloured each frame without tracing it again.

use std::collections::BTreeMap;

use euc_math::{HashRng, StreamId, Vec2, Vec3};

use std::sync::atomic::{AtomicU32, Ordering};

use euc_kernel::JobSystem;

use crate::bake::SwayMotion;
use crate::frame::{
    insert, sway_level, world_point, Gust, IsoFrame, IsoImage, Paint, Rgba8, Sway, Texel, BAND_ROWS,
};
use crate::projection::{IsoBasis, IsoProjection};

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
    /// texels recoloured. A pixel whose layers hold the same ground texel asks `color` once for
    /// it (ISO-20).
    pub fn repaint_animated(
        &mut self,
        proj: &IsoProjection,
        mut color: impl FnMut(GroundSample) -> Option<Paint>,
    ) -> u32 {
        let w = self.width() as usize;
        if w == 0 {
            return 0;
        }
        let at = RepaintAt::new(proj);
        let (top, under, ground) = self.all_layers_mut();
        repaint_rows(&at, 0, w, top, under, ground, &mut color)
    }

    /// [`IsoFrame::repaint_animated`] with the frame's rows split into bands of [`BAND_ROWS`]
    /// over `jobs` (ISO-20), so `color` is called from several threads. Each texel is
    /// recoloured on its own, so the frame is the same in every kernel mode when `color`
    /// depends only on its sample.
    pub fn repaint_animated_parallel(
        &mut self,
        jobs: &JobSystem,
        proj: &IsoProjection,
        color: impl Fn(GroundSample) -> Option<Paint> + Sync,
    ) -> u32 {
        let w = self.width() as usize;
        if w == 0 {
            return 0;
        }
        let at = &RepaintAt::new(proj);
        let color = &color;
        let count = &AtomicU32::new(0);
        let add = |n: u32| {
            count.fetch_add(n, Ordering::Relaxed);
        };
        match self.all_layers_mut() {
            (top, None, None) => jobs.parallel_rows(w, BAND_ROWS, top, |y0, t| {
                add(repaint_rows(at, y0, w, t, None, None, &mut |g| color(g)))
            }),
            (top, Some(under), None) => {
                jobs.parallel_rows(w, BAND_ROWS, (top, under), |y0, (t, u)| {
                    add(repaint_rows(at, y0, w, t, Some(u), None, &mut |g| color(g)))
                })
            }
            (top, None, Some(ground)) => {
                jobs.parallel_rows(w, BAND_ROWS, (top, ground), |y0, (t, g)| {
                    add(repaint_rows(at, y0, w, t, None, Some(g), &mut |g| color(g)))
                })
            }
            (top, Some(under), Some(ground)) => {
                jobs.parallel_rows(w, BAND_ROWS, (top, under, ground), |y0, (t, u, g)| {
                    add(repaint_rows(at, y0, w, t, Some(u), Some(g), &mut |g| {
                        color(g)
                    }))
                })
            }
        }
        count.load(Ordering::Relaxed)
    }
}

/// What a repaint reads besides the texels: the projection's basis and floored origin.
struct RepaintAt {
    basis: IsoBasis,
    origin: [i32; 2],
}

impl RepaintAt {
    fn new(proj: &IsoProjection) -> Self {
        Self {
            basis: proj.basis(),
            origin: floored(proj),
        }
    }
}

/// Recolours the animated texels of a band of rows starting at frame row `y0`, in every layer
/// given. A texel at the depth of one already recoloured at the pixel has the same sample, so
/// it takes the same paint without asking `color` again. Returns the texels recoloured.
fn repaint_rows(
    at: &RepaintAt,
    y0: usize,
    width: usize,
    top: &mut [Texel],
    mut under: Option<&mut [Texel]>,
    mut ground: Option<&mut [Texel]>,
    color: &mut dyn FnMut(GroundSample) -> Option<Paint>,
) -> u32 {
    let mut count = 0;
    for i in 0..top.len() {
        // The last sample asked at this pixel: its depth and the paint it gave.
        let mut memo: Option<(f32, Option<Paint>)> = None;
        let layers = [
            Some(&mut top[i]),
            under.as_deref_mut().map(|u| &mut u[i]),
            ground.as_deref_mut().map(|g| &mut g[i]),
        ];
        for t in layers.into_iter().flatten() {
            if t.flags & Texel::ANIMATED == 0 || t.is_empty() {
                continue;
            }
            let paint = match memo {
                Some((depth, paint)) if depth == t.depth => paint,
                _ => {
                    let (x, y) = ((i % width) as u32, (y0 + i / width) as u32);
                    let p = world_point(&at.basis, x, y, t.depth);
                    let paint = color(GroundSample {
                        world: Vec2::new(p.x, p.y),
                        pixel: [x as i32 - at.origin[0], y as i32 - at.origin[1]],
                    });
                    memo = Some((t.depth, paint));
                    paint
                }
            };
            if let Some(paint) = paint {
                t.color = paint.color();
                t.paint = paint.code();
                // A new colour is shaded (and tinted, ISO-30) again.
                t.flags &= !Texel::SHADED;
                count += 1;
            }
        }
    }
    count
}

/// Grass tufts grown from baked ground (ISO-36): at bake, a ground texel chosen by a seeded hash
/// of its world-fixed pixel grows a blade a few pixels tall straight up the screen, swaying as
/// [`crate::SwayShape::Bend`] from its foot, so the ground under it never moves and the tip moves the
/// most. A [`crate::ChunkCache`] or [`crate::GpuChunkCache`] with tufts grows them over the
/// ground of [`crate::ChunkCache::update_with_ground`]. The hash reads only the pixel and the
/// seed, so a chunk baked again, or a pixel on a chunk's edge, grows the same tuft. The engine
/// has no default: the shares, heights and paints are the game's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tufts {
    /// The share of ground texels that grow a tuft, 0 to 1.
    pub share: f32,
    /// The least and the most pixels a blade stands above its ground texel; each blade's height
    /// is hashed between them.
    pub height: [u8; 2],
    /// The share of tufts that bloom, 0 to 1: their tip is painted [`Tufts::bloom`].
    pub bloom_share: f32,
    /// How far a tip sways either way, in pixels ([`Sway::amplitude`], 63 or less); 0 holds the
    /// grass still.
    pub amplitude: u8,
    pub seed: u64,
    /// The paint of a blade. A ramp paint shades as ground does: a blade faces up.
    pub blade: Paint,
    /// The paint of a bloom's tip.
    pub bloom: Paint,
}

/// One group of tuft texels that move alike: a phase and a level (ISO-36). Each pixel holds one
/// texel, the nearest of the group's (the first of equals), in row order.
pub(crate) struct TuftGroup {
    pub(crate) motion: SwayMotion,
    /// Unshifted screen pixels and their texels.
    pub(crate) texels: Vec<([i32; 2], Texel)>,
}

/// Grows `tufts` from the ground texels at the world-fixed pixels `roots` of ground at
/// `ground_height` seen through `cache` (whose origin is ignored), each phase from `gust` when
/// there is one and from the hash otherwise. Sorts `roots`.
pub(crate) fn grow_tufts(
    tufts: &Tufts,
    gust: Option<&Gust>,
    cache: &IsoProjection,
    ground_height: f32,
    roots: &mut Vec<[i32; 2]>,
) -> Vec<TuftGroup> {
    roots.sort_by_key(|p| (p[1], p[0]));
    roots.dedup();
    let proj = IsoProjection {
        origin: Vec2::ZERO,
        ..*cache
    };
    let basis = proj.basis();
    let ppm = proj.pixels_per_metre;
    // As a sprite's card: a pixel up the screen is this much nearer.
    let rise = if basis.cos_pitch > 0.01 && ppm > 0.0 {
        basis.sin_pitch / (ppm * basis.cos_pitch)
    } else {
        0.0
    };
    let amplitude = tufts.amplitude;
    let period = (4 * amplitude as u64).clamp(1, 256);
    let [lo, hi] = [
        tufts.height[0].min(tufts.height[1]),
        tufts.height[0].max(tufts.height[1]),
    ];
    let rng = HashRng::new(tufts.seed);
    let stream = StreamId::from_name("euc_iso.tufts");
    let unit = |v: u64| (v >> 40) as f32 / (1u64 << 24) as f32;
    // By phase and level.
    type Placed = Vec<([i32; 2], Texel)>;
    let mut groups: BTreeMap<(u8, u8), Placed> = BTreeMap::new();
    // A share that is not a number grows none.
    let share = if tufts.share.is_finite() {
        tufts.share
    } else {
        0.0
    };
    for &[x, y] in roots.iter() {
        let h = rng.u64(x as u32 as u64, y as u32 as u64, stream);
        if unit(h) >= share {
            continue;
        }
        let h2 = rng.u64(x as u32 as u64, (y as u32 as u64) | (1 << 32), stream);
        let height = lo + (h2 % (hi as u64 - lo as u64 + 1)) as u8;
        if height == 0 {
            continue;
        }
        let bloom = unit(h2.rotate_left(24)) < tufts.bloom_share;
        let g = basis.screen_to_plane(Vec2::new(x as f32 + 0.5, y as f32 + 0.5), ground_height);
        if !g.x.is_finite() || !g.y.is_finite() {
            continue;
        }
        let phase = match gust {
            Some(gust) => gust.phase_at(g, amplitude),
            None => ((h >> 8) % period) as u8,
        };
        // Ground depth hangs on the screen row alone (screen x runs across the view), so it is
        // taken at the row's first pixel: blades whose feet share a row tie exactly, and both
        // caches break the tie alike, the earlier group winning.
        let row = basis.screen_to_plane(Vec2::new(0.5, y as f32 + 0.5), ground_height);
        let depth = basis.depth(Vec3::new(row.x, row.y, ground_height));
        if !depth.is_finite() {
            continue;
        }
        for k in 1..=height {
            let paint = if bloom && k == height {
                tufts.bloom
            } else {
                tufts.blade
            };
            let level = sway_level(k as i32, height as i32, amplitude);
            groups.entry((phase, level)).or_default().push((
                [x, y - k as i32],
                Texel {
                    color: paint.color(),
                    depth: depth + rise * k as f32,
                    normal: [0, 0, 127],
                    paint: paint.code(),
                    ..Texel::EMPTY
                },
            ));
        }
    }
    groups
        .into_iter()
        .map(|((phase, level), mut texels)| {
            // Stable: of a pixel's texels, the first nearest stays.
            texels.sort_by_key(|(p, _)| (p[1], p[0]));
            let mut kept: Vec<([i32; 2], Texel)> = Vec::with_capacity(texels.len());
            for (p, t) in texels {
                match kept.last_mut() {
                    Some((q, k)) if *q == p => {
                        if t.depth > k.depth {
                            *k = t;
                        }
                    }
                    _ => kept.push((p, t)),
                }
            }
            TuftGroup {
                motion: SwayMotion::whole(Sway::bend(phase, amplitude), level),
                texels: kept,
            }
        })
        .collect()
}
