//! Lane routes as paths, and the pure-pursuit helper that follows them (NAV-06).
//!
//! A route's lanes, junction curves and lane-change blends are flattened into one path of
//! `WorldPos` points with distance, speed limit and an advised speed (slow enough for the
//! path's curves and to stop at its end). [`LaneFollower`] projects a vehicle onto the path
//! after its last progress and looks ahead `max(nav.lane_lookahead_s × speed,
//! nav.lane_lookahead_min_m)`. The output is a target point and speed; behaviour's driver task
//! puts them in a `Drive` request. Signals on the route are reported, never obeyed here: what
//! to do at an amber light is the driver's policy.

use euc_math::{Vec3, WorldPos};

use crate::lane::{closest, LaneChunkKey, LaneGraph, LaneId};
use crate::{JunctionId, SignalSlotId, SignalState};

/// A route is within this of its end when it has arrived.
const ARRIVE_M: f64 = 0.5;
/// Points closer than this are merged.
const MERGE_M: f64 = 0.01;
/// Curvature is measured over neighbours at least this far apart.
const CURVE_SPAN_M: f64 = 2.0;
/// Fastest advised speed when a path is straight.
const MAX_ADVISED_MPS: f32 = 100.0;

/// How a route step's lane was reached.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RouteVia {
    /// The first step.
    Start,
    /// The same lane carried on from the last cell.
    Continue,
    /// A junction connector, arriving on `signal`'s approach.
    Junction {
        junction: JunctionId,
        signal: SignalSlotId,
    },
    /// A change from the last step's lane into this parallel one.
    Change,
}

/// One lane of a route, driven from `from_m` to `to_m` along it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LaneRouteStep {
    pub lane: LaneId,
    pub from_m: f32,
    pub to_m: f32,
    pub via: RouteVia,
    pub(crate) curve: Option<(LaneChunkKey, u32)>,
}

/// One point of a route's path.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RoutePoint {
    pub pos: WorldPos,
    /// Distance along the path.
    pub along_m: f64,
    /// The speed limit of the lane the point is on.
    pub speed_limit_mps: f32,
    /// The speed limit, slowed for the path's curvature (`nav.lane_lateral_accel_mps2`); zero
    /// at the end.
    pub advised_mps: f32,
    /// Half the width of the lane the point is on.
    pub half_width_m: f32,
    /// The step the point belongs to.
    pub step: u32,
}

/// A signal on a route: its stop line is where the junction curve starts.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RouteSignal {
    pub along_m: f64,
    pub slot: SignalSlotId,
}

/// A planned route: its lanes and the path through them.
#[derive(Clone, PartialEq, Debug)]
pub struct LaneRoute {
    pub steps: Vec<LaneRouteStep>,
    pub points: Vec<RoutePoint>,
    pub signals: Vec<RouteSignal>,
    /// Length of the path.
    pub length_m: f64,
    /// Time to drive it at the speed limits.
    pub eta_s: f32,
    /// The search's cost in seconds, with junction, lane-change, signal and congestion terms.
    pub cost_s: f32,
}

impl LaneRoute {
    /// The lanes, in order.
    pub fn lanes(&self) -> impl Iterator<Item = LaneId> + '_ {
        self.steps.iter().map(|s| s.lane)
    }

    /// The path's point `along_m` from its start, clamped to the path.
    pub fn point_at(&self, along_m: f64) -> WorldPos {
        let pts = &self.points;
        let Some(last) = pts.last() else {
            return WorldPos::ORIGIN;
        };
        if pts.len() == 1 || along_m >= last.along_m {
            return last.pos;
        }
        let i = pts.partition_point(|p| p.along_m <= along_m).max(1) - 1;
        let (a, b) = (pts[i], pts[i + 1]);
        let seg = b.along_m - a.along_m;
        let t = if seg > 0.0 {
            ((along_m - a.along_m) / seg).clamp(0.0, 1.0)
        } else {
            0.0
        };
        a.pos.offset(b.pos.relative_to(a.pos) * t as f32)
    }
}

