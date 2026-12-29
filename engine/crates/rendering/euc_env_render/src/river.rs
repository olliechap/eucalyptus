//! Rivers on the CPU side (ENV-08): the strip over a river's sections, the timing of its ripples,
//! what it runs into, and what the shader needs of the rivers one view shows.
//!
//! The strip carries the query's own numbers: how far across a point is, the current, the fall
//! and the depth of its section. The shader (`river_gpu.rs`) turns them into the parabola
//! `WaterQuery` has across the river, so what is drawn moves as a float does. A river is a mesh
//! once; its rise, its look and the time are in the uniform.
//!
//! The ripples are made as a lake's, but half of them run the other way, and in a quick river they
//! run at a twentieth of their pace. So the pattern as a whole goes nowhere of its own, and the current
//! alone carries it: a ripple a metre long would else outrun most rivers, up them as well as down.
//! Two copies of it are carried, each for [`RiverShape::period_s`] and put back while its weight is
//! 0, half a period apart. The second has sixteen ripples of its own: two like patterns would add up in
//! one place and at one moment and cancel in the next, and the river would pulse.

use std::collections::HashMap;
use std::sync::Arc;

use euc_env_water::{OceanWaveState, RiverSection, WaterBodyId};
use euc_math::WorldPos;
use euc_renderer::View;

use crate::ocean::waves_at;
use crate::water::{
    drawn_levels, part_of, ripple_steepness, ripple_waves, seen_box, turn, Foot, Neighbours,
    Overlaps, Ripples, Shape, Spread, Stood, WaterLook, APART_M, MAX_BODIES, RIPPLES,
    VIEW_HEAD_BYTES,
};

/// `vec4`s of a river in the uniform before its three sets of ripples.
const RIVER_HEAD_VECS: usize = 11;
pub(crate) const RIVER_BYTES: u64 = (RIVER_HEAD_VECS + 3 * RIPPLES) as u64 * 16;
/// Most rocks a view's rivers show white water round (ENV-41).
pub(crate) const MAX_ROCKS: usize = 64;
pub(crate) const RIVER_UNIFORM_BYTES: u64 =
    VIEW_HEAD_BYTES + MAX_ROCKS as u64 * 16 + MAX_BODIES as u64 * RIVER_BYTES;

/// Numbers of one vertex: its place and how far across it is (-1 to 1); the current on its
/// section's centre line and the fall, along x and z; the section's depth and the way left to the
/// river's end.
pub(crate) const VERTEX_FLOATS: usize = 10;
/// Banks and centre.
const ACROSS: usize = 3;
/// Farthest a joint's bank is put out, in half widths.
const MITRE_MOST: f64 = 2.0;
/// Sections in one of the boxes a view is tested against.
const BOX_SECTIONS: usize = 32;
/// From this current on, in m/s, the ripples keep only [`LEAST_PACE`] of their own speed.
const CARRIED_MPS: f64 = 0.4;
const LEAST_PACE: f64 = 0.05;
/// Of a lake's sixteen ripples, over five octaves, only six or seven are long enough to show where a
/// river is some 20 m off, and so few weave a grid. More of these are long, and they run every way.
pub(crate) const RIVER_RIPPLES: Spread = Spread {
    octaves: 3.0,
    crowd: 2,
    turn: 0.5 * std::f64::consts::PI,
};
/// The ripples of each copy that run against the wind, by bits: the eight of sixteen that leave the
/// pattern the least way of its own.
const AGAINST: [u16; 2] = [0b0011_1100_0010_1110, 0b0111_1100_0011_0100];
/// The most pairs of a point and a triangle, or of two sides, worth an exact answer.
const PAIRS: usize = 1 << 22;
/// A river's end stands in water less than the first of these below it, and by the second it is
/// a fall.
const FALL_M: [f64; 2] = [0.1, 0.5];
/// The foot of a fall reaches a half width and this share of its drop out, and at most so far.
const FOOT_SHARE: f64 = 0.5;
const FOOT_MOST_M: f64 = 12.0;

/// How much of a mouth an end `over_m` over the water below is: 1 where it runs in, 0 for a fall.
fn mouth_strength(over_m: f64) -> f64 {
    let below = (over_m - FALL_M[0]) / (FALL_M[1] - FALL_M[0]);
    let below = below.clamp(0.0, 1.0);
    1.0 - below * below * (3.0 - 2.0 * below)
}

/// A river's strip as the GPU holds it.
#[derive(Clone, Debug)]
pub(crate) struct RiverShape {
    /// The strip from above. Its origin is the river's, on the ground.
    pub plan: Shape,
    /// The height the vertices are measured from.
    pub origin_y: f64,
    pub vertices: Vec<[f32; VERTEX_FLOATS]>,
    /// Low and high corners of the strip's parts, in the world.
    boxes: Vec<[[f64; 3]; 2]>,
    /// Seconds a copy of the ripples is carried for.
    pub period_s: f64,
    /// How much of their own speed the ripples keep.
    own_pace: f64,
    /// The last section, where the river runs out.
    end: RiverSection,
}

impl RiverShape {
    /// `sections` are a [`euc_env_water::RiverSurface`]'s: two at least, none in the place of the
    /// one before it.
    pub fn new(sections: &[RiverSection]) -> Self {
        let n = sections.len();
        let along: Vec<Along> = sections
            .windows(2)
            .map(|s| Along::new(&s[0], &s[1]))
            .collect();
        let mut plan: Vec<[f64; 2]> = Vec::with_capacity(ACROSS * n);
        for (i, s) in sections.iter().enumerate() {
            let (before, after) = (&along[i.max(1) - 1], &along[i.min(n - 2)]);
            let mean = [0, 1].map(|a| before.dir[a] + after.dir[a]);
            let long = mean[0].hypot(mean[1]);
            // Where the river turns right back there is no middle direction.
            let dir = if long > 1e-9 {
                mean.map(|m| m / long)
            } else {
                after.dir
            };
            // Out along the joint's middle line, so that the bank is a half width from both parts.
            let cos = (dir[0] * after.dir[0] + dir[1] * after.dir[1]).max(1.0 / MITRE_MOST);
            let out = s.half_width_m / cos;
            for side in [-1.0, 0.0, 1.0] {
                let mut p = [s.x - side * out * dir[1], s.z + side * out * dir[0]];
                // Inside a bend tighter than the river is wide the bank would run back: it waits
                // for the river to come round.
                if i > 0 {
                    let last = plan[plan.len() - ACROSS];
                    if (p[0] - last[0]) * before.dir[0] + (p[1] - last[1]) * before.dir[1] < 0.0 {
                        p = last;
                    }
                }
                plan.push(p);
            }
        }
        let mut indices = Vec::with_capacity(12 * (n - 1));
        for i in 0..n as u32 - 1 {
            for side in 0..ACROSS as u32 - 1 {
                let a = ACROSS as u32 * i + side;
                let (b, c, d) = (a + 1, a + ACROSS as u32, a + ACROSS as u32 + 1);
                for [a, b, c] in [[a, b, c], [b, d, c]] {
                    let area = turn(plan[a as usize], plan[b as usize], plan[c as usize]);
                    // Every triangle faces up, so its front is the eye above it.
                    if area > 0.0 {
                        indices.extend([a, b, c]);
                    } else if area < 0.0 {
                        indices.extend([a, c, b]);
                    }
                }
            }
        }
        let plan = Shape::from_parts(&plan, indices);
        let heights = sections.iter().map(|s| s.y);
        let origin_y = heights.fold(f64::INFINITY, f64::min).floor();

        // How far it is to the end from each section.
        let mut left = vec![0.0f64; n];
        for i in (0..n - 1).rev() {
            left[i] = left[i + 1] + along[i].run;
        }
        let mut vertices = Vec::with_capacity(ACROSS * n);
        for (i, s) in sections.iter().enumerate() {
            let (before, after) = (&along[i.max(1) - 1], &along[i.min(n - 2)]);
            let flow =
                [0, 1].map(|a| 0.5 * f64::from(s.speed_mps) * (before.flow(a) + after.flow(a)));
            let fall = [0, 1].map(|a| 0.5 * (before.fall(a) + after.fall(a)));
            for side in 0..ACROSS {
                let [x, z] = plan.points[ACROSS * i + side];
                vertices.push([
                    x,
                    (s.y - origin_y) as f32,
                    z,
                    side as f32 - 1.0,
                    flow[0] as f32,
                    flow[1] as f32,
                    fall[0] as f32,
                    fall[1] as f32,
                    s.depth_m,
                    left[i] as f32,
                ]);
            }
        }
        let boxes = (0..n - 1)
            .step_by(BOX_SECTIONS)
            .map(|from| {
                let to = (from + BOX_SECTIONS).min(n - 1);
                let (mut low, mut high) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                for (i, s) in sections.iter().enumerate().take(to + 1).skip(from) {
                    for [x, z] in &plan.points[ACROSS * i..ACROSS * (i + 1)] {
                        let p = [
                            plan.origin[0] + f64::from(*x),
                            s.y,
                            plan.origin[1] + f64::from(*z),
                        ];
                        for axis in 0..3 {
                            low[axis] = low[axis].min(p[axis]);
                            high[axis] = high[axis].max(p[axis]);
                        }
                    }
                }
                [low, high]
            })
            .collect();
        // Across the river the current falls off to nothing within a half width, so a pattern
        // carried for longer would be drawn out of its shape.
        let quickest = sections
            .iter()
            .map(|s| s.half_width_m / f64::from(s.speed_mps).abs())
            .fold(f64::INFINITY, f64::min);
        let speeds = sections.iter().map(|s| f64::from(s.speed_mps).abs());
        let mean = speeds.sum::<f64>() / n as f64;
        Self {
            plan,
            origin_y,
            vertices,
            boxes,
            period_s: (0.6 * quickest).clamp(0.5, 8.0),
            own_pace: (1.0 - mean / CARRIED_MPS).max(LEAST_PACE),
            end: sections[n - 1],
        }
    }

