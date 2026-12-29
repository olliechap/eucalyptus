//! Lakes and pools on the CPU side (ENV-38): the look of a body's water, its ripples, the
//! triangles over its outline, and what the shader needs of the bodies one view shows.
//!
//! The drawn surface is the queried one: flat at [`StillSurface::level_m`]. Ripples only tilt its
//! normal (`water_gpu.rs` sums them; [`twin`] is the CPU copy), so a boat and a query never see
//! them. The outline is cut into triangles once and measured from the body's own origin; the
//! level is in the uniform, so moving it uploads no mesh.

use std::cmp::Ordering;
use std::collections::{HashMap, VecDeque};

use euc_env_water::{GerstnerWave, OceanWaveState, StillSurface, WaterBodyId, WaterBodyKind};
use euc_math::{Vec2, Vec4, WorldPos};
use euc_renderer::View;

use crate::ocean::waves_at;

/// Ripples a body has: enough that the pattern does not repeat, on every tier.
pub(crate) const RIPPLES: usize = 16;
/// Most bodies drawn in one view, the nearest first.
pub(crate) const MAX_BODIES: usize = 64;
/// `vec4`s of a body in the uniform before its ripples.
const BODY_HEAD_VECS: usize = 4;
pub(crate) const BODY_BYTES: u64 = (BODY_HEAD_VECS + RIPPLES) as u64 * 16;
/// Falls whose foam a view draws, the nearest of them (ENV-40).
pub(crate) const MAX_FALLS: usize = 16;
/// `vec4`s of either uniform before its bodies.
pub(crate) const VIEW_HEAD_VECS: usize = 2 + 2 * MAX_FALLS;
pub(crate) const VIEW_HEAD_BYTES: u64 = VIEW_HEAD_VECS as u64 * 16;
pub(crate) const STILL_UNIFORM_BYTES: u64 = VIEW_HEAD_BYTES + MAX_BODIES as u64 * BODY_BYTES;
/// Metres the foam's pattern repeats after, and seconds its churning about a fall does.
pub(crate) const FOAM_CYCLE: f64 = 64.0;
/// Bodies that overlap in plan are drawn at least this far apart in height.
pub(crate) const APART_M: f64 = 0.02;

const TAU: f64 = std::f64::consts::TAU;

/// The small waves on a lake, pool or river. They are drawn only: `WaterQuery` answers a surface
/// without them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ripples {
    /// How steep they are: the root mean square slope, 0 (a mirror) to 0.2 (a stiff breeze).
    pub slope: f32,
    /// Metres from crest to crest of the longest; the others go down to a thirtieth of it, on a
    /// river to an eighth.
    pub length_m: f32,
    /// The way they run on the ground, along world X and Z: down the wind. Any length. On a river
    /// as many run the other way, and the current carries them all.
    pub toward: Vec2,
}

/// What a lake's, pool's or river's water is like: its colour and clarity, its ripples, and what it
/// mirrors. Give it to `EnvironmentHandle::set_water_look`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterLook {
    /// Light absorbed per metre of water, for red, green and blue.
    pub absorption_per_m: [f32; 3],
    /// Light scattered per metre of water.
    pub scattering_per_m: [f32; 3],
    /// Perceptual roughness of the surface; ripples too small for a pixel add to it.
    pub roughness: f32,
    /// How much of the light coming down on the surface shows through it from below, spread evenly
    /// and in the water's own colour, 0 to 1 (ENV-43). What an eye under water sees above it past
    /// the bright circle overhead; 0 leaves only the light the deep water scatters, which is dark.
    pub underside: f32,
    pub ripples: Ripples,
    /// How much of what the water mirrors is the sky, 0 to 1. The rest is lighting's ambient
    /// light where the water is, so 0 suits a pool indoors.
    pub sky: f32,
    /// How much of its white water is drawn, 0 to 1 (ENV-40). A river is white where it is quick for
    /// its depth or steep, and any water is where a river falls into it. 0 draws none of it.
    pub foam: f32,
    /// Whether the body is drawn. Queries answer for it either way.
    pub visible: bool,
}

/// [`WaterLook::underside`] of every look the engine gives.
pub(crate) const UNDERSIDE: f32 = 0.1;

impl WaterLook {
    /// A lake: green-grey, 4 m clear, in a light breeze.
    pub fn lake() -> Self {
        Self::tinted([0.10, 0.20, 0.16], 4.0)
    }

    /// A pool: pale blue-green, 25 m clear, nearly still, with no white water.
    pub fn pool() -> Self {
        Self {
            ripples: Ripples {
                slope: 0.02,
                length_m: 0.8,
                ..Self::lake().ripples
            },
            foam: 0.0,
            ..Self::tinted([0.15, 0.40, 0.45], 25.0)
        }
    }

    /// A river: browner than a lake, 2 m clear, with short ripples.
    pub fn river() -> Self {
        Self {
            ripples: Ripples {
                slope: 0.07,
                length_m: 1.0,
                ..Self::lake().ripples
            },
            ..Self::tinted([0.14, 0.17, 0.12], 2.0)
        }
    }

    /// Water of the colour `color` (linear, each channel 0 to 0.95) when it is deep, through
    /// which a twentieth of the light is left after `clarity_m` metres in its clearest channel.
    /// The rest is [`WaterLook::lake`]'s.
    pub fn tinted(color: [f32; 3], clarity_m: f32) -> Self {
        let color = color.map(|c| clean(c).min(0.95));
        let most = color.into_iter().fold(0.0, f32::max);
        let clarity_m = if clarity_m.is_nan() { 0.0 } else { clarity_m }.max(0.01);
        // The duller a channel, the sooner it is gone, up to twice as fast.
        let share = |c: f32| if most > 0.0 { c / most } else { 1.0 };
        let extinction = color.map(|c| 3.0 / clarity_m * (2.0 - share(c)));
        Self {
            absorption_per_m: std::array::from_fn(|i| extinction[i] * (1.0 - color[i])),
            scattering_per_m: std::array::from_fn(|i| extinction[i] * color[i]),
            roughness: 0.05,
            underside: UNDERSIDE,
            ripples: Ripples {
                slope: 0.05,
                length_m: 2.0,
                toward: Vec2::new(0.8, 0.6),
            },
            sky: 1.0,
            foam: 1.0,
            visible: true,
        }
    }

    pub(crate) fn of_kind(kind: WaterBodyKind) -> Self {
        match kind {
            WaterBodyKind::Pool => Self::pool(),
            WaterBodyKind::River => Self::river(),
            _ => Self::lake(),
        }
    }

    /// Values that are not finite or below 0 become 0, and each is held in its range.
    pub(crate) fn cleaned(&self) -> Self {
        let toward = self.ripples.toward;
        let length = toward.length();
        Self {
            absorption_per_m: self.absorption_per_m.map(clean),
            scattering_per_m: self.scattering_per_m.map(clean),
            roughness: clean(self.roughness).clamp(0.02, 1.0),
            underside: clean(self.underside).min(1.0),
            ripples: Ripples {
                slope: clean(self.ripples.slope).min(0.2),
                length_m: clean(self.ripples.length_m).clamp(0.05, 1_000.0),
                toward: if length.is_finite() && length > 1e-6 {
                    toward * (1.0 / length)
                } else {
                    Vec2::X
                },
            },
            sky: clean(self.sky).min(1.0),
            foam: clean(self.foam).min(1.0),
            visible: self.visible,
        }
    }
}

fn clean(v: f32) -> f32 {
    if v.is_finite() {
        v.max(0.0)
    } else {
        0.0
    }
}

/// How a surface's ripples are spread.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spread {
    /// From the longest ripple to the shortest.
    pub octaves: f64,
    /// 1 spreads the lengths evenly, and 2 crowds them toward the longest.
    pub crowd: i32,
    /// How far to either side of the wind they turn, in radians.
    pub turn: f64,
}

