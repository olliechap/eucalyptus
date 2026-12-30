//! Cars that drive to a place (POP-23): a route as the streets it leaves each junction by, which
//! lanes lead to a turn, and when a car plans.
//!
//! A turn is wished for and never waited for. A car that is in the wrong lane at the line takes
//! what that lane offers and plans again from the next street, so no street can lock for a route.
//! Ids of lanes do not last: a route names roads, which are the same in every cell and after a
//! reload.

use std::sync::Arc;

use euc_math::{Vec3, WorldPos};
use euc_nav::{
    ConnectorKind, JunctionId, LaneConnector, LaneCost, LaneGraph, LaneId, LaneKind, LaneKindMask,
    LanePlanner, LaneRoute, NavError, RouteVia,
};

use crate::lane_change::{beside, next_piece, Side};
use crate::AgentId;

/// A longer way is planned in parts: in a town of 2,025 junctions 2 km would take 2 ms.
const PART_M: f64 = 800.0;
/// How many nodes of a search are looked at in a tick (POP-33), 0.3 to 0.6 ms. A usual plan takes 25
/// to 500, and one of 800 m through streets 100 m apart 1,000 at the most, so it is done in the tick in
/// which it begins. A place that no way leads to takes every lane that can be reached.
const PLAN_NODES: u32 = 2_000;
/// A place further than this from every lane has none that leads there.
const NEAR_LANE_M: f64 = 50.0;
/// From here to the line a car wants to be in the lane its turn needs.
const LOOK_M: f32 = 300.0;
/// A plan that begins less than this nearer to the place than any before it counts as one that
/// brought the car no nearer.
const NEARER_M: f64 = 50.0;
/// So many of those end the trip.
const IN_VAIN: u8 = 6;
/// Pieces of road along which the line at the end of a street is looked for.
const LOOK_PIECES: usize = 8;
/// Another part is planned while this many junctions of the last one are left.
const LEFT_TO_PLAN: usize = 2;
/// The longest a car stands in its lane where its trip ends.
pub(crate) const STANDS_S: f32 = 60.0;
/// It is there once it has stood this long, this near before the place: another may stand on it.
const STOOD_S: f32 = 1.0;
const STANDS_WITHIN_M: f32 = 15.0;
/// This near the place where it stops a car does not change lanes any more.
const KEEPS_LANE_M: f32 = 60.0;

/// A place this near ahead in the car's own street needs no route.
const BESIDE_M: f32 = 20.0;

/// How a car's trip ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TripEnd {
    /// It is there. One that stops has come to a stand.
    There,
    /// It found no way, and wanders. Its record goes on with the trip once the car is gone.
    GaveUp,
}

/// Where a car is driving to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarTrip {
    pub to: WorldPos,
    /// Junctions left on the road planned so far; none while it waits for a plan.
    pub junctions_left: Option<u32>,
    /// It stands there.
    pub stands: bool,
    /// It has a place at the kerb: it pulls in, stands there or waits to pull out.
    pub at_kerb: bool,
}

/// The street a car leaves a junction by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Exit {
    junction: JunctionId,
    road: u32,
    reverse: bool,
}

impl Exit {
    /// The street a connector leads into, if it goes through a junction.
    pub(crate) fn of(lanes: &LaneGraph, connector: &LaneConnector) -> Option<Self> {
        let ConnectorKind::Junction { junction, .. } = connector.kind else {
            return None;
        };
        Self::into(lanes, junction, connector.to)
    }

    fn into(lanes: &LaneGraph, junction: JunctionId, lane: LaneId) -> Option<Self> {
        let key = lanes.lane(lane)?.key();
        Some(Self {
            junction,
            road: key.road,
            reverse: key.reverse,
        })
    }

    /// For a hash.
    pub(crate) fn bits(&self) -> u64 {
        u64::from(self.junction.0) << 33 | u64::from(self.road) << 1 | u64::from(self.reverse)
    }
}