    /// The river's height at its end, `rise_m` above the authored one.
    pub fn end_m(&self, rise_m: f64) -> f64 {
        self.end.y + rise_m
    }

    fn raised(&self, rise_m: f64) -> impl Iterator<Item = [[f64; 3]; 2]> + '_ {
        let up = move |[x, y, z]: [f64; 3]| [x, y + rise_m, z];
        self.boxes.iter().map(move |b| b.map(up))
    }

    /// The lowest and the highest it stands anywhere, `rise_m` above the authored surface.
    pub fn stands_m(&self, rise_m: f64) -> [f64; 2] {
        let none = [f64::INFINITY, f64::NEG_INFINITY];
        (self.raised(rise_m)).fold(none, |s, [low, high]| [s[0].min(low[1]), s[1].max(high[1])])
    }

    /// How far the eye is from the river, or `None` when `view` shows none of it.
    pub fn seen_from(&self, view: &View, rise_m: f64) -> Option<f64> {
        let seen = self.raised(rise_m);
        let seen = seen.filter_map(|[low, high]| seen_box(view, low, high));
        seen.min_by(f64::total_cmp)
    }

    /// The part of the picture the river's boxes cover, as `screen_part`.
    pub fn screen_part(&self, view: &View, rise_m: f64) -> Option<[u32; 4]> {
        let parts = self.raised(rise_m).flat_map(|b| {
            // A box is its six sides.
            let corner = |i: usize| [0, 1, 2].map(|axis| b[(i >> axis) & 1][axis]);
            [
                [0, 1, 3, 2],
                [4, 5, 7, 6],
                [0, 1, 5, 4],
                [2, 3, 7, 6],
                [0, 2, 6, 4],
                [1, 3, 7, 5],
            ]
            .map(|side| part_of(view, &side.map(corner)))
        });
        parts.flatten().reduce(join)
    }

    /// The surface over a point of the ground, if the strip covers it.
    fn over(&self, p: [f64; 2]) -> Option<Over> {
        let (triangle, share) = self.plan.over(p)?;
        let mix = |lane: usize| -> f64 {
            let at = triangle.iter().zip(share);
            at.map(|(i, s)| s * f64::from(self.vertices[*i as usize][lane]))
                .sum()
        };
        let across = mix(3);
        let profile = 1.0 - across * across;
        Some(Over {
            y: self.origin_y + mix(1),
            flow: [mix(4) * profile, mix(5) * profile],
        })
    }
}

/// The least rectangle over two parts of the picture.
pub(crate) fn join(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    let low = [a[0].min(b[0]), a[1].min(b[1])];
    let high = [0, 1].map(|i| (a[i] + a[i + 2]).max(b[i] + b[i + 2]));
    [low[0], low[1], high[0] - low[0], high[1] - low[1]]
}

struct Over {
    y: f64,
    flow: [f64; 2],
}

/// The straight part between two sections.
struct Along {
    /// Unit, along x and z.
    dir: [f64; 2],
    /// Metres on the ground, and up.
    run: f64,
    up: f64,
}

impl Along {
    fn new(a: &RiverSection, b: &RiverSection) -> Self {
        let run = (b.x - a.x).hypot(b.z - a.z);
        Self {
            dir: [(b.x - a.x) / run, (b.z - a.z) / run],
            run,
            up: b.y - a.y,
        }
    }

    /// What a current of 1 along the surface is on the ground.
    fn flow(&self, axis: usize) -> f64 {
        self.dir[axis] * self.run / self.run.hypot(self.up)
    }

    /// Metres the surface rises for one along `axis`.
    fn fall(&self, axis: usize) -> f64 {
        self.dir[axis] * self.up / self.run
    }
}

// ----- the water about it -----

/// How a body stands in the plan: a lake flat at height 0, or a river as authored.
#[derive(Clone, Copy)]
pub(crate) enum Stands<'a> {
    Still(&'a Shape),
    River(&'a RiverShape),
}

impl Stands<'_> {
    fn plan(&self) -> &Shape {
        match self {
            Stands::Still(shape) => shape,
            Stands::River(river) => &river.plan,
        }
    }

    fn height(&self, corner: usize) -> f64 {
        match self {
            Stands::Still(_) => 0.0,
            Stands::River(river) => river.origin_y + f64::from(river.vertices[corner][1]),
        }
    }

    fn over(&self, p: [f64; 2]) -> Option<Over> {
        match self {
            Stands::Still(shape) => shape.over(p).map(|_| Over {
                y: 0.0,
                flow: [0.0; 2],
            }),
            Stands::River(river) => river.over(p),
        }
    }

    /// The sides of its triangles that `other`'s may cross where the two come closest: all of a
    /// river's, and of a lake, which is level, the shore alone.
    fn sides(&self, other: &Shape) -> Vec<[usize; 2]> {
        let plan = self.plan();
        let triangles = plan.indices.as_chunks::<3>().0.iter();
        let sides = triangles.flat_map(|[a, b, c]| [[a, b], [b, c], [c, a]]);
        let mut sides: Vec<[u32; 2]> = sides.map(|[a, b]| [*a.min(b), *a.max(b)]).collect();
        sides.sort_unstable();
        let shore = matches!(self, Stands::Still(_));
        let sides = sides
            .chunk_by(|a, b| a == b)
            .filter(|same| !shore || same.len() == 1);
        let sides = sides.map(|same| same[0].map(|i| i as usize));
        let near = |s: &[usize; 2]| {
            let [a, b] = s.map(|i| plan.corner(i));
            (0..2).all(|x| a[x].min(b[x]) <= other.high[x] && a[x].max(b[x]) >= other.low[x])
        };
        sides.filter(near).collect()
    }

    /// The least and the most `self` stands over `other` where both are; `None` when they share no
    /// ground. Both are flat between their triangles' sides, so that is at a corner of one inside
    /// the other or where a side of one crosses a side of the other.
    fn gaps(&self, other: &Stands<'_>) -> Option<[f64; 2]> {
        let mut out: Option<[f64; 2]> = None;
        let mut take = |gap: f64| {
            let [low, high] = out.unwrap_or([gap; 2]);
            out = Some([low.min(gap), high.max(gap)]);
        };
        for (a, b, sign) in [(self, other, 1.0), (other, self, -1.0)] {
            let (from, under) = (a.plan(), b.plan());
            let inside: Vec<_> = (0..from.points.len())
                .map(|i| (i, from.corner(i)))
                .filter(|(_, p)| (0..2).all(|x| p[x] >= under.low[x] && p[x] <= under.high[x]))
                .collect();
            let exact = inside.len() * (under.indices.len() / 3) <= PAIRS;
            for (i, p) in inside {
                let own = a.height(i);
                if exact {
                    if let Some(over) = b.over(p) {
                        take(sign * (own - over.y));
                    }
                } else if let Stands::Still(_) = b {
                    take(sign * own);
                }
            }
        }
        let (ours, theirs) = (self.sides(other.plan()), other.sides(self.plan()));
        if ours.len() * theirs.len() <= PAIRS {
            fn ends(of: &Stands<'_>, side: &[usize; 2]) -> [([f64; 2], f64); 2] {
                side.map(|i| (of.plan().corner(i), of.height(i)))
            }
            let theirs: Vec<_> = theirs.iter().map(|side| ends(other, side)).collect();
            for side in &ours {
                let ours = ends(self, side);
                for theirs in &theirs {
                    if let Some([a, b]) = crossing(ours.map(|p| p.0), theirs.map(|p| p.0)) {
                        let up = |[from, to]: [([f64; 2], f64); 2], share: f64| {
                            from.1 + (to.1 - from.1) * share
                        };
                        take(up(ours, a) - up(*theirs, b));
                    }
                }
            }
        }
        out
    }
}

