//! Water bodies as data: the ocean, lakes, pools and rivers, and their compiled forms that
//! answer "is this point in me, and where is my surface".

use std::collections::BTreeMap;

use euc_math::{DAabb, DVec3, Spline, SplineKind as CurveKind, Vec3, WorldPos};
use euc_terrain::{SplineKind, SplineRoad};

use crate::WaterError;

/// Identifies a water body in a [`crate::WaterWorld`]. The caller picks it (from the body's
/// authored data or its entity), so server and clients name a body alike whatever order the
/// bodies streamed in.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct WaterBodyId(pub u32);

/// What kind of water a body is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum WaterBodyKind {
    Ocean,
    River,
    Lake,
    Pool,
}

/// Most outline points a lake or pool may have.
pub const MAX_OUTLINE_POINTS: usize = 65_536;
/// Most control points a river may have.
pub const MAX_RIVER_POINTS: usize = 4_096;
/// Widest a river may be, in metres.
pub const MAX_RIVER_WIDTH_M: f32 = 1_024.0;
/// Metres between the points a river's curve is cut into: the spec's 2 m flow-map texel.
pub const RIVER_STEP_M: f32 = 2.0;

/// One control point of a river.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RiverPoint {
    /// On the centre line, at the water's surface.
    pub pos: WorldPos,
    pub width_m: f32,
    /// From the surface down to the bed on the centre line, where no bed is known.
    pub depth_m: f32,
    /// The current on the centre line, along the river in the order its points run.
    pub speed_mps: f32,
}

/// A water body's shape.
#[derive(Clone, PartialEq, Debug)]
pub enum WaterShape {
    /// The world's ocean (its settings are the world's), everywhere.
    Ocean,
    /// A still body with a flat surface at `level_m` inside `outline`.
    Lake(StillWater),
    /// A small still body; it differs from a lake only in what is drawn (no wind waves).
    Pool(StillWater),
    /// Flowing water along a centripetal Catmull-Rom curve through `points`, the curve terrain
    /// splines use.
    River { points: Vec<RiverPoint> },
}

/// A lake or pool.
#[derive(Clone, PartialEq, Debug)]
pub struct StillWater {
    /// The shore on the ground plane, `[x, z]` in world metres; either winding. Holes are
    /// not supported: an island is a body of its own or dry ground under the bed.
    pub outline: Vec<[f64; 2]>,
    pub level_m: f64,
    /// From the surface to the bed, where no bed is known.
    pub depth_m: f32,
}

impl WaterShape {
    pub fn kind(&self) -> WaterBodyKind {
        match self {
            WaterShape::Ocean => WaterBodyKind::Ocean,
            WaterShape::Lake(_) => WaterBodyKind::Lake,
            WaterShape::Pool(_) => WaterBodyKind::Pool,
            WaterShape::River { .. } => WaterBodyKind::River,
        }
    }

    /// A river along a terrain river spline (TERR-07): the cook flattens the ground to the
    /// spline's height, so that is the river's bed on its centre line, and the water stands
    /// `depth_m` above it. The spline's width is the river's.
    pub fn river_from_spline(
        spline: &SplineRoad,
        depth_m: f32,
        speed_mps: f32,
    ) -> Result<WaterShape, WaterError> {
        if spline.kind != SplineKind::River {
            return Err(WaterError::BadShape("the spline is not a river"));
        }
        let points = spline
            .points
            .iter()
            .map(|p| RiverPoint {
                pos: WorldPos(DVec3::new(
                    p.pos.0.x,
                    p.pos.0.y + f64::from(depth_m),
                    p.pos.0.z,
                )),
                width_m: p.width_m,
                depth_m,
                speed_mps,
            })
            .collect();
        let shape = WaterShape::River { points };
        shape.validate()?;
        Ok(shape)
    }

