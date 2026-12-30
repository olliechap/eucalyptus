//! Water bodies as data: the ocean, lakes, pools and rivers, and their compiled forms that
//! answer "is this point in me, and where is my surface".

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_math::{DAabb, DVec3, Spline, SplineKind as CurveKind, Vec3, WorldPos};
use euc_terrain::{SplineKind, SplineRoad};

use crate::rocks::{PlacedRock, RiverRock, Rocks};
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
/// Metres between the points a river's curve is cut into.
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

/// An authored water body. What it looks like (material, absorption, scattering)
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

    /// A lake: flat water at `level_m` inside `outline` (`[x, z]` corners in world metres,
    /// either winding), `depth_m` deep where no bed is known.
    pub fn lake(outline: Vec<[f64; 2]>, level_m: f64, depth_m: f32) -> WaterBody {
        WaterBody::new(WaterShape::Lake(StillWater {
            outline,
            level_m,
            depth_m,
        }))
    }

    /// A pool: as [`WaterBody::lake`], with a pool's priority.
    pub fn pool(outline: Vec<[f64; 2]>, level_m: f64, depth_m: f32) -> WaterBody {
        WaterBody::new(WaterShape::Pool(StillWater {
            outline,
            level_m,
            depth_m,
        }))
    }

    pub fn kind(&self) -> WaterBodyKind {
        self.shape.kind()
    }
}

/// One move of a body: a straight line from `from_m` at `from_tick` to `to_m` at `to_tick`, in
/// metres above its authored surface. The body then stays there until the next key begins, and
/// a next key that begins before `to_tick` cuts the line short.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RiseKey {
    pub from_tick: u64,
    /// The rise the move starts from. For a move at once, where `to_tick` is `from_tick`, it is
    /// the rise at the tick before. Before a body's first key it has this rise.
    pub from_m: f64,
    pub to_tick: u64,
    pub to_m: f64,
}

impl RiseKey {
    /// The rise on this key's line at a tick from `from_tick` on, never outside its two ends.
    fn at(&self, tick: u64) -> f64 {
        if tick >= self.to_tick {
            return self.to_m;
        }
        let share = (tick - self.from_tick) as f64 / (self.to_tick - self.from_tick) as f64;
        mix(self.from_m, self.to_m, share)
    }
}

/// Most [`RiseKey`]s a body keeps. When a move would pass it the oldest go.
pub const MAX_RISE_KEYS: usize = 128;
/// Farthest a body may be moved from its authored surface, up or down, in metres.
pub const MAX_RISE_M: f64 = 1.0e6;

/// A body's moves: at most [`MAX_RISE_KEYS`] keys, each beginning at a later tick than the one
/// before. Empty for a body that never moved.
///
/// The rise at a tick is a pure function of one key, in IEEE basic operations. So whoever holds
/// the same keys reads the same bits, and a new key changes no tick before it begins.
#[derive(Clone, Default, Debug)]
pub(crate) struct Rise {
    keys: Vec<RiseKey>,
}

impl Rise {
    /// `None` when the keys are too many or out of order, when one ends before it begins, or
    /// when one holds a rise that cannot be used.
    pub fn from_keys(keys: &[RiseKey]) -> Option<Rise> {
        let ordered = keys.windows(2).all(|k| k[0].from_tick < k[1].from_tick);
        let usable = keys
            .iter()
            .all(|k| k.from_tick <= k.to_tick && Rise::usable(k.from_m) && Rise::usable(k.to_m));
        (keys.len() <= MAX_RISE_KEYS && ordered && usable).then(|| Rise {
            keys: keys.to_vec(),
        })
    }

    /// Whether a rise is a number within [`MAX_RISE_M`].
    pub fn usable(rise_m: f64) -> bool {
        rise_m.abs() <= MAX_RISE_M
    }

    pub fn keys(&self) -> &[RiseKey] {
        &self.keys
    }

    /// The rise at a tick. Before the first key it is what that key starts from.
    pub fn at(&self, tick: u64) -> f64 {
        let begun = self.keys.partition_point(|k| k.from_tick <= tick);
        match begun.checked_sub(1) {
            Some(i) => self.keys[i].at(tick),
            None => self.keys.first().map_or(0.0, |k| k.from_m),
        }
    }