/// How far along each of two lines on the ground they cross, from 0 to 1, if they do.
fn crossing(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> Option<[f64; 2]> {
    let less = |p: [f64; 2], q: [f64; 2]| [p[0] - q[0], p[1] - q[1]];
    let cross = |p: [f64; 2], q: [f64; 2]| p[0] * q[1] - p[1] * q[0];
    let (along, other, apart) = (less(a[1], a[0]), less(b[1], b[0]), less(b[0], a[0]));
    let whole = cross(along, other);
    // Two on one line meet at a corner, which is looked at by itself.
    if whole == 0.0 {
        return None;
    }
    let shares = [cross(apart, other) / whole, cross(apart, along) / whole];
    (shares.iter().all(|s| (0.0..=1.0).contains(s))).then_some(shares)
}

/// Where a river's end stands in another body.
#[derive(Clone, Debug)]
pub(crate) struct Landing {
    /// The way left to the river's end where its centre line comes into the body.
    enters_m: f64,
    /// Its sections in the body, from the end up: the way left, and how far the centre line stands
    /// over the body there, both as authored.
    stands: Vec<[f64; 2]>,
    /// The body's height there, as authored; a lake's is 0.
    y: f64,
    flow: [f64; 2],
}

/// How far from its end a river is under other water, whose surface shows there and not its own.
/// `stands` has its sections from the end up: the way left, and how far it stands over that water.
fn under_m(stands: impl Iterator<Item = [f64; 2]>) -> f64 {
    let mut last: Option<[f64; 2]> = None;
    for [left, over] in stands {
        if over >= 0.0 {
            // Between two sections, so that it moves evenly as the water rises.
            return last.map_or(0.0, |[l, o]| l + (left - l) * o / (o - over));
        }
        last = Some([left, over]);
    }
    last.map_or(0.0, |[left, _]| left)
}

impl RiverShape {
    /// The centre line's sections from the end up: their number, their height as authored, and the
    /// way left from each.
    fn upward(&self) -> impl Iterator<Item = (usize, f64, f64)> + '_ {
        (0..self.vertices.len() / ACROSS).rev().map(|i| {
            let centre = ACROSS * i + 1;
            let v = &self.vertices[centre];
            (centre, self.origin_y + f64::from(v[1]), f64::from(v[9]))
        })
    }

    fn landing(&self, on: &Stands<'_>) -> Option<Landing> {
        let end = on.over([self.end.x, self.end.z])?;
        let most = PAIRS / (on.plan().indices.len() / 3).max(1);
        let stands: Vec<_> = self
            .upward()
            .take(most.max(1))
            .map_while(|(centre, y, left)| Some([left, y - on.over(self.plan.corner(centre))?.y]))
            .collect();
        Some(Landing {
            enters_m: stands.last().map_or(0.0, |s| s[0]),
            stands,
            y: end.y,
            flow: end.flow,
        })
    }

    /// How far from its end the sea covers the river: from where its waves reach up to it. `rise_m`
    /// is how far the river stands over its sections.
    fn under_sea_m(&self, sea: &Sea, rise_m: f64) -> f64 {
        let up_to = |height_m: f64| {
            under_m(
                self.upward()
                    .map(|(_, y, left)| [left, y + rise_m - height_m]),
            )
        };
        let still = up_to(sea.level_m);
        // The crests turn two widths more at most, or a river that runs level for miles just over
        // the sea would be sea all the way.
        up_to(sea.highest_m).min(still + 4.0 * self.end.half_width_m)
    }
}

/// What two bodies are to each other, once asked, and how the last frame's bodies stand.
#[derive(Default)]
pub(crate) struct Meetings {
    /// The first over the second.
    gaps: HashMap<(WaterBodyId, WaterBodyId), Option<[f64; 2]>>,
    /// A river's end, in the second.
    landings: HashMap<(WaterBodyId, WaterBodyId), Option<Arc<Landing>>>,
    settled: Settled,
    /// Pairs of bodies looked at to find those near each other, and pairs whose shapes were set
    /// against each other: what the frames so far have cost.
    pub looks: usize,
    pub asked: usize,
}

/// How the bodies of a frame are set apart. It holds until one of them moves, comes or goes.
#[derive(Default)]
struct Settled {
    lakes: Vec<Stood>,
    rivers: Vec<Stood>,
    /// The heights to draw the lakes at.
    levels: Vec<f64>,
    /// How far below its own height to draw each river.
    drops: Vec<f64>,
    /// The bodies each river's end stands in.
    ends: Vec<Vec<End>>,
}

struct End {
    body: EndsIn,
    landing: Arc<Landing>,
}

/// A body by its place in the frame's lakes or rivers.
#[derive(Clone, Copy)]
enum EndsIn {
    /// With where its ripples are measured from.
    Still(usize, [f64; 2]),
    River(usize),
}

/// A river to draw.
pub(crate) struct Placed<'a> {
    pub id: WaterBodyId,
    pub priority: i16,
    pub rise_m: f64,
    pub look: WaterLook,
    pub shape: &'a RiverShape,
}

/// The lakes and pools of a frame, in the order they win a query.
pub(crate) struct Lakes<'a> {
    pub stood: &'a [Stood],
    /// The heights they are drawn at as far as other lakes go ([`drawn_levels`]).
    pub levels: &'a [f64],
    pub look: &'a dyn Fn(usize) -> WaterLook,
    pub shape: &'a dyn Fn(usize) -> &'a Shape,
}

/// The water about a river: the lakes, all the frame's rivers, and the sea.
pub(crate) struct About<'a, 'l> {
    pub lakes: Lakes<'l>,
    pub rivers: &'a [Placed<'a>],
    pub sea: Option<Sea>,
}

impl Meetings {
    /// To be called when a body's mesh has changed or gone.
    pub fn forget(&mut self, id: WaterBodyId) {
        self.gaps.retain(|(a, b), _| *a != id && *b != id);
        self.landings.retain(|(a, b), _| *a != id && *b != id);
        self.settled = Settled::default();
    }

    /// The heights to draw the lakes at, once settled.
    pub fn levels(&self) -> &[f64] {
        &self.settled.levels
    }

    /// How far below its own height to draw a river, once settled.
    pub fn drop_m(&self, river: usize) -> f64 {
        self.settled.drops[river]
    }