/// Where a vehicle following a route should steer and how fast.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LaneFollowTarget {
    /// The look-ahead point on the path.
    pub target: WorldPos,
    /// The advised speed: no faster than the speed limit, slowed for curves ahead and to stop
    /// at the route's end.
    pub target_speed_mps: f32,
    /// The lane the vehicle is on.
    pub lane: LaneId,
    /// Distance along the path of the vehicle's projection.
    pub along_m: f64,
    pub remaining_m: f64,
    /// Horizontal distance from the path, positive to the right of travel.
    pub cross_track_m: f32,
    /// Half the width of the lane at the projection: a vehicle further from the path than this
    /// has left its lane.
    pub half_width_m: f32,
    /// The next signal on the route, its state and the distance to its stop line.
    pub next_signal: Option<(SignalSlotId, SignalState, f32)>,
    pub arrived: bool,
}

/// Follows one route, keeping its progress so a route that passes near itself is not
/// confused.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct LaneFollower {
    along_m: f64,
    started: bool,
}

impl LaneFollower {
    pub fn new() -> Self {
        Self::default()
    }

    /// Distance along the path at the last call.
    pub fn along_m(&self) -> f64 {
        self.along_m
    }

    /// The target for a vehicle at `pos` driving at `speed_mps`.
    pub fn target(
        &mut self,
        graph: &LaneGraph,
        route: &LaneRoute,
        pos: WorldPos,
        speed_mps: f32,
    ) -> LaneFollowTarget {
        let settings = graph.settings();
        let look =
            f64::from((speed_mps.max(0.0) * settings.lookahead_s).max(settings.lookahead_min_m));
        let pts = &route.points;
        let total = route.length_m;
        let first_lane = route.steps.first().map_or(LaneId::from_bits(0), |s| s.lane);
        if pts.len() < 2 {
            let at = pts.first().map_or(pos, |p| p.pos);
            return LaneFollowTarget {
                target: at,
                target_speed_mps: 0.0,
                lane: first_lane,
                along_m: 0.0,
                remaining_m: 0.0,
                cross_track_m: 0.0,
                half_width_m: pts.first().map_or(0.0, |p| p.half_width_m),
                next_signal: None,
                arrived: true,
            };
        }
        let (lo, hi) = if self.started {
            (self.along_m - 10.0, self.along_m + 3.0 * look + 30.0)
        } else {
            (f64::NEG_INFINITY, f64::INFINITY)
        };
        // (distance, along, signed horizontal offset, segment)
        let mut best: Option<(f32, f64, f32, usize)> = None;
        for i in 0..pts.len() - 1 {
            let (a, b) = (pts[i], pts[i + 1]);
            if b.along_m < lo || a.along_m > hi {
                continue;
            }
            let ab = b.pos.relative_to(a.pos);
            let p = pos.relative_to(a.pos);
            // The part of the segment inside the window.
            let seg = b.along_m - a.along_m;
            let (t_lo, t_hi) = if seg > 0.0 {
                (
                    ((lo - a.along_m) / seg).clamp(0.0, 1.0) as f32,
                    ((hi - a.along_m) / seg).clamp(0.0, 1.0) as f32,
                )
            } else {
                (0.0, 1.0)
            };
            let t = closest(Vec3::ZERO, ab, p).1.clamp(t_lo, t_hi);
            let q = ab * t;
            let d = (p - q).length();
            if best.is_none_or(|x| d < x.0) {
                let flat = Vec3::new(ab.x, 0.0, ab.z).normalize_or_zero();
                let off = Vec3::new(p.x - q.x, 0.0, p.z - q.z);
                // Right of travel is (-dir.z, dir.x) with y up.
                let side = off.x * -flat.z + off.z * flat.x;
                let horizontal = off.length();
                let signed = if side < 0.0 { -horizontal } else { horizontal };
                best = Some((
                    d,
                    a.along_m + f64::from(t) * (b.along_m - a.along_m),
                    signed,
                    i,
                ));
            }
        }
        let (_, along, cross, seg) = best.unwrap_or((0.0, self.along_m, 0.0, 0));
        self.along_m = along;
        self.started = true;
        let remaining = (total - along).max(0.0);
        let target = route.point_at(along + look);
        let decel = f64::from(settings.stop_decel_mps2);
        let max_limit = pts.iter().map(|p| p.speed_limit_mps).fold(0.0f32, f32::max);
        let horizon = f64::from(max_limit) * f64::from(max_limit) / (2.0 * decel) + look;
        let mut speed = pts[seg].speed_limit_mps.min(pts[seg + 1].speed_limit_mps);
        for p in &pts[seg + 1..] {
            let ahead = p.along_m - along;
            if ahead > horizon {
                break;
            }
            let advised = f64::from(p.advised_mps);
            let reach = (advised * advised + 2.0 * decel * ahead.max(0.0)).sqrt();
            speed = speed.min(reach as f32);
        }
        let arrived = remaining <= ARRIVE_M;
        let next_signal = route
            .signals
            .iter()
            .find(|s| s.along_m >= along - 1.0)
            .map(|s| {
                (
                    s.slot,
                    graph.signal_state(s.slot),
                    (s.along_m - along) as f32,
                )
            });
        LaneFollowTarget {
            target,
            target_speed_mps: if arrived { 0.0 } else { speed },
            lane: route.steps[pts[seg].step as usize].lane,
            along_m: along,
            remaining_m: remaining,
            cross_track_m: cross,
            half_width_m: pts[seg].half_width_m.min(pts[seg + 1].half_width_m),
            next_signal,
            arrived,
        }
    }
}