    /// Checks the shape can be compiled.
    pub fn validate(&self) -> Result<(), WaterError> {
        match self {
            WaterShape::Ocean => Ok(()),
            WaterShape::Lake(still) | WaterShape::Pool(still) => {
                if still.outline.len() < 3 {
                    return Err(WaterError::BadShape(
                        "an outline has fewer than three points",
                    ));
                }
                if still.outline.len() > MAX_OUTLINE_POINTS {
                    return Err(WaterError::BadShape(
                        "an outline has more than 65,536 points",
                    ));
                }
                if still
                    .outline
                    .iter()
                    .any(|p| !(p[0].is_finite() && p[1].is_finite()))
                {
                    return Err(WaterError::BadShape("an outline point is not finite"));
                }
                if !still.level_m.is_finite() {
                    return Err(WaterError::BadShape("a level is not finite"));
                }
                if !(still.depth_m.is_finite() && still.depth_m >= 0.0) {
                    return Err(WaterError::BadShape("a depth is negative"));
                }
                Ok(())
            }
            WaterShape::River { points } => {
                if points.len() < 2 {
                    return Err(WaterError::BadShape("a river has fewer than two points"));
                }
                if points.len() > MAX_RIVER_POINTS {
                    return Err(WaterError::BadShape("a river has more than 4,096 points"));
                }
                for p in points {
                    let v = p.pos.0;
                    if !(v.x.is_finite() && v.y.is_finite() && v.z.is_finite()) {
                        return Err(WaterError::BadShape("a river point is not finite"));
                    }
                    if !(p.width_m > 0.0 && p.width_m <= MAX_RIVER_WIDTH_M) {
                        return Err(WaterError::BadShape(
                            "a river width is outside 0 to 1,024 m",
                        ));
                    }
                    if !(p.depth_m.is_finite() && p.depth_m >= 0.0) {
                        return Err(WaterError::BadShape("a river depth is negative"));
                    }
                    if !p.speed_mps.is_finite() {
                        return Err(WaterError::BadShape("a river speed is not finite"));
                    }
                }
                for pair in points.windows(2) {
                    let (a, b) = (pair[0].pos.0, pair[1].pos.0);
                    if a.x == b.x && a.z == b.z {
                        return Err(WaterError::BadShape(
                            "two river points in a row share a place",
                        ));
                    }
                }
                Ok(())
            }
        }
    }
}

/// An authored water body. What it looks like (material, absorption, scattering, flow map)
/// is the renderer's, keyed by the same [`WaterBodyId`]; the query reads only this.
#[derive(Clone, PartialEq, Debug)]
pub struct WaterBody {
    pub shape: WaterShape,
    /// Where bodies overlap, the greater priority wins; then the higher surface; then the
    /// greater id. A river flowing into the sea is given a priority above the ocean's.
    pub priority: i16,
}

impl WaterBody {
    pub fn new(shape: WaterShape) -> WaterBody {
        let priority = match shape.kind() {
            WaterBodyKind::Ocean => 0,
            WaterBodyKind::Lake => 1,
            WaterBodyKind::River => 2,
            WaterBodyKind::Pool => 3,
        };
        WaterBody { shape, priority }
    }

    pub fn kind(&self) -> WaterBodyKind {
        self.shape.kind()
    }
}

/// What a body says about a point inside it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct BodyHit {
    pub surface_m: f64,
    pub normal: Vec3,
    pub flow: Vec3,
    pub depth_m: f32,
}

/// A lake or pool ready to test points against.
#[derive(Clone, Debug)]
pub(crate) struct CompiledStill {
    outline: Vec<[f64; 2]>,
    level_m: f64,
    depth_m: f32,
}

impl CompiledStill {
    fn hit(&self, x: f64, z: f64) -> Option<BodyHit> {
        // Even-odd crossings of a ray toward +X.
        let mut inside = false;
        let n = self.outline.len();
        let mut j = n - 1;
        for i in 0..n {
            let [xi, zi] = self.outline[i];
            let [xj, zj] = self.outline[j];
            if (zi > z) != (zj > z) {
                let cross = xi + (z - zi) / (zj - zi) * (xj - xi);
                if x < cross {
                    inside = !inside;
                }
            }
            j = i;
        }
        inside.then_some(BodyHit {
            surface_m: self.level_m,
            normal: Vec3::Y,
            flow: Vec3::ZERO,
            depth_m: self.depth_m,
        })
    }
}

