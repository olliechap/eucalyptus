//! Chunk baking: static scenery drawn once per world chunk into a cached raster the first time
//! the chunk comes near the view, kept under a memory budget, and composed each frame under
//! the dynamic primitives.

use std::collections::BTreeMap;

use euc_math::Vec2;
use euc_tilemap::ExploreMask;

use crate::frame::{Draw, IsoFrame, Rgba8, Texel};
use crate::projection::IsoProjection;
use crate::shade::bayer_threshold;

/// A square chunk of the ground plane, by its index: chunk (`x`, `y`) covers
/// `[x·size, (x+1)·size) × [y·size, (y+1)·size)` metres.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChunkKey {
    pub x: i32,
    pub y: i32,
}

/// One chunk's static scenery drawn at the cache's projection, in unshifted screen pixels.
#[derive(Clone, Debug)]
struct Baked {
    /// The raster's top-left corner, unshifted screen pixels.
    at: [i32; 2],
    width: u32,
    height: u32,
    texels: Vec<Texel>,
    /// The frame it was last composed in.
    used: u64,
}

impl Baked {
    fn bytes(&self) -> usize {
        self.texels.len() * std::mem::size_of::<Texel>()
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

/// Cached rasters of static scenery by chunk.
///
/// The rasters are drawn with the cache's projection with its origin at zero, so they stay
/// valid while the camera scrolls by whole pixels ([`crate::IsoCamera`] snaps to them): a frame
/// whose projection differs in anything but a whole-pixel origin needs a [`ChunkCache::clear`].
/// Each primitive belongs to the one chunk the game lists it under, and that chunk's raster
/// covers all of its pixels, so a primitive crossing a chunk edge is drawn once.
pub struct ChunkCache {
    projection: IsoProjection,
    chunk_size: f32,
    /// The tallest scenery above the ground, metres: how far up the screen a chunk's
    /// primitives may reach, used to find the chunks near the view.
    max_height: f32,
    budget_bytes: usize,
    baked: BTreeMap<ChunkKey, Baked>,
    frame: u64,
}

impl ChunkCache {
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
        }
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

    /// Drops one chunk's raster, so the next update redraws it.
    pub fn invalidate(&mut self, key: ChunkKey) {
        self.baked.remove(&key);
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
        mut scenery: impl FnMut(ChunkKey, &mut Vec<Draw<'s>>),
    ) -> BakeReport {
        self.frame += 1;
        let near = self.chunks_near(proj, view, margin);
        let mut report = BakeReport::default();
        let mut draws: Vec<Draw<'s>> = Vec::new();
        for &key in &near {
            if let Some(b) = self.baked.get_mut(&key) {
                b.used = self.frame;
                continue;
            }
            draws.clear();
            scenery(key, &mut draws);
            let baked = self.bake(&draws);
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

    fn bake(&self, draws: &[Draw<'_>]) -> Baked {
        // A raster covering every pixel the primitives reach.
        let basis = self.projection.basis();
        let (mut lo, mut hi) = ([i32::MAX; 2], [i32::MIN; 2]);
        for d in draws {
            if let Some([x0, y0, x1, y1]) = crate::frame::screen_bounds(&basis, &d.prim) {
                lo = [lo[0].min(x0), lo[1].min(y0)];
                hi = [hi[0].max(x1), hi[1].max(y1)];
            }
        }
        if lo[0] >= hi[0] || lo[1] >= hi[1] {
            return Baked {
                at: [0, 0],
                width: 0,
                height: 0,
                texels: Vec::new(),
                used: self.frame,
            };
        }
        let (w, h) = ((hi[0] - lo[0]) as u32, (hi[1] - lo[1]) as u32);
        let mut frame = IsoFrame::new(w, h);
        let proj = IsoProjection {
            origin: Vec2::new(-lo[0] as f32, -lo[1] as f32),
            ..self.projection
        };
        frame.draw(&proj, draws);
        Baked {
            at: lo,
            width: w,
            height: h,
            texels: frame.texels().to_vec(),
            used: self.frame,
        }
    }

    /// Empties `frame` and copies every baked chunk into it with a depth test, in key order,
    /// for a frame drawn with `proj` (the cache's projection with a whole-pixel origin). Draw
    /// the dynamic primitives over it with [`IsoFrame::draw`]: the result is the frame a full
    /// redraw of the same chunks' scenery (in key order) and the dynamic primitives gives.
    pub fn compose(&mut self, frame: &mut IsoFrame, proj: &IsoProjection) {
        frame.clear();
        let (fw, fh) = (frame.width() as i32, frame.height() as i32);
        let (ox, oy) = (proj.origin.x.floor() as i32, proj.origin.y.floor() as i32);
        let width = frame.width() as usize;
        for b in self.baked.values_mut() {
            b.used = self.frame;
            // The raster's corner in this frame's pixels.
            let (bx, by) = (b.at[0] + ox, b.at[1] + oy);
            let x0 = bx.max(0);
            let x1 = (bx + b.width as i32).min(fw);
            let y0 = by.max(0);
            let y1 = (by + b.height as i32).min(fh);
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            let texels = frame.texels_mut();
            for y in y0..y1 {
                let src = ((y - by) as usize) * b.width as usize;
                let dst = y as usize * width;
                for x in x0..x1 {
                    let s = &b.texels[src + (x - bx) as usize];
                    let d = &mut texels[dst + x as usize];
                    if s.depth > d.depth {
                        *d = *s;
                    }
                }
            }
        }
    }
}

/// Draws an exploration mask (TILE-08) over a drawn frame as a dither: a pixel whose ground
/// point's seen value (0 to 255) is below its Bayer threshold turns to `fog`. Unseen ground is
/// hidden, seen ground shows, and the edge between them dithers. Call after the shading.
pub fn draw_explore_mask(
    frame: &mut IsoFrame,
    proj: &IsoProjection,
    mask: &ExploreMask,
    fog: Rgba8,
) {
    let basis = proj.basis();
    let origin = [proj.origin.x.floor() as i32, proj.origin.y.floor() as i32];
    let (w, h) = (frame.width(), frame.height());
    let mut hide = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let Some(p) = frame.world_at(&basis, x, y) else {
                continue;
            };
            let seen = mask.value_at(Vec2::new(p.x, p.y)) as f32 / 255.0;
            if seen < bayer_threshold(x, y, origin) {
                hide.push((y * w + x) as usize);
            }
        }
    }
    let texels = frame.texels_mut();
    for i in hide {
        texels[i].color = fog;
    }
}