/// The pure-pursuit target for a vehicle at `pos` driving at `speed_mps`, searching the whole
/// route. A vehicle that keeps a [`LaneFollower`] searches only near its last progress.
pub fn lane_follow_target(
    graph: &LaneGraph,
    route: &LaneRoute,
    pos: WorldPos,
    speed_mps: f32,
) -> LaneFollowTarget {
    LaneFollower::new().target(graph, route, pos, speed_mps)
}

struct PathBuilder {
    points: Vec<RoutePoint>,
}

impl PathBuilder {
    fn push(&mut self, pos: WorldPos, limit: f32, half_width: f32, step: u32) {
        if let Some(last) = self.points.last() {
            let d = last.pos.distance(pos);
            if d < MERGE_M {
                return;
            }
        }
        self.points.push(RoutePoint {
            pos,
            along_m: 0.0,
            speed_limit_mps: limit,
            advised_mps: limit,
            half_width_m: half_width,
            step,
        });
    }
}

fn bezier(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let u = 1.0 - t;
    p0 * (u * u * u) + p1 * (3.0 * u * u * t) + p2 * (3.0 * u * t * t) + p3 * (t * t * t)
}

/// Builds a route's path from its steps. `cost_s` is the search's cost.
pub(crate) fn flatten_route(
    graph: &LaneGraph,
    steps: Vec<LaneRouteStep>,
    cost_s: f32,
) -> LaneRoute {
    let mut b = PathBuilder { points: Vec::new() };
    let mut signals_at: Vec<(usize, SignalSlotId)> = Vec::new();
    let mut eta = 0.0f32;
    let mut slice = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        let Some(lane) = graph.lane(step.lane) else {
            continue;
        };
        let (limit, half) = (lane.speed_limit_mps(), lane.width_m() * 0.5);
        let i32_ = i as u32;
        match step.via {
            RouteVia::Start | RouteVia::Continue => {}
            RouteVia::Junction { signal, .. } => {
                signals_at.push((b.points.len().saturating_sub(1), signal));
                if let Some((origin, curve)) = step.curve.and_then(|c| graph.connector_curve(c)) {
                    for p in curve {
                        b.push(origin.offset(*p), limit, half, i32_);
                    }
                }
            }
            RouteVia::Change => {
                if let Some(prev) = i.checked_sub(1).and_then(|j| {
                    let s = steps[j];
                    graph.lane(s.lane).map(|l| (l, s.to_m))
                }) {
                    let (prev_lane, at) = prev;
                    let origin = prev_lane.point_at(at);
                    let p0 = Vec3::ZERO;
                    let d0 = prev_lane.direction_at(at);
                    let p3 = lane.point_at(step.from_m).relative_to(origin);
                    let d3 = lane.direction_at(step.from_m);
                    let span = p3.length();
                    let c = span / 3.0;
                    let n = (span.ceil() as usize).max(4);
                    for k in 1..n {
                        let t = k as f32 / n as f32;
                        let p = bezier(p0, p0 + d0 * c, p3 - d3 * c, p3, t);
                        b.push(origin.offset(p), limit, half, i32_);
                    }
                }
            }
        }
        slice.clear();
        lane.slice(step.from_m, step.to_m, &mut slice);
        for p in &slice {
            b.push(*p, limit, half, i32_);
        }
        eta += (step.to_m - step.from_m).max(0.0) / limit.max(0.5);
    }
    let mut pts = b.points;
    let mut along = 0.0;
    for i in 0..pts.len() {
        if i > 0 {
            along += pts[i - 1].pos.distance(pts[i].pos);
        }
        pts[i].along_m = along;
    }
    let lateral = graph.settings().lateral_accel_mps2;
    let advised: Vec<f32> = (0..pts.len())
        .map(|i| {
            let r = radius_at(&pts, i);
            let curve = (f64::from(lateral) * r)
                .sqrt()
                .min(f64::from(MAX_ADVISED_MPS)) as f32;
            pts[i].speed_limit_mps.min(curve)
        })
        .collect();
    for (p, a) in pts.iter_mut().zip(advised) {
        p.advised_mps = a;
    }
    if let Some(last) = pts.last_mut() {
        last.advised_mps = 0.0;
    }
    let signals = signals_at
        .into_iter()
        .filter_map(|(i, slot)| {
            pts.get(i).map(|p| RouteSignal {
                along_m: p.along_m,
                slot,
            })
        })
        .collect();
    LaneRoute {
        steps,
        length_m: along,
        points: pts,
        signals,
        eta_s: eta,
        cost_s,
    }
}