/// One cut point of a river's curve.
#[derive(Clone, Copy, Debug)]
struct RiverSample {
    x: f64,
    y: f64,
    z: f64,
    half_width: f64,
    depth_m: f32,
    speed_mps: f32,
}

/// Metres per cell of a river's segment index.
const RIVER_CELL_M: f64 = 32.0;

/// A river cut into short straight segments, with an index from ground cells to the segments
/// that reach them.
#[derive(Clone, Debug)]
pub(crate) struct CompiledRiver {
    samples: Vec<RiverSample>,
    cells: BTreeMap<(i64, i64), Vec<u32>>,
}

impl CompiledRiver {
    fn new(points: &[RiverPoint]) -> Result<CompiledRiver, WaterError> {
        let anchor = points[0].pos;
        let local: Vec<Vec3> = points.iter().map(|p| p.pos.relative_to(anchor)).collect();
        let spline = Spline::new(CurveKind::CatmullRomCentripetal, local)
            .map_err(|_| WaterError::BadShape("a river's curve cannot be built"))?
            .with_anchor(anchor);
        let length = spline.length();
        let steps = ((length / RIVER_STEP_M).ceil() as usize).max(1);
        let spans = (points.len() - 1) as f32;
        let mut samples = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let d = length * i as f32 / steps as f32;
            let t = spline.t_at_distance(d);
            let p = spline.sample_world(t);
            // Width, depth and speed run linearly between control points.
            let s = (t * spans).clamp(0.0, spans);
            let k = (s.floor() as usize).min(points.len() - 2);
            let f = s - k as f32;
            let lerp = |a: f32, b: f32| a + (b - a) * f;
            let (a, b) = (&points[k], &points[k + 1]);
            samples.push(RiverSample {
                x: p.0.x,
                y: p.0.y,
                z: p.0.z,
                half_width: f64::from(lerp(a.width_m, b.width_m)) * 0.5,
                depth_m: lerp(a.depth_m, b.depth_m),
                speed_mps: lerp(a.speed_mps, b.speed_mps),
            });
        }
        // Drop repeats (a curve that doubles back can cut two points in one place).
        samples.dedup_by(|b, a| a.x == b.x && a.z == b.z);
        if samples.len() < 2 {
            return Err(WaterError::BadShape("a river has no length"));
        }
        let mut cells: BTreeMap<(i64, i64), Vec<u32>> = BTreeMap::new();
        for (i, pair) in samples.windows(2).enumerate() {
            let reach = pair[0].half_width.max(pair[1].half_width);
            let (lo_x, hi_x) = (
                pair[0].x.min(pair[1].x) - reach,
                pair[0].x.max(pair[1].x) + reach,
            );
            let (lo_z, hi_z) = (
                pair[0].z.min(pair[1].z) - reach,
                pair[0].z.max(pair[1].z) + reach,
            );
            for cx in cell_of(lo_x)..=cell_of(hi_x) {
                for cz in cell_of(lo_z)..=cell_of(hi_z) {
                    cells.entry((cx, cz)).or_default().push(i as u32);
                }
            }
        }
        Ok(CompiledRiver { samples, cells })
    }

    fn hit(&self, x: f64, z: f64) -> Option<BodyHit> {
        let segments = self.cells.get(&(cell_of(x), cell_of(z)))?;
        let last = self.samples.len() - 2;
        // The nearest point of the centre line.
        let mut best: Option<(f64, usize, f64, f64)> = None;
        for &i in segments {
            let i = i as usize;
            let (a, b) = (&self.samples[i], &self.samples[i + 1]);
            let (ex, ez) = (b.x - a.x, b.z - a.z);
            let len2 = ex * ex + ez * ez;
            let raw = ((x - a.x) * ex + (z - a.z) * ez) / len2;
            let u = raw.clamp(0.0, 1.0);
            let (px, pz) = (a.x + ex * u - x, a.z + ez * u - z);
            let dist = (px * px + pz * pz).sqrt();
            if best.is_none_or(|(d, _, _, _)| dist < d) {
                best = Some((dist, i, u, raw));
            }
        }
        let (dist, i, u, raw) = best?;
        // Nearest to an end of the river from beyond it: outside, however close.
        if (i == 0 && raw < 0.0) || (i == last && raw > 1.0) {
            return None;
        }
        let (a, b) = (&self.samples[i], &self.samples[i + 1]);
        let half = a.half_width + (b.half_width - a.half_width) * u;
        if dist > half {
            return None;
        }
        let surface_m = a.y + (b.y - a.y) * u;
        let (ex, ey, ez) = (b.x - a.x, b.y - a.y, b.z - a.z);
        let run = (ex * ex + ez * ez).sqrt();
        // The surface falls along the river and is level across it.
        let slope = ey / run;
        let (tx, tz) = (ex / run, ez / run);
        let normal = Vec3::new((-slope * tx) as f32, 1.0, (-slope * tz) as f32).normalize_or_zero();
        // The current: fastest on the centre line, still at the banks (a parabola across).
        let across = (dist / half).min(1.0);
        let profile = 1.0 - across * across;
        let speed = f64::from(a.speed_mps + (b.speed_mps - a.speed_mps) * u as f32) * profile;
        let len = (ex * ex + ey * ey + ez * ez).sqrt();
        let flow = Vec3::new(
            (ex / len * speed) as f32,
            (ey / len * speed) as f32,
            (ez / len * speed) as f32,
        );
        let depth = f64::from(a.depth_m + (b.depth_m - a.depth_m) * u as f32) * profile;
        Some(BodyHit {
            surface_m,
            normal,
            flow,
            depth_m: depth as f32,
        })
    }
}