/// How a lane lies to a turn at the end of its street.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Leads {
    Here,
    /// By so many changes to that side.
    Over(Side, u8),
    /// No lane of the street leads there.
    Nowhere,
    /// The line is far off, or the end of the street is not loaded.
    NotYet,
}

impl Leads {
    /// How many changes the turn needs.
    pub(crate) fn changes(self) -> u8 {
        match self {
            Leads::Here => 0,
            Leads::Over(_, count) => count,
            Leads::Nowhere | Leads::NotYet => u8::MAX,
        }
    }
}

/// The last piece of a lane before the end of its street, and the road to there from the beginning
/// of `lane`. None if that is too many pieces off.
fn end_of(lanes: &LaneGraph, lane: LaneId) -> Option<(LaneId, f32)> {
    let (mut id, mut end_m) = (lane, 0.0);
    for _ in 0..LOOK_PIECES {
        end_m += lanes.lane(id)?.length_m();
        match next_piece(lanes, id) {
            Some(next) => id = next,
            None => return Some((id, end_m)),
        }
    }
    None
}

/// How `lane` lies to a turn, however far that is.
pub(crate) fn leads(lanes: &LaneGraph, lane: LaneId, exit: &Exit) -> Leads {
    // Whether a lane ends at a line at all, and whether it leads there.
    let ways = |lane: LaneId| {
        let Some((last, _)) = end_of(lanes, lane) else {
            return [false; 2];
        };
        let through = |c: &&LaneConnector| {
            let is_car = lanes.lane(c.to).is_some_and(|l| l.kind() == LaneKind::Car);
            is_car && c.kind != ConnectorKind::Continue
        };
        let mut ways = lanes.successors(last).iter().filter(through);
        let any = ways.clone().next().is_some();
        [any, ways.any(|c| Exit::of(lanes, c) == Some(*exit))]
    };
    let Some((last, _)) = end_of(lanes, lane) else {
        return Leads::NotYet;
    };
    let [mut any, here] = ways(last);
    if here {
        return Leads::Here;
    }
    let mut at = [Some(last); 2];
    for count in 1..=u8::MAX {
        for (at, side) in at.iter_mut().zip([Side::Left, Side::Right]) {
            *at = at.and_then(|id| beside(lanes, id, side));
            let [ends, there] = at.map_or([false; 2], ways);
            if there {
                return Leads::Over(side, count);
            }
            any |= ends;
        }
        if at == [None; 2] {
            break;
        }
    }
    if any {
        Leads::Nowhere
    } else {
        Leads::NotYet
    }
}

/// The road from `s_m` on a lane to the line at the end of its street.
pub(crate) fn to_line_m(lanes: &LaneGraph, lane: LaneId, s_m: f32) -> Option<f32> {
    end_of(lanes, lane).map(|(_, end_m)| end_m - s_m)
}

/// How the place `s_m` on a lane lies to the next turn, once the line is near.
pub(crate) fn leads_from(lanes: &LaneGraph, lane: LaneId, s_m: f32, exit: &Exit) -> Leads {
    match to_line_m(lanes, lane, s_m) {
        Some(left_m) if left_m <= LOOK_M => leads(lanes, lane, exit),
        _ => Leads::NotYet,
    }
}

/// The way to a place, or the next part of it.
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    exits: Arc<[Exit]>,
    /// Where it ends, on a lane.
    at: WorldPos,
    is_last: bool,
}

/// The search for the way of one car, over as many ticks as it takes.
#[derive(Clone, Debug)]
pub(crate) struct WaySearch {
    planner: LanePlanner,
    /// So many of the planner's nodes a tick.
    pub(crate) nodes: u32,
    under_way: Option<UnderWay>,
}

#[derive(Clone, Copy, Debug)]
struct UnderWay {
    id: AgentId,
    to: WorldPos,
    /// The number of the street in which it began, where, and in which tick.
    street: u32,
    from: (LaneId, f32),
    tick: u64,
    left_m: f64,
    /// Where this part of the way ends, and whether it is the last.
    at: WorldPos,
    is_last: bool,
}

/// What a search came to: the way, if there is one, and how far it was to the place when it began.
pub(crate) struct Found {
    plan: Option<Plan>,
    left_m: f64,
}