impl Spread {
    /// A lake's and a pool's.
    pub const STILL: Self = Self {
        octaves: 5.0,
        crowd: 1,
        turn: 1.2,
    };
}

/// The ripples of a cleaned look at `time_s`, their phases as they are at the body's origin.
/// Sixteen lengths spread over the octaves and directions spread about the wind's, none in a
/// simple ratio to another, so the pattern does not repeat; all equally steep. Still water has
/// `set` 0; 1 is sixteen others.
pub(crate) fn ripple_waves(
    ripples: &Ripples,
    spread: Spread,
    set: usize,
    time_s: f64,
) -> OceanWaveState {
    let wind = f64::from(ripples.toward.y).atan2(f64::from(ripples.toward.x));
    let waves = (0..RIPPLES)
        .map(|i| {
            let place = i as f64;
            let i = (i + RIPPLES * set) as f64;
            let place = place + 0.8 * (0.754_877_666_2 * i + 0.13).fract();
            let octaves = spread.octaves * place / 15.8 * (place / 15.8).powi(spread.crowd - 1);
            let wavelength_m = f64::from(ripples.length_m) * (-octaves).exp2();
            let turn = spread.turn * (2.0 * (0.618_033_988_7 * i + 0.37).fract() - 1.0);
            let (sin, cos) = (wind + turn).sin_cos();
            GerstnerWave {
                direction: Vec2::new(cos as f32, sin as f32),
                wavelength_m: wavelength_m as f32,
                amplitude_m: (ripple_steepness(ripples) * wavelength_m / TAU) as f32,
                chop_m: 0.0,
                phase_rad: (TAU * (0.569_840_291_0 * i + 0.71).fract()) as f32,
            }
        })
        .collect();
    OceanWaveState {
        sea_level_m: 0.0,
        waves,
        time_s,
        cascade: None,
        wind_sea: None,
    }
}

/// Amplitude times wavenumber of each ripple: together they have the asked slope.
pub(crate) fn ripple_steepness(ripples: &Ripples) -> f64 {
    f64::from(ripples.slope) * (2.0 / RIPPLES as f64).sqrt()
}

// ----- the outline, cut into triangles -----

/// An outline cut into triangles.
#[derive(Clone, Debug)]
pub(crate) struct Triangles {
    /// Three points of the outline each, facing up. Some may have no area: where points lie on
    /// a line, they close the seam between their neighbours.
    pub indices: Vec<u32>,
    /// Points tested for being inside a triangle, on the way.
    #[cfg_attr(not(test), allow(dead_code))]
    pub tests: u64,
}

const CROSSES_ITSELF: &str = "its outline crosses itself";
const NO_AREA: &str = "its outline has no area";

/// Twice the area of the triangle `a, b, c` on the ground, over 0 when it faces up.
pub(crate) fn turn(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[1] - a[1]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[1] - a[1])
}

/// Cuts `outline` (`[x, z]` corners, either winding, the last may repeat the first) into
/// triangles by clipping ears, or says why it cannot. An outline may run along itself, so an
/// island can be reached by a cut from the shore and back. It may not cross itself, and one whose
/// parts meet in a single corner may be refused.
pub(crate) fn triangulate(outline: &[[f64; 2]]) -> Result<Triangles, &'static str> {
    let mut ring: Vec<u32> = (0..outline.len() as u32).collect();
    ring.dedup_by_key(|i| outline[*i as usize]);
    while ring.len() > 1 && outline[ring[0] as usize] == outline[ring[ring.len() - 1] as usize] {
        ring.pop();
    }
    if ring.len() < 3 {
        return Err(NO_AREA);
    }
    // From the first corner, so that the products are as exact as the shore is wide.
    let base = outline[ring[0] as usize];
    let mut points: Vec<[f64; 2]> = ring
        .iter()
        .map(|i| outline[*i as usize])
        .map(|p| [p[0] - base[0], p[1] - base[1]])
        .collect();
    let twice: f64 = (0..points.len())
        .map(|i| turn([0.0; 2], points[i], points[(i + 1) % points.len()]))
        .sum();
    if twice == 0.0 || !twice.is_finite() {
        return Err(NO_AREA);
    }
    if twice < 0.0 {
        ring.reverse();
        points.reverse();
    }
    if crosses_itself(&points) {
        return Err(CROSSES_ITSELF);
    }
    let mut out = clip_ears(&points)?;
    for i in &mut out.indices {
        *i = ring[*i as usize];
    }
    Ok(out)
}

/// Whether two edges of the ring cross at a point inside both. A sweep along x that keeps the
/// edges over it in order of z: two that cross are neighbours just before they do.
fn crosses_itself(points: &[[f64; 2]]) -> bool {
    let n = points.len() as u32;
    let before = |a: [f64; 2], b: [f64; 2]| {
        a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])) == Ordering::Less
    };
    // Edge `i` runs from point `i` to the next, here from its first end along the sweep.
    let edge = |i: u32| {
        let (a, b) = (points[i as usize], points[((i + 1) % n) as usize]);
        if before(a, b) {
            (a, b)
        } else {
            (b, a)
        }
    };
    let cross = |i: u32, j: u32| {
        let ((a, b), (c, d)) = (edge(i), edge(j));
        turn(a, b, c) * turn(a, b, d) < 0.0 && turn(c, d, a) * turn(c, d, b) < 0.0
    };
    let mut order: Vec<u32> = (0..n).collect();
    order.sort_by(|a, b| {
        let (a, b) = (points[*a as usize], points[*b as usize]);
        a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1]))
    });
    // The edges over the sweep, from low z to high. `turn` is negative for a point past the edge.
    let mut active: Vec<u32> = Vec::new();
    for at in order {
        let p = points[at as usize];
        let ends = [at, (at + n - 1) % n];
        for e in ends {
            if edge(e).1 != p {
                continue;
            }
            let guess = active.partition_point(|a| turn(edge(*a).0, edge(*a).1, p) < 0.0);
            let found = active[guess..]
                .iter()
                .take(8)
                .position(|a| *a == e)
                .map(|i| guess + i)
                .or_else(|| active.iter().position(|a| *a == e));
            if let Some(i) = found {
                active.remove(i);
                if i > 0 && i < active.len() && cross(active[i - 1], active[i]) {
                    return true;
                }
            }
        }
        for e in ends {
            let (first, last) = edge(e);
            if first != p {
                continue;
            }
            let i = active.partition_point(|a| {
                let (c, d) = edge(*a);
                match turn(c, d, p) {
                    // Both start here or it passes through: whichever goes on lower.
                    0.0 => turn(c, d, last) < 0.0,
                    side => side < 0.0,
                }
            });
            if (i > 0 && cross(active[i - 1], e)) || (i < active.len() && cross(e, active[i])) {
                return true;
            }
            active.insert(i, e);
        }
    }
    false
}

/// The corners of a shape that turn inward, in a tree of boxes: only they can lie in an ear. A tree
/// and not a grid, as a smooth shore crowds all its corners into the few cells along it.
struct Inward {
    boxes: Vec<InwardBox>,
    points: Vec<u32>,
}

struct InwardBox {
    low: [f64; 2],
    high: [f64; 2],
    /// Its points in `points`, when it has no boxes within it; else none.
    own: std::ops::Range<usize>,
    /// The first box after those within it, which come right after it.
    next: usize,
}

impl Inward {
    fn new(points: &[[f64; 2]], mut inward: Vec<u32>) -> Self {
        let mut boxes = Vec::with_capacity(inward.len());
        Self::split(points, &mut inward, 0, &mut boxes);
        Self {
            boxes,
            points: inward,
        }
    }