    /// Finds the heights to draw the bodies at, and what each river runs into.
    ///
    /// It is the rule of [`drawn_levels`] with rivers in it: where two bodies come within 2 cm of
    /// each other, the one that loses the query stands 2 cm below the other. A river's height
    /// varies, so what counts is where the two are closest and farthest over the ground they share.
    /// Between two rivers of one priority the one that ends higher wins, which is the one that runs
    /// into the other.
    pub fn settle(&mut self, about: &About<'_, '_>, known: &mut Overlaps) {
        let (lakes, rivers) = (&about.lakes, about.rivers);
        let flowing = rivers.iter().map(|r| (r.id, r.priority, r.rise_m));
        // While nothing moves there is nothing to do.
        if lakes.stood == self.settled.lakes
            && flowing.clone().eq(self.settled.rivers.iter().copied())
        {
            return;
        }
        struct Body<'a> {
            id: WaterBodyId,
            stands: Stands<'a>,
            /// Its place among the lakes or the rivers.
            index: usize,
            key: (i16, f64),
        }
        let shapes: Vec<&Shape> = (0..lakes.stood.len()).map(|i| (lakes.shape)(i)).collect();
        let mut lowered = lakes.stood.to_vec();
        let mut drops = vec![0.0f64; rivers.len()];
        let mut levels = lakes.levels.to_vec();
        let still = lakes.stood.iter().zip(&shapes).enumerate();
        let still = still.map(|(i, ((id, priority, level_m), shape))| Body {
            id: *id,
            stands: Stands::Still(shape),
            index: i,
            key: (*priority, *level_m),
        });
        let mut bodies: Vec<Body<'_>> = still.collect();
        bodies.extend(rivers.iter().enumerate().map(|(i, r)| Body {
            id: r.id,
            stands: Stands::River(r.shape),
            index: i,
            key: (r.priority, r.shape.end_m(r.rise_m)),
        }));
        bodies.sort_by(|a, b| {
            (b.key.0.cmp(&a.key.0))
                .then(b.key.1.total_cmp(&a.key.1))
                .then(b.id.cmp(&a.id))
        });
        let plans: Vec<&Shape> = bodies.iter().map(|b| b.stands.plan()).collect();
        let Neighbours { before, looks } = Neighbours::new(&plans);
        self.looks += looks;
        // Lowering one may bring it to the next. They only go down, so a few rounds settle any that
        // can be; the count holds a pile of a hundred coplanar bodies to a frame's time.
        for _ in 0..8 {
            let mut moved = [false; 2];
            for (loser, near) in bodies.iter().zip(&before) {
                for winner in near.iter().map(|w| &bodies[*w]) {
                    if let (Stands::Still(_), Stands::Still(_)) = (winner.stands, loser.stands) {
                        continue;
                    }
                    let asked = &mut self.asked;
                    let authored = self.gaps.entry((winner.id, loser.id)).or_insert_with(|| {
                        *asked += 1;
                        winner.stands.gaps(&loser.stands)
                    });
                    let Some(gaps) = *authored else {
                        continue;
                    };
                    let up = |b: &Body<'_>| match b.stands {
                        Stands::Still(_) => levels[b.index],
                        Stands::River(_) => rivers[b.index].rise_m - drops[b.index],
                    };
                    let gaps = gaps.map(|g| g + up(winner) - up(loser));
                    // A hair for the height's rounding to the vertex.
                    let close = |g: &&f64| g.abs() < APART_M - 1e-4;
                    let Some(gap) = gaps.iter().find(close) else {
                        continue;
                    };
                    match loser.stands {
                        Stands::Still(_) => {
                            levels[loser.index] -= APART_M - gap;
                            lowered[loser.index].2 = levels[loser.index];
                            moved[0] = true;
                        }
                        Stands::River(_) => {
                            drops[loser.index] += APART_M - gap;
                            moved[1] = true;
                        }
                    }
                }
            }
            if moved == [false; 2] {
                break;
            }
            if moved[0] {
                levels = drawn_levels(&lowered, &shapes, known);
            }
        }
        // Which bodies each river's end stands in, of those near it.
        let mut ends: Vec<Vec<End>> = rivers.iter().map(|_| Vec::new()).collect();
        for (i, near) in before.iter().enumerate() {
            for (from, on) in near.iter().flat_map(|j| [(i, *j), (*j, i)]) {
                let (from, on) = (&bodies[from], &bodies[on]);
                let Stands::River(river) = from.stands else {
                    continue;
                };
                let asked = &mut self.asked;
                let landing = self.landings.entry((from.id, on.id)).or_insert_with(|| {
                    *asked += 1;
                    river.landing(&on.stands).map(Arc::new)
                });
                if let Some(landing) = landing {
                    let body = match on.stands {
                        Stands::Still(shape) => EndsIn::Still(on.index, shape.origin),
                        Stands::River(_) => EndsIn::River(on.index),
                    };
                    let landing = landing.clone();
                    ends[from.index].push(End { body, landing });
                }
            }
        }
        self.settled = Settled {
            lakes: lakes.stood.to_vec(),
            rivers: flowing.collect(),
            levels,
            drops,
            ends,
        };
    }

    /// The body that river `r` of `about` ends in, if any: of those there, the one a query would
    /// name without the river. `about` is what was settled.
    pub fn mouth(&self, r: usize, about: &About<'_, '_>) -> Option<Mouth> {
        let Settled { levels, drops, .. } = &self.settled;
        let river = &about.rivers[r];
        let end_m = river.shape.end_m(river.rise_m);
        let strength = |level_m: f64| mouth_strength(end_m - level_m);
        // How far the river is drawn over its sections.
        let up = river.rise_m - drops[r];
        let into = self.settled.ends[r].iter().map(|End { body, landing }| {
            let (id, priority, height_m, drawn_m, look, into) = match *body {
                EndsIn::Still(i, origin) => {
                    let (id, priority, level_m) = about.lakes.stood[i];
                    let look = (about.lakes.look)(i);
                    (id, priority, level_m, levels[i], look, Into::Still(origin))
                }
                EndsIn::River(i) => {
                    let other = &about.rivers[i];
                    let drawn_m = other.rise_m - drops[i];
                    let height_m = landing.y + other.rise_m;
                    let into = Into::River(landing.flow);
                    (
                        other.id,
                        other.priority,
                        height_m,
                        drawn_m,
                        other.look,
                        into,
                    )
                }
            };
            let stands = landing.stands.iter();
            let mouth = Mouth {
                look,
                strength: strength(height_m),
                enters_m: landing.enters_m,
                under_m: under_m(stands.map(|[left, over]| [*left, over + up - drawn_m])),
                into,
            };
            ((priority, height_m, id), mouth)
        });
        let best = into
            .filter(|(_, m)| m.strength > 0.0)
            .max_by(|(a, _), (b, _)| {
                (a.0.cmp(&b.0))
                    .then(a.1.total_cmp(&b.1))
                    .then(a.2.cmp(&b.2))
            });
        best.map(|(_, mouth)| mouth).or_else(|| {
            let sea = about.sea.as_ref()?;
            let under_m = river.shape.under_sea_m(sea, river.rise_m);
            let mouth = Mouth {
                look: sea.look,
                strength: strength(sea.level_m),
                enters_m: under_m,
                under_m,
                into: Into::Sea,
            };
            (mouth.strength > 0.0).then_some(mouth)
        })
    }

    /// Where river `r` of `about` falls into the lake, pool or river under its end: of those there,
    /// the one a query would name, which may be the sea. `None` where it runs in level. `about` is
    /// what was settled.
    pub fn fall(&self, r: usize, about: &About<'_, '_>) -> Option<Foot> {
        let river = &about.rivers[r];
        let end_m = river.shape.end_m(river.rise_m);
        let under = self.settled.ends[r]
            .iter()
            .map(|End { body, landing }| match *body {
                EndsIn::Still(i, _) => {
                    let (id, priority, level_m) = about.lakes.stood[i];
                    (priority, level_m, id)
                }
                EndsIn::River(i) => {
                    let other = &about.rivers[i];
                    (other.priority, landing.y + other.rise_m, other.id)
                }
            });
        let under = under.max_by(|a, b| {
            (a.0.cmp(&b.0))
                .then(a.1.total_cmp(&b.1))
                .then(a.2.cmp(&b.2))
        });
        let sea = about.sea.as_ref().map(|sea| (sea.priority, sea.level_m));
        let (height_m, into) = match (under, sea) {
            // The sea has flooded what is there.
            (Some((priority, height_m, _)), Some((its, level_m)))
                if its
                    .cmp(&priority)
                    .then(level_m.total_cmp(&height_m))
                    .is_gt() =>
            {
                (level_m, None)
            }
            (Some((_, height_m, into)), _) => (height_m, Some(into)),
            (None, Some((_, level_m))) => (level_m, None),
            (None, None) => return None,
        };
        let drop_m = end_m - height_m;
        let strength = 1.0 - mouth_strength(drop_m);
        let end = &river.shape.end;
        (strength > 0.0).then(|| Foot {
            at: [end.x, end.z],
            radius_m: (end.half_width_m + FOOT_SHARE * drop_m).min(FOOT_MOST_M),
            strength,
            into,
        })
    }
}

/// The water a river runs into, as its uniform has it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mouth {
    look: WaterLook,
    /// How much of a mouth it is: 1 where the end stands in the water, 0 for a fall.
    strength: f64,
    /// The way left to the river's end where it comes into the water, as seen from above.
    enters_m: f64,
    /// The way left where that water's surface comes over the river's: it is that water from there.
    under_m: f64,
    into: Into,
}

impl Mouth {
    /// Whether the water is the sea.
    pub fn is_the_seas(&self) -> bool {
        matches!(self.into, Into::Sea)
    }
}

#[derive(Clone, Copy, Debug)]
enum Into {
    /// A lake, whose ripples are measured from here.
    Still([f64; 2]),
    /// A river with this current there. The ripples stay the river's, as steep as that one's.
    River([f64; 2]),
    /// The sea: the ripples stay, and come to rest.
    Sea,
}

/// The sea a river may run into.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sea {
    pub priority: i16,
    pub level_m: f64,
    /// Where its highest crest may reach.
    pub highest_m: f64,
    pub look: WaterLook,
}

// ----- the uniform -----

/// Where the carried copies of the pattern are put back to, in the length of the longest ripple:
/// one after another, two at a time. Any two in a row are far apart, and not alike.
const OFFSETS: [[f64; 2]; 8] = [
    [0.0, 0.0],
    [17.3, -9.1],
    [-12.7, 21.9],
    [6.1, 31.3],
    [-27.9, -4.3],
    [23.3, 14.7],
    [-8.3, -25.7],
    [33.1, -18.9],
];

/// One carried copy of the ripples: its weight, the seconds it has been carried for (as many
/// before its place as after), and where it was put back to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Copy {
    pub weight: f64,
    pub age_s: f64,
    pub offset: [f64; 2],
}

/// The two copies at `time_s`, their squared weights 1 together, so the water is as rough at every
/// moment.
pub(crate) fn copies(ripples: &Ripples, period_s: f64, time_s: f64) -> [Copy; 2] {
    let made = [0u64, 1].map(|i| {
        let turns = time_s / period_s + 0.5 * i as f64;
        let share = turns.fract();
        let [x, z] = OFFSETS[((2 * turns.floor() as u64 + i) % 8) as usize];
        // Turned with the ripples, so that they are as unlike whatever way the wind blows.
        let [across, along] = [f64::from(ripples.toward.y), f64::from(ripples.toward.x)];
        let length = f64::from(ripples.length_m);
        Copy {
            weight: 1.0 - (2.0 * share - 1.0).abs(),
            age_s: (share - 0.5) * period_s,
            offset: [x * along - z * across, x * across + z * along].map(|v| v * length),
        }
    });
    let whole = made[0].weight.hypot(made[1].weight);
    made.map(|c| Copy {
        weight: c.weight / whole,
        ..c
    })
}

/// One copy's sixteen ripples, those of [`AGAINST`] turned round.
fn river_ripples(ripples: &Ripples, set: usize, time_s: f64) -> OceanWaveState {
    let mut copy = ripple_waves(ripples, RIVER_RIPPLES, set, time_s);
    for (i, wave) in copy.waves.iter_mut().enumerate() {
        if (AGAINST[set] >> i) & 1 == 1 {
            wave.direction *= -1.0;
        }
    }
    copy
}