impl WaySearch {
    pub(crate) fn new() -> Self {
        Self {
            planner: LanePlanner::new(),
            nodes: PLAN_NODES,
            under_way: None,
        }
    }

    /// Whose way it searches for.
    pub(crate) fn car(&self) -> Option<AgentId> {
        self.under_way.map(|search| search.id)
    }

    /// Drops the search under way.
    pub(crate) fn stop(&mut self) {
        self.under_way = None;
    }

    /// Drops the search under way if it is for this car.
    pub(crate) fn stop_for(&mut self, id: AgentId) {
        if self.car() == Some(id) {
            self.stop();
        }
    }

    /// Begins with the way of a car. What needs no search is found at once.
    pub(crate) fn begin(
        &mut self,
        lanes: &LaneGraph,
        id: AgentId,
        trip: &Trip,
        from: (LaneId, f32),
        tick: u64,
    ) -> Option<Found> {
        self.stop();
        let to = trip.to;
        let left_m = lanes
            .lane(from.0)
            .map_or(f64::INFINITY, |l| l.point_at(from.1).distance(to));
        let at_once = |plan| Some(Found { plan, left_m });
        if let Some(beside) = plan_beside(lanes, from, to, trip.stands_s.is_some()) {
            return at_once(Some(beside));
        }
        let Some((goal, at, is_last)) = end_of_part(lanes, from, to) else {
            return at_once(None);
        };
        if self.planner.begin(lanes, from, goal, &car_lanes()).is_err() {
            return at_once(None);
        }
        self.under_way = Some(UnderWay {
            id,
            to,
            street: trip.streets,
            from,
            tick,
            left_m,
            at,
            is_last,
        });
        None
    }

    /// Searches on for a tick. None if it is not done. It is dropped, and none too, once the car has
    /// another place to go to, has left the street, or wants no plan any more, and if a chunk came or
    /// went.
    pub(crate) fn go_on(&mut self, lanes: &LaneGraph, trip: Option<&Trip>) -> Option<Found> {
        let search = self.under_way?;
        let is_for =
            |t: &Trip| t.to == search.to && t.streets == search.street && t.asked.is_some();
        if !trip.is_some_and(is_for) {
            self.stop();
            return None;
        }
        let route = self.planner.go_on(lanes, &mut { self.nodes })?;
        self.stop();
        if matches!(route, Err(NavError::LanesChanged)) {
            return None;
        }
        let exits_of = |route: LaneRoute| {
            let exits = route.steps.iter().filter_map(|step| match step.via {
                RouteVia::Junction { junction, .. } => Some(Exit::into(lanes, junction, step.lane)),
                _ => None,
            });
            exits.collect::<Option<Vec<Exit>>>()
        };
        let plan = route.ok().and_then(exits_of).map(|exits| Plan {
            exits: exits.into(),
            at: search.at,
            is_last: search.is_last,
        });
        Some(Found {
            plan,
            left_m: search.left_m,
        })
    }

    /// The search under way, for a hash.
    pub(crate) fn hashed(&self) -> impl Iterator<Item = u64> + '_ {
        self.under_way.into_iter().flat_map(|search| {
            let (lane, s_m) = search.from;
            [
                search.id.0,
                u64::from(lane.to_bits()) << 32 | u64::from(s_m.to_bits()),
                search.tick << 32 | u64::from(search.street),
            ]
        })
    }
}

fn car_lanes() -> LaneCost {
    LaneCost {
        kinds: LaneKindMask::of(LaneKind::Car),
        ..LaneCost::default()
    }
}