    /// Boxes for `part`, which starts at `first` in the whole list, and puts it in their order.
    fn split(points: &[[f64; 2]], part: &mut [u32], first: usize, boxes: &mut Vec<InwardBox>) {
        let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for i in part.iter() {
            for axis in 0..2 {
                low[axis] = low[axis].min(points[*i as usize][axis]);
                high[axis] = high[axis].max(points[*i as usize][axis]);
            }
        }
        let at = boxes.len();
        let leaf = part.len() <= 4;
        boxes.push(InwardBox {
            low,
            high,
            own: first..first + if leaf { part.len() } else { 0 },
            next: 0,
        });
        if !leaf {
            let axis = usize::from(high[1] - low[1] > high[0] - low[0]);
            let half = part.len() / 2;
            let by = |i: &u32| points[*i as usize][axis];
            part.select_nth_unstable_by(half, |a, b| by(a).total_cmp(&by(b)));
            let (a, b) = part.split_at_mut(half);
            Self::split(points, a, first, boxes);
            Self::split(points, b, first + half, boxes);
        }
        boxes[at].next = boxes.len();
    }

    /// Whether `hit` holds for a point in a box the triangle, which faces up, reaches into.
    fn any(&self, triangle: [[f64; 2]; 3], mut hit: impl FnMut(u32) -> bool) -> bool {
        let least = [0, 1].map(|a| triangle.iter().fold(f64::INFINITY, |m, p| m.min(p[a])));
        let most = [0, 1].map(|a| triangle.iter().fold(f64::NEG_INFINITY, |m, p| m.max(p[a])));
        let reaches = |low: [f64; 2], high: [f64; 2]| {
            (0..2).all(|a| low[a] <= most[a] && least[a] <= high[a])
                && (0..3).all(|i| {
                    // The corner of the box that is the furthest in from this side.
                    let (a, b) = (triangle[i], triangle[(i + 1) % 3]);
                    let x = if b[1] > a[1] { high[0] } else { low[0] };
                    let z = if b[0] > a[0] { low[1] } else { high[1] };
                    turn(a, b, [x, z]) >= 0.0
                })
        };
        let mut at = 0;
        while let Some(b) = self.boxes.get(at) {
            if !reaches(b.low, b.high) {
                at = b.next;
                continue;
            }
            if self.points[b.own.clone()].iter().any(|i| hit(*i)) {
                return true;
            }
            at += 1;
        }
        false
    }
}

/// Clips the ears of a ring that faces up and does not cross itself.
fn clip_ears(points: &[[f64; 2]]) -> Result<Triangles, &'static str> {
    let n = points.len();
    let at = |i: u32| points[i as usize];
    let mut next: Vec<u32> = (1..=n as u32).map(|i| i % n as u32).collect();
    let mut prev: Vec<u32> = (0..n as u32)
        .map(|i| (i + n as u32 - 1) % n as u32)
        .collect();
    let mut inward: Vec<bool> = (0..n as u32)
        .map(|i| turn(at(prev[i as usize]), at(i), at(next[i as usize])) < 0.0)
        .collect();
    let mut inward_left = inward.iter().filter(|r| **r).count();
    let gather = |inward: &[bool]| {
        (0..n as u32)
            .filter(|i| inward[*i as usize])
            .collect::<Vec<_>>()
    };
    let mut tree = Inward::new(points, gather(&inward));
    let mut tree_held = inward_left;

    // What rounding may make of three points on a line.
    let scale = points.iter().flatten().fold(0.0f64, |m, v| m.max(v.abs()));
    let slack = 1e-15 * scale * scale;
    let mut out = Triangles {
        indices: Vec::with_capacity(3 * (n - 2)),
        tests: 0,
    };
    let mut left = n;
    // The corners that may be ears, in turn, each with the number it was last asked for under; a
    // corner that turns inward is none, and a shore may have thousands to walk past.
    let mut asked = vec![0u32; n];
    let mut turns: VecDeque<(u32, u32)> = (0..n as u32)
        .filter(|i| !inward[*i as usize])
        .map(|i| (i, 0))
        .collect();
    // Corners still to try before giving up. Once none is an ear, the shape touches itself or
    // rounding hides its ears: then all are tried again, and points on an ear's edge do not stop it.
    let mut to_try = turns.len();
    // A corner that is left.
    let mut last = 0u32;
    let mut loose = false;
    while left > 3 {
        if to_try == 0 {
            if loose {
                return Err(CROSSES_ITSELF);
            }
            loose = true;
            turns.clear();
            let mut i = last;
            for _ in 0..left {
                turns.push_back((i, asked[i as usize]));
                i = next[i as usize];
            }
            to_try = left;
        }
        to_try -= 1;
        let Some((v, _)) = turns.pop_front().filter(|(v, n)| *n == asked[*v as usize]) else {
            continue;
        };
        let (a, b) = (prev[v as usize], next[v as usize]);
        let area = turn(at(a), at(v), at(b));
        let mut ear = area >= if loose { -slack } else { 0.0 };
        if ear && area > 0.0 && inward_left > 0 {
            let corners = [at(a), at(v), at(b)];
            ear = !tree.any(corners, |r| {
                if !inward[r as usize] || r == a || r == b {
                    return false;
                }
                out.tests += 1;
                let p = at(r);
                if let Some(c) = corners.iter().position(|c| *c == p) {
                    // The shape touches itself here: does its other part go into the ear?
                    let (before, after) = (corners[(c + 2) % 3], corners[(c + 1) % 3]);
                    return [prev[r as usize], next[r as usize]]
                        .iter()
                        .any(|w| turn(before, p, at(*w)) > 0.0 && turn(p, after, at(*w)) > 0.0);
                }
                let sides = [
                    turn(corners[0], corners[1], p),
                    turn(corners[1], corners[2], p),
                    turn(corners[2], corners[0], p),
                ];
                sides
                    .iter()
                    .all(|s| if loose { *s > slack } else { *s >= 0.0 })
            });
        }
        if !ear {
            if !inward[v as usize] {
                turns.push_back((v, asked[v as usize]));
            }
            continue;
        }
        out.indices.extend([a, v, b]);
        next[a as usize] = b;
        prev[b as usize] = a;
        left -= 1;
        asked[v as usize] = u32::MAX;
        inward_left -= usize::from(std::mem::take(&mut inward[v as usize]));
        for i in [a, b] {
            let now = turn(at(prev[i as usize]), at(i), at(next[i as usize])) < 0.0;
            if inward[i as usize] && !now {
                inward[i as usize] = false;
                inward_left -= 1;
            }
            // Not at once: the last in turn, which keeps the triangles from fanning out.
            asked[i as usize] += 1;
            if !inward[i as usize] {
                turns.push_back((i, asked[i as usize]));
            }
        }
        // As the shape loses its detail, so does the tree.
        if inward_left > 8 && 2 * inward_left < tree_held {
            tree = Inward::new(points, gather(&inward));
            tree_held = inward_left;
        }
        loose = false;
        to_try = turns.len();
        last = b;
    }
    let (a, b) = (prev[last as usize], next[last as usize]);
    // Two parts that meet in one corner can end outside the outline.
    if turn(at(a), at(last), at(b)) < -slack {
        return Err(CROSSES_ITSELF);
    }
    out.indices.extend([a, last, b]);
    Ok(out)
}

// ----- the bodies of a frame -----

/// A body's outline as the GPU holds it.
#[derive(Clone, Debug)]
pub(crate) struct Shape {
    /// Whole metres in the middle of the outline, `[x, z]` in the world. The points and the
    /// ripples are measured from it.
    pub origin: [f64; 2],
    pub low: [f64; 2],
    pub high: [f64; 2],
    pub points: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

impl Shape {
    pub fn new(outline: &[[f64; 2]]) -> Result<Self, &'static str> {
        let indices = triangulate(outline)?.indices;
        Ok(Self::from_parts(outline, indices))
    }