    /// `alpha` of the way from the rise at `tick` to the rise at the next one.
    pub fn between(&self, tick: u64, alpha: f64) -> f64 {
        let now = self.at(tick);
        if alpha > 0.0 {
            mix(now, self.at(tick.saturating_add(1)), alpha.min(1.0))
        } else {
            now
        }
    }

    /// Metres the rise changed in the tick that ended at `tick`. It looks back, never ahead, so
    /// a move made at a later tick does not change it.
    pub fn step(&self, tick: u64) -> f64 {
        match tick.checked_sub(1) {
            Some(before) => self.at(tick) - self.at(before),
            None => 0.0,
        }
    }

    /// The greatest rise at any tick; `None` for a body that never moved. A line is highest at
    /// one of its ends, and one that is cut short ends at the last tick before the next key.
    pub fn highest(&self) -> Option<f64> {
        let first = self.keys.first()?.from_m;
        let ends = self.keys.iter().enumerate().map(|(i, key)| {
            let next = self.keys.get(i + 1);
            let last = next.map_or(u64::MAX, |next| next.from_tick - 1);
            key.at(key.from_tick).max(key.at(last))
        });
        Some(ends.fold(first, f64::max))
    }

    /// From the rise at `at_tick`, straight to `rise_m` over `over_ticks`; 0 is there at
    /// `at_tick`. Every tick before `at_tick` keeps its bits, but for those before the oldest
    /// key kept. False, and nothing changes, when the end is past the last tick there is.
    pub fn set(&mut self, rise_m: f64, at_tick: u64, over_ticks: u32) -> bool {
        let Some(to_tick) = at_tick.checked_add(u64::from(over_ticks)) else {
            return false;
        };
        let start = self.at(at_tick);
        // At tick 0 there is no tick before.
        let before = at_tick.checked_sub(1).map(|tick| (tick, self.at(tick)));
        let keep = self.keys.partition_point(|k| k.from_tick < at_tick);
        self.keys.truncate(keep);
        let from_m = if over_ticks > 0 {
            start
        } else {
            before.map_or(rise_m, |(_, before_m)| before_m)
        };
        // With no key before it the new one also answers for every tick before it. Where the
        // body got to its start at once, at this very tick, those had another rise.
        if let Some((tick, before_m)) = before
            && self.keys.is_empty()
            && before_m.to_bits() != from_m.to_bits()
        {
            self.keys.push(RiseKey {
                from_tick: tick,
                from_m: before_m,
                to_tick: tick,
                to_m: before_m,
            });
        }
        self.keys.push(RiseKey {
            from_tick: at_tick,
            from_m,
            to_tick,
            to_m: rise_m,
        });
        let extra = self.keys.len().saturating_sub(MAX_RISE_KEYS);
        self.keys.drain(..extra);
        true
    }
}

/// `share` of the way from `a` to `b`, never outside them.
fn mix(a: f64, b: f64, share: f64) -> f64 {
    (a + (b - a) * share).clamp(a.min(b), a.max(b))
}

/// What a body says about a point inside it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct BodyHit {
    pub surface_m: f64,
    pub normal: Vec3,
    pub flow: Vec3,
    pub depth_m: f32,
}

impl BodyHit {
    /// The hit on a body that has been moved: the surface and the depth gain the rise, the flow
    /// its speed. `None` where the water has fallen to the authored bed. A rise of 0 changes no
    /// bit.
    pub fn raised(mut self, rise: &Rise, tick: u64, tick_hz: u32) -> Option<BodyHit> {
        let rise_m = rise.at(tick);
        if rise_m != 0.0 {
            let depth = f64::from(self.depth_m) + rise_m;
            if rise_m < 0.0 && depth <= 0.0 {
                return None;
            }
            self.surface_m += rise_m;
            self.depth_m = depth as f32;
        }
        let step_m = rise.step(tick);
        if step_m != 0.0 {
            let speed = step_m * f64::from(tick_hz);
            self.flow.y = (f64::from(self.flow.y) + speed) as f32;
        }
        Some(self)
    }
}

/// A lake or pool ready to test points against.
#[derive(Clone, Debug)]
pub(crate) struct CompiledStill {
    outline: Arc<[[f64; 2]]>,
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

/// One cut point of a river's curve: what the river is between two of them runs straight.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RiverSection {
    /// On the centre line, at the authored surface, in world metres.
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub half_width_m: f64,
    /// On the centre line. Toward the banks the depth and the current fall off as `1 - a^2`,
    /// `a` running from 0 on the centre line to 1 at a bank.
    pub depth_m: f32,
    pub speed_mps: f32,
}