/// Where the next part of a way ends, on a lane and in the world, and whether it is the last one.
fn end_of_part(
    lanes: &LaneGraph,
    from: (LaneId, f32),
    to: WorldPos,
) -> Option<((LaneId, f32), WorldPos, bool)> {
    let pos = lanes.lane(from.0)?.point_at(from.1);
    let on_lane = |near: WorldPos| {
        let (lane, s_m) = lanes.nearest_lane(near, Vec3::ZERO, car_lanes().kinds)?;
        Some(((lane, s_m), lanes.lane(lane)?.point_at(s_m)))
    };
    let far_m = pos.distance(to);
    if far_m <= PART_M {
        let (goal, at) = on_lane(to)?;
        return Some((goal, at, at.distance(to) <= NEAR_LANE_M));
    }
    let (goal, at) = on_lane(pos.offset(to.relative_to(pos) * (PART_M / far_m) as f32))?;
    Some((goal, at, false))
}

/// The way to a place beside a car in its own street, which has no turn. A route finds none there:
/// it wants 20 m for a change of lanes. To a place behind the car it leads round the block. One that is
/// to stop takes a place a little behind it as here.
fn plan_beside(
    lanes: &LaneGraph,
    (lane, s_m): (LaneId, f32),
    to: WorldPos,
    stops: bool,
) -> Option<Plan> {
    let own = lanes.lane(lane)?;
    let most_m = BESIDE_M.min(to_line_m(lanes, lane, s_m)?);
    let least_m = if stops { -STANDS_WITHIN_M } else { 0.0 };
    let (pos, ahead) = (own.point_at(s_m), own.direction_at(s_m));
    let is_beside =
        |place: WorldPos| (least_m..=most_m).contains(&place.relative_to(pos).dot(ahead));
    if !is_beside(to) || pos.distance(to) > NEAR_LANE_M {
        return None;
    }
    let (near, at_m) = lanes.nearest_lane(to, Vec3::ZERO, LaneKindMask::of(LaneKind::Car))?;
    let (near, key) = (lanes.lane(near)?, own.key());
    let at = near.point_at(at_m);
    let is_own = (near.key().road, near.key().reverse) == (key.road, key.reverse);
    (is_own && is_beside(at)).then(|| Plan {
        exits: Arc::default(),
        at,
        is_last: true,
    })
}

/// A car's trip. A clone shares the way.
#[derive(Clone, Debug)]
pub(crate) struct Trip {
    pub(crate) to: WorldPos,
    /// How long it stands there; none for one that only passes.
    stands_s: Option<f32>,
    plan: Plan,
    /// How many exits of the plan are behind it.
    passed: usize,
    /// It left the planned way, or gave a turn up, and draws at random until it has a new plan.
    off: bool,
    /// Streets it has come into, and the first of them in which it may plan again.
    streets: u32,
    plans_from: u32,
    /// The tick since when it wants a plan.
    asked: Option<u64>,
    nearest_m: f64,
    in_vain: u8,
    /// It left the planned way in this tick.
    missed: bool,
    /// In the street of the place: the road there from the front, less than 0 past it.
    goal_m: Option<f32>,
    stood_s: f32,
    is_there: bool,
    /// It stands at the kerb, in nobody's way.
    at_kerb: bool,
}

/// What a car on a trip is told to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Order {
    pub to: WorldPos,
    pub stands_s: Option<f32>,
}

impl Trip {
    pub(crate) fn new(order: Order) -> Self {
        Self {
            to: order.to,
            stands_s: order.stands_s.map(|s| s.max(0.0)),
            plan: Plan {
                exits: Arc::default(),
                at: order.to,
                is_last: false,
            },
            passed: 0,
            off: true,
            streets: 0,
            plans_from: 0,
            asked: None,
            nearest_m: f64::INFINITY,
            in_vain: 0,
            missed: false,
            goal_m: None,
            stood_s: 0.0,
            is_there: false,
            at_kerb: false,
        }
    }

    pub(crate) fn shown(&self, at_kerb: bool) -> CarTrip {
        CarTrip {
            to: self.to,
            junctions_left: (!self.off).then(|| (self.plan.exits.len() - self.passed) as u32),
            stands: self.is_there,
            at_kerb,
        }
    }

    pub(crate) fn has_missed(&self) -> bool {
        self.missed
    }