    /// A strip's points on the ground, in the world, and its triangles, which face up.
    pub fn from_parts(points: &[[f64; 2]], indices: Vec<u32>) -> Self {
        let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for p in points {
            for axis in 0..2 {
                low[axis] = low[axis].min(p[axis]);
                high[axis] = high[axis].max(p[axis]);
            }
        }
        let origin = [0, 1].map(|a| (0.5 * (low[a] + high[a])).floor());
        let points = points
            .iter()
            .map(|p| [(p[0] - origin[0]) as f32, (p[1] - origin[1]) as f32])
            .collect();
        Self {
            origin,
            low,
            high,
            points,
            indices,
        }
    }

    /// A point of it, in the world.
    pub fn corner(&self, i: usize) -> [f64; 2] {
        [0, 1].map(|a| self.origin[a] + f64::from(self.points[i][a]))
    }

    /// The triangle over a place in the world, its sides included, and how much of each corner the
    /// place is.
    pub fn over(&self, p: [f64; 2]) -> Option<([u32; 3], [f64; 3])> {
        if (0..2).any(|a| p[a] < self.low[a] || p[a] > self.high[a]) {
            return None;
        }
        let p = [0, 1].map(|a| p[a] - self.origin[a]);
        self.indices.as_chunks::<3>().0.iter().find_map(|t| {
            let c = t.map(|i| self.points[i as usize].map(f64::from));
            let whole = turn(c[0], c[1], c[2]);
            // A hair, for a corner that was rounded off its neighbour's side.
            let hair = -1e-6 * whole;
            let parts = [
                turn(c[1], c[2], p),
                turn(c[2], c[0], p),
                turn(c[0], c[1], p),
            ];
            (whole > 0.0 && parts.iter().all(|s| *s >= hair))
                .then(|| (*t, parts.map(|s| s / whole)))
        })
    }

    /// Whether the rectangles about the two shapes cover some of the same ground.
    fn near(&self, other: &Shape) -> bool {
        (0..2).all(|a| self.low[a] < other.high[a] && other.low[a] < self.high[a])
    }

    /// Whether the two shapes cover some of the same ground; sharing a shore is not enough.
    pub fn overlaps(&self, other: &Shape) -> bool {
        // The most triangle pairs worth an exact answer in a frame.
        const PAIRS: usize = 1 << 22;
        if !self.near(other) {
            return false;
        }
        let shift = [0, 1].map(|a| self.origin[a] - other.origin[a]);
        let triangles = |s: &Shape, shift: [f64; 2]| -> Vec<[[f64; 2]; 3]> {
            s.indices
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| {
                    t.map(|i| {
                        let p = s.points[i as usize];
                        [f64::from(p[0]) + shift[0], f64::from(p[1]) + shift[1]]
                    })
                })
                .collect()
        };
        let (a, b) = (triangles(self, shift), triangles(other, [0.0; 2]));
        a.len() * b.len() > PAIRS || a.iter().any(|a| b.iter().any(|b| triangles_overlap(a, b)))
    }
}

/// Whether two triangles that face up share more than a millimetre's breadth of ground.
fn triangles_overlap(a: &[[f64; 2]; 3], b: &[[f64; 2]; 3]) -> bool {
    // Apart when an edge of either has the other wholly beyond it.
    let cut = |a: &[[f64; 2]; 3], b: &[[f64; 2]; 3]| {
        (0..3).any(|i| {
            let (from, to) = (a[i], a[(i + 1) % 3]);
            let length = (to[0] - from[0]).hypot(to[1] - from[1]);
            b.iter().all(|p| turn(from, to, *p) <= 1e-3 * length)
        })
    };
    !cut(a, b) && !cut(b, a)
}

/// Which of two bodies answers a query where both are, as `WaterWorld` picks it: greater first.
pub(crate) fn by_precedence(a: &StillSurface, b: &StillSurface) -> Ordering {
    (b.priority.cmp(&a.priority))
        .then(b.level_m.total_cmp(&a.level_m))
        .then(b.id.cmp(&a.id))
}

/// Which bodies that are [`Shape::near`] each other cover some of the same ground, by the smaller id
/// and the greater. Only those that also came within 2 cm in height are ever asked about.
pub(crate) type Overlaps = HashMap<(WaterBodyId, WaterBodyId), bool>;

/// A body as it is set apart from others: its id, its priority and its height, which is a lake's
/// level or how far a river has risen.
pub(crate) type Stood = (WaterBodyId, i16, f64);

pub(crate) fn stood(s: &StillSurface) -> Stood {
    (s.id, s.priority, s.level_m)
}

/// The pairs of shapes near each other.
pub(crate) struct Neighbours {
    /// For each shape, those before it in the list, from the first on.
    pub before: Vec<Vec<usize>>,
    /// Pairs looked at to find them.
    pub looks: usize,
}

impl Neighbours {
    /// A sweep over the ground the way the shapes are spread the furthest, so that many small
    /// bodies cost little wherever they lie.
    pub fn new(shapes: &[&Shape]) -> Self {
        let spread = |axis: usize| {
            let lows = shapes.iter().map(|s| s.low[axis]);
            let (least, most) = lows.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                (a.min(v), b.max(v))
            });
            most - least
        };
        let axis = usize::from(spread(1) > spread(0));
        let mut order: Vec<usize> = (0..shapes.len()).collect();
        order.sort_by(|a, b| shapes[*a].low[axis].total_cmp(&shapes[*b].low[axis]));
        let mut out = Self {
            before: vec![Vec::new(); shapes.len()],
            looks: 0,
        };
        let mut under: Vec<usize> = Vec::new();
        for i in order {
            under.retain(|o| shapes[*o].high[axis] > shapes[i].low[axis]);
            out.looks += under.len();
            for o in under.iter().filter(|o| shapes[**o].near(shapes[i])) {
                out.before[i.max(*o)].push(i.min(*o));
            }
            under.push(i);
        }
        for before in &mut out.before {
            before.sort_unstable();
        }
        out
    }
}

/// The heights to draw the surfaces at, which come in [`by_precedence`] order. Where two overlap
/// within 2 cm of each other, the one that loses the query stands 2 cm below the other, so
/// they never flicker. `shapes` are the surfaces' own, and `known` keeps which overlap in plan.
pub(crate) fn drawn_levels(
    surfaces: &[Stood],
    shapes: &[&Shape],
    known: &mut Overlaps,
) -> Vec<f64> {
    let mut overlap = |a: usize, b: usize| {
        let pair = [a, b].map(|i| surfaces[i].0);
        *known
            .entry((pair[0].min(pair[1]), pair[0].max(pair[1])))
            .or_insert_with(|| shapes[a].overlaps(shapes[b]))
    };
    let near = Neighbours::new(shapes).before;
    let mut levels: Vec<f64> = Vec::with_capacity(surfaces.len());
    for ((_, _, level_m), near) in surfaces.iter().zip(near) {
        let mut level = *level_m;
        // Lowering it for one may bring it to the next; it only ever goes down.
        while let Some(winner) = near.iter().find(|w| {
            // A little less, so that two set apart are apart.
            (levels[**w] - level).abs() < APART_M - 1e-6 && overlap(**w, levels.len())
        }) {
            level = levels[*winner] - APART_M;
        }
        levels.push(level);
    }
    levels
}

/// How far the eye is from the rectangle `low..=high` at `level`, or `None` when `view` shows
/// none of it.
pub(crate) fn seen_from(view: &View, low: [f64; 2], high: [f64; 2], level: f64) -> Option<f64> {
    let at = |p: [f64; 2]| [p[0], level, p[1]];
    seen_box(view, at(low), at(high))
}