/// Metres per cell of a river's segment index.
const RIVER_CELL_M: f64 = 32.0;

/// A river cut into short straight segments, with an index from ground cells to the segments
/// that reach them.
#[derive(Clone, Debug)]
pub(crate) struct CompiledRiver {
    samples: Arc<[RiverSection]>,
    cells: BTreeMap<(i64, i64), Vec<u32>>,
    /// `None` for a river with no list of rocks, whose answers it does not touch.
    rocks: Option<Rocks>,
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
            samples.push(RiverSection {
                x: p.0.x,
                y: p.0.y,
                z: p.0.z,
                half_width_m: f64::from(lerp(a.width_m, b.width_m)) * 0.5,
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
            let reach = pair[0].half_width_m.max(pair[1].half_width_m);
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
        Ok(CompiledRiver {
            samples: samples.into(),
            cells,
            rocks: None,
        })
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
        let half = a.half_width_m + (b.half_width_m - a.half_width_m) * u;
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
        let mut flow = Vec3::new(
            (ex / len * speed) as f32,
            (ey / len * speed) as f32,
            (ez / len * speed) as f32,
        );
        if let Some(rocks) = &self.rocks
            && let Some([vx, vz]) = rocks.round([x, z], i, [ex / len * speed, ez / len * speed])
        {
            // It stays on the surface, which falls along the river only.
            let vy = slope * (vx * tx + vz * tz);
            flow = Vec3::new(vx as f32, vy as f32, vz as f32);
        }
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
                outline: still.outline.as_slice().into(),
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

    /// A still body's outline and its level `rise_m` above the authored one; `None` for other
    /// bodies and for one that has fallen to its authored bed, as [`BodyHit::raised`].
    pub fn still(&self, rise_m: f64) -> Option<(Arc<[[f64; 2]]>, f64)> {
        let Compiled::Still(still) = self else {
            return None;
        };
        let dry = rise_m < 0.0 && f64::from(still.depth_m) + rise_m <= 0.0;
        (!dry).then(|| (still.outline.clone(), still.level_m + rise_m))
    }

    /// A river's sections, as authored. `None` for other bodies and for a river that has fallen
    /// `rise_m` to its authored bed everywhere, as [`BodyHit::raised`].
    pub fn river(&self, rise_m: f64) -> Option<Arc<[RiverSection]>> {
        let Compiled::River(river) = self else {
            return None;
        };
        let deepest = river.samples.iter().fold(0.0, |d: f32, s| d.max(s.depth_m));
        let dry = rise_m < 0.0 && f64::from(deepest) + rise_m <= 0.0;
        (!dry).then(|| river.samples.clone())
    }

    /// Gives a river its rocks, in place of those it had; none for an empty list. An error for
    /// other bodies is the caller's.
    pub fn set_rocks(&mut self, rocks: &[RiverRock]) -> Result<(), WaterError> {
        if let Compiled::River(river) = self {
            river.rocks = Rocks::new(rocks, &river.samples)?;
        }
        Ok(())
    }

    /// The rocks a river has; empty for other bodies.
    pub fn rocks(&self) -> Arc<[PlacedRock]> {
        match self {
            Compiled::River(CompiledRiver {
                rocks: Some(rocks), ..
            }) => rocks.placed(),
            _ => Arc::default(),
        }
    }

    /// Bounds of a still body or river, from the bed to the surface. `None` for the ocean.
    pub fn bounds(&self) -> Option<DAabb> {
        let at = |x, y, z| WorldPos(DVec3::new(x, y, z));
        match self {
            Compiled::Ocean => None,
            Compiled::Still(s) => {
                let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
                for p in s.outline.iter() {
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
                for s in r.samples.iter() {
                    lo = [
                        lo[0].min(s.x - s.half_width_m),
                        lo[1].min(s.y - f64::from(s.depth_m)),
                        lo[2].min(s.z - s.half_width_m),
                    ];
                    hi = [
                        hi[0].max(s.x + s.half_width_m),
                        hi[1].max(s.y),
                        hi[2].max(s.z + s.half_width_m),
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