    /// The number of the exit after a way of these exits, if that way is the planned one.
    pub(crate) fn after(&self, way: impl Iterator<Item = Exit>) -> Option<usize> {
        if self.off {
            return None;
        }
        let mut at = self.passed;
        for exit in way {
            if self.plan.exits.get(at) != Some(&exit) {
                return None;
            }
            at += 1;
        }
        Some(at)
    }

    pub(crate) fn exit(&self, at: usize) -> Option<&Exit> {
        self.plan.exits.get(at)
    }

    /// The exit of the street it is in.
    pub(crate) fn next(&self) -> Option<&Exit> {
        self.plan.exits.get(self.passed).filter(|_| !self.off)
    }

    /// Whether the place is in the street after so many exits.
    fn ends_after(&self, exits: usize) -> bool {
        self.plan.is_last && exits == self.plan.exits.len()
    }

    /// Whether a line after a way of these exits is behind the place where the car stops.
    pub(crate) fn stops_before(&self, way: impl Iterator<Item = Exit>) -> bool {
        self.stands_s.is_some() && self.after(way).is_some_and(|at| self.ends_after(at))
    }

    /// Whether it is about to stop, so near that it stays in its lane. Behind somebody who stands in
    /// that lane it does so only where it can stop for its place there.
    pub(crate) fn keeps_lane(&self, change_m: f32, is_blocked: bool) -> bool {
        let near_m = if is_blocked {
            STANDS_WITHIN_M
        } else {
            KEEPS_LANE_M.max(change_m)
        };
        self.stands_s.is_some()
            && (self.is_there || self.goal_m.is_some_and(|goal_m| goal_m < near_m))
    }

    /// Whether it leaves a lane that ends only once its stop is over: it stands at its place, or is
    /// so near that it is there wherever it stands.
    pub(crate) fn stops_first(&self) -> bool {
        self.stands() || self.stands_s.is_some() && self.goal_m.is_some_and(|m| m < STANDS_WITHIN_M)
    }

    /// Whether it stands where it was to stop.
    pub(crate) fn stands(&self) -> bool {
        self.is_there && self.stands_s.is_some()
    }

    /// The road to where it stops, once it is in that street: not before its rear is out of the
    /// junction, and not half way between two lanes.
    pub(crate) fn stops_in_m(&self, to_be_out_m: f32, to_be_over_m: f32) -> Option<f32> {
        self.stands_s?;
        let least = |m: f32| if m > 0.0 { m + 1.0 } else { 0.0 };
        if self.is_there {
            return Some(least(to_be_over_m));
        }
        let least_m = least(to_be_out_m.max(to_be_over_m));
        self.goal_m.map(|goal_m| goal_m.max(least_m))
    }

    /// The car came into a street, through a junction.
    pub(crate) fn enter(&mut self, by: Option<Exit>) {
        self.streets += 1;
        if self.off {
            return;
        }
        if by.is_some() && self.plan.exits.get(self.passed) == by.as_ref() {
            self.passed += 1;
        } else {
            self.missed = self.passed < self.plan.exits.len();
            self.off = true;
            self.plans_from = self.streets;
        }
    }

    /// It takes another way than the planned one, and plans in the next street. In the street of the
    /// place no turn is left to give up.
    pub(crate) fn give_up_the_way(&mut self) {
        if !self.off && !self.ends_after(self.passed) {
            self.off = true;
            self.plans_from = self.streets + 1;
        }
    }

    /// The beginning of a tick in which the front is `s_m` along `lane`, or in a junction.
    pub(crate) fn note(&mut self, lanes: &LaneGraph, lane: Option<(LaneId, f32)>, tick: u64) {
        self.missed = false;
        let left = self.plan.exits.len() - self.passed;
        let wants = self.off || !self.plan.is_last && left <= LEFT_TO_PLAN;
        if wants && self.streets >= self.plans_from && !self.is_there {
            self.asked = self.asked.or(Some(tick));
        } else {
            self.asked = None;
        }
        self.goal_m = lane
            .filter(|_| !self.off && self.ends_after(self.passed))
            .and_then(|(lane, s_m)| self.goal_from(lanes, lane, s_m));
    }