/// [`seen_from`] for the box `low..=high`.
pub(crate) fn seen_box(view: &View, low: [f64; 3], high: [f64; 3]) -> Option<f64> {
    let eye = view.position.0;
    let matrix = view.view_proj(view.position);
    let corners: [Vec4; 8] = std::array::from_fn(|i| {
        let [x, y, z] = [0, 1, 2].map(|a| if (i >> a) & 1 == 0 { low[a] } else { high[a] });
        let p = [x - eye.x, y - eye.y, z - eye.z].map(|v| v as f32);
        matrix.mul_vec4(Vec4::new(p[0], p[1], p[2], 1.0))
    });
    // Out of view when all the corners are beyond one side of it. A little is spared for the
    // sub-pixel jitter and rounding.
    let beyond: [fn(&Vec4) -> f32; 5] = [
        |c| c.x + 1.01 * c.w,
        |c| 1.01 * c.w - c.x,
        |c| c.y + 1.01 * c.w,
        |c| 1.01 * c.w - c.y,
        |c| c.z,
    ];
    if beyond
        .iter()
        .any(|side| corners.iter().all(|c| side(c) < 0.0))
    {
        return None;
    }
    let off = |v: f64, low: f64, high: f64| (low - v).max(v - high).max(0.0);
    let ground = off(eye.x, low[0], high[0]).hypot(off(eye.z, low[2], high[2]));
    Some(ground.hypot(off(eye.y, low[1], high[1])))
}

/// The part of the picture that the rectangle round `shape` at `level` covers, `[x, y, width,
/// height]` in pixels with a few to spare, or `None` when it covers none.
pub(crate) fn screen_part(view: &View, shape: &Shape, level: f64) -> Option<[u32; 4]> {
    let ([x0, z0], [x1, z1]) = (shape.low, shape.high);
    let corners = [[x0, z0], [x1, z0], [x1, z1], [x0, z1]];
    part_of(view, &corners.map(|[x, z]| [x, level, z]))
}

/// [`screen_part`] for a flat, convex shape.
pub(crate) fn part_of(view: &View, corners: &[[f64; 3]]) -> Option<[u32; 4]> {
    let eye = view.position.0;
    let matrix = view.view_proj(view.position);
    let mut corners: Vec<Vec4> = corners
        .iter()
        .map(|[x, y, z]| [x - eye.x, y - eye.y, z - eye.z].map(|v| v as f32))
        .map(|p| matrix.mul_vec4(Vec4::new(p[0], p[1], p[2], 1.0)))
        .collect();
    // Cut at each side of the view, so what is behind the eye is gone before the division. The
    // sides stand a little out, for the sub-pixel jitter and rounding.
    let sides: [fn(&Vec4) -> f32; 5] = [
        |c| c.w - 1e-4,
        |c| 1.01 * c.w - c.x,
        |c| 1.01 * c.w + c.x,
        |c| 1.01 * c.w - c.y,
        |c| 1.01 * c.w + c.y,
    ];
    for side in sides {
        let mut kept = Vec::with_capacity(corners.len() + 1);
        for (i, a) in corners.iter().enumerate() {
            let b = &corners[(i + 1) % corners.len()];
            let (da, db) = (side(a), side(b));
            if da >= 0.0 {
                kept.push(*a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                let t = da / (da - db);
                kept.push(*a + (*b - *a) * t);
            }
        }
        corners = kept;
    }
    if corners.is_empty() {
        return None;
    }
    let size = [view.width, view.height];
    let mut part = [0; 4];
    for axis in 0..2 {
        let at = |c: &Vec4| {
            let ndc = if axis == 0 { c.x } else { -c.y } / c.w;
            (0.5 + 0.5 * ndc) * size[axis] as f32
        };
        let low = corners.iter().map(at).fold(f32::INFINITY, f32::min);
        let high = corners.iter().map(at).fold(f32::NEG_INFINITY, f32::max);
        // `as` holds a negative at 0.
        let low = ((low - 2.0).floor() as u32).min(size[axis] - 1);
        let high = ((high + 2.0).ceil() as u32).clamp(low + 1, size[axis]);
        part[axis] = low;
        part[axis + 2] = high - low;
    }
    Some(part)
}

/// Where a river falls into other water (ENV-40).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Foot {
    /// The river's end, on the ground.
    pub at: [f64; 2],
    pub radius_m: f64,
    /// 0 for a river that runs in level, to 1 for a full fall.
    pub strength: f64,
    /// What it falls into; `None` for the sea.
    pub into: Option<WaterBodyId>,
}

impl Foot {
    /// As the shaders take it, for a fall into the uniform's body `body`.
    pub fn lanes(&self, anchor: [f64; 2], body: usize) -> [[f32; 4]; 2] {
        let at = [0, 1].map(|a| (self.at[a] - anchor[a]) as f32);
        [
            [at[0], at[1], self.radius_m as f32, self.strength as f32],
            [body as f32, 0.0, 0.0, 0.0],
        ]
    }
}

/// What a uniform has before its bodies: the sky's code and the scene origin's height, the foam's
/// place and time, and of `feet` those in the bodies of `place`, which gives a body's place in the
/// uniform.
pub(crate) fn view_head(
    sky: u32,
    origin: WorldPos,
    anchor: [f64; 2],
    time_s: f64,
    feet: &[Foot],
    place: impl Fn(WaterBodyId) -> Option<usize>,
) -> Vec<[f32; 4]> {
    let falls: Vec<_> = feet
        .iter()
        .filter_map(|foot| Some((foot, place(foot.into?)?)))
        .take(MAX_FALLS)
        .collect();
    let cycle = |v: f64| v.rem_euclid(FOAM_CYCLE) as f32;
    let mut lanes = vec![
        [
            f32::from_bits(sky),
            origin.0.y as f32,
            f32::from_bits(falls.len() as u32),
            0.0,
        ],
        [cycle(anchor[0]), cycle(anchor[1]), cycle(time_s), 0.0],
    ];
    for (foot, body) in falls {
        lanes.extend(foot.lanes(anchor, body));
    }
    lanes.resize(VIEW_HEAD_VECS, [0.0; 4]);
    lanes
}

/// One body as the shader takes it, `BODY_BYTES` long. `origin` is the scene's and `anchor` where
/// the ripples' phases are formed, by the eye, so they are as fine 90 km out as at the origin.
pub(crate) fn body_uniform(
    shape: &Shape,
    level_m: f64,
    look: &WaterLook,
    time_s: f64,
    anchor: [f64; 2],
    origin: WorldPos,
) -> Vec<[f32; 4]> {
    let look = look.cleaned();
    let from_origin = [anchor[0] - shape.origin[0], anchor[1] - shape.origin[1]];
    let ripples = waves_at(
        &ripple_waves(&look.ripples, Spread::STILL, 0, time_s),
        from_origin,
    );
    let [ar, ag, ab] = look.absorption_per_m;
    let [sr, sg, sb] = look.scattering_per_m;
    let mut lanes = vec![
        [
            (shape.origin[0] - origin.0.x) as f32,
            (level_m - origin.0.y) as f32,
            (shape.origin[1] - origin.0.z) as f32,
            look.sky,
        ],
        [
            -from_origin[0] as f32,
            -from_origin[1] as f32,
            ripple_steepness(&look.ripples) as f32,
            look.foam,
        ],
        [ar, ag, ab, look.roughness],
        [sr, sg, sb, look.underside],
    ];
    debug_assert_eq!(lanes.len(), BODY_HEAD_VECS);
    lanes.extend(ripples.iter().map(|w| w.phase));
    lanes
}

/// The CPU twin of the shader's ripples, `still_ripples` in `water_gpu.rs`.
#[cfg(test)]
pub(crate) mod twin {
    use crate::ocean::twin::{kept, sin_cos};