/// One river as the shader takes it, `RIVER_BYTES` long. `rise_m` is the queried rise and `drop_m`
/// how far below it the river is drawn, and `rocks` where its rocks are among the view's; the rest is as `body_uniform` has it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn river_uniform(
    shape: &RiverShape,
    [rise_m, drop_m]: [f64; 2],
    look: &WaterLook,
    mouth: Option<&Mouth>,
    time_s: f64,
    anchor: [f64; 2],
    origin: WorldPos,
    rocks: std::ops::Range<usize>,
) -> Vec<[f32; 4]> {
    let look = look.cleaned();
    let place = shape.plan.origin;
    let from = |origin: [f64; 2]| [anchor[0] - origin[0], anchor[1] - origin[1]];
    let own = [0, 1].map(|set| {
        let pace = time_s * shape.own_pace;
        waves_at(&river_ripples(&look.ripples, set, pace), from(place))
    });
    let steep = ripple_steepness(&look.ripples) as f32;
    let [a, b] = copies(&look.ripples, shape.period_s, time_s)
        .map(|c| [c.weight, c.age_s, c.offset[0], c.offset[1]].map(|v| v as f32));

    let into = mouth.map_or(look, |m| m.look.cleaned());
    let their_steep = ripple_steepness(&into.ripples) as f32;
    // A lake's own ripples come in as the river's go out.
    let (theirs, flow, own_steep, set_steep) = match mouth.map(|m| m.into) {
        Some(Into::Still(at)) => {
            let waves = waves_at(
                &ripple_waves(&into.ripples, Spread::STILL, 0, time_s),
                from(at),
            );
            (Some(waves), [0.0; 2], 0.0, their_steep)
        }
        Some(Into::River(flow)) => (None, flow, their_steep, 0.0),
        Some(Into::Sea) | None => (None, [0.0; 2], steep, 0.0),
    };
    let [strength, enters_m, under_m] =
        mouth.map_or([0.0; 3], |m| [m.strength, m.enters_m, m.under_m]);
    let width = 2.0 * shape.end.half_width_m;
    let lane = |[r, g, b]: [f32; 3], w: f32| [r, g, b, w];
    let [ox, oz] = from(place).map(|v| -v as f32);
    let mut lanes = vec![
        [
            (place[0] - origin.0.x) as f32,
            (shape.origin_y + rise_m - drop_m - origin.0.y) as f32,
            (place[1] - origin.0.z) as f32,
            look.sky,
        ],
        [ox, oz, steep, rise_m as f32],
        lane(look.absorption_per_m, look.roughness),
        lane(look.scattering_per_m, look.underside),
        lane(into.absorption_per_m, into.roughness),
        lane(into.scattering_per_m, into.sky),
        [strength as f32, enters_m as f32, width as f32, set_steep],
        [flow[0] as f32, flow[1] as f32, own_steep, under_m as f32],
        a,
        b,
        [look.foam, rocks.start as f32, rocks.end as f32, 0.0],
    ];
    debug_assert_eq!(lanes.len(), RIVER_HEAD_VECS);
    lanes.extend(own.iter().flatten().map(|w| w.phase));
    let theirs = theirs.iter().flatten().map(|w| w.phase);
    lanes.extend(theirs.chain(std::iter::repeat([0.0; 4])).take(RIPPLES));
    lanes
}

/// The CPU twin of the shader's current and ripples (`river_gpu.rs`), over `river_uniform`'s lanes.
#[cfg(test)]
pub(crate) mod twin {
    use super::{RIPPLES, RIVER_HEAD_VECS};
    use crate::ocean::twin::{kept, sin_cos};

    /// Where on the river a point is: across it, the way left to its end, the current on its
    /// section's centre line and how steep it is there.
    #[derive(Clone, Copy, Debug)]
    pub struct At {
        pub across: f32,
        pub left: f32,
        pub centre: [f32; 2],
        pub fall: f32,
    }

    pub fn mouth(body: &[[f32; 4]], at: At) -> [f32; 2] {
        let [strength, enters, width, _] = body[6];
        let along = (1.0 - (at.left - body[7][3]) / (2.0 * width)).clamp(0.0, 1.0);
        let turned = strength * along * along * (3.0 - 2.0 * along);
        let inside = ((enters + width - at.left) / width).clamp(0.0, 1.0);
        let inside = inside * inside * (3.0 - 2.0 * inside);
        let inside = strength * inside * at.across * at.across;
        [turned, 1.0 - (1.0 - turned) * (1.0 - inside)]
    }