    /// The road from `s_m` on a lane to level with the place, along the pieces of the street.
    fn goal_from(&self, lanes: &LaneGraph, lane: LaneId, s_m: f32) -> Option<f32> {
        let (mut id, mut begins_m) = (lane, -s_m);
        let mut best: Option<(f32, f32)> = None;
        for _ in 0..LOOK_PIECES {
            let l = lanes.lane(id)?;
            let (at_m, off_m) = l.project(self.plan.at);
            if best.is_none_or(|(least_m, _)| off_m < least_m) {
                best = Some((off_m, begins_m + at_m));
            }
            begins_m += l.length_m();
            match next_piece(lanes, id) {
                Some(next) => id = next,
                None => break,
            }
        }
        best.map(|(_, goal_m)| goal_m)
    }

    #[cfg(test)]
    pub(crate) fn in_vain(&self) -> u8 {
        self.in_vain
    }

    /// Since when it waits for a plan.
    pub(crate) fn asked(&self) -> Option<u64> {
        self.asked
    }

    /// Takes the plan that was found. The end of the trip, if this was one in vain too many.
    pub(crate) fn take(&mut self, found: Found) -> Option<TripEnd> {
        self.asked = None;
        self.plans_from = self.streets + 1;
        if found.plan.is_none() || found.left_m > self.nearest_m - NEARER_M {
            self.in_vain += 1;
        }
        self.nearest_m = self.nearest_m.min(found.left_m);
        self.off = found.plan.is_none();
        if let Some(plan) = found.plan {
            (self.plan, self.passed) = (plan, 0);
        }
        (self.in_vain >= IN_VAIN).then_some(TripEnd::GaveUp)
    }

    /// The search for its way was dropped. If it still wants a plan it waits behind the others: where
    /// chunks come and go all the time, one long search that begins again and again would keep them
    /// from ever having one.
    pub(crate) fn asks_again(&mut self, tick: u64) {
        self.asked = self.asked.map(|_| tick);
    }

    /// The car goes on by `moved_m`. True once, when it is there.
    pub(crate) fn moves(&mut self, moved_m: f32, is_standing: bool, dt: f32) -> bool {
        if self.is_there {
            self.stood_s += dt;
            return false;
        }
        let Some(goal_m) = self.goal_m else {
            self.stood_s = 0.0;
            return false;
        };
        let left_m = goal_m - moved_m;
        if self.stands_s.is_none() {
            self.is_there = left_m <= 0.0;
            return self.is_there;
        }
        // However far it is past the place: one that is called at speed needs its road to stop, and a
        // long one stands with its rear out of the junction.
        self.stood_s = if is_standing && left_m <= STANDS_WITHIN_M {
            self.stood_s + dt
        } else {
            0.0
        };
        self.is_there = self.stood_s >= STOOD_S;
        self.is_there
    }

    /// [`Self::moves`] for a car whose place is at the kerb: it is there once it stands in it.
    pub(crate) fn stands_at_kerb(&mut self, is_standing: bool, dt: f32) -> bool {
        self.at_kerb = true;
        if self.is_there {
            self.stood_s += dt;
            return false;
        }
        self.stood_s = if is_standing { self.stood_s + dt } else { 0.0 };
        self.is_there = self.stands_s.is_none() || self.stood_s >= STOOD_S;
        self.is_there
    }

    /// It is on its way to the kerb, and nowhere yet.
    pub(crate) fn is_coming_to_kerb(&mut self) {
        self.stood_s = 0.0;
    }

    /// The beginning of a tick in which its car is in a parking lane: it plans nothing there.
    pub(crate) fn rests(&mut self) {
        self.missed = false;
        self.asked = None;
        self.goal_m = None;
    }

    /// The road to where it is to stop, for one that still drives there and is in that street.
    pub(crate) fn drives_to_stop_m(&self) -> Option<f32> {
        self.stands_s?;
        self.goal_m.filter(|_| !self.is_there)
    }

    /// Whether nothing is left of it: it only passed the place, or it has stood there long enough.
    pub(crate) fn is_over(&self) -> bool {
        self.is_there
            && self.stands_s.is_none_or(|stands_s| {
                let most_s = if self.at_kerb {
                    f32::INFINITY
                } else {
                    STANDS_S
                };
                self.stood_s >= stands_s.min(most_s)
            })
    }