    /// The surface's slope `q` metres from the anchor, turned to be its normal's lean, and the
    /// mean square slope of the ripples that faded out. `body` is `body_uniform`'s.
    pub fn ripples(body: &[[f32; 4]], q: [f32; 2], steps: [[f32; 2]; 2]) -> ([f32; 2], f32) {
        let steep = body[1][2];
        let least = 0.1
            * steps
                .map(|s| s[0].hypot(s[1]))
                .into_iter()
                .fold(0.0, f32::max);
        let (mut slope, mut lost) = ([0.0f32; 2], 0.0f32);
        for [kx, kz, phase, k] in &body[super::BODY_HEAD_VECS..] {
            let along = |s: [f32; 2]| (kx * s[0] + kz * s[1]).abs();
            // `kept` takes the wavenumber and the step apart.
            let step = along(steps[0]).max(along(steps[1])).max(k * least);
            let keep = kept(1.0, step);
            let sin = sin_cos(phase + kx * q[0] + kz * q[1])[0];
            slope[0] += steep * keep * sin * kx / k;
            slope[1] += steep * keep * sin * kz / k;
            lost += 0.5 * steep * steep * (1.0 - keep * keep);
        }
        (slope, lost)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::river::RIVER_RIPPLES;
    use std::sync::Arc;

    use euc_math::{DVec3, Rng, StreamId};

    /// A shore of `n` points round `(x, z)`: a circle pushed in and out by a few smooth waves and
    /// by noise a point, so about half of its corners turn inward. No two edges cross, as the
    /// angle only grows.
    fn shore(n: usize, seed: u64, centre: [f64; 2]) -> Vec<[f64; 2]> {
        let mut rng = Rng::stream(seed, StreamId::from_name("env38.shore"));
        let waves: Vec<[f64; 3]> = (2..7)
            .map(|k| {
                [
                    f64::from(k),
                    0.09 * f64::from(rng.f32()),
                    TAU * f64::from(rng.f32()),
                ]
            })
            .collect();
        (0..n)
            .map(|i| {
                let a = TAU * i as f64 / n as f64;
                let bumps: f64 = waves.iter().map(|[k, h, p]| h * (k * a + p).sin()).sum();
                let r = 300.0 * (1.0 + bumps) * (1.0 - 0.3 * f64::from(rng.f32()));
                [centre[0] + r * a.cos(), centre[1] + r * a.sin()]
            })
            .collect()
    }

    /// A comb: a spine with `teeth` long teeth.
    fn comb(teeth: usize) -> Vec<[f64; 2]> {
        let mut out = vec![[teeth as f64, -1.0], [0.0, -1.0]];
        for i in 0..teeth {
            out.extend([[i as f64, 0.0], [i as f64 + 0.5, 100.0]]);
        }
        out.push([teeth as f64, 0.0]);
        out
    }

    fn area(outline: &[[f64; 2]]) -> f64 {
        let n = outline.len();
        let twice: f64 = (0..n)
            .map(|i| turn(outline[0], outline[i], outline[(i + 1) % n]))
            .sum();
        0.5 * twice.abs()
    }

    /// Every triangle faces up, uses the outline's points, and together they have its area.
    fn assert_cut(name: &str, outline: &[[f64; 2]]) -> Triangles {
        let cut = triangulate(outline).unwrap_or_else(|why| panic!("{name}: {why}"));
        let triangles = cut.indices.as_chunks::<3>().0;
        assert!(triangles.len() <= outline.len() - 2, "{name}");
        let mut sum = 0.0;
        for t in triangles {
            let [a, b, c] = t.map(|i| outline[i as usize]);
            let twice = turn(a, b, c);
            assert!(twice >= -1e-9, "{name}: {t:?} faces down, {twice}");
            sum += 0.5 * twice;
        }
        let want = area(outline);
        assert!(
            (sum - want).abs() <= 1e-9 * want,
            "{name}: {sum} for {want}"
        );
        cut
    }

    #[test]
    fn an_outline_is_cut_into_its_own_area() {
        for (case, n) in [3, 4, 5, 7, 12, 40, 123, 500, 1_500, 4_096]
            .into_iter()
            .enumerate()
        {
            for seed in 0..6 {
                let mut outline = shore(n, seed * 100 + case as u64, [40.0, -900.0]);
                for way in ["one way", "the other"] {
                    let cut = assert_cut(&format!("{n} points, {seed}, {way}"), &outline);
                    assert_eq!(cut.indices.len(), 3 * (n - 2));
                    outline.reverse();
                }
            }
        }
        assert_cut("a comb", &comb(2_000));
    }

    /// A smooth shore of `n` points: a few long waves on a circle and no noise.
    fn smooth(n: usize) -> Vec<[f64; 2]> {
        (0..n)
            .map(|i| TAU * i as f64 / n as f64)
            .map(|a| {
                (
                    a,
                    300.0 * (1.0 + 0.2 * (3.0 * a).sin() + 0.1 * (7.0 * a + 1.0).sin()),
                )
            })
            .map(|(a, r)| [r * a.cos(), r * a.sin()])
            .collect()
    }

    /// A moat of `n` points round an island, reached by a cut.
    fn moat(n: usize) -> Vec<[f64; 2]> {
        let round = |r: f64, way: f64| {
            (0..=n / 2)
                .map(move |i| way * TAU * i as f64 / (n / 2) as f64)
                .map(move |a| [r * a.cos(), r * a.sin()])
        };
        let mut out: Vec<_> = round(300.0, 1.0).chain(round(240.0, -1.0)).collect();
        // The cut is the same line both ways, to the bit.
        (out[n / 2], out[n + 1]) = (out[0], out[n / 2 + 1]);
        out
    }

    /// A channel of `n` points that winds in on itself six times.
    fn spiral(n: usize) -> Vec<[f64; 2]> {
        let side = |wide: f64| {
            (0..n / 2)
                .map(move |i| 6.0 * TAU * i as f64 / (n / 2) as f64)
                .map(move |a| (a, 30.0 + 8.0 * a + wide))
                .map(|(a, r)| [r * a.cos(), r * a.sin()])
        };
        side(0.0).chain(side(20.0).rev()).collect()
    }

    #[test]
    fn a_long_shore_takes_few_tests_a_point() {
        let n = 65_536;
        for (name, outline) in [
            ("shore", shore(n, 3, [0.0; 2])),
            ("comb", comb(n / 2 - 2)),
            ("smooth shore", smooth(n)),
            ("moat", moat(n - 2)),
            ("spiral", spiral(n)),
        ] {
            let each = assert_cut(name, &outline).tests as f64 / outline.len() as f64;
            println!("{name}: {each:.1} containment tests a point");
            assert!(each <= 64.0, "{name}: {each}");
        }
    }

    #[test]
    fn odd_outlines_are_cut_or_refused() {
        // Points along straight shores, some twice, and the first given again at the end.
        let mut grid = Vec::new();
        for i in 0..10 {
            grid.push([f64::from(i), 0.0]);
        }
        grid.extend([
            [10.0, 0.0],
            [10.0, 0.0],
            [10.0, 5.0],
            [10.0, 10.0],
            [4.0, 10.0],
        ]);
        grid.extend([[4.0, 4.0], [0.0, 4.0], [0.0, 2.0], [0.0, 0.0]]);
        assert_cut("straight shores", &grid);
        // An island, reached by a cut from the shore and back.
        let island = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
            [0.0, 0.0],
            [3.0, 3.0],
            [3.0, 7.0],
            [7.0, 7.0],
            [7.0, 3.0],
            [3.0, 3.0],
        ];
        let cut = assert_cut("an island", &island);
        assert!((area(&island) - 84.0).abs() < 1e-9);
        for t in cut.indices.as_chunks::<3>().0 {
            let mid = [0, 1].map(|a| t.iter().map(|i| island[*i as usize][a]).sum::<f64>() / 3.0);
            let [a, b, c] = t.map(|i| island[i as usize]);
            let on_island = mid.iter().all(|v| (3.0..7.0).contains(v));
            assert!(
                turn(a, b, c) == 0.0 || !on_island,
                "{t:?} covers the island"
            );
        }

        let bow = [[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0]];
        let lopsided = [[0.0, 0.0], [10.0, 10.0], [12.0, 0.0], [0.0, 7.0]];
        let star: Vec<[f64; 2]> = (0..5)
            .map(|i| f64::from(i) * 0.8 * TAU / 2.0)
            .map(|a| [a.cos(), a.sin()])
            .collect();
        // A shore that comes round over its own start: every corner turns the same way.
        let snail: Vec<[f64; 2]> = (0..40)
            .map(|i| f64::from(i) * 0.2)
            .map(|a| [(8.0 + a * 0.4) * a.cos(), (8.0 + a * 0.4) * a.sin()])
            .chain(
                (0..40)
                    .rev()
                    .map(|i| f64::from(i) * 0.2)
                    .map(|a| [(5.0 + a * 0.4) * a.cos(), (5.0 + a * 0.4) * a.sin()]),
            )
            .collect();
        let mut long = shore(5_000, 9, [0.0; 2]);
        long.swap(700, 3_000);
        // Two parts that meet in one corner, cut so that the last triangle would lie outside both.
        let pinched = [
            [0.0, 0.0],
            [1.0, 0.0],
            [1.0, 1.0],
            [3.0, 1.0],
            [3.0, 2.0],
            [1.0, 2.0],
            [1.0, 1.0],
            [0.0, 1.0],
        ];
        for (name, outline, why) in [
            ("pinched", pinched.to_vec(), CROSSES_ITSELF),
            ("bow", bow.to_vec(), NO_AREA),
            ("lopsided bow", lopsided.to_vec(), CROSSES_ITSELF),
            ("star", star, CROSSES_ITSELF),
            ("snail", snail, CROSSES_ITSELF),
            ("a point out of place", long, CROSSES_ITSELF),
            ("a line", vec![[0.0, 0.0], [5.0, 5.0], [9.0, 9.0]], NO_AREA),
            ("a point", vec![[1.0, 1.0]; 4], NO_AREA),
        ] {
            assert_eq!(triangulate(&outline).map(|_| ()), Err(why), "{name}");
        }
    }