    /// The share of the surface that is white where the water runs at `speed` over `depth` metres and
    /// falls by `fall` a metre (ENV-40).
    pub fn foam_amount(speed: f32, depth: f32, fall: f32) -> f32 {
        let step = |a: f32, b: f32, v: f32| {
            let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let froude = speed / (9.81 * depth.max(1e-3)).sqrt();
        let steep = step(0.2, 0.6, fall) * step(0.5, 1.5, speed);
        1.0 - (1.0 - step(0.7, 1.3, froude)) * (1.0 - steep)
    }

    /// The share that is white for one rock, `[x, z, radius, turn]` as the shader has it, `off` from
    /// its centre in water that would run at `speed` there (ENV-41).
    pub fn rock_foam(rock: [f32; 4], off: [f32; 2], speed: f32) -> f32 {
        let step = |a: f32, b: f32, v: f32| {
            let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let (sin, cos) = rock[3].sin_cos();
        let along = (off[0] * cos + off[1] * sin) / rock[2];
        let across = (off[0] * sin - off[1] * cos) / rock[2];
        let r = along.hypot(across);
        let collar = (1.0 - step(1.0, 1.4, r)) * (1.0 - step(-0.3, 0.3, along / r.max(1e-3)));
        let side = (1.0 - across * across).max(0.0);
        let left = (1.0 - along / 6.0).max(0.0);
        let slack = step(0.0, 1.0, along) * left * left * side * side;
        step(0.4, 1.6, speed) * collar.max(slack)
    }

    pub fn flow(body: &[[f32; 4]], at: At) -> [f32; 2] {
        let turned = mouth(body, at)[0];
        let profile = (1.0 - at.across * at.across).max(0.0);
        [0, 1].map(|a| at.centre[a] * profile * (1.0 - turned) + body[7][a] * turned)
    }

    fn waves(waves: &[[f32; 4]], q: [f32; 2], step: f32) -> ([f32; 2], f32) {
        let (mut slope, mut lost) = ([0.0f32; 2], 0.0f32);
        for [kx, kz, phase, k] in waves {
            let keep = kept(1.0, step * kx.abs().max(kz.abs()).max(0.1 * k));
            let [s, _] = sin_cos(phase + kx * q[0] + kz * q[1]);
            slope = [slope[0] + keep * s / k * kx, slope[1] + keep * s / k * kz];
            lost += 0.5 * (1.0 - keep * keep);
        }
        (slope, lost)
    }

    /// The lean of the normal and the mean square slope that faded out, `q` metres from the anchor.
    /// The samples are `step` apart along x and along z.
    pub fn ripples(body: &[[f32; 4]], at: At, q: [f32; 2], step: f32) -> ([f32; 2], f32) {
        let own = body[1][2] * (1.0 + 4.0 * at.fall).min(3.0);
        let look = mouth(body, at)[1];
        let steep = (own * own * (1.0 - look) + body[7][2].powi(2) * look).sqrt();
        let flow = flow(body, at);
        let theirs = body[6][3] * look.sqrt();
        let (river, lake) = body[RIVER_HEAD_VECS..].split_at(2 * RIPPLES);
        let sets = body[8..10].iter().zip(river.chunks(RIPPLES));
        let copies = sets.map(|([weight, age, x, z], river)| {
            let q = [q[0] - flow[0] * age + x, q[1] - flow[1] * age + z];
            (steep * weight, waves(river, q, step))
        });
        let lake = (theirs > 0.0).then(|| (theirs, waves(lake, q, step)));
        let all = copies.chain(lake);
        all.fold(([0.0; 2], 0.0), |(slope, lost), (steep, (s, l))| {
            let slope = [slope[0] + steep * s[0], slope[1] + steep * s[1]];
            (slope, lost + steep * steep * l)
        })
    }
}

#[cfg(test)]
mod tests {
    use euc_env_water::{
        RiverPoint, WaterBody, WaterQuery, WaterShape, WaterWorld, MAX_RIVER_WIDTH_M,
    };
    use euc_math::{DVec3, Rng, StreamId};

    use super::*;

    const RIVER: WaterBodyId = WaterBodyId(1);

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    fn world(points: Vec<RiverPoint>) -> WaterWorld {
        let mut world = WaterWorld::new(60).unwrap();
        let river = WaterBody::new(WaterShape::River { points });
        world.insert(RIVER, river).unwrap();
        world
    }

    fn shape(world: &WaterWorld) -> RiverShape {
        let river = world.river_surfaces(0, 0.0).next().unwrap();
        RiverShape::new(&river.sections)
    }

    /// Two bends of a river 12 m wide, one each way, that fall 1 in 10.
    fn bends(radius_m: f64) -> WaterWorld {
        let (mut x, mut z, mut way) = (0.0f64, 0.0f64, 0.0f64);
        let (apart_m, count) = (radius_m / 12.0, 72);
        let points = (0..=count)
            .map(|i| {
                let point = RiverPoint {
                    pos: at(x, 20.0 - 0.1 * apart_m * f64::from(i), z),
                    width_m: 12.0,
                    depth_m: 1.5,
                    speed_mps: 2.0,
                };
                x += apart_m * way.cos();
                z += apart_m * way.sin();
                way += if 2 * i < count { apart_m } else { -apart_m } / radius_m;
                point
            })
            .collect();
        world(points)
    }

    /// 120 m of it along +x from the origin.
    fn straight(half_width_m: f64, speed_mps: f32) -> WaterWorld {
        let point = |x| RiverPoint {
            pos: at(x, 0.0, 0.0),
            width_m: 2.0 * half_width_m as f32,
            depth_m: 1.0,
            speed_mps,
        };
        world([0.0, 60.0, 120.0].map(point).to_vec())
    }

    #[test]
    fn the_strip_has_the_querys_height_and_current() {
        // Twice as wide in radius as the river, and wider.
        for radius_m in [24.0, 40.0] {
            let world = bends(radius_m);
            let shape = shape(&world);
            let mut rng = Rng::stream(8, StreamId::from_name("env08.strip"));
            let (low, high) = (shape.plan.low, shape.plan.high);
            let (mut off, mut worst, mut apart) = (Vec::new(), 0.0f64, 0);
            for _ in 0..30_000 {
                let p = [0, 1].map(|a| low[a] + (high[a] - low[a]) * f64::from(rng.f32()));
                let asked = world.sample(at(p[0], 0.0, p[1]), 0);
                let (Some(drawn), Some(asked)) = (shape.over(p), asked) else {
                    apart += u32::from(shape.over(p).is_some() != asked.is_some());
                    continue;
                };
                off.push((drawn.y - asked.surface_height_m).abs());
                let flow = [asked.flow_mps.x, asked.flow_mps.z].map(f64::from);
                let speed = flow[0].hypot(flow[1]);
                if speed > 0.2 {
                    let by = (drawn.flow[0] - flow[0]).hypot(drawn.flow[1] - flow[1]);
                    worst = worst.max(by / speed);
                }
            }
            off.sort_by(f64::total_cmp);
            let (p99, most) = (off[off.len() * 99 / 100], off[off.len() - 1]);
            // The query's current turns at once where two sections meet. The drawn one turns over
            // the sections, or the ripples would be torn there, so at the joint it is half the
            // turn from either.
            let river = world.river_surfaces(0, 0.0).next().unwrap();
            let ways: Vec<_> = river
                .sections
                .windows(2)
                .map(|s| Along::new(&s[0], &s[1]))
                .collect();
            let turns = ways.windows(2).map(|w| {
                let cos = w[0].dir[0] * w[1].dir[0] + w[0].dir[1] * w[1].dir[1];
                0.5 * cos.min(1.0).acos()
            });
            let half_turn = turns.fold(0.0, f64::max);
            println!(
                "{radius_m} m: {} points, {p99:.4} m off at p99, {most:.4} at most; the current \
                 {:.2}% off at most, half a joint's turn is {:.2}%; {apart} on one side of a bank \
                 only",
                off.len(),
                100.0 * worst,
                100.0 * half_turn
            );
            assert!(off.len() > 5_000);
            assert!(p99 <= 0.15 && most <= 0.25);
            assert!(worst <= half_turn + 0.01, "{worst}");
            assert!(apart < 40, "{apart}");
            for t in shape.plan.indices.as_chunks::<3>().0 {
                let [a, b, c] = t.map(|i| shape.plan.corner(i as usize));
                assert!(turn(a, b, c) > 0.0);
            }
        }
    }

    #[test]
    fn odd_rivers_make_sound_strips() {
        let point = |x: f64, z: f64, width_m: f32, speed_mps: f32| RiverPoint {
            pos: at(x, 0.1 * x, z),
            width_m,
            depth_m: 1.0,
            speed_mps,
        };
        for (name, points) in [
            (
                "two points",
                vec![point(0.0, 0.0, 4.0, 1.0), point(0.5, 0.0, 4.0, 1.0)],
            ),
            (
                "a hairpin tighter than it is wide",
                vec![
                    point(0.0, 0.0, 12.0, 1.0),
                    point(20.0, 0.0, 12.0, 1.0),
                    point(22.0, 3.0, 12.0, 1.0),
                    point(20.0, 6.0, 12.0, 1.0),
                    point(0.0, 6.0, 12.0, 1.0),
                ],
            ),
            (
                "right back on itself",
                vec![
                    point(0.0, 0.0, 3.0, 0.0),
                    point(30.0, 0.0, 3.0, 0.0),
                    point(1.0, 0.0, 3.0, 0.0),
                ],
            ),
            (
                "the widest, and against its points",
                vec![
                    point(0.0, 0.0, MAX_RIVER_WIDTH_M, -3.0),
                    point(900.0, 40.0, 1.0, -9.0),
                ],
            ),
        ] {
            let world = world(points);
            let shape = shape(&world);
            assert!(shape.vertices.iter().flatten().all(|v| v.is_finite()));
            assert!(!shape.plan.indices.is_empty(), "{name}");
            for t in shape.plan.indices.as_chunks::<3>().0 {
                let [a, b, c] = t.map(|i| shape.plan.corner(i as usize));
                assert!(turn(a, b, c) > 0.0, "{name}: {t:?}");
            }
            assert!((0.5..=8.0).contains(&shape.period_s), "{name}");
            // Its own centre line is covered.
            let river = world.river_surfaces(0, 0.0).next().unwrap();
            for s in river.sections.iter() {
                assert!(shape.over([s.x, s.z]).is_some(), "{name}: {s:?}");
            }
        }
    }

    fn uniform(shape: &RiverShape, look: &WaterLook, time_s: f64) -> Vec<[f32; 4]> {
        let origin = at(0.0, 0.0, 0.0);
        river_uniform(
            shape,
            [0.0; 2],
            look,
            None,
            time_s,
            [60.0, 0.0],
            origin,
            0..0,
        )
    }

    /// The way the pattern as a whole goes of its own is the one that a still picture carried along
    /// differs from it the least: the sum of the ripples' `k k^T` times it is that of their `w k`.
    #[test]
    fn the_ripples_go_nowhere_of_their_own() {
        for (set, against) in AGAINST.iter().enumerate() {
            let copy = river_ripples(&WaterLook::river().ripples, set, 0.0);
            let (mut m, mut b) = ([0.0f64; 3], [0.0f64; 2]);
            for wave in &copy.waves {
                let k = std::f64::consts::TAU / f64::from(wave.wavelength_m);
                let [x, z] = [wave.direction.x, wave.direction.y].map(|d| k * f64::from(d));
                m = [m[0] + x * x, m[1] + x * z, m[2] + z * z];
                let pace = (9.81 * k).sqrt();
                b = [b[0] + pace * x, b[1] + pace * z];
            }
            let whole = m[0] * m[2] - m[1] * m[1];
            let goes =
                ((m[2] * b[0] - m[1] * b[1]) / whole).hypot((m[0] * b[1] - m[1] * b[0]) / whole);
            println!("copy {set}: {goes:.3} m/s, and a ripple a metre long 1.25");
            assert!(goes <= 0.1 && against.count_ones() == 8, "{goes}");
        }
    }

    /// The pattern itself: each copy, read a frame later as far on as the current goes, is the same
    /// one. The ripples' own pace is held still, as eight run each way; how the whole is seen to
    /// move is `the_ripples_run_as_a_float_does` in `tests/rivers.rs`.
    #[test]
    fn ripples_move_with_the_current() {
        const STEP: f64 = 1.0 / 60.0;
        let look = WaterLook::river();
        for speed in [1.5f32, 0.4] {
            let shape = shape(&straight(4.0, speed));
            let period = shape.period_s;
            assert!(
                (period - 0.6 * 4.0 / f64::from(speed)).abs() < 1e-6,
                "{period}"
            );
            let mut rng = Rng::stream(3, StreamId::from_name("env08.carried"));
            let (mut checked, mut worst) = (0, 0.0f64);
            for i in 0..4_000 {
                let time = 1_000.0 + 0.003 * f64::from(i);
                let mut before = uniform(&shape, &look, time);
                let mut after = uniform(&shape, &look, time + STEP);
                after[RIVER_HEAD_VECS..].copy_from_slice(&before[RIVER_HEAD_VECS..]);
                for copy in 0..2 {
                    let [a, b] = [before[8 + copy], after[8 + copy]];
                    if a[2..] != b[2..] {
                        // Put back, unseen.
                        let least = f64::from(a[0].min(b[0]));
                        assert!(least <= 2.0 * STEP / period * 1.5, "{least}");
                        continue;
                    }
                    // This copy alone.
                    for body in [&mut before, &mut after] {
                        body[8][0] = f32::from(copy == 0);
                        body[9][0] = f32::from(copy == 1);
                    }
                    let point = twin::At {
                        across: 1.6 * rng.f32() - 0.8,
                        left: 1e3,
                        centre: [speed, 0.0],
                        fall: 0.0,
                    };
                    let flow = twin::flow(&before, point);
                    let q = [40.0 * rng.f32() - 20.0, 4.0 * point.across];
                    let on = [0, 1].map(|a| q[a] + flow[a] * STEP as f32);
                    let hair = 1e-3;
                    let lean =
                        |body: &[[f32; 4]], q| f64::from(twin::ripples(body, point, q, 1e-4).0[0]);
                    let slope = (lean(&before, [q[0] + hair, q[1]])
                        - lean(&before, [q[0] - hair, q[1]]))
                        / (2.0 * f64::from(hair));
                    // Where it is steep enough to tell a place by.
                    if slope.abs() > 0.3 {
                        let off = (lean(&after, on) - lean(&before, q)) / slope;
                        worst = worst.max(off.abs());
                        checked += 1;
                    }
                }
            }
            println!(
                "{speed} m/s: {checked} places, the pattern within {worst:.1e} m of the current's way"
            );
            assert!(checked > 1_000 && worst <= 1e-3, "{worst}");
        }
    }

    #[test]
    fn the_flow_does_not_pulse() {
        for (half, speed, name) in [(4.0, 1.5, "a brook"), (30.0, 0.5, "a slow river")] {
            let shape = shape(&straight(half, speed));
            let look = WaterLook::river();
            let period = shape.period_s;
            // How far the pattern is drawn out across the river, at the bank and just before it is
            // put back: the current falls by `2 speed / half` a metre there.
            let stretch = 0.5 * period * 2.0 * f64::from(speed) / half;
            let nominal = f64::from(look.ripples.slope).powi(2);
            let mut range = [f64::INFINITY, 0.0f64];
            for moment in 0..64 {
                let time = 500.0 + 4.0 * period * f64::from(moment) / 64.0;
                let body = uniform(&shape, &look, time);
                let mut sum = 0.0;
                const N: u32 = 24_000;
                for i in 0..N {
                    // Evenly over 100 m of it, in no ratio to a ripple.
                    let share = |by: f64| (f64::from(i) * by).fract();
                    let x = 10.0 + 100.0 * share(0.754_877_666_2);
                    let across = 2.0 * share(0.569_840_291_0) - 1.0;
                    let at = twin::At {
                        across: across as f32,
                        left: 1e3,
                        centre: [speed, 0.0],
                        fall: 0.0,
                    };
                    let q = [(x - 60.0) as f32, (across * half) as f32];
                    let (slope, _) = twin::ripples(&body, at, q, 1e-4);
                    sum += f64::from(slope[0]).powi(2) + f64::from(slope[1]).powi(2);
                }
                let share = sum / f64::from(N) / nominal;
                assert!(share.is_finite());
                range = [range[0].min(share), range[1].max(share)];
            }
            println!(
                "{name}: put back every {period:.2} s, stretched by {stretch:.2}, its mean square \
                 slope {:.3} to {:.3} of the asked one",
                range[0], range[1]
            );
            assert!(stretch <= 0.6 + 1e-9, "{stretch}");
            assert!(range[0] >= 0.95 && range[1] <= 1.05, "{range:?}");
            // Neither copy jumps while it can be seen.
            let step = period / 5_000.0;
            let mut before = copies(&look.ripples, period, 90.0);
            for i in 1..25_000 {
                let now = copies(&look.ripples, period, 90.0 + step * f64::from(i));
                for (a, b) in before.iter().zip(&now) {
                    let jumped = a.offset != b.offset || (b.age_s - a.age_s - step).abs() > 1e-9;
                    assert!(!jumped || a.weight.max(b.weight) <= 0.01);
                }
                before = now;
            }
        }
    }

    #[test]
    fn foam_amount_by_hand() {
        let quick = |froude: f32| froude * (9.81f32 * 2.0).sqrt();
        for (froude, want) in [(0.7, 0.0), (1.0, 0.5), (1.3, 1.0)] {
            let got = twin::foam_amount(quick(froude), 2.0, 0.0);
            assert!((got - want).abs() <= 1e-6, "Froude {froude}: {got}");
        }
        // Deep water at 2 m/s, down a weir.
        for (fall, want) in [(0.2, 0.0), (0.4, 0.5), (0.6, 1.0)] {
            let got = twin::foam_amount(2.0, 50.0, fall);
            assert!((got - want).abs() <= 1e-6, "a fall of {fall}: {got}");
        }
        // Water that hardly runs is not white however steep it lies.
        assert_eq!(twin::foam_amount(0.4, 50.0, 1.0), 0.0);
    }

    /// The foot of a fall, for a river 8 m wide that ends `drop_m` over a pond or another river.
    #[test]
    fn a_fall_has_a_foot() {
        let point = |x: f64| RiverPoint {
            pos: at(x, 0.0, 0.0),
            width_m: 8.0,
            depth_m: 1.0,
            speed_mps: 1.0,
        };
        let shape = shape(&world(vec![point(0.0), point(50.0)]));
        let pond = [[40.0, -9.0], [90.0, -9.0], [90.0, 9.0], [40.0, 9.0]];
        let pond = Shape::new(&pond).unwrap();
        let foot = |drop_m: f64, pond_priority: i16| {
            let river = |id, priority, rise_m| Placed {
                id: WaterBodyId(id),
                priority,
                rise_m,
                look: WaterLook::river(),
                shape: &shape,
            };
            // Another river of the same course lies under everything.
            let rivers = [river(1, 5, drop_m), river(2, 0, -20.0)];
            let stood: [Stood; 1] = [(WaterBodyId(9), pond_priority, 0.0)];
            let lakes = Lakes {
                stood: &stood,
                levels: &[0.0],
                look: &|_| WaterLook::lake(),
                shape: &|_| &pond,
            };
            let about = About {
                lakes,
                rivers: &rivers,
                sea: None,
            };
            let mut meetings = Meetings::default();
            meetings.settle(&about, &mut Overlaps::new());
            meetings.fall(0, &about)
        };
        assert_eq!(foot(0.05, 1), None);
        for (drop_m, strength, radius_m) in [(0.3, 0.5, 4.15), (2.0, 1.0, 5.0), (90.0, 1.0, 12.0)] {
            let foot = foot(drop_m, 1).unwrap();
            assert!((foot.strength - strength).abs() <= 1e-3, "{foot:?}");
            assert!((foot.radius_m - radius_m).abs() <= 1e-6, "{foot:?}");
            assert_eq!((foot.at, foot.into), ([50.0, 0.0], Some(WaterBodyId(9))));
        }
        // A query names the river over a pond of a lower priority, so the water falls to it.
        let low = foot(2.0, -1).unwrap();
        assert_eq!((low.into, low.radius_m), (Some(WaterBodyId(2)), 12.0));

        let sunken = [0, 1].map(|priority| [(WaterBodyId(2), priority, -4.0)]);
        // The sea, where nothing else is under the end.
        let sea = Sea {
            priority: 0,
            level_m: -2.0,
            highest_m: -1.0,
            look: WaterLook::river(),
        };
        let rivers = [Placed {
            id: WaterBodyId(1),
            priority: 0,
            rise_m: 0.0,
            look: WaterLook::river(),
            shape: &shape,
        }];
        let about = About {
            lakes: Lakes {
                stood: &[],
                levels: &[],
                look: &|_| WaterLook::lake(),
                shape: &|_| &pond,
            },
            rivers: &rivers,
            sea: Some(sea),
        };
        let mut meetings = Meetings::default();
        meetings.settle(&about, &mut Overlaps::new());
        let foot = meetings.fall(0, &about).unwrap();
        assert_eq!((foot.into, foot.radius_m, foot.strength), (None, 5.0, 1.0));

        // A lake under the sea: of the sea's priority it is flooded, and above it a basin.
        for (stood, into) in sunken.iter().zip([None, Some(WaterBodyId(2))]) {
            let flooded = About {
                lakes: Lakes {
                    stood,
                    levels: &[-4.0],
                    ..about.lakes
                },
                ..about
            };
            let mut meetings = Meetings::default();
            meetings.settle(&flooded, &mut Overlaps::new());
            assert_eq!(meetings.fall(0, &flooded).unwrap().into, into);
        }
    }

    /// What the first of `rivers` runs into, with `lakes` that are as high as they are told to be.
    fn runs_into(
        lakes: &[(Stood, &Shape)],
        rivers: &[Placed<'_>],
        sea: Option<Sea>,
    ) -> Option<Mouth> {
        let stood: Vec<Stood> = lakes.iter().map(|l| l.0).collect();
        let levels: Vec<f64> = stood.iter().map(|s| s.2).collect();
        let lakes = Lakes {
            stood: &stood,
            levels: &levels,
            look: &|_| WaterLook::lake(),
            shape: &|i| lakes[i].1,
        };
        let about = About { lakes, rivers, sea };
        let mut meetings = Meetings::default();
        meetings.settle(&about, &mut Overlaps::new());
        meetings.mouth(0, &about)
    }

    /// A lake over a sloping river's end covers it from where the two are one height, and the river
    /// is that water from there on. It moves evenly as the lake rises.
    #[test]
    fn a_risen_lake_takes_the_river_as_far_as_it_covers_it() {
        // Down 1 in 20 to the lake's level at 0.
        let point = |x: f64| RiverPoint {
            pos: at(x, 5.0 - 0.05 * x, 0.0),
            width_m: 8.0,
            depth_m: 1.0,
            speed_mps: 1.0,
        };
        let shape = shape(&world(vec![point(0.0), point(50.0), point(100.0)]));
        let river = |rise_m| Placed {
            id: RIVER,
            priority: 2,
            rise_m,
            look: WaterLook::river(),
            shape: &shape,
        };
        // Its outline reaches 40 m up the river.
        let basin = [[60.0, -50.0], [200.0, -50.0], [200.0, 50.0], [60.0, 50.0]];
        let basin = Shape::new(&basin).unwrap();
        for (level_m, rise_m, want) in [
            (0.0, 0.0, 0.0),
            (0.1, 0.0, 2.0),
            (0.13, 0.0, 2.6),
            (1.0, 0.0, 20.0),
            (1.0, 0.4, 12.0),
            (-0.3, 0.0, 0.0),
            // Past its outline there is no lake to be.
            (3.0, 0.0, 40.0),
        ] {
            let lake = ((WaterBodyId(9), 1, level_m), &basin);
            let mouth = runs_into(&[lake], &[river(rise_m)], None).unwrap();
            let got = mouth.under_m;
            println!("the lake at {level_m} m, the river {rise_m} m up: under it for {got:.3} m");
            assert!((got - want).abs() < 0.01 || (want == 40.0 && (got - want).abs() < 2.1));
        }
        // Another river across the end is level where the first comes down to it.
        let ends = [-40.0, 40.0].map(|z| RiverPoint {
            pos: at(97.0, 0.0, z),
            width_m: 12.0,
            ..point(0.0)
        });
        let across = self::shape(&world(ends.to_vec()));
        let other = Placed {
            id: WaterBodyId(9),
            priority: 1,
            rise_m: 0.2,
            look: WaterLook::river(),
            shape: &across,
        };
        let mouth = runs_into(&[], &[river(0.0), other], None).unwrap();
        assert!((mouth.under_m - 4.0).abs() < 0.01, "{}", mouth.under_m);
    }

    /// Two brooks under 2 m wide that cross have no corner in each other, and yet come within 2 cm.
    #[test]
    fn narrow_brooks_that_cross_are_set_apart() {
        let brook = |points: [[f64; 3]; 2]| {
            let points = points.map(|[x, y, z]| RiverPoint {
                pos: at(x, y, z),
                width_m: 0.8,
                depth_m: 0.3,
                speed_mps: 1.0,
            });
            shape(&world(points.to_vec()))
        };
        // The crossing is half way between two sections of either.
        let a = brook([[-9.0, 1.0, 0.0], [9.0, 1.0, 0.0]]);
        let b = brook([[0.0, 1.01, -9.0], [0.0, 1.01, 9.0]]);
        let inside = |a: &RiverShape, b: &RiverShape| {
            let corners = 0..a.plan.points.len();
            corners
                .filter(|i| b.plan.over(a.plan.corner(*i)).is_some())
                .count()
        };
        assert_eq!((inside(&a, &b), inside(&b, &a)), (0, 0));
        let gaps = Stands::River(&a).gaps(&Stands::River(&b)).unwrap();
        assert!(gaps.iter().all(|g| (g + 0.01).abs() < 1e-5), "{gaps:?}");
        let placed = [(1, &a), (2, &b)].map(|(id, shape)| Placed {
            id: WaterBodyId(id),
            priority: 0,
            rise_m: 0.0,
            look: WaterLook::river(),
            shape,
        });
        let lakes = Lakes {
            stood: &[],
            levels: &[],
            look: &|_| WaterLook::lake(),
            shape: &|_| &a.plan,
        };
        let about = About {
            lakes,
            rivers: &placed,
            sea: None,
        };
        let mut meetings = Meetings::default();
        meetings.settle(&about, &mut Overlaps::new());
        // The higher wins.
        assert_eq!(meetings.drop_m(1), 0.0);
        assert!((meetings.drop_m(0) - 0.01).abs() < 1e-5);
    }

    /// What a frame asks of a world of many bodies: nothing while they rest, only a look at who is
    /// near whom when one moves, and only the pairs of one that changed.
    #[test]
    fn many_bodies_cost_little_a_frame() {
        let (ponds, count) = (1_000u32, 100u32);
        let square = |x: f64, z: f64| {
            Shape::new(&[[x, z], [x + 4.0, z], [x + 4.0, z + 4.0], [x, z + 4.0]]).unwrap()
        };
        // A pond at either end of every river and the rest about, each river 30 m from the next.
        let shapes: Vec<Shape> = (0..ponds)
            .map(|i| square(f64::from(i / 100) * 7.0, 30.0 * f64::from(i % 100)))
            .collect();
        let rivers: Vec<RiverShape> = (0..count)
            .map(|i| {
                let z = 30.0 * f64::from(i) + 2.0;
                let ends = [2.0, 65.0].map(|x| RiverPoint {
                    pos: at(x, 1.0 - 0.01 * x, z),
                    width_m: 2.0,
                    depth_m: 0.5,
                    speed_mps: 1.0,
                });
                shape(&world(ends.to_vec()))
            })
            .collect();
        let mut stood: Vec<Stood> = (0..ponds)
            .map(|i| (WaterBodyId(5_000 - i), 1, 0.35))
            .collect();
        let mut meetings = Meetings::default();
        let mut known = Overlaps::new();
        let mut frame = |meetings: &mut Meetings, stood: &[Stood], shapes: &[Shape]| {
            let before = (meetings.looks, meetings.asked);
            let levels: Vec<f64> = stood.iter().map(|s| s.2).collect();
            let placed: Vec<_> = (0..count)
                .map(|i| Placed {
                    id: WaterBodyId(i),
                    priority: 2,
                    rise_m: 0.0,
                    look: WaterLook::river(),
                    shape: &rivers[i as usize],
                })
                .collect();
            let lakes = Lakes {
                stood,
                levels: &levels,
                look: &|_| WaterLook::lake(),
                shape: &|i| &shapes[i],
            };
            let about = About {
                lakes,
                rivers: &placed,
                sea: None,
            };
            meetings.settle(&about, &mut known);
            let mouths = (0..count as usize).filter(|r| meetings.mouth(*r, &about).is_some());
            assert_eq!(mouths.count(), count as usize);
            (meetings.looks - before.0, meetings.asked - before.1)
        };
        let first = frame(&mut meetings, &stood, &shapes);
        let rests = frame(&mut meetings, &stood, &shapes);
        stood[7].2 = 0.4;
        let moved = frame(&mut meetings, &stood, &shapes);
        // One gets another outline, or leaves and comes back.
        meetings.forget(stood[7].0);
        let changed = frame(&mut meetings, &stood, &shapes);
        println!(
            "pairs looked at and set against each other: {first:?} at first, {rests:?} at rest, \
             {moved:?} when one moves, {changed:?} when one changes"
        );
        let n = (ponds + count) as usize;
        assert!(
            first.0 <= 64 * n && first.1 <= 2 * 10 * count as usize,
            "{first:?}"
        );
        assert_eq!(rests, (0, 0));
        assert!(moved.0 <= 64 * n && moved.1 == 0, "{moved:?}");
        assert!(changed.1 <= 2, "{changed:?}");
    }

    #[test]
    fn a_river_is_sea_where_the_waves_reach_it() {
        // Down 1 in 100 to 20 cm under the sea's level.
        let point = |x: f64| RiverPoint {
            pos: at(x, 1.8 - 0.01 * x, 0.0),
            width_m: 10.0,
            depth_m: 1.0,
            speed_mps: 1.0,
        };
        let shape = shape(&world(vec![point(0.0), point(100.0), point(200.0)]));
        let river = |rise_m| Placed {
            id: RIVER,
            priority: 2,
            rise_m,
            look: WaterLook::river(),
            shape: &shape,
        };
        let sea = Sea {
            priority: 0,
            level_m: 0.0,
            highest_m: 0.04,
            look: WaterLook::lake(),
        };
        let end = |rise_m| {
            let rivers = [river(rise_m)];
            runs_into(&[], &rivers, Some(sea))
        };
        // Lower than 4 cm for the last 14 m, and once it has fallen for the last 74 m.
        assert!((end(0.1).unwrap().enters_m - 14.0).abs() < 2.1);
        assert!((end(-0.5).unwrap().enters_m - 74.0).abs() < 2.1);
        // Waves of half a metre reach 60 m up it. Past the 10 m under the sea's level, two widths
        // of them count.
        let rough = Sea {
            priority: 0,
            highest_m: 0.5,
            ..sea
        };
        let up = runs_into(&[], &[river(0.1)], Some(rough)).unwrap().enters_m;
        assert!((up - 30.0).abs() < 2.1, "{up}");
        assert_eq!(end(0.0).unwrap().strength, 1.0);
        // The nearer it ends to half a metre up, the less of a mouth it is, and then it is a fall.
        let some = end(0.5).unwrap().strength;
        assert!(some > 0.2 && some < 0.8, "{some}");
        assert!(end(0.8).is_none());
    }
}