    /// What it is, for a hash.
    pub(crate) fn hashed(&self) -> impl Iterator<Item = u64> + '_ {
        let flags = u64::from(self.off) | u64::from(self.plan.is_last) << 1;
        [self.to.0.x, self.to.0.y, self.to.0.z]
            .into_iter()
            .map(f64::to_bits)
            .chain(self.plan.exits.iter().map(|exit| exit.bits()))
            .chain([
                (self.passed as u64) << 32 | u64::from(self.in_vain) << 2 | flags,
                u64::from(self.streets) << 32 | u64::from(self.plans_from),
                u64::from(self.stood_s.to_bits()),
            ])
    }
}

#[cfg(test)]
mod tests {
    use euc_math::{DVec3, Rng, StreamId};

    use super::*;
    use crate::roads::*;

    const OPEN: fn(f32, f32) -> End = End::Open;

    /// The exit from a junction into the street that goes from (x, z) the way of (dx, dz).
    fn exit(g: &LaneGraph, id: usize, (x, z): (f32, f32), (dx, dz): (f32, f32)) -> Exit {
        let (lane, _) = lane_at(g, x, z, dx, dz);
        Exit::into(g, junction(id), lane).unwrap()
    }

    #[test]
    fn which_lanes_lead_there() {
        for lanes in [TWO_ONE_WAY, THREE_ONE_WAY] {
            // Along x to the origin, over the edges of cells, and there to both sides only.
            let mut r = Roads::default();
            let j = r.junction(0.0, 0.0);
            r.street(OPEN(-500.0, 0.0), End::At(j), lanes);
            r.street(End::At(j), OPEN(0.0, -200.0), ONE_WAY);
            r.street(End::At(j), OPEN(0.0, 200.0), ONE_WAY);
            r.street(OPEN(300.0, 0.0), End::At(j), ONE_WAY);
            let g = r.graph();
            let north = exit(&g, 0, (0.0, -60.0), (0.0, -1.0));
            let south = exit(&g, 0, (0.0, 60.0), (0.0, 1.0));
            // Two pieces further back too, in another cell.
            for x in [-100.0, -250.0] {
                let at = |z: f32| lane_at(&g, x, z, 1.0, 0.0).0;
                let mut row: Vec<(f32, LaneId)> = lanes.iter().map(|l| (l.0, at(l.0))).collect();
                row.sort_by(|a, b| a.0.total_cmp(&b.0));
                let last = row.len() - 1;
                for (i, (_, lane)) in row.iter().enumerate() {
                    let to_left = leads(&g, *lane, &north);
                    let to_right = leads(&g, *lane, &south);
                    println!(
                        "{} lanes, {x}, lane {i}: {to_left:?}, {to_right:?}",
                        row.len()
                    );
                    let over = |side, count: usize| match count {
                        0 => Leads::Here,
                        n => Leads::Over(side, n as u8),
                    };
                    assert_eq!(to_left, over(Side::Left, i));
                    assert_eq!(to_right, over(Side::Right, last - i));
                }
            }
            // The street it comes from is no way out.
            let back = Exit {
                reverse: !north.reverse,
                ..north
            };
            let (lane, _) = lane_at(&g, -100.0, lanes[0].0, 1.0, 0.0);
            assert_eq!(leads(&g, lane, &back), Leads::Nowhere);
            // From 300 m before the line on, which is at -14.
            for (x, is_far) in [(-324.0, true), (-304.0, false)] {
                let (lane, s_m) = lane_at(&g, x, lanes[0].0, 1.0, 0.0);
                let found = leads_from(&g, lane, s_m, &north);
                assert_eq!(found == Leads::NotYet, is_far, "{x}: {found:?}");
            }
        }
    }