    #[test]
    fn the_part_of_the_picture_holds_the_whole_body() {
        use euc_math::{Quat, Vec3};
        use euc_renderer::ViewId;

        let square = |x: f64, z: f64, half: f64| {
            let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
            Shape::new(&corners.map(|[a, b]| [x + a * half, z + b * half])).unwrap()
        };
        let mut rng = Rng::stream(2, StreamId::from_name("env39.part"));
        let (mut partial, mut none) = (0, 0);
        for _ in 0..400 {
            let mut within = |a: f64, b: f64| a + (b - a) * f64::from(rng.f32());
            let eye = DVec3::new(within(-20.0, 20.0), within(0.5, 30.0), within(-20.0, 20.0));
            let turn = Quat::from_axis_angle(Vec3::Y, within(-3.1, 3.1) as f32)
                * Quat::from_axis_angle(Vec3::X, within(-1.5, 0.4) as f32);
            let mut view = View::perspective(ViewId(0), WorldPos(eye), 0.9, 640, 360);
            view.rotation = turn;
            let shape = square(within(-15.0, 15.0), within(-15.0, 15.0), within(1.0, 12.0));
            let part = screen_part(&view, &shape, 0.0);
            // Every point of the body that is in the picture is in the part.
            let matrix = view.view_proj(view.position);
            let mut seen = 0;
            for i in 0..2_500 {
                let share = |i: u32| f64::from(i) / 49.0;
                let x = shape.low[0] + share(i % 50) * (shape.high[0] - shape.low[0]);
                let z = shape.low[1] + share(i / 50) * (shape.high[1] - shape.low[1]);
                let p = [x - eye.x, -eye.y, z - eye.z].map(|v| v as f32);
                let c = matrix.mul_vec4(Vec4::new(p[0], p[1], p[2], 1.0));
                if c.w <= 0.1 || c.x.abs() > c.w || c.y.abs() > c.w {
                    continue;
                }
                seen += 1;
                let at = [
                    (0.5 + 0.5 * c.x / c.w) * 640.0,
                    (0.5 - 0.5 * c.y / c.w) * 360.0,
                ];
                let [x, y, w, h] = part.expect("some of it is seen").map(|v| v as f32);
                assert!(at[0] >= x && at[0] <= x + w, "{at:?} for {part:?}");
                assert!(at[1] >= y && at[1] <= y + h, "{at:?} for {part:?}");
            }
            match part {
                None => none += 1,
                Some([x, y, w, h]) => {
                    assert!(w > 0 && h > 0 && x + w <= 640 && y + h <= 360);
                    partial += u32::from(seen > 0 && w * h < 640 * 360 / 2);
                }
            }
        }
        println!("{partial} parts under half the picture, {none} bodies out of it");
        assert!(partial > 50 && none > 50);
    }

    fn lanes(ripples: Ripples, time_s: f64) -> Vec<[f32; 4]> {
        let shape = Shape::new(&[[0.0, 0.0], [9.0, 0.0], [9.0, 9.0], [0.0, 9.0]]).unwrap();
        let look = WaterLook {
            ripples,
            ..WaterLook::lake()
        };
        let origin = WorldPos(DVec3::new(0.0, 0.0, 0.0));
        body_uniform(&shape, 0.0, &look, time_s, [4.0; 2], origin)
    }

    #[test]
    fn ripples_keep_their_slope() {
        let mut rng = Rng::stream(1, StreamId::from_name("env38.slope"));
        for (slope, length_m) in [(0.05, 2.0), (0.02, 0.8), (0.2, 6.0)] {
            let ripples = Ripples {
                slope,
                length_m,
                toward: Vec2::new(-0.6, 0.8),
            };
            let body = lanes(ripples, 1_234.5);
            let mut sum = 0.0;
            for _ in 0..100_000 {
                let q = [0, 1].map(|_| (rng.f32() - 0.5) * 400.0 * length_m);
                let ([x, z], lost) = twin::ripples(&body, q, [[0.0; 2]; 2]);
                assert_eq!(lost, 0.0);
                sum += f64::from(x * x + z * z);
            }
            let rms = (sum / 1e5).sqrt() as f32;
            println!("slope {slope}, {length_m} m: rms {rms}");
            assert!((rms / slope - 1.0).abs() <= 0.02, "{rms} for {slope}");
        }
        // What fades out of the normal goes to the roughness, whatever the pixel's size.
        let body = lanes(WaterLook::lake().ripples, 7.0);
        let (n, whole) = (20_000, 0.05f64 * 0.05);
        for step in [0.0f32, 0.01, 0.03, 0.1, 0.3, 1.0, 3.0] {
            let mut kept = 0.0;
            let mut gone = 0.0;
            for _ in 0..n {
                let q = [0, 1].map(|_| (rng.f32() - 0.5) * 800.0);
                let ([x, z], lost) = twin::ripples(&body, q, [[step, 0.0], [0.0, step]]);
                kept += f64::from(x * x + z * z) / f64::from(n);
                gone = f64::from(lost);
            }
            println!("pixels of {step} m: {kept:.6} kept, {gone:.6} lost of {whole:.6}");
            assert!((kept + gone - whole).abs() <= 1e-4);
        }
    }

    #[test]
    fn ripples_do_not_repeat() {
        // A lake, a pool and a river.
        for (look, spread, set) in [
            (WaterLook::lake(), Spread::STILL, 0),
            (WaterLook::pool(), Spread::STILL, 0),
            (WaterLook::river(), RIVER_RIPPLES, 0),
            (WaterLook::river(), RIVER_RIPPLES, 1),
        ] {
            let length_m = f64::from(look.ripples.length_m);
            let state = ripple_waves(&look.ripples, spread, set, 0.0);
            let k: Vec<[f64; 2]> = state
                .waves
                .iter()
                .map(|w| TAU / f64::from(w.wavelength_m))
                .zip(&state.waves)
                .map(|(k, w)| [k * f64::from(w.direction.x), k * f64::from(w.direction.y)])
                .collect();
            // How like itself the pattern is `d` metres on: 1 is the same again.
            let (mut most, mut at) = (0.0f64, [0.0; 2]);
            for xi in 0..=200 {
                for zi in -4_000..=4_000 {
                    let d = [f64::from(xi), 0.05 * f64::from(zi)];
                    let away = d[0].hypot(d[1]);
                    if !(4.0 * length_m..=200.0).contains(&away) {
                        continue;
                    }
                    let like = k.iter().map(|k| (k[0] * d[0] + k[1] * d[1]).cos());
                    let like = like.sum::<f64>() / RIPPLES as f64;
                    if like > most {
                        (most, at) = (like, d);
                    }
                }
            }
            println!("{length_m} m: at most {most:.3} like itself, {at:?} m on");
            assert!(most <= 0.85, "{most} at {at:?}");
        }
    }