fn cell_of(v: f64) -> i64 {
    (v / RIVER_CELL_M).floor() as i64
}

/// A body ready to sample.
#[derive(Clone, Debug)]
pub(crate) enum Compiled {
    Ocean,
    Still(CompiledStill),
    River(CompiledRiver),
}

impl Compiled {
    pub fn new(shape: &WaterShape) -> Result<Compiled, WaterError> {
        shape.validate()?;
        Ok(match shape {
            WaterShape::Ocean => Compiled::Ocean,
            WaterShape::Lake(still) | WaterShape::Pool(still) => Compiled::Still(CompiledStill {
                outline: still.outline.clone(),
                level_m: still.level_m,
                depth_m: still.depth_m,
            }),
            WaterShape::River { points } => Compiled::River(CompiledRiver::new(points)?),
        })
    }

    /// The hit for a still body or a river; the ocean is sampled by the world.
    pub fn hit(&self, x: f64, z: f64) -> Option<BodyHit> {
        match self {
            Compiled::Ocean => None,
            Compiled::Still(still) => still.hit(x, z),
            Compiled::River(river) => river.hit(x, z),
        }
    }

    /// Bounds of a still body or river, from the bed to the surface. `None` for the ocean.
    pub fn bounds(&self) -> Option<DAabb> {
        let at = |x, y, z| WorldPos(DVec3::new(x, y, z));
        match self {
            Compiled::Ocean => None,
            Compiled::Still(s) => {
                let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
                for p in &s.outline {
                    lo = [lo[0].min(p[0]), lo[1].min(p[1])];
                    hi = [hi[0].max(p[0]), hi[1].max(p[1])];
                }
                Some(DAabb {
                    min: at(lo[0], s.level_m - f64::from(s.depth_m), lo[1]),
                    max: at(hi[0], s.level_m, hi[1]),
                })
            }
            Compiled::River(r) => {
                let mut lo = [f64::MAX; 3];
                let mut hi = [f64::MIN; 3];
                for s in &r.samples {
                    lo = [
                        lo[0].min(s.x - s.half_width),
                        lo[1].min(s.y - f64::from(s.depth_m)),
                        lo[2].min(s.z - s.half_width),
                    ];
                    hi = [
                        hi[0].max(s.x + s.half_width),
                        hi[1].max(s.y),
                        hi[2].max(s.z + s.half_width),
                    ];
                }
                Some(DAabb {
                    min: at(lo[0], lo[1], lo[2]),
                    max: at(hi[0], hi[1], hi[2]),
                })
            }
        }
    }
}