    /// The plan of a car that stands, with so many nodes a tick, and the ticks it takes.
    fn plan_in_parts(
        g: &LaneGraph,
        search: &mut WaySearch,
        from: (LaneId, f32),
        to: WorldPos,
    ) -> (Option<Plan>, u32) {
        let mut trip = Trip::new(Order { to, stands_s: None });
        trip.note(g, Some(from), 1);
        if let Some(found) = search.begin(g, AgentId(1), &trip, from, 1) {
            return (found.plan, 1);
        }
        let mut ticks = 1;
        loop {
            if let Some(found) = search.go_on(g, Some(&trip)) {
                return (found.plan, ticks);
            }
            assert_eq!(search.car(), Some(AgentId(1)));
            ticks += 1;
        }
    }

    fn plan(g: &LaneGraph, from: (LaneId, f32), to: WorldPos) -> Option<Plan> {
        let mut search = WaySearch::new();
        let (plan, ticks) = plan_in_parts(g, &mut search, from, to);
        assert_eq!(ticks, 1);
        plan
    }

    #[test]
    fn parts_do_not_change_the_way() {
        let g = grid(12, 100.0).graph();
        let mut parts = WaySearch::new();
        parts.nodes = 20;
        let mut rng = Rng::stream(1, StreamId(1));
        let (mut most, mut ways) = (0, 0);
        for n in 0..100 {
            let mut place = || {
                let mut m = || 1_100.0 * f64::from(rng.f32());
                WorldPos(DVec3::new(m(), 0.0, m()))
            };
            let (from, to) = (place(), place());
            let from = g.nearest_lane(from, Vec3::ZERO, car_lanes().kinds).unwrap();
            let whole = plan(&g, from, to);
            let (in_parts, ticks) = plan_in_parts(&g, &mut parts, from, to);
            let shown = |p: &Option<Plan>| p.as_ref().map(|p| (p.exits.clone(), p.at, p.is_last));
            assert_eq!(shown(&whole), shown(&in_parts), "{n}");
            most = most.max(ticks);
            ways += usize::from(whole.is_some());
        }
        println!("{ways} ways, in {most} ticks at the most");
        assert!(most > 10 && ways > 80);
    }

    #[test]
    fn a_route_is_its_streets() {
        let chunks = || grid(6, 100.0).chunks();
        let mut g = graph_of(chunks());
        let from = |g: &LaneGraph| lane_at(g, 30.0, 1.75, 1.0, 0.0);
        let to = lane_at(&g, 298.25, 250.0, 0.0, 1.0);
        let to = g.lane(to.0).unwrap().point_at(to.1);
        let first = plan(&g, from(&g), to).unwrap();
        assert!(first.is_last && first.at.distance(to) < 0.01);
        assert_eq!(first.exits.len(), 5);
        let cells = [(100.0, 0.0), (200.0, 0.0), (300.0, 0.0), (300.0, 200.0)];
        let mut cells: Vec<_> = cells.map(|(x, z)| chunk_at(x, z)).into();
        cells.dedup();
        assert!(cells.len() >= 3);
        // Each exit is of the next junction, and into the street the next one is at the end of.
        for pair in first.exits.windows(2) {
            assert_ne!(pair[0].junction, pair[1].junction);
        }
        let ids: Vec<LaneId> = g.lanes().map(|(id, _)| id).collect();
        for chunk in chunks() {
            assert!(g.remove_chunk(chunk.key));
        }
        for chunk in chunks().into_iter().rev() {
            g.insert_chunk(chunk).unwrap();
        }
        assert!(ids.iter().all(|id| g.lane(*id).is_none()));
        let again = plan(&g, from(&g), to).unwrap();
        assert_eq!(first.exits, again.exits);
        // Too far for one part, and too far from every lane.
        let g = graph_of(long_grid(16, 2, 100.0).chunks());
        let far = WorldPos(DVec3::new(1_450.0, 0.0, 0.0));
        let part = plan(&g, from(&g), far).unwrap();
        assert!(!part.is_last && part.exits.len() == 8);
        let off = WorldPos(DVec3::new(250.0, 0.0, -80.0));
        assert!(!plan(&g, from(&g), off).unwrap().is_last);
    }
}