    #[test]
    fn a_tint_is_the_colour_and_the_clarity() {
        let look = WaterLook::tinted([0.10, 0.20, 0.16], 4.0);
        let sigma: [f32; 3] =
            std::array::from_fn(|i| look.absorption_per_m[i] + look.scattering_per_m[i]);
        // A twentieth is left after 4 m of green, and less of the others.
        assert!(((-4.0 * sigma[1]).exp() - 0.05).abs() < 0.001);
        assert!(sigma[0] > sigma[2] && sigma[2] > sigma[1]);
        for (c, want) in [0.10, 0.20, 0.16].into_iter().enumerate() {
            assert!((look.scattering_per_m[c] / sigma[c] - want).abs() < 1e-6);
        }
        assert_eq!(look, WaterLook::lake());
        assert_eq!(WaterLook::of_kind(WaterBodyKind::Pool), WaterLook::pool());
        for (color, clarity) in [
            ([f32::NAN, -1.0, 7.0], 0.0),
            ([0.0; 3], f32::NAN),
            ([1.0; 3], f32::INFINITY),
        ] {
            let look = WaterLook::tinted(color, clarity);
            let numbers = [look.absorption_per_m, look.scattering_per_m];
            assert!(numbers.iter().flatten().all(|v| v.is_finite() && *v >= 0.0));
        }
        let odd = WaterLook {
            absorption_per_m: [f32::NAN, -1.0, 0.5],
            scattering_per_m: [f32::INFINITY, 0.1, 0.0],
            roughness: 9.0,
            ripples: Ripples {
                slope: 3.0,
                length_m: f32::NAN,
                toward: Vec2::new(0.0, f32::NAN),
            },
            sky: 2.0,
            foam: 1.5,
            visible: true,
            underside: 3.0,
        };
        let clean = odd.cleaned();
        assert_eq!(clean.absorption_per_m, [0.0, 0.0, 0.5]);
        assert_eq!(clean.scattering_per_m, [0.0, 0.1, 0.0]);
        assert_eq!((clean.roughness, clean.sky), (1.0, 1.0));
        assert_eq!((clean.underside, clean.foam), (1.0, 1.0));
        assert_eq!((clean.ripples.slope, clean.ripples.length_m), (0.2, 0.05));
        assert_eq!(clean.ripples.toward, Vec2::X);
    }

    #[test]
    fn overlapping_bodies_are_set_apart() {
        let square = |x: f64, half: f64| {
            [
                [x - half, -half],
                [x + half, -half],
                [x + half, half],
                [x - half, half],
            ]
        };
        let shapes = [
            square(0.0, 10.0),
            square(0.0, 10.0),
            square(20.0, 10.0),
            square(2.0, 3.0),
        ]
        .map(|o| Shape::new(&o).unwrap());
        // The same ground, a shared shore, and one inside another.
        let overlaps = |a: usize, b: usize| shapes[a].overlaps(&shapes[b]);
        assert!(overlaps(0, 1) && overlaps(0, 3) && overlaps(3, 0));
        assert!(!overlaps(0, 2) && !overlaps(2, 3));
        let surface = |id: u32, priority: i16, level_m: f64| StillSurface {
            id: WaterBodyId(id),
            kind: WaterBodyKind::Lake,
            priority,
            outline: Arc::from([[0.0; 2]; 3]),
            level_m,
        };
        let levels = |mut all: Vec<StillSurface>, overlap: bool| {
            all.sort_by(by_precedence);
            // On the same ground, or on ground 20 m apart.
            let place = |s: &StillSurface| {
                if overlap {
                    0
                } else {
                    2 * usize::from(s.id.0 > 1)
                }
            };
            let on: Vec<_> = all.iter().map(|s| &shapes[place(s)]).collect();
            let stood: Vec<_> = all.iter().map(stood).collect();
            let drawn = drawn_levels(&stood, &on, &mut Overlaps::new());
            let ids = all.iter().map(|s| s.id.0);
            ids.zip(drawn).collect::<Vec<_>>()
        };
        // The greater priority wins, then the higher, then the greater id.
        let two = vec![surface(1, 1, 5.0), surface(2, 0, 5.01)];
        assert_eq!(levels(two.clone(), true), [(1, 5.0), (2, 5.0 - APART_M)]);
        assert_eq!(levels(two, false), [(1, 5.0), (2, 5.01)]);
        let same = vec![surface(1, 1, 5.0), surface(2, 1, 5.0)];
        assert_eq!(levels(same, true), [(2, 5.0), (1, 5.0 - APART_M)]);
        // Set apart from the first, the third would meet the second.
        let three = vec![
            surface(1, 3, 5.0),
            surface(2, 2, 4.975),
            surface(3, 1, 4.99),
        ];
        let got = levels(three, true);
        assert_eq!(got[1], (2, 4.975));
        assert!((got[2].1 - (4.975 - APART_M)).abs() < 1e-12);
        // Well apart they stay where they are.
        let apart = vec![surface(1, 1, 5.0), surface(2, 1, 4.0)];
        assert_eq!(levels(apart, true), [(1, 5.0), (2, 4.0)]);
    }

    #[test]
    fn many_separate_bodies_cost_little() {
        let n = 1_024u32;
        let square = |x: f64, z: f64| {
            Shape::new(&[[x, z], [x + 4.0, z], [x + 4.0, z + 4.0], [x, z + 4.0]]).unwrap()
        };
        let surface = |i: u32| StillSurface {
            id: WaterBodyId(n - i),
            kind: WaterBodyKind::Pool,
            priority: 0,
            outline: Arc::from([[0.0; 2]; 3]),
            level_m: 2.0,
        };
        let surfaces: Vec<_> = (0..n).map(surface).collect();
        // All at one level, in a square, a row each way, and a row where each covers the next: there
        // every second one is lowered, and only it is asked about.
        type Place = fn(f64) -> [f64; 2];
        let places: [(&str, Place, usize); 4] = [
            (
                "a square",
                |i| [6.0 * (i % 32.0), 6.0 * (i / 32.0).floor()],
                0,
            ),
            ("a row", |i| [6.0 * i, 0.0], 0),
            ("a column", |i| [0.0, 6.0 * i], 0),
            ("a chain", |i| [3.0 * i, 0.0], 512),
        ];
        for (name, place, pairs) in places {
            let shapes: Vec<_> = (0..n)
                .map(|i| place(f64::from(i)))
                .map(|[x, z]| square(x, z))
                .collect();
            let shapes: Vec<_> = shapes.iter().collect();
            let looks = Neighbours::new(&shapes).looks;
            let mut known = Overlaps::new();
            let stood: Vec<_> = surfaces.iter().map(stood).collect();
            let levels = drawn_levels(&stood, &shapes, &mut known);
            println!("{name}: {looks} pairs looked at, {} kept", known.len());
            assert!(looks <= 64 * n as usize, "{name}: {looks}");
            assert_eq!(known.len(), pairs, "{name}");
            if pairs == 0 {
                assert!(levels.iter().all(|l| *l == 2.0), "{name}");
            } else {
                let off = levels.windows(2).map(|l| (l[0] - l[1]).abs());
                assert!(off.fold(f64::INFINITY, f64::min) >= APART_M - 1e-6);
            }
        }
    }
}
