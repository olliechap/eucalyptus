//! Coarse routes on navigation's lane graph (POP-03): virtual vehicles drive its car and bus
//! lanes and virtual pedestrians walk its sidewalks, wherever the lanes are loaded. Navigation
//! does the search (invariant 6); this only picks the lanes at each end and thins the path.

use euc_math::{Vec3, WorldPos};
use euc_nav::{LaneCost, LaneGraph, LaneKind, LaneKindMask};

use crate::{AgentKind, CoarsePoint, CoarseRouter};

/// Route points closer than this along the path are dropped (the ends are kept): virtual
/// agents need the shape of the trip, not the lane's curve samples.
pub const LANE_ROUTE_SPACING_M: f64 = 20.0;

/// Slowest speed a route is timed at, so a lane with no limit does not stall a trip.
const MIN_SPEED_MPS: f32 = 0.5;

/// A [`CoarseRouter`] over a [`LaneGraph`]. Vehicles and service units take `vehicle`'s lanes,
/// pedestrians `pedestrian`'s; wildlife has no lanes and goes direct.
#[derive(Clone, Copy, Debug)]
pub struct LaneRouter<'a> {
    graph: &'a LaneGraph,
    vehicle: LaneCost,
    pedestrian: LaneCost,
    walk_speed_mps: f32,
}

impl<'a> LaneRouter<'a> {
    /// Vehicles on car and bus lanes, pedestrians on sidewalks at 1.4 m/s at most.
    pub fn new(graph: &'a LaneGraph) -> Self {
        let vehicle = LaneCost {
            kinds: LaneKindMask::of(LaneKind::Car).with(LaneKind::Bus),
            ..LaneCost::default()
        };
        let pedestrian = LaneCost {
            kinds: LaneKindMask::of(LaneKind::Sidewalk),
            ..LaneCost::default()
        };
        Self::with_costs(graph, vehicle, pedestrian)
    }

    /// With the caller's costs for each kind.
    pub fn with_costs(graph: &'a LaneGraph, vehicle: LaneCost, pedestrian: LaneCost) -> Self {
        Self {
            graph,
            vehicle,
            pedestrian,
            walk_speed_mps: 1.4,
        }
    }

    /// The fastest a pedestrian route is timed at (sidewalk limits are for the lane, not the
    /// walker).
    #[must_use]
    pub fn walk_speed(mut self, mps: f32) -> Self {
        if mps.is_finite() && mps > 0.0 {
            self.walk_speed_mps = mps;
        }
        self
    }
}

impl CoarseRouter for LaneRouter<'_> {
    fn route(
        &mut self,
        kind: AgentKind,
        from: WorldPos,
        to: WorldPos,
        out: &mut Vec<CoarsePoint>,
    ) -> bool {
        out.clear();
        let (cost, cap) = match kind {
            AgentKind::Vehicle | AgentKind::ServiceUnit => (&self.vehicle, f32::INFINITY),
            AgentKind::Pedestrian => (&self.pedestrian, self.walk_speed_mps),
            AgentKind::Wildlife => return false,
        };
        let Some(start) = self.graph.nearest_lane(from, Vec3::ZERO, cost.kinds) else {
            return false;
        };
        let Some(goal) = self.graph.nearest_lane(to, Vec3::ZERO, cost.kinds) else {
            return false;
        };
        let Ok(route) = self.graph.route(start, goal, cost) else {
            return false;
        };
        let points = &route.points;
        if points.len() < 2 {
            return false;
        }
        let mut t = 0.0f64;
        let mut kept_along = f64::NEG_INFINITY;
        for (i, p) in points.iter().enumerate() {
            if i > 0 {
                let a = &points[i - 1];
                let len = (p.along_m - a.along_m).max(0.0);
                let v = a.speed_limit_mps.min(cap).max(MIN_SPEED_MPS);
                t += len / f64::from(v);
            }
            let last = i + 1 == points.len();
            if i == 0 || last || p.along_m - kept_along >= LANE_ROUTE_SPACING_M {
                out.push(CoarsePoint {
                    pos: p.pos,
                    t_s: t as f32,
                });
                kept_along = p.along_m;
            }
        }
        out.len() >= 2
    }
}