/// The horizontal radius of the circle through the points about `CURVE_SPAN_M` before and
/// after point `i`; infinite where the path is straight or ends.
fn radius_at(pts: &[RoutePoint], i: usize) -> f64 {
    let at = pts[i].along_m;
    let before = pts[..i]
        .iter()
        .rev()
        .find(|p| at - p.along_m >= CURVE_SPAN_M);
    let after = pts[i + 1..].iter().find(|p| p.along_m - at >= CURVE_SPAN_M);
    let (Some(a), Some(c)) = (before, after) else {
        return f64::INFINITY;
    };
    let o = pts[i].pos.0;
    let (ax, az) = (a.pos.0.x - o.x, a.pos.0.z - o.z);
    let (cx, cz) = (c.pos.0.x - o.x, c.pos.0.z - o.z);
    let cross = ax * cz - az * cx;
    if cross.abs() < 1e-9 {
        return f64::INFINITY;
    }
    let (la, lc) = ((ax * ax + az * az).sqrt(), (cx * cx + cz * cz).sqrt());
    let (dx, dz) = (cx - ax, cz - az);
    let lac = (dx * dx + dz * dz).sqrt();
    la * lc * lac / (2.0 * cross.abs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lane::{ChunkLane, LaneChunk, LaneCost, LaneKey, LaneKind};
    use crate::LaneSettings;
    use euc_math::DVec3;

    /// One lane bent into a hairpin: 40 m east, a half circle of radius 3 m, 40 m back west.
    fn hairpin() -> (LaneGraph, LaneId) {
        let mut points: Vec<Vec3> = (0..=20)
            .map(|i| Vec3::new(2.0 * i as f32, 0.0, 0.0))
            .collect();
        for k in 1..24 {
            let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * k as f32 / 24.0;
            points.push(Vec3::new(40.0 + 3.0 * a.cos(), 0.0, 3.0 + 3.0 * a.sin()));
        }
        points.extend((0..=20).rev().map(|i| Vec3::new(2.0 * i as f32, 0.0, 6.0)));
        let mut g = LaneGraph::new(LaneSettings::default());
        g.insert_chunk(LaneChunk {
            key: LaneChunkKey(1),
            origin: WorldPos(DVec3::new(1000.0, 0.0, 1000.0)),
            lanes: vec![ChunkLane {
                key: LaneKey {
                    road: 1,
                    lane: 0,
                    reverse: false,
                },
                kind: LaneKind::Car,
                width_m: 3.5,
                speed_limit_mps: 10.0,
                s_entry_m: 0.0,
                s_exit_m: 89.4,
                points,
                left: None,
                right: None,
            }],
            connectors: vec![],
            junctions: vec![],
        })
        .unwrap();
        let id = g.lanes().next().unwrap().0;
        (g, id)
    }

    #[test]
    fn the_follower_keeps_to_its_own_leg_of_a_hairpin() {
        let (g, id) = hairpin();
        let route = g
            .route((id, 0.0), (id, 100.0), &LaneCost::default())
            .unwrap();
        assert!((route.length_m - 89.4).abs() < 0.1, "{}", route.length_m);
        let at = |x: f64, z: f64| WorldPos(DVec3::new(1000.0 + x, 0.0, 1000.0 + z));
        // Nearer the return leg than the outward one: a search of the whole route takes the
        // return leg; a follower that has driven 18 m stays on the outward leg.
        let pos = at(20.0, 3.2);
        let whole = lane_follow_target(&g, &route, pos, 5.0);
        assert!(
            (whole.along_m - (route.length_m - 20.0)).abs() < 0.01,
            "{}",
            whole.along_m
        );
        let mut follower = LaneFollower::new();
        follower.target(&g, &route, at(18.0, 0.0), 5.0);
        let t = follower.target(&g, &route, pos, 5.0);
        assert!((t.along_m - 20.0).abs() < 0.01, "{}", t.along_m);
        assert!((t.cross_track_m.abs() - 3.2).abs() < 0.01);
        // Looking ahead max(0.8 s × 5 m/s, 4 m) = 4 m.
        let ahead = t.target.relative_to(at(24.0, 0.0));
        assert!(ahead.length() < 0.01);
        assert!(!t.arrived);
    }

    #[test]
    fn the_advised_speed_slows_for_the_bend_and_stops_at_the_end() {
        let (g, id) = hairpin();
        let route = g
            .route((id, 0.0), (id, 100.0), &LaneCost::default())
            .unwrap();
        let at = |x: f64, z: f64| WorldPos(DVec3::new(1000.0 + x, 0.0, 1000.0 + z));
        let mut follower = LaneFollower::new();
        let far = follower.target(&g, &route, at(2.0, 0.0), 10.0);
        assert_eq!(far.target_speed_mps, 10.0);
        let near = follower.target(&g, &route, at(38.0, 0.0), 10.0);
        assert!(near.target_speed_mps < 6.0, "{}", near.target_speed_mps);
        let mut end = LaneFollower::new();
        let last = end.target(&g, &route, at(0.2, 6.0), 1.0);
        assert!(last.arrived);
        assert_eq!(last.target_speed_mps, 0.0);
    }
}