#[cfg(test)]
mod tests {
    use euc_math::DVec3;
    use euc_nav::{LaneChunkKey, LaneSettings};
    use euc_nav_build::{cook_lane_chunks, LaneCellInput, LaneRunInput, LaneTravel};

    use super::*;

    /// A straight road 400 m east from the origin: one car lane each way (13.9 m/s) and a
    /// sidewalk on the south side, all in one chunk.
    fn road() -> LaneGraph {
        let line = |z: f32| {
            (0..=40)
                .map(|i| Vec3::new(i as f32 * 10.0, 0.0, z))
                .collect::<Vec<_>>()
        };
        let run = |lane: u8, kind, travel, z: f32, speed: f32| LaneRunInput {
            road: 1,
            lane,
            kind,
            travel,
            width_m: 3.5,
            speed_limit_mps: speed,
            s_start_m: 0.0,
            s_end_m: 400.0,
            points: line(z),
        };
        let cell = LaneCellInput {
            chunk: LaneChunkKey(1),
            origin: WorldPos::ORIGIN,
            runs: vec![
                run(0, LaneKind::Car, LaneTravel::Forward, 1.75, 13.9),
                run(1, LaneKind::Car, LaneTravel::Backward, -1.75, 13.9),
                run(2, LaneKind::Sidewalk, LaneTravel::Both, 6.0, 2.0),
            ],
            junctions: Vec::new(),
        };
        let settings = LaneSettings::default();
        let mut graph = LaneGraph::new(settings);
        for chunk in cook_lane_chunks(&[cell], &settings).unwrap() {
            graph.insert_chunk(chunk).unwrap();
        }
        graph
    }

    fn at(x: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, 0.0, z))
    }

    #[test]
    fn lane_router_follows_the_road() {
        let graph = road();
        let mut router = LaneRouter::new(&graph);
        let mut out = Vec::new();

        // East along the eastbound lane: 300 m at 13.9 m/s, points 20 m apart or more.
        assert!(router.route(AgentKind::Vehicle, at(50.0, 3.0), at(350.0, 3.0), &mut out));
        let first = out[0];
        let last = *out.last().unwrap();
        assert!((first.pos.0.x - 50.0).abs() < 1.0, "{first:?}");
        assert!((last.pos.0.x - 350.0).abs() < 1.0, "{last:?}");
        assert!((first.pos.0.z - 1.75).abs() < 0.01);
        assert!(
            (f64::from(last.t_s) - 300.0 / 13.9).abs() < 0.1,
            "{}",
            last.t_s
        );
        for w in out.windows(2) {
            assert!(w[1].t_s > w[0].t_s);
            assert!(w[1].pos.0.x - w[0].pos.0.x >= LANE_ROUTE_SPACING_M - 1e-6 || w[1] == last);
        }

        // West: the westbound lane.
        assert!(router.route(
            AgentKind::Vehicle,
            at(350.0, -3.0),
            at(50.0, -3.0),
            &mut out
        ));
        assert!((out[0].pos.0.z + 1.75).abs() < 0.01);
        assert!(out.last().unwrap().pos.0.x < out[0].pos.0.x);

        // A pedestrian walks the sidewalk at 1.4 m/s, not its 2 m/s limit.
        assert!(router.route(
            AgentKind::Pedestrian,
            at(100.0, 6.0),
            at(200.0, 6.0),
            &mut out
        ));
        assert!((out[0].pos.0.z - 6.0).abs() < 0.01);
        assert!((out.last().unwrap().t_s - 100.0 / 1.4).abs() < 0.1);

        // Wildlife has no lanes; nothing routes on an empty graph.
        assert!(!router.route(AgentKind::Wildlife, at(0.0, 0.0), at(1.0, 0.0), &mut out));
        assert!(out.is_empty());
        let empty = LaneGraph::new(LaneSettings::default());
        assert!(!LaneRouter::new(&empty).route(
            AgentKind::Vehicle,
            at(0.0, 0.0),
            at(10.0, 0.0),
            &mut out
        ));
    }
}
