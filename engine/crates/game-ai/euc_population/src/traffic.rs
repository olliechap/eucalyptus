//! Cars on the lane graph (POP-02): who is where, who may enter a junction and how fast each
//! one goes.
//!
//! The model has no entities. It reads a [`LaneGraph`] and keeps its own cars, each a front on
//! a lane or on a junction's connector, a length, a speed and the way it has drawn ahead. The
//! Intelligent Driver Model keeps the distance to the car in front. Every car's acceleration
//! comes from where all of them were when the tick began, and then all move.
//!
//! In a junction claims keep them apart (POP-16). A car asks for its way through before it is
//! too near to stop, and gets it if no other car has claimed one that crosses it. Signals only
//! say who may ask.
//!
//! Once the first car's front has crossed its line, another may start in behind it (POP-22).
//! Until the first one's rear is past the place their ways share, the other never drives faster
//! than it can stop from before that place, whatever the first one does. So a car only ever
//! waits for cars that crossed their lines before it.
//!
//! A car that changes lanes (POP-15) is on both of them for everybody, from the first tick to
//! the last: the lane it goes to is its own, and it keeps the piece beside each piece it covers.
//! So the rules of a single lane keep it apart from the others, and only its first tick needs a
//! rule of its own ([`TrafficFlow::may_begin`]).
//!
//! A car with a place at the kerb ([`crate::kerb`], POP-25) goes to the parking lane and back by the
//! same changes. While it stands there nobody in the car lane knows of it.
//!
//! Whatever else is in the streets is a box that moves ([`RoadUser`], POP-27). Each car looks along
//! its own way for one, and keeps its distance as from a car. One that would have to stop inside a
//! junction for it waits at the line, and claims nothing.

use euc_ecs::Resource;
use euc_math::{mix64, Rng, StreamId, Vec3, WorldPos};
use euc_nav::{
    ConnectorKind, JunctionId, LaneConnector, LaneGraph, LaneId, LaneKind, SignalSlotId,
    SignalState,
};

use crate::congestion::Congestion;
use crate::junctions::{
    has_waited_enough, near_m, takes_s, Curve, Place, Shared, SLACK_M, SPARE_S,
};
use crate::kerb::{self, slows_mps, stops_mps, sweeps_m, AtKerb, Looks, Place as KerbPlace, Step};
use crate::lane_change::{
    across, beside, change_m, changes_m, ends_after_m, gain, needs, next_piece, Side, ASKS_AFTER_S,
    GIVEN_UP_S, LETS_IN_MPS2, LOOKS_HZ, NEEDED_MPS2, PAST, PAUSE_S, PAYS_MPS2, SPARE_M,
};
use crate::parking::SpotKey;
use crate::road_users::{strip_half_m, Crowd, InWay, InWays};
use crate::signals::TrafficController;
use crate::trips::{leads, leads_from, to_line_m, Exit, Leads, Order, Trip, WaySearch};
use crate::{AgentId, CarTrip, DriverParams, PopulationError, RoadUser, TripEnd};

/// Connectors a car draws ahead. What lies past them counts as a standing car.
const WAY: usize = 8;
/// Pieces of road behind its front a car may cover: 25 m of car over lanes of 3 m and more.
const BODY: usize = 12;
/// A car stops for a signal, or for a full street, unless it would have to brake harder.
const STOP_DECEL_MPS2: f32 = 3.0;
/// No car brakes harder than this.
const MAX_DECEL_MPS2: f32 = 8.0;
/// The most a driver plans to brake for a line. The model lets the braking a stop needs grow
/// to the driver's comfortable one, and past [`STOP_DECEL_MPS2`] a held car would not stop.
const LINE_COMFORT_MPS2: f32 = 2.0;
/// The most a driver plans to brake for a car ahead, short of [`MAX_DECEL_MPS2`] for the same
/// reason.
const CAR_COMFORT_MPS2: f32 = 6.0;
/// Road left over behind a car that enters a street. The model creeps up to its last standing
/// distance, and the tail must be out of the junction before that.
pub(crate) const CREEP_M: f32 = 1.0;
/// Slower than this is standing.
const STANDING_MPS: f32 = 0.1;
/// A lane's limit counts as this at least, so a car leaves a lane without one.
const MIN_SPEED_MPS: f32 = 0.5;
/// A car that has stood this long at a green light, waiting for room behind the junction,
/// draws another way. With the first draw kept, cars that wait for each other round a block
/// would wait for ever.
const PATIENCE_S: f32 = 2.0;
/// The most cars that plan their way in a second, one in a tick: in a town of
/// 2,025 junctions a plan takes 0.2 ms, 0.5 at worst.
const PLANS_HZ: u32 = 20;
/// No index.
const NONE: u32 = u32::MAX;
/// How far a car looks, in the distances its driver wants to a standing car.
const LOOK: f32 = 4.0;
/// The same for a road user, which is looked for on the ground.
const LOOKS_FOR_USERS: f32 = 2.0;
/// How far apart the points of a connector's curve are in a [`Road`].
const CURVE_STEP_M: f32 = 1.0;
pub(crate) const CAR_LENGTH_M: std::ops::RangeInclusive<f32> = 1.0..=25.0;
pub(crate) const CAR_WIDTH_M: std::ops::RangeInclusive<f32> = 0.5..=3.0;

pub(crate) fn check_tick_hz(tick_hz: u32) -> Result<(), PopulationError> {
    if (1..=1_000).contains(&tick_hz) {
        Ok(())
    } else {
        Err(PopulationError::Invalid(format!(
            "tick_hz {tick_hz} is not 1 to 1,000"
        )))
    }
}

/// A car to put on a lane.
#[derive(Clone, Debug, PartialEq)]
pub struct TrafficCar {
    pub id: AgentId,
    /// Decides the car's turns.
    pub seed: u64,
    pub lane: LaneId,
    /// How far along the lane its front is.
    pub s_m: f32,
    pub speed_mps: f32,
    /// 1 to 25 m.
    pub length_m: f32,
    /// 0.5 to 3 m.
    pub width_m: f32,
    pub driver: DriverParams,
}

/// Where a car's front is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficPose {
    pub pos: WorldPos,
    /// The way the lane or connector goes there.
    pub forward: Vec3,
    pub speed_mps: f32,
}

/// What the last step found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrafficStats {
    pub cars: u32,
    /// Cars slower than 0.1 m/s.
    pub standing: u32,
    /// Cars on their way to a line where a signal holds them.
    pub held_by_signal: u32,
    /// Cars on their way to a line where they wait for room behind the junction.
    pub held_by_room: u32,
    /// Cars on their way to a line where they wait for another one's way through the junction.
    pub held_by_way: u32,
    /// Cars whose front stands inside a junction.
    pub standing_inside: u32,
    /// Cars on their way from one lane to the one beside it.
    pub changing: u32,
    /// Cars that stand in a lane that leads nowhere until they can leave it.
    pub waiting_to_change: u32,
    /// Cars that stand because a road user is in their way.
    pub blocked: u32,
    /// Cars on a trip.
    pub trips: u32,
    /// Cars that left their planned road in this step.
    pub missed: u32,
    /// Cars that stand at the kerb.
    pub at_kerb: u32,
    /// Cars on their way to the kerb or from it.
    pub pulling: u32,
}

/// A piece of road cars are ordered on: a lane, or every connector out of one, which lie on
/// each other where they begin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Piece(u64);

impl Piece {
    fn lane(id: LaneId) -> Self {
        Self(u64::from(id.to_bits()) << 1)
    }

    fn out_of(id: LaneId) -> Self {
        Self(u64::from(id.to_bits()) << 1 | 1)
    }
}

/// One connector ahead and the lane it leads to.
#[derive(Clone, Copy, Debug)]
struct Hop {
    connector: LaneConnector,
    /// The speeds the driver wants on the connector and on the lane.
    connector_mps: f32,
    lane_mps: f32,
    lane_length_m: f32,
    /// The street it leads into, if it goes through a junction.
    exit: Option<Exit>,
    /// The way it begins and the way it ends.
    headings: [Vec3; 2],
}

impl Hop {
    fn is_junction(&self) -> bool {
        self.signal().is_some()
    }

    /// The signal at the line before the connector, if it goes through a junction.
    fn signal(&self) -> Option<SignalSlotId> {
        match self.connector.kind {
            ConnectorKind::Junction { signal, .. } => Some(signal),
            ConnectorKind::Continue => None,
        }
    }
}

/// The lane beside a piece, while the body is on both.
#[derive(Clone, Copy, Debug)]
struct Beside {
    lane: LaneId,
    length_m: f32,
}

impl Beside {
    fn of(lanes: &LaneGraph, lane: LaneId) -> Option<Self> {
        let length_m = lanes.lane(lane)?.length_m();
        Some(Self { lane, length_m })
    }

    /// The same lane in the next cell, if it is beside `lane` there.
    fn next(&self, lanes: &LaneGraph, lane: LaneId) -> Option<Self> {
        let next = next_piece(lanes, self.lane)?;
        let sides = [Side::Left, Side::Right];
        let is_beside = sides.iter().any(|s| beside(lanes, lane, *s) == Some(next));
        Self::of(lanes, next).filter(|_| is_beside)
    }

    /// The place beside `s_m` on a piece of `piece_m`: the same share of the length, for lanes
    /// in a bend are not equally long.
    fn at_m(&self, s_m: f32, piece_m: f32) -> f32 {
        if s_m <= piece_m {
            s_m * self.length_m / piece_m
        } else {
            self.length_m + s_m - piece_m
        }
    }
}

/// How far a change of lanes is. The front is over at `length_m`, the back a car's length later.
#[derive(Clone, Copy, Debug)]
struct Change {
    done_m: f32,
    length_m: f32,
}

/// Where a car would be on the lane beside its own, and how long its change would be.
#[derive(Clone, Copy, Debug)]
struct Move {
    side: Side,
    lane: LaneId,
    s_m: f32,
    change_m: f32,
}

/// A car that waits at the end of its lane to be let into the one beside it.
#[derive(Clone, Copy, Debug)]
struct Asker {
    /// Where its back would be.
    piece: Piece,
    back_m: f32,
    id: AgentId,
    car: u32,
}

/// The car another one stays behind to let it in, and the road to its back.
#[derive(Clone, Copy, Debug)]
struct LetsIn {
    id: AgentId,
    car: u32,
    gap_m: f32,
}

/// A car in a lane that leads nowhere.
#[derive(Clone, Copy, Debug)]
struct Needy {
    /// The last piece of its lane, and the road to its end.
    last: LaneId,
    end_m: f32,
    id: AgentId,
    car: u32,
}

/// A piece behind the car's front that its body still covers.
#[derive(Clone, Copy, Debug)]
struct Covered {
    piece: Piece,
    length_m: f32,
    /// The lane, or the lane the connector leaves.
    lane: LaneId,
    /// For a connector: the lane it leads to and its junction.
    connector: Option<(LaneId, JunctionId)>,
    /// For a connector: the tick in which the front crossed its line.
    crossed: u64,
    beside: Option<Beside>,
}

#[derive(Clone, Debug)]
struct Car {
    id: AgentId,
    seed: u64,
    length_m: f32,
    width_m: f32,
    driver: DriverParams,
    speed_mps: f32,
    /// The lane the front is on, or the lane its connector leaves.
    lane: LaneId,
    lane_length_m: f32,
    lane_mps: f32,
    /// Whether the front is on the connector `ahead[0]`.
    crossing: bool,
    /// The tick in which the front crossed the last line it came to.
    crossed: u64,
    /// The speed gained in the last tick, over its length.
    gain_mps2: f32,
    /// How far along its piece the front is.
    s_m: f32,
    /// How far the front went in the last step.
    moved_m: f32,
    /// Connectors passed, which is also the stream of the next draw.
    turns: u64,
    /// How long it has stood waiting for room since it last moved.
    waited_s: f32,
    /// How long in all it has stood giving way at the line it is held at.
    gave_way_s: f32,
    /// The lane at whose end it was held in the last tick.
    held_at: Option<LaneId>,
    /// Ways given up for want of room; part of the stream of the next draw.
    given_up: u32,
    /// The connectors drawn, nearest first, then `None`.
    ahead: [Option<Hop>; WAY],
    /// The lane the way ends on leads nowhere.
    dead_end: bool,
    /// Nearest the front first, then `None`.
    covers: [Option<Covered>; BODY],
    /// While the car changes lanes, and beside the lane the front is on.
    change: Option<Change>,
    beside: Option<Beside>,
    /// Changes begun, and the tick in which the last one ended.
    changes: u32,
    changed: u64,
    /// The way out of a lane that leads nowhere.
    need: Option<(Side, u8)>,
    /// How long it has stood without a break in a lane it needs to leave.
    stood_s: f32,
    /// It asks to be let in, and how long in all it could have gone and did not. Only a change
    /// sets that back: one that asks again later in the same lane has less left.
    asks: bool,
    open_s: f32,
    lets_in: Option<LetsIn>,
    /// It will not leave the lane that leads nowhere any more, but drive to its end.
    stays: bool,
    /// The road to where it stops while a change still fits; infinite for a car that needs none.
    stop_short_m: f32,
    /// How long it has stood because a road user is in its way.
    blocked_s: f32,
    /// None for a car that wanders.
    trip: Option<Trip>,
    /// Its place at the kerb.
    kerb: Option<AtKerb>,
    /// The tick in which it last asked for one, and how long in all it has waited in its lane to
    /// pull in, on this trip.
    kerb_asked: u64,
    kerb_waited_s: f32,
    /// How far to the right of the middle of the parking lane it stood that it pulls out from.
    aside_m: f32,
}

/// A parked car in the first tick of its way out, for [`TrafficFlow::joins`].
#[derive(Clone, Debug)]
pub(crate) struct FromKerb(Car);

impl FromKerb {
    pub(crate) fn id(&self) -> AgentId {
        self.0.id
    }
}

/// Where the front of a car is on a piece its body touches; past the piece's length where the
/// front has left it.
#[derive(Clone, Copy, Debug)]
struct OnPiece {
    piece: Piece,
    front_m: f32,
    id: AgentId,
    car: u32,
}

/// A car on its way through a junction to the lane behind it.
#[derive(Clone, Copy, Debug)]
struct Joining {
    /// From the front to where the lane begins.
    to_join_m: f32,
    /// From the front to the line; 0 on the connector.
    to_line_m: f32,
    /// The lane the connector leaves, and the one it leads to.
    from: LaneId,
    lane: LaneId,
    id: AgentId,
    car: u32,
    hop: u32,
    /// For a car that changes lanes: the lane at whose end the line its old lane leads to is.
    also: Option<LaneId>,
    signal: SignalSlotId,
    state: SignalState,
    /// It is on the connector, or can no longer stop before it.
    is_in: bool,
    /// It asks for its way now.
    near: bool,
    place: Place,
}

/// What the cars let into a junction have to do with each other.
#[derive(Clone, Copy, Debug)]
struct Spot {
    junction: JunctionId,
    /// The last of [`TrafficFlow::claims`] here.
    claim: u32,
}

/// A car's way through a junction.
#[derive(Clone, Copy, Debug)]
struct Claim {
    arm: u8,
    curve: u32,
    from: LaneId,
    to: LaneId,
    length_m: f32,
    /// For a car whose front has crossed its line.
    inside: Option<Inside>,
    /// When it is at its line, for a car that has not asked yet; none for one that has its way.
    comes_s: Option<f32>,
    before: u32,
}

/// A car that has crossed its line: where its rear is, and what it was doing.
#[derive(Clone, Copy, Debug)]
struct Inside {
    /// Who crossed before whom.
    since: (u64, AgentId),
    /// From the line; where [`Curve::rear_m`] has it.
    rear_m: f32,
    speed_mps: f32,
    gain_mps2: f32,
    most_mps: f32,
}

impl Inside {
    /// The time until the rear is `at_m` from the line, if the car goes on as it does now.
    fn past_s(&self, at_m: f32) -> f32 {
        let left_m = at_m - self.rear_m;
        if self.gain_mps2 > 0.0 {
            takes_s(left_m, self.speed_mps, self.gain_mps2, self.most_mps).0
        } else if self.speed_mps > STANDING_MPS {
            left_m / self.speed_mps
        } else {
            f32::INFINITY
        }
    }
}

impl Claim {
    /// The way of a car that has not crossed its line.
    fn of(car: &Car, signal: SignalSlotId, connector: &LaneConnector) -> Self {
        Self {
            arm: signal.arm,
            curve: NONE,
            from: car.lane,
            to: connector.to,
            length_m: car.length_m,
            inside: None,
            comes_s: None,
            before: NONE,
        }
    }
}

/// The cars on their way to one line.
#[derive(Clone, Copy, Debug, Default)]
struct Line {
    /// The place of the last one looked at, if there was one.
    place: Option<Place>,
    /// Somebody has been looked at.
    began: bool,
    /// One of them is held here, and so are those behind it.
    held: bool,
}

/// What a car's [`Road`] is made of. It changes when the front passes onto another piece, when
/// the car draws another way and when it begins to change lanes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct RoadKey {
    turns: u64,
    crossing: bool,
    next: Option<LaneId>,
    changes: u32,
}

/// The road under a car and just ahead of it, rear first.
#[derive(Clone, Debug, Default)]
pub(crate) struct Road {
    pub points: Vec<WorldPos>,
    /// The first point of the piece the front is on, and the first after that piece.
    pub front: usize,
    pub next: usize,
    /// The length of that piece as the flow counts it.
    pub piece_m: f32,
    /// Where a change of lanes begins and ends on it: the point, and the place as the flow
    /// counts it.
    pub change: Option<[(usize, f32); 2]>,
    /// Scratch: the places on a piece that get a point.
    places: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    Signal,
    Room,
    /// Behind a car that is held at the same line.
    Behind,
    /// Another car's way crosses its own.
    Way,
    /// A road user is in the way, and the car would stand inside the junction.
    Blocked,
}

/// What a car's place in the junctions ahead comes to.
#[derive(Clone, Copy, Debug)]
struct Entry {
    /// The hop whose line it must stop at.
    held: Option<(usize, Hold)>,
    /// The most it may speed up behind a car that joins the same lane from beside it.
    beside_mps2: f32,
    /// From its front to where it must be able to stop inside a junction, before the place its
    /// way shares with that of a car which crossed its line first.
    stop_m: f32,
}

/// The cars. Ascending by id, whatever order they came in.
#[derive(Clone, Debug)]
pub struct TrafficFlow {
    dt: f32,
    /// Ticks from one look for another lane to the next.
    look_every: u64,
    /// Ticks from one car's plan to the next one's.
    plan_every: u64,
    tick: u64,
    seen: u64,
    cars: Vec<Car>,
    lost: Vec<AgentId>,
    at_end: Vec<AgentId>,
    /// Cars that have stood too long half way to or from the kerb because somebody is in their way.
    shut_in: Vec<AgentId>,
    /// The car lanes beside a parking lane, ascending.
    kerbs: Vec<LaneId>,
    /// How many cars were taken out while they had spots at the kerb.
    left_kerb: u64,
    /// Plans the ways of cars on trips, one after another.
    ways: WaySearch,
    /// The trips that ended in the last step.
    ended: Vec<(AgentId, TripEnd)>,
    /// The junctions a car is in, ascending.
    occupied: Vec<JunctionId>,
    stats: TrafficStats,
    congestion: Congestion,
    /// What is in the streets beside the cars.
    crowd: Crowd,
    // Scratch the step reuses.
    /// Those near one car.
    near: Crowd,
    /// By car: who is in its way.
    in_way: Vec<Option<InWays>>,
    pieces: Vec<OnPiece>,
    longest_m: f32,
    joining: Vec<Joining>,
    entries: Vec<Entry>,
    /// Road promised at the start of each lane, by the lane's slot.
    promised: Vec<f32>,
    speeds: Vec<f32>,
    /// The junctions cars are in or near, ascending.
    spots: Vec<Spot>,
    claims: Vec<Claim>,
    /// The curves of the connectors looked at lately, and where each is, by its two lanes. They
    /// are kept while the graph stays as it is: looking one up takes nine points.
    curves: Vec<Curve>,
    curve_at: Vec<((LaneId, LaneId), u32)>,
    /// By the slot of the lane that ends at the line.
    lines: Vec<Line>,
    /// By car: its place at the junction before.
    later: Vec<Option<Place>>,
    needy: Vec<Needy>,
    /// By their pieces and backs.
    askers: Vec<Asker>,
}

impl TrafficFlow {
    /// No cars, stepped `tick_hz` times a second (1 to 1,000).
    pub fn new(tick_hz: u32) -> Result<Self, PopulationError> {
        check_tick_hz(tick_hz)?;
        Ok(Self {
            dt: 1.0 / tick_hz as f32,
            look_every: u64::from((tick_hz / LOOKS_HZ).max(1)),
            plan_every: u64::from(tick_hz.div_ceil(PLANS_HZ)),
            tick: 0,
            seen: 0,
            cars: Vec::new(),
            lost: Vec::new(),
            at_end: Vec::new(),
            left_kerb: 0,
            shut_in: Vec::new(),
            kerbs: Vec::new(),
            ways: WaySearch::new(),
            ended: Vec::new(),
            occupied: Vec::new(),
            stats: TrafficStats::default(),
            congestion: Congestion::new(tick_hz),
            crowd: Crowd::default(),
            near: Crowd::default(),
            in_way: Vec::new(),
            pieces: Vec::new(),
            longest_m: 0.0,
            joining: Vec::new(),
            entries: Vec::new(),
            promised: Vec::new(),
            speeds: Vec::new(),
            spots: Vec::new(),
            claims: Vec::new(),
            curves: Vec::new(),
            curve_at: Vec::new(),
            lines: Vec::new(),
            later: Vec::new(),
            needy: Vec::new(),
            askers: Vec::new(),
        })
    }

    /// Puts a car on a lane. Refused when the lane is not a loaded car lane, when the whole car
    /// is not on it, when a number is out of range or the car could not stop by the lane's end,
    /// and when there is no room: the car ahead must be `min_gap_m` off, and neither the new
    /// car nor one behind it may have to brake harder than 3 m/s². Road users count as cars do.
    pub fn insert(&mut self, lanes: &LaneGraph, car: TrafficCar) -> Result<(), PopulationError> {
        let at = match self.cars.binary_search_by_key(&car.id, |c| c.id) {
            Ok(_) => return Err(PopulationError::DuplicateAgent(car.id)),
            Err(at) => at,
        };
        let lane = lanes
            .lane(car.lane)
            .filter(|l| l.kind() == LaneKind::Car)
            .ok_or(PopulationError::UnknownLane(car.lane))?;
        let bad = |m: String| Err(PopulationError::Invalid(m));
        for (name, value, least, most) in car.driver.ranges() {
            if !(least..=most).contains(&value) {
                return bad(format!("driver.{name} {value} is not {least} to {most}"));
            }
        }
        if !CAR_LENGTH_M.contains(&car.length_m) {
            return bad(format!("length_m {} is not 1 to 25 m", car.length_m));
        }
        if !CAR_WIDTH_M.contains(&car.width_m) {
            return bad(format!("width_m {} is not 0.5 to 3 m", car.width_m));
        }
        if !(car.length_m..=lane.length_m()).contains(&car.s_m) {
            return bad(format!(
                "s_m {} does not put a car of {} m on a lane of {} m",
                car.s_m,
                car.length_m,
                lane.length_m()
            ));
        }
        let left_m = lane.length_m() - car.s_m;
        if !(car.speed_mps >= 0.0 && stopping_m(car.speed_mps) <= left_m) {
            return bad(format!(
                "speed_mps {} does not stop in the {left_m} m left of the lane",
                car.speed_mps
            ));
        }
        let mut new = Car::new(&car, self.dt);
        new.link(lanes);
        let clear = |behind: &Car, front: &Car| {
            let gap = behind.gap_to(lanes, front);
            gap.is_none_or(|gap| {
                behind.clear(gap, front.speed_mps) && gap >= behind.keeps_its_way_m()
            })
        };
        let is_free = || {
            let ahead = Self::users_on_own(lanes, &self.crowd, &new, new.looks_for_users_m());
            ahead.is_none_or(|users| new.clears(users)) && self.nobody_comes_behind(lanes, &new)
        };
        if !self.cars.iter().all(|c| clear(c, &new) && clear(&new, c)) || !is_free() {
            return Err(PopulationError::NoRoom(car.id));
        }
        self.cars.insert(at, new);
        Ok(())
    }

    /// What a car that is parked on a parking lane, `aside_m` to the right of its middle, would be if it
    /// pulled out now. None if it may not. Nothing here knows of the other parked cars.
    pub(crate) fn may_leave_kerb(
        &self,
        lanes: &LaneGraph,
        car: &TrafficCar,
        kerb: AtKerb,
        aside_m: f32,
    ) -> Option<FromKerb> {
        let parked = Car {
            aside_m,
            ..Car::new(car, self.dt)
        };
        let new = parked.pulls_out(lanes, &kerb, self.tick)?;
        // It has no place among the cars yet.
        self.may_pull_out(lanes, self.cars.len(), &new)
            .then_some(FromKerb(new))
    }

    /// Takes a car in that may leave the kerb, in the same tick.
    pub(crate) fn joins(&mut self, car: FromKerb) {
        if let Err(at) = self.cars.binary_search_by_key(&car.0.id, |c| c.id) {
            self.cars.insert(at, car.0);
        }
    }

    /// Takes a car out. False if it is not there.
    pub fn remove(&mut self, id: AgentId) -> bool {
        let Ok(at) = self.cars.binary_search_by_key(&id, |c| c.id) else {
            return false;
        };
        let car = self.cars.remove(at);
        self.ways.stop_for(id);
        if car.kerb.is_some_and(|kerb| !kerb.is_coming()) {
            self.left_kerb += 1;
        }
        self.at_end.retain(|other| *other != id);
        self.shut_in.retain(|other| *other != id);
        self.note_occupied();
        true
    }

    /// Whether it measures how much time cars lose on each lane, so that trips keep out of full
    /// streets. Off at first. While it is on, nobody else may write
    /// [`LaneGraph::set_congestion`]. Turned off, it takes back what it wrote, in the next
    /// [`Traffic::step`], which also does the measuring.
    pub fn measure_congestion(&mut self, on: bool) {
        self.congestion.turn_on(on);
    }

    /// Seconds that a lane costs a trip beside what is measured, 0 to 600: for a street that is
    /// closed. 0 takes it back. It is forgotten when the lane's cell goes, as signal states are,
    /// and does nothing while nothing is measured. It keeps trips out, not cars that wander: put
    /// something in the road for them.
    pub fn set_delay(&mut self, lane: LaneId, seconds: f32) {
        self.congestion.set_delay(lane, seconds);
    }

    /// How full a lane is: 0 where cars go as fast as they may, 1 where they stand. 0 if nothing
    /// is measured.
    pub fn congestion(&self, lane: LaneId) -> f32 {
        self.congestion.of(lane)
    }

    /// Once a tick, after the cars have moved. A car in a junction is on no lane, and one at the
    /// kerb is in nobody's way.
    fn note_congestion(&mut self, lanes: &mut LaneGraph) {
        let drives = |c: &&Car| !c.crossing && !c.kerb.as_ref().is_some_and(|k| k.is_on_kerb());
        let cars = self.cars.iter().filter(drives);
        let cars = cars.map(|c| (c.lane, c.speed_mps));
        self.congestion.step(lanes, cars);
    }

    /// Sends a car somewhere, or lets it wander again. It plans in one of the next ticks.
    pub(crate) fn set_trip(&mut self, lanes: &LaneGraph, id: AgentId, order: Option<Order>) {
        let Ok(at) = self.cars.binary_search_by_key(&id, |c| c.id) else {
            return;
        };
        self.ways.stop_for(id);
        let car = &mut self.cars[at];
        car.trip = order.map(Trip::new);
        car.kerb_waited_s = 0.0;
        car.kerb = car.kerb.filter(|kerb| !kerb.is_coming());
        // One that stands near there is there.
        let front = car.front(lanes);
        if let Some(kerb) = &mut car.kerb {
            let is_near = |order: Order| front.is_some_and(|at| kerb::is_near(at, order.to));
            kerb.stays = kerb.is_on_kerb() && order.is_some_and(is_near);
        }
    }

    /// Which car lanes have a parking lane beside them.
    pub(crate) fn set_kerbs(&mut self, kerbs: &[LaneId]) {
        if self.kerbs != kerbs {
            self.kerbs.clear();
            self.kerbs.extend_from_slice(kerbs);
        }
    }

    /// The car that is to look for a place at the kerb in this tick: of those that may, the one that
    /// has not asked for longest.
    pub(crate) fn looks_for_kerb(&mut self, lanes: &LaneGraph) -> Option<(AgentId, Looks)> {
        if self.kerbs.is_empty() {
            return None;
        }
        let again = ((kerb::ASKS_AGAIN_S / self.dt).round() as u64).max(1);
        let mut next: Option<(u64, usize)> = None;
        for (i, c) in self.cars.iter().enumerate() {
            let is_due = c.kerb_asked == 0 || self.tick - c.kerb_asked >= again;
            if is_due
                && next.is_none_or(|(first, _)| c.kerb_asked < first)
                && c.to_stop_m()
                    .is_some_and(|goal_m| goal_m <= kerb::LOOKS_FOR_PLACE_M)
                && c.change.is_none()
            {
                next = Some((c.kerb_asked, i));
            }
        }
        let (_, i) = next?;
        self.cars[i].kerb_asked = self.tick;
        let c = &self.cars[i];
        let looks = Looks {
            lane: c.lane,
            s_m: c.s_m,
            to: c.trip.as_ref()?.to,
            goal_m: c.to_stop_m()? - c.moved_m,
            speed_mps: c.speed_mps,
            size_m: [c.length_m, c.width_m],
            out_m: c.driver.min_gap_m + CREEP_M,
            open_m: f32::INFINITY,
        };
        let blocked_m = self.blocked_in_m(lanes, i, c.lane, c.s_m, looks.most_m());
        let looks = Looks {
            open_m: blocked_m.unwrap_or(f32::INFINITY),
            ..looks
        };
        (self.kerb_from(lanes, c.lane, c.s_m, looks.most_m()) == Leads::Here)
            .then_some((c.id, looks))
    }

    /// Gives a car its place at the kerb.
    pub(crate) fn comes_to(&mut self, id: AgentId, place: KerbPlace) {
        if let Ok(at) = self.cars.binary_search_by_key(&id, |c| c.id) {
            self.cars[at].kerb = Some(AtKerb::coming(place));
        }
    }

    /// Whether a car has this spot for its place at the kerb.
    pub(crate) fn holds(&self, spot: SpotKey) -> bool {
        let mut kerbs = self.cars.iter().filter_map(|c| c.kerb.as_ref());
        kerbs.any(|kerb| kerb.holds().any(|held| held == spot))
    }

    /// Goes up when a car with spots at the kerb is taken out, crashed or not: it may stand there still.
    pub(crate) fn left_kerb(&self) -> u64 {
        self.left_kerb
    }

    /// Cars half way to or from the kerb that have stood for somebody for so long that they may go.
    /// Ascending.
    pub(crate) fn shut_in(&self) -> &[AgentId] {
        &self.shut_in
    }

    /// How the lane beside the kerb lies to a place on a lane, up to `most_m` further on.
    fn kerb_from(&self, lanes: &LaneGraph, lane: LaneId, s_m: f32, most_m: f32) -> Leads {
        let has_kerb = |lane: LaneId| {
            let (mut id, mut begins_m) = (lane, -s_m);
            for _ in 0..WAY {
                if self.kerbs.binary_search(&id).is_ok() {
                    return true;
                }
                begins_m += lanes.lane(id).map_or(f32::INFINITY, |l| l.length_m());
                match next_piece(lanes, id) {
                    Some(next) if begins_m <= most_m => id = next,
                    _ => break,
                }
            }
            false
        };
        if has_kerb(lane) {
            return Leads::Here;
        }
        let mut at = [Some(lane); 2];
        for count in 1..=u8::MAX {
            for (at, side) in at.iter_mut().zip([Side::Right, Side::Left]) {
                *at = at.and_then(|id| beside(lanes, id, side));
                if at.is_some_and(has_kerb) {
                    return Leads::Over(side, count);
                }
            }
            if at == [None; 2] {
                break;
            }
        }
        Leads::Nowhere
    }

    pub(crate) fn trip(&self, id: AgentId) -> Option<CarTrip> {
        let at = self.cars.binary_search_by_key(&id, |c| c.id).ok()?;
        let car = &self.cars[at];
        let has_place = car.kerb.is_some_and(|kerb| kerb.step != Step::Out);
        car.trip.as_ref().map(|trip| trip.shown(has_place))
    }

    /// The trips that ended in the last step, by the cars' ids.
    pub(crate) fn ended(&self) -> &[(AgentId, TripEnd)] {
        &self.ended
    }

    /// Where the car's front is. None for a car that is not here, or whose road has gone since
    /// the last step.
    pub fn pose(&self, lanes: &LaneGraph, id: AgentId) -> Option<TrafficPose> {
        let at = self.cars.binary_search_by_key(&id, |c| c.id).ok()?;
        let car = &self.cars[at];
        let (pos, forward) = match &car.ahead[0] {
            Some(hop) if car.crossing => lanes.connector_at(&hop.connector, car.s_m)?,
            _ => car.on_lane(lanes)?,
        };
        Some(TrafficPose {
            pos,
            forward,
            speed_mps: car.speed_mps,
        })
    }

    /// Writes the road under a car and just ahead of it. False if there is no such car.
    pub(crate) fn road(&self, lanes: &LaneGraph, id: AgentId, out: &mut Road) -> bool {
        let Ok(at) = self.cars.binary_search_by_key(&id, |c| c.id) else {
            return false;
        };
        self.cars[at].road(lanes, out);
        true
    }

    /// The key of a car's road, how far along its piece the front is and how far it went in the
    /// last step.
    pub(crate) fn place(&self, id: AgentId) -> Option<(RoadKey, f32, f32)> {
        let at = self.cars.binary_search_by_key(&id, |c| c.id).ok()?;
        let c = &self.cars[at];
        Some((c.road_key(), c.s_m, c.moved_m))
    }

    /// The cars, ascending.
    pub fn ids(&self) -> impl Iterator<Item = AgentId> + '_ {
        self.cars.iter().map(|c| c.id)
    }

    /// Whether any part of a car is in the junction.
    pub fn occupies(&self, junction: JunctionId) -> bool {
        self.occupied.binary_search(&junction).is_ok()
    }

    /// Cars that stand at the end of the road: a dead end, or the edge of what is loaded. They
    /// stay until the caller removes them, or more road loads.
    pub fn at_end(&self) -> &[AgentId] {
        &self.at_end
    }

    /// What is in the streets beside the cars, from now until the next call. Leaves out what is not
    /// a number.
    pub fn set_road_users(&mut self, users: &[RoadUser]) {
        self.crowd.set(users);
    }

    /// The cars that stand because a road user is in their way, and for how many seconds: for a
    /// horn. Not those that would wait at a light anyway. Ascending.
    pub fn blocked(&self) -> impl Iterator<Item = (AgentId, f32)> + '_ {
        let blocked = self.cars.iter().filter(|c| c.blocked_s > 0.0);
        blocked.map(|c| (c.id, c.blocked_s))
    }

    /// Cars taken out in the last step because the lane under them went.
    pub fn lost(&self) -> &[AgentId] {
        &self.lost
    }

    pub fn stats(&self) -> TrafficStats {
        self.stats
    }

    /// A hash of every car in id order, for determinism checks.
    pub fn state_hash(&self) -> u64 {
        let mut h = 0x7472_6166_6669_6300u64;
        let mut add = |v: u64| h = mix64(h ^ v).wrapping_add(0x9e37_79b9_7f4a_7c15);
        for c in &self.cars {
            add(c.id.0);
            add(c.seed);
            add(u64::from(c.lane.to_bits()) << 1 | u64::from(c.crossing));
            add(u64::from(c.s_m.to_bits()) << 32 | u64::from(c.speed_mps.to_bits()));
            add(c.turns);
            add(u64::from(c.given_up) << 32 | u64::from(c.waited_s.to_bits()));
            let held_at = c.held_at.map_or(0, |lane| u64::from(lane.to_bits()) + 1);
            add(held_at << 32 | u64::from(c.gave_way_s.to_bits()));
            add(c.crossed << 32 ^ u64::from(c.gain_mps2.to_bits()));
            for hop in c.ahead.iter().flatten() {
                add(u64::from(hop.connector.to.to_bits()));
            }
            let two = |a: f32, b: f32| u64::from(a.to_bits()) << 32 | u64::from(b.to_bits());
            if let Some(change) = c.change {
                add(two(change.done_m, change.length_m));
                let behind = c.covers.iter().flatten().map(|b| b.beside);
                for b in std::iter::once(c.beside).chain(behind) {
                    add(b.map_or(0, |b| u64::from(b.lane.to_bits()) + 1));
                }
            }
            add(c.changed << 32 ^ u64::from(c.changes) << 1 ^ u64::from(c.asks));
            add(two(c.stood_s, c.open_s));
            add(c.lets_in.map_or(0, |other| other.id.0.wrapping_add(1)));
            if c.blocked_s > 0.0 {
                add(u64::from(c.blocked_s.to_bits()));
            }
            if let Some(trip) = &c.trip {
                trip.hashed().for_each(&mut add);
            }
            if let Some(kerb) = &c.kerb {
                add(kerb.bits());
                add(u64::from(kerb.came_m.to_bits()));
            }
            if c.kerb_asked > 0 {
                add(c.kerb_asked << 32 | u64::from(c.kerb_waited_s.to_bits()));
            }
            if c.aside_m != 0.0 {
                add(u64::from(c.aside_m.to_bits()));
            }
        }
        self.congestion.hashed().for_each(&mut add);
        self.ways.hashed().for_each(&mut add);
        h
    }

    /// One fixed tick. Allocates nothing once its scratch has grown to the cars.
    pub fn step(&mut self, lanes: &LaneGraph) {
        self.tick += 1;
        self.lost.clear();
        if self.seen != lanes.revision() {
            self.seen = lanes.revision();
            self.curves.clear();
            self.curve_at.clear();
            let lost = &mut self.lost;
            self.cars.retain_mut(|c| {
                let kept = c.stands_on(lanes);
                if kept {
                    // The spots are worked out anew.
                    c.kerb = c.kerb.filter(|kerb| !kerb.is_coming());
                    c.link(lanes);
                } else {
                    lost.push(c.id);
                }
                kept
            });
        }
        self.plan_ways(lanes);
        self.note_pieces();
        self.note_needs();
        let changed = self.change_lanes(lanes);
        if self.pull(lanes) || changed {
            self.note_pieces();
        }
        self.let_in(lanes);
        self.note_users(lanes);
        self.decide_entries(lanes);
        let decel = lanes.settings().stop_decel_mps2;
        self.speeds.clear();
        for i in 0..self.cars.len() {
            let v = self.next_speed(lanes, i, decel);
            self.speeds.push(v);
        }
        // Before the cars move: a car that passes a cell edge counts its hops anew.
        for (car, e) in self.cars.iter_mut().zip(&self.entries) {
            car.held_at = e.held.and_then(|(hop, _)| car.leaves_at(hop));
        }
        for (car, v) in self.cars.iter_mut().zip(&self.speeds) {
            let moved = (car.speed_mps + v) * 0.5 * self.dt;
            car.gain_mps2 = (v - car.speed_mps) / self.dt;
            car.speed_mps = *v;
            if let Some(trip) = &mut car.trip {
                let is_there = match &car.kerb {
                    Some(kerb) if kerb.is_coming() => {
                        trip.is_coming_to_kerb();
                        false
                    }
                    Some(kerb) if kerb.is_on_kerb() => {
                        kerb.stays && trip.stands_at_kerb(kerb.step == Step::Stands, self.dt)
                    }
                    _ => trip.moves(moved, *v < STANDING_MPS, self.dt),
                };
                if is_there {
                    self.ended.push((car.id, TripEnd::There));
                }
                if trip.is_over() {
                    car.trip = None;
                    if let Some(kerb) = &mut car.kerb {
                        kerb.stays = false;
                    }
                }
            }
            car.advance(moved, self.tick, lanes);
            car.comes_to_stand();
        }
        for ((car, e), user) in self.cars.iter_mut().zip(&self.entries).zip(&self.in_way) {
            // Whoever waits at a red light too is nobody to sound a horn at.
            let is_blocked = user.is_some_and(|users| {
                car.speed_mps < STANDING_MPS
                    && users.nearest.gap_m <= car.driver.min_gap_m + CREEP_M
                    && !car.waits_for_green(lanes)
            });
            car.blocked_s = if is_blocked {
                car.blocked_s + self.dt
            } else {
                0.0
            };
            // Another way does not help one that has somebody before its line.
            let is_shut = match e.held {
                Some((0, Hold::Room)) => true,
                Some((0, Hold::Blocked)) => {
                    user.is_some_and(|users| users.first_to_stop.gap_m > car.to_piece_end_m())
                }
                _ => false,
            };
            let stands_for_way = matches!(e.held, Some((hop, Hold::Way))
                if car.speed_mps < STANDING_MPS
                    && !car.ahead[..hop].iter().flatten().any(Hop::is_junction));
            // One that goes first by its time keeps counting until it enters, or another that is
            // held would overtake it, and the two would take turns at creeping.
            if stands_for_way || has_waited_enough(car.gave_way_s) {
                car.gave_way_s += self.dt;
            }
            if car.speed_mps >= STANDING_MPS {
                car.waited_s = 0.0;
            } else if is_shut {
                car.waited_s += self.dt;
                if car.waited_s >= PATIENCE_S {
                    car.draw_again(lanes);
                }
            }
            if car.need.is_some() && car.speed_mps < STANDING_MPS {
                car.stood_s += self.dt;
            } else {
                car.stood_s = 0.0;
                car.asks = false;
            }
        }
        self.note_occupied();
        self.note_stats();
    }

    /// Notes how each trip stands. Now and then one car plans, the one that has waited longest of
    /// those whose line is so far off that they claim no way there yet. A long search goes on in each
    /// tick until it is done (POP-33), and no other car plans meanwhile.
    fn plan_ways(&mut self, lanes: &LaneGraph) {
        self.ended.clear();
        self.ended.reserve(self.cars.len());
        let mut next: Option<(u64, usize)> = None;
        for (i, c) in self.cars.iter_mut().enumerate() {
            let is_on_kerb = c.is_on_kerb();
            let Some(trip) = &mut c.trip else { continue };
            if is_on_kerb {
                trip.rests();
                continue;
            }
            trip.note(lanes, (!c.crossing).then_some((c.lane, c.s_m)), self.tick);
            if let Some(asked) = trip.asked()
                && next.is_none_or(|(first, _)| asked < first)
                && c.may_draw_anew()
            {
                next = Some((asked, i));
            }
        }
        let (i, at_once) = match self.ways.car() {
            Some(id) => {
                let Ok(i) = self.cars.binary_search_by_key(&id, |c| c.id) else {
                    self.ways.stop();
                    return;
                };
                (i, None)
            }
            None => {
                let next = next.filter(|_| self.tick.is_multiple_of(self.plan_every));
                let Some((_, i)) = next else { return };
                let c = &self.cars[i];
                let Some(trip) = &c.trip else { return };
                let from = (c.lane, c.s_m);
                (i, self.ways.begin(lanes, c.id, trip, from, self.tick))
            }
        };
        let c = &mut self.cars[i];
        let found = at_once.or_else(|| self.ways.go_on(lanes, c.trip.as_ref()));
        // By now its line may be too near for another way.
        let Some(found) = found.filter(|_| c.may_draw_anew()) else {
            if self.ways.car().is_none()
                && let Some(trip) = &mut c.trip
            {
                trip.asks_again(self.tick);
            }
            return;
        };
        if let Some(end) = c.trip.as_mut().and_then(|trip| trip.take(found)) {
            c.trip = None;
            self.ended.push((c.id, end));
        }
        c.ahead.fill(None);
        c.dead_end = false;
        c.draw(lanes);
    }

    /// Who is where: every car on every piece its body touches.
    fn note_pieces(&mut self) {
        self.pieces.clear();
        self.longest_m = 0.0;
        for (i, c) in self.cars.iter().enumerate() {
            self.longest_m = self.longest_m.max(c.length_m);
            let (id, car) = (c.id, i as u32);
            self.pieces
                .extend(c.touches().map(|(piece, front_m, _)| OnPiece {
                    piece,
                    front_m,
                    id,
                    car,
                }));
        }
        self.pieces.sort_unstable_by(|a, b| {
            a.piece
                .cmp(&b.piece)
                .then(a.front_m.total_cmp(&b.front_m))
                .then(a.id.cmp(&b.id))
        });
    }

    /// The one with the nearest back of those on `piece` from place `at` of the list on, other than
    /// car `i`. It need not be the one with the nearest front: a long car that goes round another
    /// has its front past that one and its back still behind it.
    fn nearest_back(&self, at: usize, piece: Piece, i: Option<usize>) -> Option<&OnPiece> {
        let mut nearest: Option<(f32, &OnPiece)> = None;
        for p in self.pieces[at..].iter().take_while(|p| p.piece == piece) {
            if nearest.is_some_and(|(back_m, _)| p.front_m - self.longest_m >= back_m) {
                break;
            }
            let back_m = p.front_m - self.cars[p.car as usize].length_m;
            if i != Some(p.car as usize) && nearest.is_none_or(|(least_m, _)| back_m < least_m) {
                nearest = Some((back_m, p));
            }
        }
        nearest.map(|(_, p)| p)
    }

    /// The car just ahead of car `i` on the piece its front is on.
    fn next_on(&self, i: usize) -> Option<&OnPiece> {
        let c = &self.cars[i];
        let piece = c.piece();
        let at = self.pieces.partition_point(|p| {
            let place = p.piece.cmp(&piece).then(p.front_m.total_cmp(&c.s_m));
            place.then(p.id.cmp(&c.id)).is_le()
        });
        self.nearest_back(at, piece, Some(i))
    }

    /// The hindmost car on a piece that begins `at` metres ahead of car `i`, other than itself,
    /// and how far ahead its front is.
    fn last_on(&self, piece: Piece, i: usize, at_m: f32) -> Option<(u32, f32)> {
        let at = self.pieces.partition_point(|p| p.piece < piece);
        self.nearest_back(at, piece, Some(i))
            .map(|p| (p.car, at_m + p.front_m))
    }

    /// The car on a street with the nearest back of those whose front is past `s_m` on `lane`,
    /// other than car `i`, and the road from there to its back. Nothing begins further away than
    /// `most_m`.
    fn ahead_on(
        &self,
        lanes: &LaneGraph,
        i: usize,
        lane: LaneId,
        s_m: f32,
        most_m: f32,
    ) -> Option<(&Car, f32)> {
        let id = self.cars[i].id;
        let (mut lane, mut from_m) = (lane, -s_m);
        let mut at = self.pieces.partition_point(|p| {
            let place = p.piece.cmp(&Piece::lane(lane));
            place
                .then(p.front_m.total_cmp(&s_m))
                .then(p.id.cmp(&id))
                .is_le()
        });
        for _ in 0..WAY {
            let piece = Piece::lane(lane);
            if let Some(p) = self.nearest_back(at, piece, Some(i)) {
                let car = &self.cars[p.car as usize];
                return Some((car, from_m + p.front_m - car.length_m));
            }
            from_m += lanes.lane(lane)?.length_m();
            if from_m > most_m {
                return None;
            }
            lane = next_piece(lanes, lane)?;
            at = self.pieces.partition_point(|p| p.piece < Piece::lane(lane));
        }
        None
    }

    /// The car and the road users ahead on a street, as [`Self::ahead_on`] looks.
    fn lead_on(
        &self,
        lanes: &LaneGraph,
        i: usize,
        lane: LaneId,
        s_m: f32,
        most_m: f32,
    ) -> Option<InWays> {
        let car = self.ahead_on(lanes, i, lane, s_m, most_m);
        let car = car.map(|(lead, gap_m)| {
            InWays::one(InWay {
                gap_m,
                mps: lead.speed_mps,
            })
        });
        InWays::join(
            car,
            self.user_on_street(lanes, &self.cars[i], lane, s_m, most_m),
        )
    }

    /// The road users on a car's way along a street from `s_m` on `lane` on.
    fn user_on_street(
        &self,
        lanes: &LaneGraph,
        c: &Car,
        lane: LaneId,
        s_m: f32,
        most_m: f32,
    ) -> Option<InWays> {
        if self.crowd.is_empty() {
            return None;
        }
        let half_m = strip_half_m(c.width_m);
        if !self.crowd.is_near(lanes.lane(lane)?.point_at(s_m), most_m) {
            return None;
        }
        let (mut id, mut s_m, mut at_m) = (Some(lane), s_m, 0.0);
        let mut found: Option<InWays> = None;
        for _ in 0..WAY {
            let Some(lane) = id.and_then(|id| lanes.lane(id)) else {
                break;
            };
            let on = self.crowd.on_lane(lane, s_m, half_m, most_m - at_m);
            found = InWays::join(found, on.map(|on| on.after(at_m)));
            at_m += lane.length_m() - s_m;
            if at_m > most_m || found.is_some_and(|f| f.end_by(at_m)) {
                break;
            }
            s_m = 0.0;
            id = id.and_then(|id| next_piece(lanes, id));
        }
        found
    }

    /// The road users on the way a car has drawn.
    fn users_on_own(lanes: &LaneGraph, crowd: &Crowd, c: &Car, most_m: f32) -> Option<InWays> {
        if crowd.is_empty() {
            return None;
        }
        let half_m = strip_half_m(c.width_m);
        let mut found = lanes
            .lane(c.lane)
            .filter(|_| !c.crossing)
            .and_then(|lane| crowd.on_lane(lane, c.s_m, half_m, most_m));
        let mut at_m = if c.crossing { 0.0 } else { c.to_piece_end_m() };
        for (n, h) in c.ahead.iter().flatten().enumerate() {
            if at_m > most_m || found.is_some_and(|f| f.end_by(at_m)) {
                break;
            }
            let s_m = if n == 0 && c.crossing { c.s_m } else { 0.0 };
            if h.connector.length_m > 0.0 {
                let on = crowd.on_connector(lanes, &h.connector, s_m, half_m);
                found = InWays::join(found, on.map(|on| on.after(at_m)));
                at_m += h.connector.length_m - s_m;
            }
            let Some(lane) = lanes.lane(h.connector.to) else {
                break;
            };
            let on = crowd.on_lane(lane, 0.0, half_m, most_m - at_m);
            found = InWays::join(found, on.map(|on| on.after(at_m)));
            at_m += h.lane_length_m;
        }
        found
    }

    /// Those on the lane a car is leaving, while it still follows others there.
    fn users_on_old(&self, lanes: &LaneGraph, c: &Car) -> Option<InWays> {
        let b = c.old_lane()?;
        let most_m = c.looks_on_old_m(c.looks_for_users_m());
        self.user_on_street(lanes, c, b.lane, c.beside_m(&b), most_m)
            .and_then(|users| users.within(most_m))
    }

    /// Whether every road user behind a car, and on its lane, can stay there. One beside it can not,
    /// but one that stands beside a car that begins to pull in is none of those it swings over.
    fn nobody_comes_behind(&self, lanes: &LaneGraph, c: &Car) -> bool {
        if self.crowd.is_empty() {
            return true;
        }
        let Some(lane) = lanes.lane(c.lane) else {
            return true;
        };
        let (front, forward) = (lane.point_at(c.s_m), lane.direction_at(c.s_m));
        let half_m = strip_half_m(c.width_m);
        let mut behind = self.crowd.behind(front, forward, c.length_m, half_m);
        let pulls_in = c.kerb.is_some_and(|kerb| kerb.step == Step::In);
        behind.all(|user| {
            pulls_in && user.mps < STANDING_MPS
                || user.gap_m >= c.driver.min_gap_m
                    && stopping_m(user.mps) <= user.gap_m + stopping_m(c.speed_mps)
        })
    }

    /// Who is in the way of each car.
    fn note_users(&mut self, lanes: &LaneGraph) {
        self.in_way.clear();
        if self.crowd.is_empty() {
            self.in_way.resize(self.cars.len(), None);
            return;
        }
        let mut in_way = std::mem::take(&mut self.in_way);
        let mut near = std::mem::take(&mut self.near);
        in_way.extend(self.cars.iter().map(|c| {
            if c.stands_at_kerb() {
                return None;
            }
            let most_m = c.looks_for_users_m();
            self.crowd.gather(c.front(lanes)?, most_m, &mut near);
            let own = Self::users_on_own(lanes, &near, c, most_m);
            InWays::join(own, self.users_on_old(lanes, c))
        }));
        (self.in_way, self.near) = (in_way, near);
    }

    /// The car whose front is the first behind `s_m` on this piece of lane, other than car `i`,
    /// and the road from its front.
    fn behind_on(&self, i: usize, lane: LaneId, s_m: f32) -> Option<(&Car, f32)> {
        let (id, piece) = (self.cars[i].id, Piece::lane(lane));
        let at = self.pieces.partition_point(|p| {
            let place = p.piece.cmp(&piece).then(p.front_m.total_cmp(&s_m));
            place.then(p.id.cmp(&id)).is_lt()
        });
        let mut on = self.pieces[..at].iter().rev();
        let p = on.find(|p| p.car as usize != i)?;
        (p.piece == piece).then(|| (&self.cars[p.car as usize], s_m - p.front_m))
    }

    /// Where the cars in lanes that lead nowhere stop, and which of them will not get out any
    /// more. Those count as the end of the lane for the ones behind them, which would wait there
    /// for good.
    fn note_needs(&mut self) {
        self.needy.clear();
        self.needy.reserve(self.cars.len());
        for (i, c) in self.cars.iter_mut().enumerate() {
            c.stays = false;
            c.stop_short_m = f32::INFINITY;
            if c.need.is_some() && !c.crossing && !c.is_pulling() {
                let ahead = c.ahead.iter().flatten();
                self.needy.push(Needy {
                    last: ahead.clone().last().map_or(c.lane, |h| h.connector.to),
                    end_m: c.to_piece_end_m() + ahead.map(|h| h.lane_length_m).sum::<f32>(),
                    id: c.id,
                    car: i as u32,
                });
            }
        }
        self.needy.sort_unstable_by(|a, b| {
            let ends = a.last.cmp(&b.last).then(a.end_m.total_cmp(&b.end_m));
            ends.then(a.id.cmp(&b.id))
        });
        // The road at the end of this lane that others keep.
        let (mut last, mut kept_m) = (None, 0.0);
        for n in &self.needy {
            if last != Some(n.last) {
                (last, kept_m) = (Some(n.last), 0.0);
            }
            let c = &mut self.cars[n.car as usize];
            let count = c.need.map_or(1, |(_, count)| count);
            let left_m = n.end_m - kept_m - changes_m(count, c.length_m);
            c.stays = c.open_s >= GIVEN_UP_S || left_m < stopping_m(c.speed_mps);
            if c.stays {
                kept_m += c.keeps_m();
            } else {
                // One on its way over must get to where its next change begins, or a driver who keeps
                // little distance would stand between the lanes for good.
                let spare_m = if c.change.is_some() { 0.0 } else { SPARE_M };
                c.stop_short_m = left_m - spare_m;
            }
        }
    }

    /// Lets the cars that look in this tick begin to change lanes, first those that need to. The
    /// next one finds the one before it on both lanes. True if anyone began.
    fn change_lanes(&mut self, lanes: &LaneGraph) -> bool {
        let mut began = false;
        for needed in [true, false] {
            for i in 0..self.cars.len() {
                let c = &self.cars[i];
                let looks = self
                    .tick
                    .wrapping_add(c.id.0)
                    .is_multiple_of(self.look_every);
                if !looks || c.crossing || c.change.is_some() || c.kerb.is_some() {
                    continue;
                }
                let new = match (c.need.is_some(), needed) {
                    (true, true) => self.needed_change(lanes, i),
                    (false, false) => self.paying_change(lanes, i),
                    (false, true) => self
                        .turning_change(lanes, i)
                        .or_else(|| self.kerb_change(lanes, i)),
                    (true, false) => None,
                };
                if let Some(new) = new {
                    self.cars[i] = new;
                    began = true;
                }
            }
        }
        began
    }

    /// The car as it is when it begins to leave a lane that leads nowhere, if it may. If it may
    /// not and has stood long enough, it asks.
    fn needed_change(&mut self, lanes: &LaneGraph, i: usize) -> Option<Car> {
        let c = &self.cars[i];
        let (side, count) = c.need?;
        let to = if c.stays || c.trip.as_ref().is_some_and(Trip::stops_first) {
            None
        } else {
            c.move_to(lanes, side)
        };
        let to = to.filter(|to| {
            self.has_way_out(lanes, i, to) && self.leaves_the_next(lanes, i, to, count - 1)
        });
        let Some(to) = to else {
            self.cars[i].asks = false;
            return None;
        };
        let new = c.begun(lanes, &to, self.tick)?;
        if self.gap_beside(lanes, i, &to, NEEDED_MPS2)
            && self.may_begin(lanes, i, &new, NEEDED_MPS2)
        {
            return Some(new);
        }
        // Whoever lets it in stands where those in the junction behind were promised room.
        if !c.asks && c.stood_s >= ASKS_AFTER_S {
            self.cars[i].asks = self.leaves_promised_room(lanes, i, &new);
        }
        None
    }

    /// The car as it is when it begins to change into the lane that its next turn needs, or a
    /// nearer one, if it may. If it may not it drives on: it never waits for a turn. One that has
    /// no lane left for it gives the turn up.
    fn turning_change(&mut self, lanes: &LaneGraph, i: usize) -> Option<Car> {
        let c = &self.cars[i];
        let exit = c.trip.as_ref()?.next()?;
        let (side, count) = match leads_from(lanes, c.lane, c.s_m, exit) {
            Leads::Over(side, count) => (side, count),
            Leads::Nowhere => {
                if let Some(trip) = &mut self.cars[i].trip {
                    trip.give_up_the_way();
                }
                return None;
            }
            Leads::Here | Leads::NotYet => return None,
        };
        self.wished_change(lanes, i, (side, count), None)
    }

    /// The car as it is when it begins to change towards the lane beside the kerb, if it is to stop in
    /// this street and may. It never waits for that either.
    fn kerb_change(&self, lanes: &LaneGraph, i: usize) -> Option<Car> {
        let c = &self.cars[i];
        if self.kerbs.is_empty() {
            return None;
        }
        let goal_m = c
            .to_stop_m()
            .filter(|goal_m| *goal_m <= kerb::LOOKS_FOR_LANE_M)?;
        match self.kerb_from(lanes, c.lane, c.s_m, goal_m) {
            Leads::Over(side, count) => self.wished_change(lanes, i, (side, count), Some(goal_m)),
            _ => None,
        }
    }

    /// The first of `count` changes to one side, if it may begin and leaves road for the others
    /// before the line or `most_m` ahead.
    fn wished_change(
        &self,
        lanes: &LaneGraph,
        i: usize,
        (side, count): (Side, u8),
        most_m: Option<f32>,
    ) -> Option<Car> {
        let c = &self.cars[i];
        let to = c.move_to(lanes, side)?;
        let more_m = if count > 1 {
            c.length_m + changes_m(count - 1, c.length_m)
        } else {
            0.0
        };
        let line_m = to_line_m(lanes, to.lane, to.s_m)?;
        let left_m = most_m.map_or(line_m, |most_m| most_m.min(line_m));
        if to.change_m + more_m + SPARE_M > left_m
            || !self.has_way_out(lanes, i, &to)
            || self.is_blocked(lanes, i, to.lane, to.s_m)
        {
            return None;
        }
        let new = c.begun(lanes, &to, self.tick)?;
        // It must be over even if the one ahead there stands for good: half way it would hold up both
        // lanes for its turn.
        let comes_over = |leads: InWays| {
            leads.first_to_stop.stops_m() >= to.change_m + c.driver.min_gap_m + CREEP_M
        };
        let ahead = self.lead_on(lanes, i, to.lane, to.s_m, left_m);
        let may = ahead.is_none_or(comes_over)
            && self.gap_beside(lanes, i, &to, NEEDED_MPS2)
            && self.may_begin(lanes, i, &new, NEEDED_MPS2);
        may.then_some(new)
    }

    /// Whether somebody stands before the line at the end of a lane who may stand there for good: a
    /// road user, or a car where its trip ended. Nobody keeps to such a lane for a turn.
    fn is_blocked(&self, lanes: &LaneGraph, i: usize, lane: LaneId, s_m: f32) -> bool {
        let left_m = to_line_m(lanes, lane, s_m);
        left_m.is_some_and(|left_m| self.blocked_in_m(lanes, i, lane, s_m, left_m).is_some())
    }

    /// The road to the first of those, of what there is about `most_m` ahead.
    fn blocked_in_m(
        &self,
        lanes: &LaneGraph,
        i: usize,
        lane: LaneId,
        s_m: f32,
        most_m: f32,
    ) -> Option<f32> {
        let user = self.user_on_street(lanes, &self.cars[i], lane, s_m, most_m);
        let user = user
            .map(|users| users.first_to_stop)
            .filter(|user| user.mps < STANDING_MPS)
            .map(|user| user.gap_m);
        let car = self
            .ahead_on(lanes, i, lane, s_m, most_m)
            .filter(|(car, _)| car.trip.as_ref().is_some_and(Trip::stands))
            .map(|(_, gap_m)| gap_m);
        match (user, car) {
            (Some(user), Some(car)) => Some(user.min(car)),
            (user, car) => user.or(car),
        }
    }

    /// Whether a car that needs `more` changes after this one can stop where the next one begins
    /// once this one is over. One that is too fast slows down for its place first, and then the
    /// change is shorter.
    fn leaves_the_next(&self, lanes: &LaneGraph, i: usize, to: &Move, more: u8) -> bool {
        let Some(end_m) = ends_after_m(lanes, to.lane).filter(|_| more > 0) else {
            return true;
        };
        let c = &self.cars[i];
        let last = last_piece(lanes, to.lane);
        let stays = |n: &&Needy| Some(n.last) == last && self.cars[n.car as usize].stays;
        let kept = self.needy.iter().filter(stays);
        let kept_m = kept.map(|n| self.cars[n.car as usize].keeps_m());
        let next_m = changes_m(more, c.length_m) + kept_m.sum::<f32>();
        to.s_m + to.change_m + c.keeps_m() + next_m <= end_m
    }

    /// The car as it is when it begins to change into a lane that is quicker, if it may.
    fn paying_change(&self, lanes: &LaneGraph, i: usize) -> Option<Car> {
        let c = &self.cars[i];
        let since = self.tick.saturating_sub(c.changed) as f32 * self.dt;
        if c.changes > 0 && since < PAUSE_S {
            return None;
        }
        let trip = c.trip.as_ref();
        let is_blocked = trip.is_some() && self.is_blocked(lanes, i, c.lane, c.s_m);
        let change_m = change_m(c.length_m, c.speed_mps) + c.length_m;
        if trip.is_some_and(|trip| trip.keeps_lane(change_m, is_blocked)) {
            return None;
        }
        // Nor is any worth a place at the kerb.
        let may_stop = c
            .to_stop_m()
            .filter(|goal_m| !self.kerbs.is_empty() && *goal_m <= kerb::LOOKS_FOR_LANE_M);
        if !is_blocked
            && may_stop
                .is_some_and(|goal_m| self.kerb_from(lanes, c.lane, c.s_m, goal_m) == Leads::Here)
        {
            return None;
        }
        // Near the line no gain is worth its turn, unless the turn cannot be had here.
        let next = trip.and_then(Trip::next).filter(|_| !is_blocked);
        let turn = next.and_then(|exit| {
            let own = leads_from(lanes, c.lane, c.s_m, exit);
            (own != Leads::NotYet).then_some((exit, own.changes()))
        });
        let mut best: Option<(f32, Move)> = None;
        for side in [Side::Left, Side::Right] {
            let Some(to) = c.move_to(lanes, side) else {
                continue;
            };
            // Where every lane ends, none is worse than another.
            if needs(lanes, to.lane).is_some() {
                continue;
            }
            if turn.is_some_and(|(exit, own)| leads(lanes, to.lane, exit).changes() > own) {
                continue;
            }
            let Some(gain) = self.gain(lanes, i, &to) else {
                continue;
            };
            if gain > c.driver.change_threshold_m_s2 && best.is_none_or(|(most, _)| gain > most) {
                best = Some((gain, to));
            }
        }
        let (_, to) = best?;
        let new = c.begun(lanes, &to, self.tick)?;
        self.may_begin(lanes, i, &new, PAYS_MPS2).then_some(new)
    }

    /// Whether a car can swing out behind the one ahead on its own lane.
    fn has_way_out(&self, lanes: &LaneGraph, i: usize, to: &Move) -> bool {
        let c = &self.cars[i];
        let needs_m = c.way_out_m(to.change_m);
        self.lead_on(lanes, i, c.lane, c.s_m, needs_m)
            .is_none_or(|leads| leads.first_to_stop.stops_m() >= needs_m)
    }

    /// Whether the nearest cars on the lane it goes to leave a gap for a car.
    fn gap_beside(&self, lanes: &LaneGraph, i: usize, to: &Move, brakes_mps2: f32) -> bool {
        let c = &self.cars[i];
        let ahead = self.lead_on(lanes, i, to.lane, to.s_m, c.look_m());
        ahead.is_none_or(|leads| c.clears(leads))
            && self
                .behind_on(i, to.lane, to.s_m)
                .is_none_or(|(b, front_m)| {
                    let gap = front_m - c.length_m;
                    b.clear(gap, c.speed_mps)
                        && b.follow_mps2(gap, c.speed_mps, CAR_COMFORT_MPS2) >= -brakes_mps2
                })
    }

    /// What a change would bring (MOBIL), from the list of the tick's beginning. None where the
    /// cars near it do not leave the room.
    fn gain(&self, lanes: &LaneGraph, i: usize, to: &Move) -> Option<f32> {
        let c = &self.cars[i];
        let look = c.look_m().max(c.way_out_m(to.change_m));
        let old = self.lead_on(lanes, i, c.lane, c.s_m, look);
        let new = self.lead_on(lanes, i, to.lane, to.s_m, look);
        let limit_mps = lanes.lane(to.lane)?.speed_limit_mps();
        let follows = |c: &Car, mps: f32, leads: Option<InWays>| {
            let free = c.free_at(mps);
            leads.map_or(free, |leads| {
                free.min(c.follow_all_mps2(leads) - c.free_mps2() + free)
            })
        };
        let own = [
            follows(c, c.lane_mps, old),
            follows(c, c.wants_on(limit_mps), new),
        ];
        // No driver gives more than this for the others' sake.
        if own[1] <= own[0] && c.driver.politeness == 0.0 {
            return None;
        }
        let ends_m = to.change_m + c.driver.min_gap_m;
        let has_room = |leads: Option<InWays>, needs_m: f32| {
            leads.is_none_or(|leads| leads.first_to_stop.stops_m() >= needs_m)
        };
        if !has_room(old, c.way_out_m(to.change_m))
            || !has_room(new, ends_m)
            || !self.gap_beside(lanes, i, to, PAYS_MPS2)
        {
            return None;
        }
        // The one behind goes from this car to the one ahead of it, or the other way round.
        let behind = |b: Option<(&Car, f32)>, lead: Option<InWays>| {
            b.map_or([0.0; 2], |(b, front_m)| {
                let this = InWays::one(InWay {
                    gap_m: front_m - c.length_m,
                    mps: c.speed_mps,
                });
                let me = follows(b, b.wants_mps(), Some(this));
                let on = follows(b, b.wants_mps(), lead.map(|lead| lead.after(front_m)));
                [on, me]
            })
        };
        let gives_way = behind(self.behind_on(i, to.lane, to.s_m), new);
        let [without, with] = behind(self.behind_on(i, c.lane, c.s_m), old);
        Some(gain(own, [gives_way, [with, without]], c.driver.politeness))
    }

    /// Whether car `i` may begin to change lanes and become `new`, asking every car where it is
    /// now: those that began in this tick are on both their lanes already. From here on the rules
    /// of a single lane keep the cars apart.
    fn may_begin(&self, lanes: &LaneGraph, i: usize, new: &Car, brakes_mps2: f32) -> bool {
        let Some(change) = new.change else {
            return false;
        };
        let pays = brakes_mps2 < NEEDED_MPS2;
        let others = self.cars.iter().enumerate().filter(|(k, _)| *k != i);
        // One that pays must be over even if the one ahead stops now.
        let follows = |gap: f32, mps: f32| {
            let ends_m = change.length_m + new.driver.min_gap_m;
            new.clear(gap, mps) && (!pays || gap + stopping_m(mps) >= ends_m)
        };
        let swings_out =
            |gap: f32, mps: f32| gap + stopping_m(mps) >= new.way_out_m(change.length_m);
        let clear = others.map(|(_, c)| c).all(|c| {
            let ahead = |gap: f32| follows(gap, c.speed_mps);
            // Nor does one go round a car that is on its way to or from the kerb: its tail would be in
            // that one's way for as long as it has to stand beside it.
            let goes_round_m = if c.is_pulling() {
                change.length_m + new.length_m
            } else {
                0.0
            };
            let swings = |gap: f32| swings_out(gap, c.speed_mps) && gap >= goes_round_m;
            let behind = |gap: f32| {
                let brakes = c.follow_mps2(gap, new.speed_mps, CAR_COMFORT_MPS2);
                c.clear(gap, new.speed_mps) && brakes >= -brakes_mps2 && gap >= c.keeps_its_way_m()
            };
            new.gap_on_own(c, true).is_none_or(ahead)
                && new.gap_on_old(lanes, c, true).is_none_or(swings)
                && c.gap_on_own(new, false).is_none_or(behind)
                && c.gap_on_old(lanes, new, false).is_none_or(behind)
        });
        let (own, old) = (
            Self::users_on_own(lanes, &self.crowd, new, new.looks_for_users_m()),
            self.users_on_old(lanes, new),
        );
        clear
            && own.is_none_or(|users| users.both().iter().all(|u| follows(u.gap_m, u.mps)))
            && old.is_none_or(|users| {
                let last = users.first_to_stop;
                swings_out(last.gap_m, last.mps)
            })
            && self.nobody_comes_behind(lanes, new)
            && self.leaves_promised_room(lanes, i, new)
    }

    /// Lets the cars at the kerb go on: those on their way there begin to swing in or give their place
    /// up, and those whose time is up look for a gap. True if anyone began.
    fn pull(&mut self, lanes: &LaneGraph) -> bool {
        let mut began = false;
        for i in 0..self.cars.len() {
            let c = &self.cars[i];
            let Some(mut kerb) = c.kerb else { continue };
            match kerb.step {
                Step::Coming { .. } => {
                    let Some(left_m) = c.to_begin_m(lanes, &kerb.place) else {
                        self.cars[i].kerb = None;
                        continue;
                    };
                    let turn = self.tick.wrapping_add(c.id.0);
                    if turn.is_multiple_of(self.look_every)
                        && self
                            .blocked_in_m(lanes, i, c.lane, c.s_m, left_m)
                            .is_some_and(|m| m < left_m)
                    {
                        // Somebody stands before it who may stand there for good.
                        self.cars[i].kerb = None;
                        continue;
                    }
                    if left_m > kerb::LOOKS_M {
                        continue;
                    }
                    let new = c.pulls_in(lanes, &kerb, left_m, self.tick);
                    let new = new.filter(|new| self.may_pull_in(lanes, i, new, left_m));
                    let may = new.is_some();
                    if (-kerb::BEGINS_WITHIN_M..=0.0).contains(&left_m)
                        && let Some(new) = new
                    {
                        self.cars[i] = new;
                        began = true;
                        continue;
                    }
                    kerb.step = Step::Coming { may };
                    let c = &mut self.cars[i];
                    if !may {
                        c.kerb_waited_s += self.dt;
                    }
                    let is_past = left_m < -kerb::BEGINS_WITHIN_M;
                    let gives_up = is_past || !may && c.kerb_waited_s >= kerb::WAITS_S;
                    c.kerb = (!gives_up).then_some(kerb);
                }
                Step::Stands if !kerb.stays => {
                    let turn = self.tick.wrapping_add(c.id.0);
                    if turn.is_multiple_of(self.look_every)
                        && let Some(new) = c.pulls_out(lanes, &kerb, self.tick)
                        && self.may_pull_out(lanes, i, &new)
                    {
                        self.cars[i] = new;
                        began = true;
                    }
                }
                _ => {}
            }
        }
        began
    }

    /// Whether car `i` would be over if it began to swing in `left_m` further on and everybody ahead
    /// stopped now.
    fn may_pull_in(&self, lanes: &LaneGraph, i: usize, new: &Car, left_m: f32) -> bool {
        let Some(kerb) = &new.kerb else { return false };
        let left_m = left_m.max(0.0);
        // The one ahead in its lane, until it is past that, and anybody in its place.
        let out_m = left_m + new.way_out_m(kerb::CURVE_M);
        let in_m = kerb.place.stands_m - new.s_m;
        let others = self.cars.iter().enumerate().filter(|(k, _)| *k != i);
        let clear = others.map(|(_, c)| c).all(|c| {
            new.gap_on_own(c, true)
                .is_none_or(|gap| gap >= in_m + new.driver.min_gap_m)
                && new
                    .gap_on_old(lanes, c, true)
                    .is_none_or(|gap| gap + hard_stop_m(c.speed_mps) >= out_m)
                && !c.goes_round(lanes, new)
        });
        // Nor may anybody stand where it is to swing out again.
        let spots_m = in_m + kerb::STANDS_BEFORE_M;
        let own = Self::users_on_own(lanes, &self.crowd, new, spots_m);
        let old = self.users_on_old(lanes, new);
        clear
            && own.is_none_or(|users| users.nearest.gap_m >= spots_m)
            && old.is_none_or(|users| users.nearest.gap_m >= out_m)
            && self.nobody_comes_behind(lanes, new)
    }

    /// Whether car `i`, or one that is not in yet, would be over if it began to swing out now and everybody ahead stopped, those
    /// behind it can stay there without braking much, and nobody loses road that it was promised.
    fn may_pull_out(&self, lanes: &LaneGraph, i: usize, new: &Car) -> bool {
        let needs_m = new.keeps_its_way_m();
        let sweeps_m = sweeps_m(new.length_m);
        let others = self.cars.iter().enumerate().filter(|(k, _)| *k != i);
        let clear = others.map(|(_, c)| c).all(|c| {
            let behind = |gap: f32| {
                let brakes = c.follow_mps2(gap, new.speed_mps, CAR_COMFORT_MPS2);
                c.clear(gap, new.speed_mps) && brakes >= -PAYS_MPS2 && gap >= c.keeps_its_way_m()
            };
            new.gap_on_own(c, true)
                .is_none_or(|gap| gap + hard_stop_m(c.speed_mps) >= needs_m)
                && new
                    .gap_on_old(lanes, c, true)
                    .is_none_or(|gap| gap >= sweeps_m)
                && c.gap_on_own(new, false).is_none_or(behind)
                && c.gap_on_old(lanes, new, false).is_none_or(behind)
                && !c.goes_round(lanes, new)
        });
        let own = Self::users_on_own(lanes, &self.crowd, new, new.looks_for_users_m());
        clear
            && own.is_none_or(|users| users.nearest.gap_m >= needs_m)
            && self.users_on_old(lanes, new).is_none()
            && self.nobody_comes_behind(lanes, new)
            && self.leaves_promised_room(lanes, i, new)
    }

    /// Whether everybody behind `new` on its lane still has the road it needs. Cars were let
    /// into the junction there because the lane had room for them; one that takes it would leave
    /// them standing inside.
    fn leaves_promised_room(&self, lanes: &LaneGraph, i: usize, new: &Car) -> bool {
        let (mut needs_m, mut room_m) = (0.0, f32::INFINITY);
        for (k, c) in self.cars.iter().enumerate() {
            if k == i {
                continue;
            }
            let old = || c.gap_on_old(lanes, new, false);
            let Some(gap) = c.gap_on_own(new, false).or_else(old) else {
                continue;
            };
            let Some(from_street_m) = c.street_m(gap) else {
                continue;
            };
            needs_m += c.needs_m();
            if let Some(m) = from_street_m {
                room_m = room_m.min(gap + m);
            }
        }
        needs_m <= room_m + stopping_m(new.speed_mps)
    }

    /// Who stays behind a car that waits to be let in. Those beside it drive on.
    fn let_in(&mut self, lanes: &LaneGraph) {
        self.askers.clear();
        self.askers.reserve(self.cars.len());
        for (i, c) in self.cars.iter().enumerate() {
            let side = c.need.filter(|_| c.asks && !c.stays);
            if let Some((side, _)) = side
                && let Some((lane, back_m)) = c.back_beside(lanes, side)
            {
                self.askers.push(Asker {
                    piece: Piece::lane(lane),
                    back_m,
                    id: c.id,
                    car: i as u32,
                });
            }
        }
        self.askers.sort_unstable_by(|a, b| {
            let place = a.piece.cmp(&b.piece).then(a.back_m.total_cmp(&b.back_m));
            place.then(a.id.cmp(&b.id))
        });
        for i in 0..self.cars.len() {
            self.cars[i].lets_in = if self.askers.is_empty() {
                None
            } else {
                self.asked(lanes, i)
            };
        }
        // One that could go and does not is waited for only so long.
        for k in 0..self.askers.len() {
            let a = self.askers[k];
            let i = a.car as usize;
            let is_let_in = |c: &Car| c.lets_in.is_some_and(|other| other.id == a.id);
            let c = &self.cars[i];
            let Some(to) = c.need.and_then(|(side, _)| c.move_to(lanes, side)) else {
                continue;
            };
            let look = c.look_m();
            let ahead = self.lead_on(lanes, i, to.lane, to.s_m, look);
            let beside = self.behind_on(i, to.lane, to.s_m);
            // Nor for a road user beside it, or it would be given up for whoever waits there.
            let is_free = || {
                self.crowd.is_empty()
                    || c.begun(lanes, &to, self.tick)
                        .is_none_or(|new| self.nobody_comes_behind(lanes, &new))
            };
            if ahead.is_none_or(|leads| c.clears(leads))
                && beside.is_none_or(|(_, front_m)| front_m >= c.length_m)
                && is_free()
                && self.cars.iter().any(is_let_in)
            {
                self.cars[i].open_s += self.dt;
            }
        }
    }

    /// The car that asks car `i` to let it in, if it does: the first one ahead on its lane before
    /// the next line, with nobody between them, that it can stay behind.
    fn asked(&self, lanes: &LaneGraph, i: usize) -> Option<LetsIn> {
        let c = &self.cars[i];
        if c.change.is_some() || c.asks {
            return None;
        }
        let (mut lane, mut s_m, mut at_m) = match &c.ahead[0] {
            Some(hop) if c.crossing => (hop.connector.to, 0.0, c.to_piece_end_m()),
            _ => (c.lane, c.s_m, 0.0),
        };
        for _ in 0..WAY {
            let piece = Piece::lane(lane);
            let after = |p: Piece, m: f32| p.cmp(&piece).then(m.total_cmp(&s_m));
            let at = self
                .askers
                .partition_point(|a| after(a.piece, a.back_m).is_lt());
            let asker = self.askers.get(at).filter(|a| a.piece == piece);
            let from = self
                .pieces
                .partition_point(|p| after(p.piece, p.front_m).then(p.id.cmp(&c.id)).is_le());
            let mut on = self.pieces[from..].iter().take_while(|p| p.piece == piece);
            // The next front will do: whom it lets in it still follows by the nearest back.
            let lead = on.find(|p| p.car as usize != i);
            if let Some(a) = asker
                && lead.is_none_or(|p| p.front_m > a.back_m)
            {
                // It stands with a little to spare: the gap would never open for one that creeps
                // up to its last standing distance.
                let gap_m = at_m + a.back_m - s_m - CREEP_M;
                let lets = c.lets_in.is_some_and(|other| other.id == a.id);
                let (brakes_mps2, spare_m) = if lets {
                    (NEEDED_MPS2, CREEP_M)
                } else {
                    (LETS_IN_MPS2, 0.0)
                };
                let left_m = gap_m - c.driver.min_gap_m + spare_m;
                let stops = c.speed_mps * c.speed_mps <= 2.0 * brakes_mps2 * left_m;
                // Standing there it must be out of the junction behind.
                let is_out = left_m >= c.to_be_out_m();
                return (stops && is_out).then_some(LetsIn {
                    id: a.id,
                    car: a.car,
                    gap_m,
                });
            }
            if lead.is_some() {
                return None;
            }
            at_m += lanes.lane(lane)?.length_m() - s_m;
            s_m = 0.0;
            lane = next_piece(lanes, lane)?;
        }
        None
    }

    /// Who may enter each junction ahead, and who follows whom into a lane from beside.
    fn decide_entries(&mut self, lanes: &LaneGraph) {
        self.entries.clear();
        self.entries.resize(
            self.cars.len(),
            Entry {
                held: None,
                beside_mps2: f32::INFINITY,
                stop_m: f32::INFINITY,
            },
        );
        // Both are as new from the last tick, but for their size: a town has many more lanes than
        // cars near it.
        self.promised.resize(lanes.slot_count(), 0.0);
        self.lines.resize(lanes.slot_count(), Line::default());
        self.list_joining(lanes);
        self.order_joining();

        let joining = std::mem::take(&mut self.joining);
        for j in joining.iter().filter(|j| j.is_in) {
            self.keep_clear(lanes, j);
        }
        for j in &joining {
            let i = j.car as usize;
            // Past a line it stops at, a car takes nobody's place.
            if j.is_in || self.entries[i].held.is_some() {
                continue;
            }
            let c = &self.cars[i];
            let line = &mut self.lines[j.from.slot() as usize];
            let first = !std::mem::replace(&mut line.began, true);
            let behind = line.held || c.lets_in.is_some();
            // A car that changes lanes counts at the line of its old one too. One behind it there
            // would claim its way through the junction and then stand behind it.
            if let Some(also) = j.also {
                self.lines[also.slot() as usize].began = true;
            }
            let lit = matches!(j.state, SignalState::Amber | SignalState::Red);
            // The first at the line, if it has given way through the green, still goes at amber.
            let late = first && c.gave_way_s > 0.0 && j.state == SignalState::Amber;
            let promised_m = self.promised[j.lane.slot() as usize];
            let needs_m = c.needs_m();
            let stops_inside =
                |users: InWays| users.first_to_stop.stops_m() < j.to_join_m + needs_m;
            // One that stops in this street, before the line, leaves the junction to others.
            let hop = j.hop as usize;
            let stops_before = c.trip.as_ref().is_some_and(|trip| {
                trip.stops_before(c.ahead[..hop].iter().flatten().filter_map(|h| h.exit))
            });
            let hold = if stops_before {
                Some(Hold::Behind)
            } else if lit && !late {
                Some(Hold::Signal)
            } else if self.in_way[i].is_some_and(stops_inside) {
                Some(Hold::Blocked)
            } else if !self.fits(lanes, c, j.lane, promised_m) {
                Some(Hold::Room)
            } else if behind {
                Some(Hold::Behind)
            } else if j.near && self.gives_way(lanes, j) {
                Some(Hold::Way)
            } else {
                None
            };
            let c = &self.cars[i];
            let Some(hop) = c.ahead[j.hop as usize] else {
                continue;
            };
            let mut comes_s = None;
            if let Some(hold) = hold {
                self.entries[i].held = Some((j.hop as usize, hold));
                for line in [Some(j.from), j.also].into_iter().flatten() {
                    self.lines[line.slot() as usize].held = true;
                }
                // One that has waited long enough keeps its way free of cars that could still
                // stop, or a line without a gap would shut it out for ever.
                if hold != Hold::Way || !has_waited_enough(c.gave_way_s) {
                    continue;
                }
            } else {
                if !j.near {
                    let accel = c.driver.max_accel_m_s2;
                    comes_s = Some(takes_s(j.to_line_m, c.speed_mps, accel, c.lane_mps).0);
                }
                self.promised[j.lane.slot() as usize] += needs_m;
            }
            let claim = Claim {
                comes_s,
                ..Claim::of(c, j.signal, &hop.connector)
            };
            self.claim(lanes, j.from, &hop.connector, claim);
        }
        for j in &joining {
            self.promised[j.lane.slot() as usize] = 0.0;
            for line in [Some(j.from), j.also].into_iter().flatten() {
                self.lines[line.slot() as usize] = Line::default();
            }
        }
        self.joining = joining;

        // Of two cars let into one lane, the one further from the join follows the nearer one.
        let entries = &self.entries;
        self.joining.retain(|j| {
            entries[j.car as usize]
                .held
                .is_none_or(|(hop, _)| (j.hop as usize) < hop)
        });
        self.joining.sort_unstable_by(|a, b| {
            a.lane
                .cmp(&b.lane)
                .then(a.to_join_m.total_cmp(&b.to_join_m))
                .then(a.id.cmp(&b.id))
        });
        for (at, behind) in self.joining.iter().enumerate() {
            // One that waits inside for a car of another arm is not in that car's way, and would
            // wait for ever if it were followed.
            let before = self.joining[..at].iter().rev();
            let front = before
                .take_while(|front| front.lane == behind.lane)
                .find(|front| {
                    front.signal.arm == behind.signal.arm
                        || self.entries[front.car as usize].stop_m == f32::INFINITY
                });
            // A way that comes round to a lane again has the car in the list twice.
            let Some(front) = front.filter(|front| front.car != behind.car) else {
                continue;
            };
            let lead = &self.cars[front.car as usize];
            let c = &self.cars[behind.car as usize];
            let gap = behind.to_join_m - front.to_join_m - lead.length_m;
            let mut a = c.follow_mps2(gap, lead.speed_mps, CAR_COMFORT_MPS2);
            if behind.to_join_m > stopping_m(c.speed_mps) {
                a = a.max(-c.driver.comfort_decel_m_s2);
            }
            let e = &mut self.entries[behind.car as usize];
            e.beside_mps2 = e.beside_mps2.min(a);
        }
    }

    /// Lists the cars on their way through each junction and claims the ways of those that are
    /// in.
    fn list_joining(&mut self, lanes: &LaneGraph) {
        self.joining.clear();
        self.spots.clear();
        self.claims.clear();
        // The most there can be, so that only another car makes them grow.
        let most = self.cars.len() * (WAY + BODY);
        self.joining.reserve(self.cars.len() * WAY);
        self.spots.reserve(most);
        self.claims.reserve(most);
        let ways = self.cars.len() * WAY;
        if self.curves.len() > ways {
            self.curves.clear();
            self.curve_at.clear();
        }
        self.curves.reserve(2 * ways);
        self.curve_at.reserve(2 * ways);
        let spot = |junction| Spot {
            junction,
            claim: NONE,
        };
        for (i, c) in self.cars.iter().enumerate() {
            let covered = c.covers.iter().flatten().filter_map(|b| b.connector);
            self.spots
                .extend(covered.map(|(_, junction)| spot(junction)));
            let stopping = stopping_m(c.speed_mps);
            let near = near_m(c.speed_mps, c.driver.max_accel_m_s2, stopping);
            let look = c.look_m().max(near);
            let mut to_line_m = c.to_piece_end_m();
            let mut from = c.lane;
            // Until the front is over the first line.
            let old = c.beside.filter(|_| !c.is_pulling());
            let mut also = old.and_then(|b| last_piece(lanes, b.lane));
            for (hop, h) in c.ahead.iter().flatten().enumerate() {
                let crossing = hop == 0 && c.crossing;
                let to_join_m = if crossing {
                    to_line_m
                } else {
                    to_line_m + h.connector.length_m
                };
                if let Some(signal) = h.signal() {
                    // One between two lanes is there for the ones behind it on the old lane, who may
                    // look further than it does.
                    if !crossing && to_line_m > look && also.is_none() {
                        break;
                    }
                    let state = lanes.signal_state(signal);
                    let no_lights = state == SignalState::Off;
                    let limit = lanes.lane(from).filter(|_| no_lights);
                    self.joining.push(Joining {
                        to_join_m,
                        to_line_m: if crossing { 0.0 } else { to_line_m },
                        from,
                        lane: h.connector.to,
                        id: c.id,
                        car: i as u32,
                        hop: hop as u32,
                        also: also.take(),
                        signal,
                        state,
                        is_in: crossing || (to_line_m < stopping && c.held_at != Some(from)),
                        near: to_line_m <= near,
                        place: Place::new(
                            c.gave_way_s,
                            limit.map(|l| l.speed_limit_mps()),
                            h.headings,
                        ),
                    });
                    self.spots.push(spot(signal.junction));
                }
                to_line_m = to_join_m + h.lane_length_m;
                from = h.connector.to;
            }
        }
        self.spots.sort_unstable_by_key(|s| s.junction);
        self.spots.dedup_by_key(|s| s.junction);

        for i in 0..self.joining.len() {
            let j = self.joining[i];
            let c = &self.cars[j.car as usize];
            if let (true, Some(hop)) = (j.is_in, c.ahead[j.hop as usize]) {
                self.promised[j.lane.slot() as usize] += c.needs_m();
                let mut claim = Claim::of(c, j.signal, &hop.connector);
                if c.crossing && j.hop == 0 {
                    claim.inside = Some(c.inside(c.crossed, c.s_m));
                }
                self.claim(lanes, j.from, &hop.connector, claim);
            }
        }
        for i in 0..self.cars.len() {
            let mut front_m = self.cars[i].s_m;
            for k in 0..BODY {
                let c = &self.cars[i];
                let Some(b) = c.covers[k] else { break };
                front_m += b.length_m;
                let Some((to, _)) = b.connector else { continue };
                let ways = lanes.successors(b.lane).iter();
                if let Some(way) = ways.clone().find(|w| w.to == to)
                    && let ConnectorKind::Junction { signal, .. } = way.kind
                {
                    let claim = Claim {
                        inside: Some(c.inside(b.crossed, front_m)),
                        ..Claim::of(c, signal, way)
                    };
                    self.claim(lanes, b.lane, way, claim);
                }
            }
        }
    }

    /// Puts the cars in the order they are looked at. A car comes after the one ahead of it at
    /// a line, and at a second junction not before it did at the first.
    fn order_joining(&mut self) {
        self.joining.sort_unstable_by(|a, b| {
            a.to_line_m
                .total_cmp(&b.to_line_m)
                .then(a.id.cmp(&b.id))
                .then(a.hop.cmp(&b.hop))
        });
        self.later.clear();
        self.later.resize(self.cars.len(), None);
        for j in &mut self.joining {
            let line = &mut self.lines[j.from.slot() as usize];
            let mine = &mut self.later[j.car as usize];
            for before in [line.place, *mine].into_iter().flatten() {
                j.place = j.place.later(before);
            }
            *mine = Some(j.place);
            line.place = Some(j.place);
            if let Some(also) = j.also {
                let line = &mut self.lines[also.slot() as usize];
                line.place = Some(line.place.map_or(j.place, |p| p.later(j.place)));
            }
        }
        self.joining.sort_unstable_by(|a, b| {
            a.place
                .order(&b.place)
                .then(a.to_line_m.total_cmp(&b.to_line_m))
                .then(a.id.cmp(&b.id))
                .then(a.hop.cmp(&b.hop))
        });
    }

    /// Where the curve of a connector is in the list, put there if it is not.
    fn curve(&mut self, lanes: &LaneGraph, from: LaneId, connector: &LaneConnector) -> Option<u32> {
        let key = (from, connector.to);
        let slot = match self.curve_at.binary_search_by_key(&key, |c| c.0) {
            Ok(at) => return Some(self.curve_at[at].1),
            Err(slot) => slot,
        };
        let at = self.curves.len() as u32;
        self.curves.push(Curve::of(lanes, from, connector)?);
        self.curve_at.insert(slot, (key, at));
        Some(at)
    }

    fn spot(&self, junction: JunctionId) -> Option<usize> {
        let spots = &self.spots;
        spots.binary_search_by_key(&junction, |s| s.junction).ok()
    }

    /// Notes that a car has its way through a junction, or when it comes.
    fn claim(
        &mut self,
        lanes: &LaneGraph,
        from: LaneId,
        connector: &LaneConnector,
        mut claim: Claim,
    ) {
        let ConnectorKind::Junction { junction, .. } = connector.kind else {
            return;
        };
        let (Some(spot), Some(curve)) = (self.spot(junction), self.curve(lanes, from, connector))
        else {
            return;
        };
        claim.curve = curve;
        claim.from = from;
        if let Some(inside) = &mut claim.inside {
            inside.rear_m = self.curves[curve as usize].rear_m(inside.rear_m, claim.length_m);
        }
        claim.before = std::mem::replace(&mut self.spots[spot].claim, self.claims.len() as u32);
        self.claims.push(claim);
    }

    /// The place a way shares with a claimed one: on the way itself, then on the claimed one.
    fn shared(&self, curve: u32, length_m: f32, to: LaneId, claim: &Claim) -> Option<[Shared; 2]> {
        let (mine, other) = (
            &self.curves[curve as usize],
            &self.curves[claim.curve as usize],
        );
        let mut shared = mine.shared(length_m, other, claim.length_m)?;
        // Ways that join one lane part nowhere.
        if claim.to == to {
            for s in &mut shared {
                s.end_m = f32::INFINITY;
            }
        }
        Some(shared)
    }

    /// Whether a car that asks for its way finds it claimed, or finds no gap before one that
    /// goes first. If not, notes where it must be able to stop inside.
    fn gives_way(&mut self, lanes: &LaneGraph, j: &Joining) -> bool {
        let c = &self.cars[j.car as usize];
        let (Some(spot), Some(hop)) = (self.spot(j.signal.junction), c.ahead[j.hop as usize])
        else {
            return false;
        };
        let (length_m, accel, speed_mps) = (c.length_m, c.driver.max_accel_m_s2, c.speed_mps);
        let was_held = c.held_at == Some(j.from);
        let (line_s, line_mps) = takes_s(j.to_line_m, speed_mps, accel, c.lane_mps);
        let through_m = hop.connector.length_m + length_m;
        let most_mps = hop.connector_mps;
        let clear_s = line_s + takes_s(through_m, line_mps, accel, most_mps).0;
        let mut mine = None;
        let mut stop_m = f32::INFINITY;
        let mut at = self.spots[spot].claim;
        while at != NONE {
            let claim = self.claims[at as usize];
            at = claim.before;
            // One arm's ways do not cross, and one that joins another follows it.
            if claim.arm == j.signal.arm || claim.comes_s.is_some_and(|s| s >= clear_s) {
                continue;
            }
            if mine.is_none() {
                mine = self.curve(lanes, j.from, &hop.connector);
            }
            let Some(mine) = mine else {
                return false;
            };
            let Some([here, there]) = self.shared(mine, length_m, j.lane, &claim) else {
                continue;
            };
            // One that has not crossed its line yet goes first, all the way.
            let Some(other) = claim.inside else {
                return true;
            };
            let past_m = there.end_m + SLACK_M;
            if other.rear_m >= past_m {
                continue;
            }
            // Behind one that has, it must be able to stop before the place they share, whatever
            // the other does.
            let left_m = j.to_line_m + here.start_m - SLACK_M;
            // One that was held starts only with room to spare; one that was let in can stop
            // there as long as it can stop at its line, and is not held again for the difference.
            let spare_m = 1.5 * stopping_m(speed_mps) + 1.0;
            if here.start_m <= SLACK_M || (was_held && left_m < spare_m) {
                return true;
            }
            // And it starts only if the other looks to be gone in time.
            let out_m = past_m.min(self.curves[claim.curve as usize].length_m());
            let there_s = line_s + takes_s(here.start_m, line_mps, accel, most_mps).0;
            if other.past_s(out_m) + SPARE_S > there_s {
                return true;
            }
            if self.joins_one_before(spot, j, other.since) {
                return true;
            }
            stop_m = stop_m.min(left_m);
        }
        let e = &mut self.entries[j.car as usize];
        e.stop_m = e.stop_m.min(stop_m);
        false
    }

    /// Whether a car that comes beside `j` and joins the same lane is in, and crossed its line
    /// before the one that did at `since`. That one may wait for it, and it would follow `j`: if
    /// `j` then waited inside for the third, none of them could go.
    fn joins_one_before(&self, spot: usize, j: &Joining, since: (u64, AgentId)) -> bool {
        let mut at = self.spots[spot].claim;
        while at != NONE {
            let claim = &self.claims[at as usize];
            at = claim.before;
            if claim.arm == j.signal.arm
                && claim.to == j.lane
                && claim.from != j.from
                && claim.inside.is_some_and(|inside| inside.since < since)
            {
                return true;
            }
        }
        false
    }

    /// Notes where a car that is in must be able to stop: before the place its way shares with
    /// that of one which crossed its line first, until that one's rear is past it.
    fn keep_clear(&mut self, lanes: &LaneGraph, j: &Joining) {
        let c = &self.cars[j.car as usize];
        let (Some(spot), Some(hop)) = (self.spot(j.signal.junction), c.ahead[j.hop as usize])
        else {
            return;
        };
        let crossed = c.crossing && j.hop == 0;
        let since = crossed.then_some((c.crossed, c.id));
        let to_line_m = if crossed { -c.s_m } else { j.to_line_m };
        let length_m = c.length_m;
        let mut at = self.spots[spot].claim;
        while at != NONE {
            let claim = self.claims[at as usize];
            at = claim.before;
            let Some(other) = claim.inside.filter(|_| claim.arm != j.signal.arm) else {
                continue;
            };
            if since.is_some_and(|since| since < other.since) {
                continue;
            }
            let Some(mine) = self.curve(lanes, j.from, &hop.connector) else {
                return;
            };
            if let Some([here, there]) = self.shared(mine, length_m, j.lane, &claim)
                && other.rear_m < there.end_m + SLACK_M
            {
                let e = &mut self.entries[j.car as usize];
                e.stop_m = e.stop_m.min(to_line_m + here.start_m - SLACK_M);
            }
        }
    }

    /// Whether the car would be out of the junction behind it once it stood in `lane`, of
    /// which `promised_m` goes to cars that are nearer. The road runs on through continuations, up
    /// to a car that waits to be let in or a road user, and in a lane that leads nowhere up to
    /// where a car can still leave it.
    fn fits(&self, lanes: &LaneGraph, car: &Car, lane: LaneId, promised_m: f32) -> bool {
        let (mut id, mut start_m) = (lane, 0.0);
        let mut room_m = None;
        for _ in 0..WAY {
            let Some(l) = lanes.lane(id) else { break };
            let piece = Piece::lane(id);
            let at = self.askers.partition_point(|a| a.piece < piece);
            if let Some(a) = self.askers.get(at).filter(|a| a.piece == piece) {
                room_m = Some(start_m + a.back_m);
            }
            let at = self.pieces.partition_point(|p| p.piece < piece);
            if let Some(last) = self.nearest_back(at, piece, None) {
                let c = &self.cars[last.car as usize];
                let rear_m = start_m + last.front_m - c.length_m + stopping_m(c.speed_mps);
                room_m = Some(room_m.map_or(rear_m, |m: f32| m.min(rear_m)));
            }
            if !self.crowd.is_empty() {
                let (half_m, most_m) = (strip_half_m(car.width_m), promised_m + car.needs_m());
                let on = self.crowd.on_lane(l, 0.0, half_m, most_m - start_m);
                if let Some(users) = on {
                    let rear_m = start_m + users.first_to_stop.stops_m();
                    room_m = Some(room_m.map_or(rear_m, |m: f32| m.min(rear_m)));
                }
            }
            start_m += l.length_m();
            let on = lanes
                .successors(id)
                .iter()
                .find(|c| c.kind == ConnectorKind::Continue);
            match on {
                Some(c) if room_m.is_none() && start_m < promised_m + car.needs_m() => id = c.to,
                _ => break,
            }
        }
        // The first car for an empty lane fits, or a lane shorter than a car would stay shut.
        if room_m.is_none() && promised_m == 0.0 {
            return true;
        }
        let mut most_m = room_m.map_or(start_m, |r| r.min(start_m));
        if let Some(end_m) = ends_after_m(lanes, lane)
            && let Some((_, count)) = needs(lanes, lane)
        {
            most_m = most_m.min(end_m - changes_m(count, car.length_m) - SPARE_M);
        }
        promised_m + car.needs_m() <= most_m
    }

    /// The speed car `i` ends the tick with. The car in front, the line it is held at, the end
    /// of its way and every slower piece ahead all count, and the hardest braking wins: a car in
    /// front must not hide a line or a bend behind it.
    fn next_speed(&self, lanes: &LaneGraph, i: usize, decel: f32) -> f32 {
        let c = &self.cars[i];
        if c.stands_at_kerb() {
            return 0.0;
        }
        let e = &self.entries[i];
        let look = c.look_m();
        let mut most = stopping_speed(e.stop_m).min(c.kerb_mps(lanes));
        let mut a = c.free_mps2().min(e.beside_mps2);
        // The first car on the way is the one to follow.
        let mut lead = self.next_on(i).map(|p| (p.car, p.front_m - c.s_m));
        let mut at = c.to_piece_end_m();
        let mut from = c.lane;
        let mut seen = true;
        for (n, h) in c.ahead.iter().flatten().enumerate() {
            if !(n == 0 && c.crossing) {
                // Held here, or too far on to matter.
                let held = e.held.is_some_and(|(hop, _)| hop == n);
                if held || at > look {
                    seen = held;
                    break;
                }
                if h.connector.length_m > 0.0 {
                    most = most.min(slows_to(h.connector_mps, at, decel));
                    lead = lead.or_else(|| self.last_on(Piece::out_of(from), i, at));
                    at += h.connector.length_m;
                }
            }
            most = most.min(slows_to(h.lane_mps, at, decel));
            from = h.connector.to;
            lead = lead.or_else(|| self.last_on(Piece::lane(from), i, at));
            at += h.lane_length_m;
        }
        // At the kerb it stops long before the end of the lane.
        if seen && !c.is_on_kerb() {
            a = a.min(c.stop_mps2(at));
        }
        if let Some((car, front_m)) = lead {
            let lead = &self.cars[car as usize];
            let gap = front_m - lead.length_m;
            a = a.min(c.follow_mps2(gap, lead.speed_mps, CAR_COMFORT_MPS2));
        }
        // Until it is past the one ahead on its old lane, a car that changes follows that too.
        if let Some(b) = c.old_lane()
            && let Some((lead, gap)) = self.ahead_on(lanes, i, b.lane, c.beside_m(&b), look)
            && gap <= c.looks_on_old_m(f32::INFINITY)
        {
            a = a.min(c.follow_mps2(gap, lead.speed_mps, CAR_COMFORT_MPS2));
        }
        if let Some(users) = self.in_way[i] {
            a = a.min(c.follow_all_mps2(users));
        }
        if c.stop_short_m < look {
            a = a.min(c.stop_mps2(c.stop_short_m));
        }
        let stops_in_m = c
            .trip
            .as_ref()
            .filter(|_| c.kerb.is_none_or(|kerb| kerb.step == Step::Out))
            .and_then(|t| t.stops_in_m(c.to_be_out_m(), c.to_be_over_m()));
        if let Some(stops_in_m) = stops_in_m.filter(|m| *m < look) {
            a = a.min(c.stop_at_mps2(stops_in_m));
        }
        if let Some(other) = c.lets_in {
            let mps = self.cars[other.car as usize].speed_mps;
            let model = c.follow_mps2(other.gap_m, mps, CAR_COMFORT_MPS2);
            a = a.min(model.max(-NEEDED_MPS2));
        }
        let v = c.speed_mps;
        let least = v - MAX_DECEL_MPS2 * self.dt;
        (v + a * self.dt).min(most).max(least).max(0.0)
    }

    fn note_occupied(&mut self) {
        self.occupied.clear();
        for c in &self.cars {
            if let (true, Some(hop)) = (c.crossing, &c.ahead[0])
                && let ConnectorKind::Junction { junction, .. } = hop.connector.kind
            {
                self.occupied.push(junction);
            }
            let covered = c.covers.iter().flatten().filter_map(|b| b.connector);
            self.occupied.extend(covered.map(|(_, junction)| junction));
        }
        self.occupied.sort_unstable();
        self.occupied.dedup();
    }

    fn note_stats(&mut self) {
        let held = |by: Hold| {
            let is = |e: &&Entry| e.held.is_some_and(|(_, h)| h == by);
            self.entries.iter().filter(is).count() as u32
        };
        let standing = |c: &&Car| c.speed_mps < STANDING_MPS;
        let inside = |c: &&Car| c.crossing && c.ahead[0].is_some_and(|h| h.is_junction());
        let waits = |c: &&Car| c.need.is_some() && c.change.is_none() && !c.stays;
        self.stats = TrafficStats {
            cars: self.cars.len() as u32,
            standing: self.cars.iter().filter(standing).count() as u32,
            held_by_signal: held(Hold::Signal),
            held_by_room: held(Hold::Room),
            held_by_way: held(Hold::Way),
            standing_inside: self.cars.iter().filter(standing).filter(inside).count() as u32,
            changing: {
                let changes = |c: &&Car| c.change.is_some() && !c.is_pulling();
                self.cars.iter().filter(changes).count() as u32
            },
            waiting_to_change: self.cars.iter().filter(standing).filter(waits).count() as u32,
            blocked: self.blocked().count() as u32,
            trips: self.cars.iter().filter(|c| c.trip.is_some()).count() as u32,
            missed: {
                let trips = self.cars.iter().filter_map(|c| c.trip.as_ref());
                trips.filter(|trip| trip.has_missed()).count() as u32
            },
            at_kerb: self.cars.iter().filter(|c| c.stands_at_kerb()).count() as u32,
            pulling: self.cars.iter().filter(|c| c.is_pulling()).count() as u32,
        };
        self.shut_in.clear();
        let shut = |c: &&Car| c.is_pulling() && c.blocked_s >= kerb::SHUT_S;
        self.shut_in
            .extend(self.cars.iter().filter(shut).map(|c| c.id));
        self.at_end.clear();
        for c in self
            .cars
            .iter()
            .filter(standing)
            .filter(|c| !c.is_on_kerb())
        {
            let last = c.dead_end && c.ahead[0].is_none();
            if last && c.to_piece_end_m() <= c.driver.min_gap_m + CREEP_M {
                self.at_end.push(c.id);
            }
        }
    }
}

impl Car {
    /// Not on its lane yet.
    fn new(car: &TrafficCar, dt: f32) -> Self {
        Self {
            id: car.id,
            seed: car.seed,
            length_m: car.length_m,
            width_m: car.width_m,
            driver: car.driver,
            speed_mps: car.speed_mps,
            lane: car.lane,
            lane_length_m: 0.0,
            lane_mps: 0.0,
            crossing: false,
            crossed: 0,
            gain_mps2: 0.0,
            s_m: car.s_m,
            // As if it had driven here.
            moved_m: car.speed_mps * dt,
            turns: 0,
            waited_s: 0.0,
            gave_way_s: 0.0,
            held_at: None,
            given_up: 0,
            ahead: [None; WAY],
            dead_end: false,
            covers: [None; BODY],
            change: None,
            beside: None,
            changes: 0,
            changed: 0,
            need: None,
            stood_s: 0.0,
            asks: false,
            open_s: 0.0,
            lets_in: None,
            stays: false,
            stop_short_m: f32::INFINITY,
            blocked_s: 0.0,
            trip: None,
            kerb: None,
            kerb_asked: 0,
            kerb_waited_s: 0.0,
            aside_m: 0.0,
        }
    }

    fn road_key(&self) -> RoadKey {
        RoadKey {
            turns: self.turns,
            crossing: self.crossing,
            next: self.ahead[0].map(|h| h.connector.to),
            changes: self.changes,
        }
    }

    /// The road from the rear to the lane after the next connector.
    fn road(&self, lanes: &LaneGraph, out: &mut Road) {
        out.points.clear();
        out.change = None;
        let lane = |id: LaneId, out: &mut Road| {
            if let Some(l) = lanes.lane(id) {
                out.points.extend(l.points());
            }
        };
        let connector = |c: &LaneConnector, out: &mut Road| {
            let steps = (c.length_m / CURVE_STEP_M).ceil() as u32;
            for k in 0..=steps {
                let at = c.length_m * k as f32 / steps.max(1) as f32;
                let place = lanes.connector_at(c, at);
                out.points.extend(place.map(|(pos, _)| pos));
            }
        };
        // How far each piece begins behind the front, the last one first.
        let mut begins_m = self.s_m
            + self
                .covers
                .iter()
                .flatten()
                .map(|b| b.length_m)
                .sum::<f32>();
        for b in self.covers.iter().rev().flatten() {
            let from_m = begins_m;
            begins_m -= b.length_m;
            match b.connector {
                None => match b.beside {
                    Some(old) => {
                        self.change_road(lanes, b.lane, b.length_m, &old, -from_m, out);
                    }
                    None => lane(b.lane, out),
                },
                Some((to, _)) => {
                    let mut ways = lanes.successors(b.lane).iter();
                    if let Some(c) = ways.find(|c| c.to == to) {
                        connector(c, out);
                    }
                }
            }
        }
        out.front = out.points.len();
        match &self.ahead[0] {
            Some(hop) if self.crossing => connector(&hop.connector, out),
            _ => match &self.beside {
                Some(old) => {
                    out.change =
                        self.change_road(lanes, self.lane, self.lane_length_m, old, -self.s_m, out);
                }
                None => lane(self.lane, out),
            },
        }
        out.next = out.points.len();
        if let Some(hop) = &self.ahead[0] {
            if !self.crossing {
                connector(&hop.connector, out);
            }
            let to = hop.connector.to;
            // A change goes on over a cell edge.
            let old = self.beside.filter(|_| !self.crossing && !hop.is_junction());
            match old.and_then(|old| old.next(lanes, to)) {
                Some(old) => {
                    let from_m = self.to_piece_end_m();
                    self.change_road(lanes, to, hop.lane_length_m, &old, from_m, out);
                }
                None => lane(to, out),
            }
        }
        out.piece_m = self.piece_length_m();
    }

    /// Writes the road over a piece of `lane` that begins `from_m` ahead of the front and has the
    /// old lane beside it: along the old lane up to the change, then over, then along the new one.
    /// Gives where the change begins and ends on it.
    fn change_road(
        &self,
        lanes: &LaneGraph,
        lane: LaneId,
        length_m: f32,
        old: &Beside,
        from_m: f32,
        out: &mut Road,
    ) -> Option<[(usize, f32); 2]> {
        let (change, new, was) = (self.change?, lanes.lane(lane)?, lanes.lane(old.lane)?);
        let on = |at_m: f32| at_m.clamp(0.0, length_m);
        let begins_m = on(-change.done_m - from_m);
        let ends_m = on(change.length_m - change.done_m - from_m);
        let share = length_m / old.length_m;
        // One that leaves the kerb is still a little askew from its way in, and stays on that.
        let came = self.kerb.filter(|kerb| kerb.step == Step::Out);
        let came = came.and_then(|kerb| kerb.way_in());
        // One that was parked stands a little beside the middle.
        let aside = |lane: &euc_nav::Lane, at_m: f32| match self.aside_m {
            0.0 => Vec3::ZERO,
            m => right_at(lane, at_m) * m,
        };
        let mut places = std::mem::take(&mut out.places);
        places.clear();
        places.extend([0.0, begins_m, ends_m, length_m]);
        let mut corners = |lane: &euc_nav::Lane, share: f32, from_m: f32, to_m: f32| {
            let (mut at_m, mut last) = (0.0, None::<WorldPos>);
            for point in lane.points() {
                at_m += last.map_or(0.0, |last| point.relative_to(last).length()) * share;
                last = Some(point);
                if at_m > from_m && at_m < to_m {
                    places.push(at_m);
                }
            }
        };
        corners(was, share, 0.0, begins_m);
        corners(new, 1.0, ends_m, length_m);
        let steps = ((ends_m - begins_m) / CURVE_STEP_M).ceil() as u32;
        places.extend((1..steps).map(|k| begins_m + (ends_m - begins_m) * k as f32 / steps as f32));
        if let Some([from_m, to_m]) = came {
            let steps = ((to_m - from_m) / CURVE_STEP_M).ceil() as u32;
            let at_m = |k: u32| from_m + (to_m - from_m) * k as f32 / steps as f32;
            let on_way_in = (0..=steps).map(|k| at_m(k) * share);
            places.extend(on_way_in.filter(|at_m| *at_m > 0.0 && *at_m < begins_m));
        }
        places.sort_unstable_by(f32::total_cmp);
        places.dedup();
        let mut marks = [(out.points.len(), begins_m), (out.points.len(), ends_m)];
        for s_m in &places {
            for (point, at_m) in &mut marks {
                if s_m == at_m {
                    *point = out.points.len();
                }
            }
            let p = (change.done_m + from_m + s_m) / change.length_m;
            let (mut over, _) = across(p);
            if let Some([from_m, to_m]) = came.filter(|_| *s_m < begins_m) {
                over = 1.0 - across((*s_m / share - from_m) / (to_m - from_m)).0;
            }
            let (to, from_m) = (new.point_at(*s_m), *s_m / share);
            let from = was.point_at(from_m).offset(aside(was, from_m));
            out.points
                .push(to.offset(from.relative_to(to) * (1.0 - over)));
        }
        out.places = places;
        Some(marks)
    }

    /// Where the front is on its lane, or on its way to it from the one beside, and the way it
    /// goes there.
    fn on_lane(&self, lanes: &LaneGraph) -> Option<(WorldPos, Vec3)> {
        let lane = lanes.lane(self.lane)?;
        let (pos, forward) = (lane.point_at(self.s_m), lane.direction_at(self.s_m));
        let (Some(change), Some(b)) = (self.change, self.beside) else {
            return Some((pos, forward));
        };
        let (old, at_m) = (lanes.lane(b.lane)?, self.beside_m(&b));
        let (over, slope) = across(change.done_m / change.length_m);
        let mut from = old.point_at(at_m).relative_to(pos);
        if self.aside_m != 0.0 {
            from += right_at(old, at_m) * self.aside_m;
        }
        let along = old.direction_at(at_m) * (b.length_m / self.lane_length_m);
        let turned = forward * over + along * (1.0 - over) - from * (slope / change.length_m);
        let forward = turned.normalize_or_zero();
        Some((pos.offset(from * (1.0 - over)), forward))
    }

    /// The car on a connector whose line its front crossed at `tick`, and is `front_m` past.
    fn inside(&self, tick: u64, front_m: f32) -> Inside {
        Inside {
            since: (tick, self.id),
            rear_m: front_m,
            speed_mps: self.speed_mps,
            gain_mps2: self.gain_mps2,
            most_mps: self.wants_mps(),
        }
    }

    /// The lane that ends where the connector `ahead[hop]` begins.
    fn leaves_at(&self, hop: usize) -> Option<LaneId> {
        match hop {
            0 => Some(self.lane),
            n => self.ahead[n - 1].map(|h| h.connector.to),
        }
    }

    /// The piece the front is on.
    fn piece(&self) -> Piece {
        if self.crossing {
            Piece::out_of(self.lane)
        } else {
            Piece::lane(self.lane)
        }
    }

    fn piece_length_m(&self) -> f32 {
        match &self.ahead[0] {
            Some(hop) if self.crossing => hop.connector.length_m,
            _ => self.lane_length_m,
        }
    }

    fn to_piece_end_m(&self) -> f32 {
        (self.piece_length_m() - self.s_m).max(0.0)
    }

    /// Every piece the body touches, how far along it the front is, or has gone past, and
    /// whether it is one of the car's own lane. A car that changes is on the old lane too.
    fn touches(&self) -> impl Iterator<Item = (Piece, f32, bool)> + '_ {
        let both = |piece, front_m, length_m, beside: Option<Beside>| {
            let old = beside.map(|b| (Piece::lane(b.lane), b.at_m(front_m, length_m), false));
            std::iter::once((piece, front_m, true)).chain(old)
        };
        let mut past = self.s_m;
        let behind = self.covers.iter().flatten().flat_map(move |b| {
            past += b.length_m;
            both(b.piece, past, b.length_m, b.beside)
        });
        both(self.piece(), self.s_m, self.lane_length_m, self.beside).chain(behind)
    }

    /// Where the front is beside its own place.
    fn beside_m(&self, b: &Beside) -> f32 {
        b.at_m(self.s_m, self.lane_length_m)
    }

    /// The lane a car that changes still has to follow others on.
    fn old_lane(&self) -> Option<Beside> {
        let change = self.change?;
        let follows = change.done_m < PAST * change.length_m;
        self.beside.filter(|_| follows)
    }

    /// Whether the car may be behind all of these.
    fn clears(&self, ahead: InWays) -> bool {
        let mut all = ahead.both().into_iter();
        all.all(|one| self.clear(one.gap_m, one.mps))
    }

    /// Whether the car may be `gap` behind one that goes `front_mps`: it keeps its distance, and
    /// can stop behind it without braking hard.
    fn clear(&self, gap: f32, front_mps: f32) -> bool {
        gap >= self.driver.min_gap_m && stopping_m(self.speed_mps) <= gap + stopping_m(front_mps)
    }

    /// The road to one ahead that a change of `change_m` needs, so that the car is past it and
    /// does not creep up to it half way over.
    fn way_out_m(&self, change_m: f32) -> f32 {
        PAST * change_m + self.driver.min_gap_m + CREEP_M
    }

    /// The road until the back is out of the junction the car is in, 0 if it is in none.
    fn to_be_out_m(&self) -> f32 {
        if self.crossing {
            return self.to_piece_end_m() + self.length_m;
        }
        let mut on_street_m = self.s_m;
        for b in self.covers.iter().flatten() {
            if b.connector.is_some() {
                return self.length_m - on_street_m;
            }
            on_street_m += b.length_m;
        }
        0.0
    }

    /// The road until the back is over too in a change of lanes under way, 0 if there is none.
    fn to_be_over_m(&self) -> f32 {
        self.change
            .map_or(0.0, |c| c.length_m + self.length_m - c.done_m)
    }

    /// For a car with one `gap` ahead: `None` if a line is between them, which it can still stop
    /// at. Else, for a car that is in the junction behind that street, or can not stop before it,
    /// how far its front is past the street's beginning.
    fn street_m(&self, gap: f32) -> Option<Option<f32>> {
        let mut at_m = self.to_piece_end_m();
        let mut begins_m = None;
        if self.crossing {
            begins_m = Some(-at_m);
        } else if self.to_be_out_m() > 0.0 {
            begins_m = Some(self.length_m - self.to_be_out_m());
        }
        for (hop, h) in self.ahead.iter().flatten().enumerate() {
            if at_m > gap {
                break;
            }
            if h.is_junction() && !(hop == 0 && self.crossing) {
                let is_in =
                    at_m < stopping_m(self.speed_mps) && self.held_at != self.leaves_at(hop);
                if !is_in {
                    return None;
                }
                begins_m = Some(-(at_m + h.connector.length_m));
            }
            at_m += h.lane_length_m;
            if !(hop == 0 && self.crossing) {
                at_m += h.connector.length_m;
            }
        }
        Some(begins_m)
    }

    /// Where the back would be on the lane beside the car's own.
    fn back_beside(&self, lanes: &LaneGraph, side: Side) -> Option<(LaneId, f32)> {
        let (mut lane, mut piece_m) = (self.lane, self.lane_length_m);
        let mut back_m = self.s_m - self.length_m;
        for b in self.covers.iter().flatten() {
            if back_m >= 0.0 {
                break;
            }
            (lane, piece_m) = (b.lane, b.length_m);
            back_m += b.length_m;
        }
        let b = Beside::of(lanes, beside(lanes, lane, side)?)?;
        Some((b.lane, b.at_m(back_m.max(0.0), piece_m)))
    }

    /// Where the car would be on the lane beside its own, if the road allows it to change: no part
    /// of it is in a junction, both lanes stay beside each other until it is over, and the line
    /// ahead is far enough that it need not be let through yet.
    fn move_to(&self, lanes: &LaneGraph, side: Side) -> Option<Move> {
        let lane = beside(lanes, self.lane, side)?;
        for b in self.covers.iter().flatten() {
            if b.connector.is_some() {
                return None;
            }
            beside(lanes, b.lane, side)?;
        }
        let length_m = lanes.lane(lane)?.length_m();
        let s_m = self.s_m * length_m / self.lane_length_m;
        let change_m = change_m(self.length_m, self.speed_mps);
        let line_m = change_m.max(1.5 * stopping_m(self.speed_mps) + 1.0);
        let (mut old, mut new, mut ahead_m) = (self.lane, lane, length_m - s_m);
        while ahead_m < line_m {
            let next = next_piece(lanes, new)?;
            if ahead_m < change_m {
                old = next_piece(lanes, old)?;
                if beside(lanes, old, side) != Some(next) {
                    return None;
                }
            }
            new = next;
            ahead_m += lanes.lane(new)?.length_m();
        }
        Some(Move {
            side,
            lane,
            s_m,
            change_m,
        })
    }

    fn is_on_kerb(&self) -> bool {
        self.kerb.is_some_and(|kerb| kerb.is_on_kerb())
    }

    fn is_pulling(&self) -> bool {
        self.kerb.is_some_and(|kerb| kerb.is_pulling())
    }

    fn stands_at_kerb(&self) -> bool {
        self.kerb.is_some_and(|kerb| kerb.step == Step::Stands)
    }

    /// The road to where it is to stop, for a car on a lane in that street that has no place at the
    /// kerb.
    fn to_stop_m(&self) -> Option<f32> {
        if self.crossing || self.kerb.is_some() {
            return None;
        }
        self.trip.as_ref()?.drives_to_stop_m()
    }

    /// The road to where the car begins to swing in, less than 0 past it.
    fn to_begin_m(&self, lanes: &LaneGraph, place: &KerbPlace) -> Option<f32> {
        let (mut id, mut at_m) = (self.lane, -self.s_m);
        for _ in 0..WAY {
            if id == place.car_lane {
                return (!self.crossing).then_some(at_m + place.begins_m);
            }
            at_m += lanes.lane(id)?.length_m();
            id = next_piece(lanes, id)?;
        }
        None
    }

    /// The most a car does for its place at the kerb.
    fn kerb_mps(&self, lanes: &LaneGraph) -> f32 {
        let Some(kerb) = &self.kerb else {
            return f32::INFINITY;
        };
        match kerb.step {
            Step::Coming { may } => self
                .to_begin_m(lanes, &kerb.place)
                .map_or(f32::INFINITY, |left_m| slows_mps(left_m, may)),
            Step::In => stops_mps(kerb.place.stands_m - self.s_m),
            Step::Stands => 0.0,
            Step::Out => kerb::MOST_MPS,
        }
    }

    /// The road from its front that a car on its way to or from the kerb needs to be over: nobody
    /// comes nearer ahead of it. 0 for any other.
    fn keeps_its_way_m(&self) -> f32 {
        let (Some(kerb), Some(change)) = (&self.kerb, self.change) else {
            return 0.0;
        };
        let needs_m = match kerb.step {
            Step::In => self.way_out_m(change.length_m),
            Step::Out => change.length_m + self.length_m + self.driver.min_gap_m + CREEP_M,
            _ => return 0.0,
        };
        needs_m - change.done_m
    }

    /// Whether the car is leaving the lane that `other` is on ahead of it, and could be beside that one
    /// before its back is over.
    fn goes_round(&self, lanes: &LaneGraph, other: &Car) -> bool {
        let (Some(change), Some(b)) = (self.change, &self.beside) else {
            return false;
        };
        let gap = self.gap_beside(lanes, b, other, true);
        !self.is_pulling()
            && gap.is_some_and(|gap| gap < change.length_m + self.length_m - change.done_m)
    }

    /// How far a car that changes looks along the lane it leaves, `most_m` at most: past the way out
    /// of its place nobody at the kerb is in its way.
    fn looks_on_old_m(&self, most_m: f32) -> f32 {
        match (&self.kerb, self.change) {
            (Some(kerb), Some(change)) if kerb.step == Step::Out => {
                most_m.min(sweeps_m(self.length_m) - change.done_m)
            }
            _ => most_m,
        }
    }

    /// The car in the first tick of its way in, if it began now, `left_m` before the place for it.
    fn pulls_in(&self, lanes: &LaneGraph, kerb: &AtKerb, left_m: f32, tick: u64) -> Option<Self> {
        let (own, lane) = (
            lanes.lane(kerb.place.car_lane)?,
            lanes.lane(kerb.place.lane)?,
        );
        if self.lane != kerb.place.car_lane || self.covers[0].is_some() {
            return None;
        }
        let s_m = self.s_m * lane.length_m() / own.length_m();
        let to = Move {
            side: Side::Right,
            lane: kerb.place.lane,
            s_m,
            change_m: kerb.place.ends_m - s_m - left_m.max(0.0),
        };
        let mut new = self.begun_as(
            lanes,
            &to,
            tick,
            Some(AtKerb {
                step: Step::In,
                came_m: s_m,
                ..*kerb
            }),
        )?;
        new.lane_mps = kerb::MOST_MPS;
        Some(new)
    }

    /// The same for its way out.
    fn pulls_out(&self, lanes: &LaneGraph, kerb: &AtKerb, tick: u64) -> Option<Self> {
        let (own, lane) = (lanes.lane(self.lane)?, lanes.lane(kerb.place.car_lane)?);
        let to = Move {
            side: Side::Left,
            lane: kerb.place.car_lane,
            s_m: self.s_m * lane.length_m() / own.length_m(),
            change_m: kerb::CURVE_M,
        };
        self.begun_as(
            lanes,
            &to,
            tick,
            Some(AtKerb {
                step: Step::Out,
                ..*kerb
            }),
        )
    }

    /// A car whose front has come to its place at the kerb is in the parking lane only.
    fn comes_to_stand(&mut self) {
        if let Some(kerb) = &mut self.kerb
            && kerb.step == Step::In
            && self.speed_mps < STANDING_MPS
            && kerb.place.stands_m - self.s_m <= kerb::THERE_M
        {
            kerb.step = Step::Stands;
            (self.speed_mps, self.gain_mps2) = (0.0, 0.0);
            (self.change, self.beside) = (None, None);
        }
    }

    /// The car in the first tick of a change. The new lane is its lane, and it draws its way ahead
    /// from there.
    fn begun(&self, lanes: &LaneGraph, to: &Move, tick: u64) -> Option<Self> {
        self.begun_as(lanes, to, tick, self.kerb)
    }

    fn begun_as(
        &self,
        lanes: &LaneGraph,
        to: &Move,
        tick: u64,
        kerb: Option<AtKerb>,
    ) -> Option<Self> {
        let mut new = self.clone();
        new.kerb = kerb;
        for b in new.covers.iter_mut().flatten() {
            let lane = beside(lanes, b.lane, to.side)?;
            b.beside = Beside::of(lanes, b.lane);
            (b.lane, b.piece) = (lane, Piece::lane(lane));
            b.length_m = lanes.lane(lane)?.length_m();
        }
        let lane = lanes.lane(to.lane)?;
        new.beside = Beside::of(lanes, self.lane);
        new.lane = to.lane;
        new.lane_length_m = lane.length_m();
        new.lane_mps = self.wants_on(lane.speed_limit_mps());
        new.s_m = to.s_m;
        new.change = Some(Change {
            done_m: 0.0,
            length_m: to.change_m,
        });
        new.changes += 1;
        new.changed = tick;
        (new.waited_s, new.gave_way_s, new.held_at) = (0.0, 0.0, None);
        (new.stood_s, new.open_s, new.asks, new.lets_in) = (0.0, 0.0, false, None);
        (new.stays, new.stop_short_m) = (false, f32::INFINITY);
        new.need = needs(lanes, new.lane);
        new.ahead.fill(None);
        new.dead_end = false;
        new.draw(lanes);
        Some(new)
    }

    /// Whether the next line is so far off that nobody counts on the car's way there yet, as for a
    /// change of lanes.
    fn may_draw_anew(&self) -> bool {
        if self.crossing {
            return false;
        }
        let change_m = change_m(self.length_m, self.speed_mps);
        let least_m = change_m.max(1.5 * stopping_m(self.speed_mps) + 1.0);
        let mut line_m = self.to_piece_end_m();
        for h in self.ahead.iter().flatten() {
            if h.is_junction() {
                return line_m >= least_m;
            }
            line_m += h.connector.length_m + h.lane_length_m;
        }
        true
    }

    /// The road that is not there for others where the car stands.
    fn keeps_m(&self) -> f32 {
        self.length_m + self.driver.min_gap_m
    }

    /// The road the car takes up standing in a street, with what it keeps in front and behind.
    fn needs_m(&self) -> f32 {
        self.keeps_m() + CREEP_M
    }

    fn wants_mps(&self) -> f32 {
        match &self.ahead[0] {
            Some(hop) if self.crossing => hop.connector_mps,
            _ => self.lane_mps,
        }
    }

    /// The Intelligent Driver Model's distance to a car of `lead_mps`.
    fn wants_m(&self, lead_mps: f32, most_comfort: f32) -> f32 {
        let d = &self.driver;
        let v = self.speed_mps;
        let comfort = d.comfort_decel_m_s2.min(most_comfort);
        let closing = v * (v - lead_mps) / (2.0 * (d.max_accel_m_s2 * comfort).sqrt());
        d.min_gap_m + (v * d.time_headway_s + closing).max(0.0)
    }

    fn look_m(&self) -> f32 {
        LOOK * self.wants_m(0.0, LINE_COMFORT_MPS2)
    }

    /// How far ahead a road user counts: also through every junction whose line is near, or one that
    /// stands at a line would drive in to somebody it does not see from there.
    fn looks_for_users_m(&self) -> f32 {
        let near_m = LOOKS_FOR_USERS * self.wants_m(0.0, LINE_COMFORT_MPS2);
        let mut look_m = near_m;
        let mut at_m = self.to_piece_end_m();
        for (n, h) in self.ahead.iter().flatten().enumerate() {
            if at_m > near_m {
                break;
            }
            let is_on = n == 0 && self.crossing;
            if h.connector.length_m > 0.0 && !is_on {
                at_m += h.connector.length_m;
                look_m = look_m.max(at_m + self.needs_m());
            }
            at_m += h.lane_length_m;
        }
        look_m
    }

    /// Where the front is.
    fn front(&self, lanes: &LaneGraph) -> Option<WorldPos> {
        match &self.ahead[0] {
            Some(hop) if self.crossing => lanes.connector_at(&hop.connector, self.s_m),
            _ => self.on_lane(lanes),
        }
        .map(|(pos, _)| pos)
    }

    /// The model's acceleration on an empty road.
    fn free_mps2(&self) -> f32 {
        self.free_at(self.wants_mps())
    }

    /// The same for a car that wants to go `mps`.
    fn free_at(&self, mps: f32) -> f32 {
        let x = self.speed_mps / mps;
        let x2 = x * x;
        self.driver.max_accel_m_s2 * (1.0 - x2 * x2)
    }

    /// The model's acceleration `gap` behind a car.
    fn follow_mps2(&self, gap: f32, lead_mps: f32, most_comfort: f32) -> f32 {
        let x = self.wants_m(lead_mps, most_comfort) / gap.max(0.01);
        self.free_mps2() - self.driver.max_accel_m_s2 * x * x
    }

    /// The same behind all of these.
    fn follow_all_mps2(&self, ahead: InWays) -> f32 {
        let [a, b] = ahead
            .both()
            .map(|one| self.follow_mps2(one.gap_m, one.mps, CAR_COMFORT_MPS2));
        a.min(b)
    }

    /// Whether the light at the next line on the car's way says stop.
    fn waits_for_green(&self, lanes: &LaneGraph) -> bool {
        let next = self.ahead.iter().flatten().skip(usize::from(self.crossing));
        let signal = next.filter_map(Hop::signal).next();
        let state = signal.map(|signal| lanes.signal_state(signal));
        matches!(state, Some(SignalState::Amber | SignalState::Red))
    }

    /// The acceleration of a car that stops for a line. Where the model would brake too late
    /// it brakes as much as the stop needs, so a car that is held stays held.
    fn stop_mps2(&self, gap: f32) -> f32 {
        let needs = self.speed_mps * self.speed_mps / (2.0 * gap.max(0.01));
        let model = self.follow_mps2(gap, 0.0, LINE_COMFORT_MPS2);
        if needs > LINE_COMFORT_MPS2 {
            model.min(-needs)
        } else {
            model
        }
    }

    /// The same for a car that stops with its front at a place, `gap` ahead: as well as it can, if
    /// that is too near.
    fn stop_at_mps2(&self, gap: f32) -> f32 {
        let gap = gap.max(stopping_m(self.speed_mps));
        let needs = self.speed_mps * self.speed_mps / (2.0 * gap.max(0.01));
        let to_m = gap + self.driver.min_gap_m;
        let model = self.follow_mps2(to_m, 0.0, LINE_COMFORT_MPS2);
        if needs > LINE_COMFORT_MPS2 {
            model.min(-needs)
        } else {
            model
        }
    }

    /// The road between this car's front and the back of `other`, along this car's way. None
    /// if `other` is not on it. A car that changes lanes has two ways, and the nearer counts.
    fn gap_to(&self, lanes: &LaneGraph, other: &Car) -> Option<f32> {
        let (own, old) = (
            self.gap_on_own(other, true),
            self.gap_on_old(lanes, other, true),
        );
        match (own, old) {
            (Some(own), Some(old)) => Some(own.min(old)),
            (own, old) => own.or(old),
        }
    }

    /// [`Self::gap_to`] along the car's own lane and the way drawn from it. `both`: `other` counts
    /// where it is on its old lane too.
    fn gap_on_own(&self, other: &Car, both: bool) -> Option<f32> {
        if let Some(rear) = other.rear_on(self.piece(), self.s_m, both) {
            return Some(rear - self.s_m);
        }
        let mut at = self.to_piece_end_m();
        let mut from = self.lane;
        for (n, h) in self.ahead.iter().flatten().enumerate() {
            if !(n == 0 && self.crossing) {
                if let Some(rear) = other.rear_on(Piece::out_of(from), 0.0, both) {
                    return Some(at + rear);
                }
                at += h.connector.length_m;
            }
            from = h.connector.to;
            if let Some(rear) = other.rear_on(Piece::lane(from), 0.0, both) {
                return Some(at + rear);
            }
            at += h.lane_length_m;
        }
        None
    }

    /// [`Self::gap_to`] along the lane the car is leaving, to its end.
    fn gap_on_old(&self, lanes: &LaneGraph, other: &Car, both: bool) -> Option<f32> {
        // The tail of one on its way to the kerb is in the lane to the last, and nobody comes there.
        let tail = self.beside.filter(|_| self.is_pulling());
        self.gap_beside(lanes, &tail.or_else(|| self.old_lane())?, other, both)
    }

    /// The same along the lane beside the front.
    fn gap_beside(&self, lanes: &LaneGraph, b: &Beside, other: &Car, both: bool) -> Option<f32> {
        let s_m = self.beside_m(b);
        if let Some(rear) = other.rear_on(Piece::lane(b.lane), s_m, both) {
            return Some(rear - s_m);
        }
        let (mut lane, mut at) = (b.lane, b.length_m - s_m);
        for _ in 0..WAY {
            lane = next_piece(lanes, lane)?;
            if let Some(rear) = other.rear_on(Piece::lane(lane), 0.0, both) {
                return Some(at + rear);
            }
            at += lanes.lane(lane)?.length_m();
        }
        None
    }

    /// Where the back is on a piece the body touches, if the front is at `past_m` or further.
    fn rear_on(&self, piece: Piece, past_m: f32, both: bool) -> Option<f32> {
        let mut on = self.touches();
        let on = on.find(|(p, front, own)| *p == piece && *front >= past_m && (both || *own));
        on.map(|(_, front, _)| front - self.length_m)
    }

    /// Whether the graph still has every piece of road under the car.
    fn stands_on(&self, lanes: &LaneGraph) -> bool {
        let leads = |from: LaneId, to: LaneId| lanes.successors(from).iter().any(|c| c.to == to);
        let front = match &self.ahead[0] {
            Some(hop) if self.crossing => leads(self.lane, hop.connector.to),
            _ => lanes.lane(self.lane).is_some(),
        };
        front
            && self.covers.iter().flatten().all(|b| match b.connector {
                Some((to, _)) => leads(b.lane, to),
                None => lanes.lane(b.lane).is_some(),
            })
    }

    /// Reads the lane again, looks every connector ahead up by the lane it leads to, and draws
    /// from the first that has gone.
    fn link(&mut self, lanes: &LaneGraph) {
        if let Some(l) = lanes.lane(self.lane) {
            self.lane_length_m = l.length_m();
            self.lane_mps = self.wants_on(l.speed_limit_mps());
        }
        if self.is_on_kerb() {
            self.lane_mps = kerb::MOST_MPS;
        }
        self.need = needs(lanes, self.lane);
        let mut from = self.lane;
        for n in 0..WAY {
            let Some(hop) = self.ahead[n] else { break };
            let to = hop.connector.to;
            let found = lanes.successors(from).iter().find(|c| c.to == to);
            self.ahead[n] = found.and_then(|c| self.hop(lanes, from, *c));
            if self.ahead[n].is_none() {
                self.ahead[n..].fill(None);
            }
            from = to;
        }
        self.dead_end = false;
        self.draw(lanes);
    }

    fn wants_on(&self, limit_mps: f32) -> f32 {
        wanted_mps(&self.driver, limit_mps)
    }

    fn hop(&self, lanes: &LaneGraph, from: LaneId, connector: LaneConnector) -> Option<Hop> {
        let (a, b) = (lanes.lane(from)?, lanes.lane(connector.to)?);
        let lane_mps = self.wants_on(b.speed_limit_mps());
        let bend = lanes.settings().lateral_accel_mps2 * connector.min_radius_m;
        Some(Hop {
            connector,
            connector_mps: lane_mps
                .min(self.wants_on(a.speed_limit_mps()))
                .min(bend.max(MIN_SPEED_MPS * MIN_SPEED_MPS).sqrt()),
            lane_mps,
            lane_length_m: b.length_m(),
            exit: Exit::of(lanes, &connector),
            headings: [a.direction_at(a.length_m()), b.direction_at(0.0)],
        })
    }

    /// Gives up the way ahead for want of room.
    fn draw_again(&mut self, lanes: &LaneGraph) {
        self.waited_s = 0.0;
        self.given_up = self.given_up.wrapping_add(1);
        if let Some(trip) = &mut self.trip {
            trip.give_up_the_way();
        }
        self.ahead.fill(None);
        self.dead_end = false;
        self.draw(lanes);
    }

    /// Draws the way until it is full or ends: along the planned one while a lane leads there, and
    /// at random.
    fn draw(&mut self, lanes: &LaneGraph) {
        // A parking lane leads nowhere.
        self.dead_end |= self.is_on_kerb();
        let drawn = self.ahead.iter().flatten().count();
        let mut from = match drawn {
            0 => self.lane,
            n => self.ahead[n - 1].map_or(self.lane, |h| h.connector.to),
        };
        let exits = self.ahead.iter().flatten().filter_map(|h| h.exit);
        let mut next = self.trip.as_ref().and_then(|trip| trip.after(exits));
        for n in drawn..WAY {
            if self.dead_end {
                return;
            }
            let for_cars = |c: &&LaneConnector| {
                let to = lanes.lane(c.to);
                to.is_some_and(|l| l.kind() == LaneKind::Car)
            };
            // A lane that leads nowhere is taken only where every way does.
            let goes_on = |c: &&LaneConnector| lanes.successors(c.to).iter().any(|c| for_cars(&c));
            let planned = next.zip(self.trip.as_ref()).and_then(|(at, trip)| {
                let exit = trip.exit(at)?;
                // The best lane of that street: one that goes on, near the turn after this one.
                let rank = |c: &LaneConnector| {
                    let after = trip.exit(at + 1);
                    let more = after.map_or(0, |after| leads(lanes, c.to, after).changes());
                    (!goes_on(&c), more)
                };
                let leads_there =
                    |c: &&LaneConnector| Exit::of(lanes, c).as_ref() == Some(exit) && for_cars(c);
                let there = lanes.successors(from).iter().filter(leads_there);
                there
                    .map(rank)
                    .min()
                    .map(|least| (*exit, least, trip.exit(at + 1)))
            });
            let is_planned = |c: &&LaneConnector| {
                planned.is_none_or(|(exit, least, after)| {
                    let more = |after| leads(lanes, c.to, after).changes();
                    Exit::of(lanes, c) == Some(exit)
                        && (!goes_on(c), after.map_or(0, more)) == least
                })
            };
            let open = lanes.successors(from).iter().filter(for_cars);
            let open = open.filter(is_planned);
            let any_goes_on = open.clone().any(|c| goes_on(&c));
            let ways = open.filter(|c| !any_goes_on || goes_on(c));
            let count = ways.clone().count() as u32;
            let pick = if count > 1 {
                let turn = self.turns + n as u64;
                let stream = StreamId(turn | u64::from(self.given_up) << 40);
                let mut rng = Rng::stream(self.seed, stream);
                rng.range_u32(0..count)
            } else {
                0
            };
            let hop = ways
                .clone()
                .nth(pick as usize)
                .and_then(|c| self.hop(lanes, from, *c));
            match hop {
                Some(h) => {
                    if h.is_junction() {
                        next = next.filter(|_| planned.is_some()).map(|at| at + 1);
                    }
                    from = h.connector.to;
                    self.ahead[n] = Some(h);
                }
                None => self.dead_end = true,
            }
        }
    }

    /// Moves the front on, over the ends of lanes and connectors, and draws what that uses up.
    fn advance(&mut self, moved_m: f32, tick: u64, lanes: &LaneGraph) {
        self.s_m += moved_m;
        self.moved_m = moved_m;
        while self.s_m > self.piece_length_m() {
            let length_m = self.piece_length_m();
            let Some(hop) = self.ahead[0] else {
                // The end of the road.
                self.moved_m = (moved_m - (self.s_m - length_m)).max(0.0);
                self.s_m = length_m;
                self.speed_mps = 0.0;
                break;
            };
            self.s_m -= length_m;
            let connector = match hop.connector.kind {
                ConnectorKind::Junction { junction, .. } if self.crossing => {
                    Some((hop.connector.to, junction))
                }
                _ => None,
            };
            if length_m > 0.0 {
                self.covers.rotate_right(1);
                self.covers[0] = Some(Covered {
                    piece: self.piece(),
                    length_m,
                    lane: self.lane,
                    connector,
                    crossed: self.crossed,
                    beside: self.beside,
                });
            }
            if self.crossing || hop.connector.length_m <= 0.0 {
                self.crossing = false;
                self.lane = hop.connector.to;
                if let Some(trip) = self.trip.as_mut().filter(|_| hop.is_junction()) {
                    trip.enter(hop.exit);
                }
                self.beside = self.beside.and_then(|b| b.next(lanes, self.lane));
                self.need = needs(lanes, self.lane);
                self.lane_length_m = hop.lane_length_m;
                self.lane_mps = hop.lane_mps;
                self.ahead[0] = None;
                self.ahead.rotate_left(1);
                self.turns += 1;
                self.draw(lanes);
            } else {
                self.crossing = true;
                self.beside = None;
                self.crossed = tick;
                self.gave_way_s = 0.0;
            }
        }
        let mut past = self.s_m;
        for b in &mut self.covers {
            if past >= self.length_m {
                *b = None;
            }
            past += b.map_or(0.0, |b| b.length_m);
        }
        if let Some(change) = &mut self.change {
            change.done_m += self.moved_m;
            // Its back is over too.
            if change.done_m >= change.length_m + self.length_m {
                self.change = None;
                self.changed = tick;
                self.beside = None;
                self.kerb = None;
                self.aside_m = 0.0;
                for b in self.covers.iter_mut().flatten() {
                    b.beside = None;
                }
            }
        }
    }
}

/// To the right of the way a lane goes.
pub(crate) fn right_at(lane: &euc_nav::Lane, at_m: f32) -> Vec3 {
    lane.direction_at(at_m).cross(Vec3::Y).normalize_or_zero()
}

/// The last piece of a street's lane, where its line is.
fn last_piece(lanes: &LaneGraph, lane: LaneId) -> Option<LaneId> {
    let mut id = lane;
    for _ in 0..WAY {
        match next_piece(lanes, id) {
            Some(next) => id = next,
            None => return Some(id),
        }
    }
    None
}

/// The lane beside one that leads nowhere, on the side of the way out, for a car that is too near
/// the end to change into it by itself.
pub(crate) fn way_out(lanes: &LaneGraph, lane: LaneId, s_m: f32, length_m: f32) -> Option<LaneId> {
    let (side, _) = needs(lanes, lane)?;
    beside(lanes, lane, side)
        .filter(|_| to_change_m(lanes, lane, s_m.max(length_m), length_m) < 0.0)
}

/// The road from `s_m` on a lane to the last place where a car can still change out of it, less
/// than 0 past that place, and infinite where it need not.
pub(crate) fn to_change_m(lanes: &LaneGraph, lane: LaneId, s_m: f32, length_m: f32) -> f32 {
    let Some(end_m) = ends_after_m(lanes, lane) else {
        return f32::INFINITY;
    };
    needs(lanes, lane).map_or(f32::INFINITY, |(_, count)| {
        end_m - s_m - changes_m(count, length_m) - SPARE_M
    })
}

/// The road a car needs to stop at 3 m/s².
pub(crate) fn stopping_m(speed_mps: f32) -> f32 {
    speed_mps * speed_mps / (2.0 * STOP_DECEL_MPS2)
}

/// The road on which a car stops that brakes as hard as it can.
fn hard_stop_m(speed_mps: f32) -> f32 {
    speed_mps * speed_mps / (2.0 * MAX_DECEL_MPS2)
}

/// The speed from which [`stopping_m`] is `left_m`.
pub(crate) fn stopping_speed(left_m: f32) -> f32 {
    (2.0 * STOP_DECEL_MPS2 * left_m.max(0.0)).sqrt()
}

/// How fast a driver goes on a lane with this limit.
pub(crate) fn wanted_mps(driver: &DriverParams, limit_mps: f32) -> f32 {
    limit_mps.max(MIN_SPEED_MPS) * driver.desired_speed_factor
}

/// The most a car may do `at_m` before a piece it takes at `mps`, braking `decel`.
fn slows_to(mps: f32, at_m: f32, decel: f32) -> f32 {
    (mps * mps + 2.0 * decel * at_m).sqrt()
}

/// The signals and the cars, stepped in the order they must run.
#[derive(Clone, Debug)]
pub struct Traffic {
    pub signals: TrafficController,
    pub flow: TrafficFlow,
}

impl Resource for Traffic {}

impl Traffic {
    /// No cars, stepped `tick_hz` times a second (1 to 1,000).
    pub fn new(tick_hz: u32) -> Result<Self, PopulationError> {
        Ok(Self {
            signals: TrafficController::new(tick_hz)?,
            flow: TrafficFlow::new(tick_hz)?,
        })
    }

    /// One fixed tick: signals, then cars, then how full the lanes are.
    pub fn step(&mut self, lanes: &mut LaneGraph) {
        self.signals.update(lanes, &self.flow);
        self.flow.step(lanes);
        self.flow.note_congestion(lanes);
    }
}

#[cfg(test)]
#[path = "../tests/support/watch.rs"]
mod watch;

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use euc_math::DVec3;

    use super::watch::Watch;
    use super::*;
    use crate::roads::{
        cross, grid, lane_at, End, Roads, ONE_WAY, THREE_ONE_WAY, TWO_ONE_WAY, TWO_WAY,
    };

    #[test]
    fn a_held_car_keeps_its_line_over_a_cell_edge() {
        // The cell edge at 160 m is 16 m before the line.
        let mut r = Roads::default();
        let j = r.junction(190.0, 0.0);
        r.street(End::Open(20.0, 0.0), End::At(j), ONE_WAY);
        r.street(End::At(j), End::Open(400.0, 0.0), ONE_WAY);
        let mut g = r.graph();
        let slots: Vec<SignalSlotId> = g.signal_slots().collect();
        for slot in slots {
            g.set_signal_state(slot, SignalState::Red);
        }
        let (from, s_m) = lane_at(&g, 60.0, 0.0, 1.0, 0.0);
        let (last, _) = lane_at(&g, 170.0, 0.0, 1.0, 0.0);
        assert_ne!(from, last);
        let mut flow = TrafficFlow::new(60).unwrap();
        let car = TrafficCar {
            id: AgentId(0),
            seed: 0,
            lane: from,
            s_m,
            speed_mps: 12.0,
            length_m: 4.5,
            width_m: 1.8,
            driver: DriverParams::default(),
        };
        flow.insert(&g, car).unwrap();
        let mut held_before_the_edge = false;
        for tick in 0..1_200 {
            flow.step(&g);
            let c = &flow.cars[0];
            if flow.entries[0].held.is_some() {
                held_before_the_edge |= c.lane == from;
                assert_eq!(c.held_at, Some(last), "at tick {tick}");
            }
        }
        assert!(held_before_the_edge);
        assert_eq!(flow.cars[0].lane, last);
    }

    /// A standing car on `lane` that leaves the junction ahead the way `goes`.
    fn bound(g: &LaneGraph, id: u64, (lane, s_m): (LaneId, f32), goes: Vec3) -> TrafficCar {
        let car = |seed| TrafficCar {
            id: AgentId(id),
            seed,
            lane,
            s_m,
            speed_mps: 0.0,
            length_m: 4.5,
            width_m: 1.8,
            driver: DriverParams::default(),
        };
        let goes_there = |seed: &u64| {
            let mut flow = TrafficFlow::new(60).unwrap();
            flow.insert(g, car(*seed)).unwrap();
            flow.cars[0].ahead[0].unwrap().headings[1].dot(goes) > 0.9
        };
        car((0..64).find(goes_there).unwrap())
    }

    #[test]
    fn two_that_have_waited_do_not_swap() {
        let g = cross(100.0).graph();
        let mut flow = TrafficFlow::new(60).unwrap();
        let from_west = lane_at(&g, -16.0, 1.75, 1.0, 0.0);
        let from_north = lane_at(&g, -1.75, -16.0, 0.0, 1.0);
        flow.insert(&g, bound(&g, 0, from_west, Vec3::X)).unwrap();
        flow.insert(&g, bound(&g, 1, from_north, Vec3::Z)).unwrap();
        flow.cars[0].gave_way_s = 20.02;
        flow.cars[1].gave_way_s = 20.0;
        let mut entered = [None; 2];
        let mut through = [None; 2];
        for tick in 0..20 * 60 {
            flow.step(&g);
            for i in 0..2 {
                let c = &flow.cars[i];
                if c.crossing {
                    entered[i].get_or_insert(tick);
                } else if c.turns > 0 {
                    through[i].get_or_insert(tick);
                }
            }
            if entered[0].is_none() {
                assert!(flow.entries[0].held.is_none(), "held at tick {tick}");
                assert!(entered[1].is_none());
            }
        }
        assert!(entered[0].is_some_and(|t| t < 3 * 60), "{entered:?}");
        assert!(through.iter().all(Option::is_some), "{through:?}");
    }

    #[test]
    fn a_car_that_waits_inside_is_not_followed() {
        // From the west across, and from the east by the near turn, into one lane to the north.
        let g = cross(100.0).graph();
        let mut flow = TrafficFlow::new(60).unwrap();
        let from_west = lane_at(&g, -16.0, 1.75, 1.0, 0.0);
        let from_east = lane_at(&g, 16.0, -1.75, -1.0, 0.0);
        let north = -Vec3::Z;
        flow.insert(&g, bound(&g, 0, from_west, north)).unwrap();
        flow.insert(&g, bound(&g, 1, from_east, north)).unwrap();
        let ways = [0, 1].map(|i| {
            let c: &Car = &flow.cars[i];
            Curve::of(&g, c.lane, &c.ahead[0].unwrap().connector).unwrap()
        });
        let [_, near] = ways[0].shared(4.5, &ways[1], 4.5).unwrap();
        // The first one is 3 m over its line and the other stands before the place they share.
        for (i, in_m) in [(0, 3.0), (1, near.start_m - SLACK_M - 0.1)] {
            let c = &mut flow.cars[i];
            c.advance(c.to_piece_end_m() + in_m, 1 + i as u64, &g);
        }
        let to_join = |c: &Car| c.to_piece_end_m();
        assert!(to_join(&flow.cars[1]) < to_join(&flow.cars[0]));
        flow.step(&g);
        assert!(flow.entries[1].stop_m < 0.2);
        for _ in 0..20 * 60 {
            flow.step(&g);
        }
        assert!(flow.cars.iter().all(|c| c.turns > 0 && !c.crossing));
    }

    #[test]
    fn two_that_join_wait_for_the_one_between() {
        // Two lanes from the west join one to the east, and a street from the north crosses them.
        let mut r = Roads::default();
        let j = r.junction(0.0, 0.0);
        r.street(End::Open(-120.0, 0.0), End::At(j), TWO_ONE_WAY);
        r.street(End::At(j), End::Open(120.0, 0.0), ONE_WAY);
        r.street(End::Open(0.0, -120.0), End::At(j), ONE_WAY);
        r.street(End::At(j), End::Open(0.0, 120.0), ONE_WAY);
        let g = r.graph();
        let mut flow = TrafficFlow::new(60).unwrap();
        let west = |z| lane_at(&g, -16.0, z, 1.0, 0.0);
        let north = lane_at(&g, 0.0, -16.0, 0.0, 1.0);
        flow.insert(&g, bound(&g, 0, west(-1.75), Vec3::X)).unwrap();
        flow.insert(&g, bound(&g, 1, north, Vec3::Z)).unwrap();
        flow.insert(&g, bound(&g, 2, west(1.75), Vec3::X)).unwrap();
        // The first is 3 m over its line, and the one that crosses comes over its own behind it.
        for (i, in_m) in [(0, 3.0), (1, 0.1)] {
            let c = &mut flow.cars[i];
            c.advance(c.to_piece_end_m() + in_m, 1 + i as u64, &g);
        }
        flow.tick = 2;
        let mut both_in = 0;
        for tick in 0..30 * 60 {
            let covers = |c: &Car| c.covers.iter().flatten().any(|b| b.connector.is_some());
            let is_in = |c: &Car| c.crossing || covers(c);
            if is_in(&flow.cars[0]) && is_in(&flow.cars[1]) {
                both_in += 1;
                flow.step(&g);
                assert!(flow.entries[2].held.is_some(), "not held at tick {tick}");
            } else {
                flow.step(&g);
            }
        }
        assert!(both_in > 60, "{both_in}");
        assert!(flow.cars.iter().all(|c| c.turns > 0 && !c.crossing));
    }

    fn plain(id: u64, (lane, s_m): (LaneId, f32), speed_mps: f32) -> TrafficCar {
        TrafficCar {
            id: AgentId(id),
            seed: id,
            lane,
            s_m,
            speed_mps,
            length_m: 4.5,
            width_m: 1.8,
            driver: DriverParams::default(),
        }
    }

    /// Makes a car brake `mps2` until it stands, whatever is ahead of it.
    fn brake(c: &mut Car, mps2: f32) {
        // Where the model's pull towards the wanted speed is just that.
        let over = (1.0 + mps2 / c.driver.max_accel_m_s2).sqrt().sqrt();
        c.lane_mps = (c.speed_mps / over).max(1.0e-3);
    }

    /// Begins a change of car 0 to the left as the rules allow it, or says no.
    fn begin(flow: &mut TrafficFlow, g: &LaneGraph) -> bool {
        flow.note_pieces();
        let c = &flow.cars[0];
        let to = c.move_to(g, Side::Left).unwrap();
        let new = c.begun(g, &to, 1).unwrap();
        let may = flow.may_begin(g, 0, &new, NEEDED_MPS2);
        if may {
            flow.cars[0] = new;
        }
        may
    }

    #[test]
    fn the_one_ahead_may_stop() {
        let mut r = Roads::default();
        r.street(End::Open(0.0, 0.0), End::Open(700.0, 0.0), TWO_ONE_WAY);
        let g = r.graph();
        // At 3 m/s² the rule for the first tick is enough on the old lane. A driver may brake harder
        // than that, and then only following the one ahead there helps.
        for (what, z, mps2) in [("new", -1.75, 3.0), ("old", 1.75, 3.0), ("old", 1.75, 5.0)] {
            for tenth in 0..10 {
                let at = |x: f32, z: f32| lane_at(&g, x, z, 1.0, 0.0);
                // The nearest place ahead of it that lets it begin.
                let mut flow = (0..160)
                    .find_map(|k| {
                        let mut flow = TrafficFlow::new(60).unwrap();
                        flow.insert(&g, plain(0, at(30.0, 1.75), 11.0)).unwrap();
                        let lead = plain(1, at(37.0 + 0.25 * k as f32, z), 11.0);
                        flow.insert(&g, lead).ok()?;
                        begin(&mut flow, &g).then_some(flow)
                    })
                    .unwrap();
                // Nobody goes back for a gain.
                flow.cars
                    .iter_mut()
                    .for_each(|c| c.driver.change_threshold_m_s2 = 100.0);
                let mut watch = Watch::default();
                let mut least_m = f32::INFINITY;
                let (mut brakes, mut stood) = (false, 0);
                let limit = flow.cars[1].lane_mps;
                for tick in 0..60 * 60 {
                    let change = flow.cars[0].change;
                    let done = change.map_or(1.0, |c| c.done_m / c.length_m);
                    brakes |= done >= tenth as f32 / 10.0;
                    if brakes && stood < 600 {
                        brake(&mut flow.cars[1], mps2);
                        stood += u32::from(flow.cars[1].speed_mps < STANDING_MPS);
                    } else {
                        flow.cars[1].lane_mps = limit;
                    }
                    flow.step(&g);
                    watch.see(&g, &flow);
                    let touch = watch.touching(&flow);
                    assert_eq!(
                        touch, None,
                        "{what} {mps2}, from {tenth} tenths, tick {tick}"
                    );
                    if let Some(gap) = flow.cars[0].gap_to(&g, &flow.cars[1]) {
                        least_m = least_m.min(gap);
                    }
                    if stood >= 600 && flow.cars[0].change.is_none() {
                        break;
                    }
                }
                assert!(
                    stood >= 600 && flow.cars[0].change.is_none(),
                    "{what} {tenth}"
                );
                assert!(least_m > 0.5, "{what} {tenth}: {least_m} m");
            }
        }
    }

    #[test]
    fn promised_room_stays() {
        // Two long lorries are in the junction on their way to the right lane, which has room for
        // the two and no more. One on the left lane would have more road ahead on the right one.
        let mut r = Roads::default();
        let j = r.junction_of(0.0, 0.0, 30.0);
        r.street(End::Open(-150.0, 0.0), End::At(j), TWO_ONE_WAY);
        r.street(End::At(j), End::Open(150.0, 0.0), TWO_ONE_WAY);
        let g = r.graph();
        let run = |lorries: bool| {
            let mut flow = TrafficFlow::new(60).unwrap();
            let out = |id, s_m: f32, z| plain(id, lane_at(&g, 30.0 + s_m, z, 1.0, 0.0), 0.0);
            flow.insert(&g, out(0, 64.5, 1.75)).unwrap();
            flow.insert(&g, out(1, 48.0, -1.75)).unwrap();
            let mut waits = out(15, 24.5, -1.75);
            (waits.driver.politeness, waits.driver.change_threshold_m_s2) = (0.0, 0.0);
            flow.insert(&g, waits).unwrap();
            if lorries {
                for (id, in_m) in [(20, 28.0), (21, 1.0)] {
                    let line = lane_at(&g, -31.0, 1.75, 1.0, 0.0);
                    let mut c = plain(id, (line.0, line.1), 0.0);
                    c.length_m = 25.0;
                    flow.insert(&g, c).unwrap();
                    let c = flow.cars.last_mut().unwrap();
                    c.advance(c.to_piece_end_m() + in_m, 1, &g);
                    c.speed_mps = 3.0;
                }
            }
            let mut inside = 0;
            for _ in 0..40 * 60 {
                for k in [0, 1] {
                    flow.cars[k].lane_mps = 1.0e-3;
                }
                flow.step(&g);
                inside = inside.max(flow.stats().standing_inside);
            }
            (flow.cars[2].changes, inside)
        };
        assert_eq!(run(true), (0, 0));
        assert_eq!(run(false), (1, 0), "the lorries are what it waits for");
    }

    /// Two lanes east over a junction, and a street from the north that crosses them.
    fn two_lanes_crossed() -> LaneGraph {
        let mut r = Roads::default();
        let j = r.junction(0.0, 0.0);
        r.street(End::Open(-150.0, 0.0), End::At(j), TWO_ONE_WAY);
        r.street(End::At(j), End::Open(150.0, 0.0), TWO_ONE_WAY);
        r.street(End::Open(0.0, -150.0), End::At(j), ONE_WAY);
        r.street(End::At(j), End::Open(0.0, 150.0), ONE_WAY);
        r.graph()
    }

    #[test]
    fn a_car_between_two_lanes_holds_both() {
        let g = two_lanes_crossed();
        let mut flow = TrafficFlow::new(60).unwrap();
        let west = |x: f32, z: f32| lane_at(&g, x, z, 1.0, 0.0);
        let north = lane_at(&g, 0.0, -30.0, 0.0, 1.0);
        flow.insert(&g, bound(&g, 0, west(-32.0, 1.75), Vec3::X))
            .unwrap();
        assert!(begin(&mut flow, &g));
        // It stands half over before its line, for there is no room behind the junction.
        let c = &mut flow.cars[0];
        c.advance(16.0, 1, &g);
        c.change.as_mut().unwrap().done_m = 8.0;
        assert!(c.to_piece_end_m() < 2.5 && !c.crossing);
        for (id, x) in [(5, 19.0), (6, 26.0)] {
            flow.insert(&g, plain(id, west(x, -1.75), 0.0)).unwrap();
        }
        let next = bound(&g, 1, west(-24.0, 1.75), Vec3::X);
        flow.insert(&g, next).unwrap();
        flow.insert(&g, bound(&g, 2, north, Vec3::Z)).unwrap();
        for tick in 0..20 * 60 {
            for c in flow.cars.iter_mut().filter(|c| c.id.0 >= 5) {
                c.lane_mps = 1.0e-3;
            }
            flow.step(&g);
            assert!(flow.cars[0].change.is_some());
            assert!(flow.entries[1].held.is_some(), "not held at tick {tick}");
        }
        assert!(flow.cars[2].turns > 0, "the one that crosses waits");
        assert_eq!(flow.stats().held_by_way, 0);
    }

    #[test]
    fn a_changer_far_from_its_line_holds_it() {
        let g = two_lanes_crossed();
        let mut flow = TrafficFlow::new(60).unwrap();
        let west = |x: f32, z: f32| lane_at(&g, x, z, 1.0, 0.0);
        // It stands between two lanes 22 m from the line, behind a row that has no room to go to.
        flow.insert(&g, bound(&g, 0, west(-44.0, 1.75), Vec3::X))
            .unwrap();
        assert!(begin(&mut flow, &g));
        let c = &mut flow.cars[0];
        c.advance(8.0, 1, &g);
        c.change.as_mut().unwrap().done_m = 8.0;
        assert!((20.0..25.0).contains(&c.to_piece_end_m()));
        for (id, x) in [(5, 19.0), (6, 26.0)] {
            flow.insert(&g, plain(id, west(x, -1.75), 0.0)).unwrap();
        }
        for (id, x) in [(7, -15.0), (8, -22.0), (9, -29.0)] {
            flow.insert(&g, bound(&g, id, west(x, -1.75), Vec3::X))
                .unwrap();
        }
        let mut next = bound(&g, 1, west(-44.0, 1.75), Vec3::X);
        next.driver.max_accel_m_s2 = 6.0;
        flow.insert(&g, next).unwrap();
        let north = lane_at(&g, 0.0, -30.0, 0.0, 1.0);
        flow.insert(&g, bound(&g, 2, north, Vec3::Z)).unwrap();
        let at = |flow: &TrafficFlow, id: u64| flow.cars.iter().position(|c| c.id.0 == id);
        for tick in 0..20 * 60 {
            for c in flow.cars.iter_mut().filter(|c| c.id.0 >= 5) {
                c.lane_mps = 1.0e-3;
            }
            flow.step(&g);
            let next = at(&flow, 1).unwrap();
            assert!(flow.cars[0].change.is_some());
            assert!(
                flow.entries[next].held.is_some(),
                "it claims its way at tick {tick}"
            );
        }
        let crosses = at(&flow, 2).unwrap();
        assert!(flow.cars[crosses].turns > 0, "the one that crosses waits");
    }

    #[test]
    fn a_long_one_that_goes_round_is_seen_behind_the_one_it_passes() {
        let mut r = Roads::default();
        r.street(End::Open(0.0, 0.0), End::Open(400.0, 0.0), TWO_ONE_WAY);
        let g = r.graph();
        let on = |x: f32, z: f32| lane_at(&g, x, z, 1.0, 0.0);
        for stops in [false, true] {
            for (length_m, min_gap_m) in [(4.5, 2.0), (12.0, 2.0), (4.5, 0.5), (12.0, 0.5)] {
                let what = format!("{length_m} m, {min_gap_m} m, stops: {stops}");
                let mut flow = TrafficFlow::new(60).unwrap();
                let mut watch = Watch {
                    wider_m: 0.7,
                    ..Watch::default()
                };
                // One stands, one of 25 m goes round it from standing, one waits behind that.
                flow.insert(&g, plain(0, on(150.0, 1.75), 0.0)).unwrap();
                let mut long = plain(1, on(103.0, 1.75), 0.0);
                (long.length_m, long.driver.politeness) = (25.0, 0.0);
                long.driver.change_threshold_m_s2 = 0.0;
                flow.insert(&g, long).unwrap();
                let mut next = plain(2, on(75.0, 1.75), 0.0);
                (next.length_m, next.driver.min_gap_m) = (length_m, min_gap_m);
                next.driver.change_threshold_m_s2 = 2.0;
                flow.insert(&g, next).unwrap();
                watch.lengths = [(1, 25.0), (2, f64::from(length_m))]
                    .map(|(id, m)| (AgentId(id), m))
                    .into();
                let x = |flow: &TrafficFlow, id| flow.pose(&g, AgentId(id)).unwrap().pos.0.x;
                let mut stands = 0;
                let mut before_m = 0.0;
                for tick in 0..90 * 60 {
                    for id in [0, 3] {
                        // As if it had just changed lanes, so that it does not go too.
                        let now = flow.tick;
                        if let Some(c) = flow.cars.iter_mut().find(|c| c.id.0 == id) {
                            (c.lane_mps, c.changes, c.changed) = (1.0e-3, 1, now);
                        }
                    }
                    // Its front comes to stand just past the front of the one it goes round.
                    let there = flow.cars.iter().position(|c| c.id.0 == 3);
                    if stops && there.is_none() && stands == 0 && flow.cars[1].change.is_some() {
                        flow.insert(&g, plain(3, on(158.0, -1.75), 0.0)).unwrap();
                    }
                    if there.is_some() {
                        stands += u32::from(flow.cars[1].speed_mps < STANDING_MPS);
                        if stands == 20 * 60 {
                            assert!(x(&flow, 1) > 150.0, "{what}");
                            before_m = x(&flow, 2);
                            flow.remove(AgentId(3));
                        }
                    }
                    flow.step(&g);
                    watch.see(&g, &flow);
                    let touch = watch.touching(&flow);
                    assert_eq!(touch, None, "{what}, tick {tick}");
                    if x(&flow, 1) > 350.0 {
                        break;
                    }
                }
                assert!(x(&flow, 1) > 350.0, "{what}");
                assert_eq!(stops, stands >= 20 * 60, "{what}");
                // It goes on, up to the one that stands.
                let m = x(&flow, 2);
                assert!(m > before_m + 1.0 && m > 135.0, "{what}: {before_m} to {m}");
            }
        }
    }

    /// Three lanes to a junction, of which only the left one goes on.
    fn two_lanes_end() -> LaneGraph {
        let mut r = Roads::default();
        let j = r.junction(0.0, 0.0);
        r.street(End::Open(-350.0, 0.0), End::At(j), THREE_ONE_WAY);
        r.street(End::At(j), End::Open(0.0, -200.0), ONE_WAY);
        r.graph()
    }

    #[test]
    fn one_that_comes_late_and_fast_makes_both_changes() {
        let g = two_lanes_end();
        let mut ran = 0;
        for left_m in 40..70u8 {
            for speed_mps in 0..14u8 {
                for min_gap_m in [0.5, 2.0] {
                    let mut flow = TrafficFlow::new(60).unwrap();
                    let at = lane_at(&g, -14.0 - f32::from(left_m), 3.5, 1.0, 0.0);
                    // With this id it looks in its first tick.
                    let mut c = plain(14, at, f32::from(speed_mps));
                    c.driver.min_gap_m = min_gap_m;
                    flow.insert(&g, c).unwrap();
                    flow.step(&g);
                    if flow.cars[0].stays {
                        // It came too late.
                        continue;
                    }
                    let mut ticks = 0;
                    while flow.cars[0].turns == 0 {
                        flow.step(&g);
                        ticks += 1;
                        let c = &flow.cars[0];
                        let is_lost = c.stays || ticks > 60 * 60;
                        assert!(
                            !is_lost,
                            "{left_m} m left at {speed_mps} m/s, {min_gap_m} m: {:?}",
                            c.change
                        );
                    }
                    ran += 1;
                }
            }
        }
        assert!(ran > 400, "{ran}");
    }

    /// A place in a lane that ends: a car that stops there stands in one lane, and leaves that lane
    /// afterwards.
    #[test]
    fn a_stop_in_a_lane_that_ends() {
        let g = two_lanes_end();
        let (mut stood, mut changed) = (0, 0);
        // The place just after the front, further on, where it may be changing lanes, and so near the
        // end that it must have changed before.
        for case in 0..160u16 {
            let x = -130.0 + f32::from(case % 20) * 2.5;
            let ahead_m = [3.0, 12.0, 25.0, 60.0][usize::from(case / 20 % 4)];
            let speed_mps = f32::from(case / 80) * 9.0;
            let mut flow = TrafficFlow::new(60).unwrap();
            let c = plain(u64::from(case), lane_at(&g, x, 3.5, 1.0, 0.0), speed_mps);
            flow.insert(&g, c).unwrap();
            let to = WorldPos(DVec3::new(f64::from(x + ahead_m), 0.0, 5.0));
            let order = Order {
                to,
                stands_s: Some(8.0),
            };
            flow.set_trip(&g, AgentId(u64::from(case)), Some(order));
            let (mut there, mut ticks) = (0, 0);
            while flow.cars[0].turns == 0 {
                flow.step(&g);
                ticks += 1;
                assert!(ticks < 3 * 60 * 60, "{case}");
                there += flow
                    .ended()
                    .iter()
                    .filter(|e| e.1 == TripEnd::There)
                    .count();
                let c = &flow.cars[0];
                if c.trip.as_ref().is_some_and(Trip::stands) {
                    stood += 1;
                    assert!(c.change.is_none() && !c.asks, "{case}: {:?}", c.change);
                }
                changed += u32::from(c.change.is_some());
            }
            assert_eq!(there, 1, "{case}");
        }
        assert!(
            stood > 160 * 6 * 60 && changed > 160 * 60,
            "{stood} {changed}"
        );
    }

    /// Nine cars side by side and behind each other, each with a place of its own in a street that
    /// loses two of its three lanes: they stop, get over and leave it, and nobody stands for good.
    #[test]
    fn stops_where_lanes_end_let_all_through() {
        let g = two_lanes_end();
        let mut longest = 0;
        for seed in 0..60u64 {
            let mut rng = Rng::stream(seed, StreamId::from_name("stops"));
            let mut flow = TrafficFlow::new(60).unwrap();
            let mut watch = Watch::default();
            for k in 0..9u16 {
                let (x, z) = (
                    -90.0 - f32::from(k / 3) * 12.0,
                    f32::from(k % 3) * 3.5 - 3.5,
                );
                let id = seed * 9 + u64::from(k);
                flow.insert(&g, plain(id, lane_at(&g, x, z, 1.0, 0.0), 0.0))
                    .unwrap();
                let to_x = f64::from(x + 2.0 + rng.f32() * (-18.0 - x));
                let order = Order {
                    to: WorldPos(DVec3::new(to_x, 0.0, f64::from(z))),
                    stands_s: Some(10.0),
                };
                flow.set_trip(&g, AgentId(id), Some(order));
            }
            let (mut ticks, mut there) = (0, 0);
            while !flow.cars.is_empty() {
                flow.step(&g);
                ticks += 1;
                let left = flow.cars.len();
                assert!(ticks < 20 * 60 * 60, "{seed}: {left} left");
                watch.see(&g, &flow);
                assert_eq!(watch.touching(&flow), None, "{seed}, tick {ticks}");
                there += flow
                    .ended()
                    .iter()
                    .filter(|e| e.1 == TripEnd::There)
                    .count();
                let gone = flow.cars.iter().filter(|c| c.turns > 0 && !c.crossing);
                for id in gone.map(|c| c.id).collect::<Vec<_>>() {
                    if flow.pose(&g, id).unwrap().pos.0.z < -100.0 {
                        flow.remove(id);
                        watch.trails.remove(&id);
                    }
                }
            }
            longest = longest.max(ticks);
            assert!(there >= 7, "{seed}: {there}");
        }
        println!("all through in {} s at most", longest / 60);
    }

    /// A long one whose place is just behind a junction stands where its rear is out of it, and
    /// that is there.
    #[test]
    fn a_long_one_stops_behind_a_junction() {
        let mut r = Roads::default();
        let j = r.junction(0.0, 0.0);
        r.street(End::Open(-300.0, 0.0), End::At(j), ONE_WAY);
        r.street(End::At(j), End::Open(300.0, 0.0), ONE_WAY);
        let g = r.graph();
        let mut flow = TrafficFlow::new(60).unwrap();
        let mut c = plain(0, lane_at(&g, -100.0, 0.0, 1.0, 0.0), 0.0);
        c.length_m = 18.0;
        flow.insert(&g, c).unwrap();
        let order = Order {
            to: WorldPos(DVec3::new(15.0, 0.0, 3.0)),
            stands_s: Some(5.0),
        };
        flow.set_trip(&g, AgentId(0), Some(order));
        let mut there_at = None;
        for tick in 0..2 * 60 * 60 {
            flow.step(&g);
            if !flow.ended().is_empty() {
                assert_eq!(flow.ended(), [(AgentId(0), TripEnd::There)]);
                assert_eq!((there_at, flow.cars[0].to_be_out_m()), (None, 0.0));
                there_at = Some(tick);
            }
        }
        assert!(there_at.is_some());
        assert!(flow.cars[0].trip.is_none());
    }

    fn to(x: f64, z: f64) -> Option<Order> {
        Some(Order {
            to: WorldPos(DVec3::new(x, 0.0, z)),
            stands_s: None,
        })
    }

    fn planned(flow: &TrafficFlow) -> bool {
        let trip = flow.cars[0].trip.as_ref();
        trip.is_some_and(|trip| trip.shown(false).junctions_left.is_some())
    }

    #[test]
    fn a_place_that_no_way_leads_to() {
        let mut r = grid(20, 100.0);
        r.street(
            End::Open(600.0, -200.0),
            End::Open(1_200.0, -200.0),
            TWO_WAY,
        );
        let g = r.graph();
        let mut flow = TrafficFlow::new(60).unwrap();
        let from = lane_at(&g, 930.0, 1.75, 1.0, 0.0);
        flow.insert(&g, plain(0, from, 0.0)).unwrap();
        flow.set_trip(&g, AgentId(0), to(950.0, -205.0));
        let (mut searches, mut ticks, mut longest, mut moved_m) = (0, 0, 0, 0.0f32);
        let (mut had, mut in_a_row) = (false, 0);
        while flow.ended().is_empty() {
            flow.step(&g);
            ticks += 1;
            assert!(ticks < 10 * 60 * 60);
            moved_m += flow.cars[0].speed_mps / 60.0;
            let has = flow.ways.car().is_some();
            searches += u32::from(has && !had);
            in_a_row = if has { in_a_row + 1 } else { 0 };
            (had, longest) = (has, longest.max(in_a_row));
        }
        println!(
            "gave up after {} s, {searches} searches, the longest {longest} ticks",
            ticks / 60
        );
        assert_eq!(flow.ended(), [(AgentId(0), TripEnd::GaveUp)]);
        assert!(searches >= 6 && longest > 1);
        // It drove on all the while, but for the junctions.
        assert!(moved_m > 3.0 * ticks as f32 / 60.0, "{moved_m} m");
    }

    /// A search that begins again and again because chunks come and go keeps nobody else waiting.
    #[test]
    fn a_dropped_search_goes_behind_the_others() {
        let mut r = grid(20, 100.0);
        r.street(
            End::Open(600.0, -200.0),
            End::Open(1_200.0, -200.0),
            TWO_WAY,
        );
        let mut chunks = r.chunks();
        let far = crate::roads::chunk_at(1_800.0, 1_800.0);
        let mut g = crate::roads::graph_of(chunks.clone());
        chunks.retain(|chunk| chunk.key == far);
        let mut flow = TrafficFlow::new(60).unwrap();
        // The long search takes more ticks than a chunk stays.
        flow.ways.nodes = 500;
        for (id, x, place) in [(0, 930.0, to(950.0, -205.0)), (1, 730.0, to(750.0, 206.0))] {
            let from = lane_at(&g, x, 1.75, 1.0, 0.0);
            flow.insert(&g, plain(id, from, 0.0)).unwrap();
            flow.set_trip(&g, AgentId(id), place);
            flow.step(&g);
        }
        let mut ticks = 0;
        let has_plan = |flow: &TrafficFlow| {
            let trip = flow.trip(AgentId(1)).unwrap();
            trip.junctions_left.is_some()
        };
        while !has_plan(&flow) {
            if ticks % 5 == 0 && !g.remove_chunk(far) {
                g.insert_chunk(chunks[0].clone()).unwrap();
            }
            flow.step(&g);
            ticks += 1;
            assert!(ticks < 30);
        }
        println!("the other one plans after {ticks} ticks");
    }

    #[test]
    fn the_hash_has_the_search() {
        let g = grid(6, 200.0).graph();
        let mut flow = TrafficFlow::new(60).unwrap();
        flow.ways.nodes = 0;
        let from = lane_at(&g, 30.0, 1.75, 1.0, 0.0);
        flow.insert(&g, plain(0, from, 0.0)).unwrap();
        flow.set_trip(&g, AgentId(0), to(650.0, 806.0));
        for _ in 0..3 {
            flow.step(&g);
        }
        let mut stopped = flow.clone();
        assert_eq!(flow.state_hash(), stopped.state_hash());
        assert!(stopped.ways.car().is_some());
        stopped.ways.stop();
        assert_ne!(flow.state_hash(), stopped.state_hash());
    }

    #[test]
    fn a_long_way_round_is_found() {
        // The street is 300 m from the town, and 5 km along the only road there.
        let mut r = grid(20, 100.0);
        let (east, north) = (r.junction(4_000.0, 0.0), r.junction(4_000.0, -300.0));
        r.street(End::At(19), End::At(east), TWO_WAY);
        r.street(End::At(east), End::At(north), TWO_WAY);
        r.street(End::At(north), End::Open(700.0, -300.0), TWO_WAY);
        let g = r.graph();
        for nodes in [2_000, 50] {
            let mut flow = TrafficFlow::new(60).unwrap();
            flow.ways.nodes = nodes;
            let from = lane_at(&g, 920.0, 1.75, 1.0, 0.0);
            flow.insert(&g, plain(0, from, 0.0)).unwrap();
            flow.set_trip(&g, AgentId(0), to(950.0, -306.0));
            let mut searched = 0;
            while !planned(&flow) {
                flow.step(&g);
                searched += u32::from(flow.ways.car().is_some());
                assert!(searched < 600 && flow.cars[0].trip.is_some());
            }
            let mut ticks = 0;
            while flow.ended().is_empty() {
                flow.step(&g);
                ticks += 1;
                assert!(ticks < 20 * 60 * 60);
            }
            println!(
                "{nodes} nodes a tick: {searched} ticks to search, there after {} s",
                ticks / 60
            );
            assert_eq!(flow.ended(), [(AgentId(0), TripEnd::There)]);
            assert!(searched >= 1);
        }
    }

    #[test]
    fn a_plan_for_a_street_that_is_behind() {
        let mut g = grid(6, 200.0).graph();
        let begun = |g: &LaneGraph, x: f32, nodes: u32| {
            let mut flow = TrafficFlow::new(60).unwrap();
            flow.ways.nodes = nodes;
            let from = lane_at(g, x, 1.75, 1.0, 0.0);
            flow.insert(g, plain(0, from, 0.0)).unwrap();
            flow.set_trip(g, AgentId(0), to(650.0, 806.0));
            while flow.ways.car().is_none() {
                flow.step(g);
                assert!(flow.tick < 60);
            }
            flow
        };
        let plans = |flow: &mut TrafficFlow, g: &LaneGraph| {
            flow.ways.nodes = 2_000;
            let mut ticks = 0;
            while !planned(flow) {
                flow.step(g);
                ticks += 1;
                assert!(ticks < 60 * 60);
            }
            assert_eq!(flow.cars[0].trip.as_ref().unwrap().in_vain(), 0);
            ticks
        };
        // It is too near its line when the search is done, or in another street before it is.
        for is_done in [true, false] {
            let mut flow = begun(&g, 130.0, 0);
            let street = g.lane(flow.cars[0].lane).unwrap().key();
            while flow.cars[0].may_draw_anew() {
                flow.step(&g);
            }
            flow.ways.nodes = if is_done { 2_000 } else { 0 };
            let mut ticks = 0;
            while flow.ways.car().is_some() {
                assert!(!planned(&flow) && ticks < 60 * 60);
                flow.step(&g);
                ticks += 1;
            }
            assert_eq!(ticks == 1, is_done);
            assert!(!planned(&flow));
            plans(&mut flow, &g);
            let now = g.lane(flow.cars[0].lane).unwrap().key();
            assert_ne!((street.road, street.reverse), (now.road, now.reverse));
        }
        // Another trip, though to the same place.
        let mut flow = begun(&g, 30.0, 0);
        flow.set_trip(&g, AgentId(0), to(650.0, 806.0));
        assert_eq!(flow.ways.car(), None);
        assert!(plans(&mut flow, &g) <= 3);
        // None.
        let mut flow = begun(&g, 30.0, 0);
        flow.set_trip(&g, AgentId(0), None);
        assert_eq!(flow.ways.car(), None);
        // Taken out, and another with its number comes in.
        let mut flow = begun(&g, 30.0, 0);
        assert!(flow.remove(AgentId(0)));
        assert_eq!(flow.ways.car(), None);
        let from = lane_at(&g, 30.0, 401.75, 1.0, 0.0);
        flow.insert(&g, plain(0, from, 0.0)).unwrap();
        flow.set_trip(&g, AgentId(0), to(350.0, 6.0));
        assert!(plans(&mut flow, &g) <= 3);
        // A chunk goes.
        let mut flow = begun(&g, 30.0, 0);
        assert!(g.remove_chunk(crate::roads::chunk_at(1_000.0, 1_000.0)));
        flow.step(&g);
        assert_eq!(flow.ways.car(), None);
        assert!(plans(&mut flow, &g) <= 3);
    }

    #[test]
    fn a_street_that_loses_two_lanes_lets_all_through() {
        let g = two_lanes_end();
        let mut cases = Vec::new();
        for length_m in [4.5, 12.0] {
            for min_gap_m in [0.5, 2.0] {
                cases.extend([3u16, 30].map(|cars| (length_m, min_gap_m, cars)));
            }
        }
        for (length_m, min_gap_m, cars) in cases {
            let what = format!("{cars} cars of {length_m} m, {min_gap_m} m");
            let mut flow = TrafficFlow::new(60).unwrap();
            let mut watch = Watch::default();
            let every_m = if cars > 3 { length_m + 5.0 } else { 40.0 };
            let mut x = -85.0;
            for k in 0..u64::from(cars) {
                let z = (k % 3) as f32 * 3.5 - 3.5;
                let mut c = plain(k, lane_at(&g, x, z, 1.0, 0.0), 0.0);
                if c.s_m < length_m {
                    // It would lie over the edge of a cell.
                    x -= every_m;
                    c = plain(k, lane_at(&g, x, z, 1.0, 0.0), 0.0);
                }
                (c.length_m, c.driver.min_gap_m) = (length_m, min_gap_m);
                watch.lengths.insert(c.id, f64::from(length_m));
                flow.insert(&g, c).unwrap();
                if k % 3 == 2 {
                    x -= every_m;
                }
            }
            let needy = flow.cars.iter().filter_map(|c| c.need);
            assert_eq!(needy.filter(|n| n.1 == 2).count(), usize::from(cars / 3));
            let mut stuck = BTreeMap::new();
            let (mut longest, mut ticks) = (0, 0);
            while !flow.cars.is_empty() {
                ticks += 1;
                assert!(ticks < 15 * 60 * 60, "{what}: {} left", flow.cars.len());
                flow.step(&g);
                watch.see(&g, &flow);
                assert_eq!(watch.touching(&flow), None, "{what}, tick {ticks}");
                assert_eq!(flow.at_end(), [], "{what}, tick {ticks}");
                assert!(flow.cars.iter().all(|c| !c.stays), "{what}, tick {ticks}");
                for (i, c) in flow.cars.iter().enumerate() {
                    let ahead = flow.ahead_on(&g, i, c.lane, c.s_m, 30.0);
                    let old = c.beside.and_then(|b| {
                        let s_m = c.beside_m(&b);
                        flow.ahead_on(&g, i, b.lane, s_m, 30.0)
                    });
                    let stands = c.change.is_some() && c.speed_mps < STANDING_MPS;
                    let ticks = stuck.entry(c.id).or_insert(0);
                    let is_stuck = stands && ahead.is_none() && old.is_none();
                    *ticks = if is_stuck { *ticks + 1 } else { 0 };
                    longest = longest.max(*ticks);
                }
                // They are gone before the end of the street, which would hold them up.
                let gone = flow.cars.iter().filter(|c| c.turns > 0 && !c.crossing);
                for id in gone.map(|c| c.id).collect::<Vec<_>>() {
                    let pos = flow.pose(&g, id).unwrap().pos;
                    if pos.0.z < -100.0 {
                        flow.remove(id);
                        watch.trails.remove(&id);
                    }
                }
            }
            let stood_s = watch.longest_stand / 60;
            println!("{what}: all through in {} s, longest stand {stood_s} s, alone between two lanes {longest} ticks", ticks / 60);
            assert!(longest < 60 * 60, "{what}: {longest} ticks");
        }
    }

    #[test]
    fn nobody_is_asked_for_ever() {
        // From a junction to one with a way out from the left lane only, 40 m further.
        let mut r = Roads::default();
        let (j, k) = (r.junction(0.0, 0.0), r.junction(68.0, 0.0));
        r.street(End::Open(-150.0, 0.0), End::At(j), TWO_ONE_WAY);
        r.street(End::At(j), End::At(k), TWO_ONE_WAY);
        r.street(End::At(k), End::Open(68.0, -150.0), ONE_WAY);
        let g = r.graph();
        let run = |stuck: bool| {
            let mut flow = TrafficFlow::new(60).unwrap();
            let on = |s_m: f32, z| lane_at(&g, 14.0 + s_m, z, 1.0, 0.0);
            flow.insert(&g, plain(0, on(21.0, 1.75), 0.0)).unwrap();
            flow.insert(&g, plain(1, on(11.0, -1.75), 0.0)).unwrap();
            assert!(flow.cars[0].need.is_some());
            flow.cars[0].asks = true;
            flow.cars[0].stood_s = 5.0;
            if stuck {
                // It takes the road that the one that asks would leave too little of.
                let line = lane_at(&g, -15.0, -1.75, 1.0, 0.0);
                let mut c = plain(2, line, 0.0);
                c.length_m = 25.0;
                flow.insert(&g, c).unwrap();
                let c = &mut flow.cars[2];
                c.advance(c.to_piece_end_m() + 5.0, 1, &g);
            }
            let mut lets_s = 0.0;
            for _ in 0..30 * 60 {
                if stuck {
                    flow.cars[2].ahead[0].as_mut().unwrap().connector_mps = 1.0e-3;
                }
                flow.step(&g);
                lets_s += f32::from(u8::from(flow.cars[1].lets_in.is_some())) / 60.0;
            }
            (lets_s, flow.cars[0].changes, flow.cars[1].turns)
        };
        let (lets_s, changes, turns) = run(true);
        assert!((9.9..10.2).contains(&lets_s), "{lets_s} s");
        assert_eq!(changes, 0);
        assert!(turns > 0, "it drives on");
        let (lets_s, changes, _) = run(false);
        assert!(lets_s < 5.0 && changes == 1, "{lets_s} s, {changes}");
    }

    #[test]
    fn one_that_lets_another_in_keeps_to_it() {
        // Two lanes, of which only the left one goes on.
        let mut r = Roads::default();
        let (j, k) = (r.junction(0.0, 0.0), r.junction(68.0, 0.0));
        r.street(End::Open(-150.0, 0.0), End::At(j), TWO_ONE_WAY);
        r.street(End::At(j), End::At(k), TWO_ONE_WAY);
        r.street(End::At(k), End::Open(68.0, -150.0), ONE_WAY);
        let g = r.graph();
        let mut flow = TrafficFlow::new(60).unwrap();
        let on = |s_m: f32, z| lane_at(&g, 14.0 + s_m, z, 1.0, 0.0);
        flow.insert(&g, plain(0, on(21.0, 1.75), 0.0)).unwrap();
        flow.cars[0].asks = true;
        flow.cars[0].stood_s = 5.0;
        // One stands beside it and shuts the gap ahead for 20 s, another comes from behind.
        flow.insert(&g, plain(1, on(25.0, -1.75), 0.0)).unwrap();
        flow.insert(&g, plain(2, lane_at(&g, -30.0, -1.75, 1.0, 0.0), 8.0))
            .unwrap();
        let mut lets = 0;
        for tick in 0..40 * 60 {
            if tick < 20 * 60 {
                flow.cars[1].lane_mps = 1.0e-3;
            } else {
                flow.cars[1].lane_mps = 13.9;
            }
            flow.step(&g);
            if flow.cars[0].changes > 0 {
                break;
            }
            let is_let_in = flow.cars[2].lets_in.is_some();
            assert!(is_let_in || lets == 0, "it drives on at tick {tick}");
            lets += u32::from(is_let_in);
        }
        assert!(lets > 12 * 60, "{lets} ticks");
        assert_eq!(flow.cars[0].changes, 1);
    }

    #[test]
    fn one_that_asks_ends_the_room() {
        let g = two_lanes_crossed();
        let mut flow = TrafficFlow::new(60).unwrap();
        let west = |x: f32| lane_at(&g, x, -1.75, 1.0, 0.0);
        flow.insert(&g, bound(&g, 0, west(-20.0), Vec3::X)).unwrap();
        flow.insert(&g, plain(1, lane_at(&g, 35.0, 1.75, 1.0, 0.0), 0.0))
            .unwrap();
        flow.note_pieces();
        flow.cars[1].need = Some((Side::Left, 1));
        // Its back is 16.5 m along the street, where a car needs 7.5 m.
        let lane = west(35.0).0;
        for (asks, promised_m, fits) in [(true, 8.9, true), (true, 9.1, false), (false, 9.1, true)]
        {
            flow.cars[1].asks = asks;
            flow.let_in(&g);
            assert_eq!(
                flow.fits(&g, &flow.cars[0], lane, promised_m),
                fits,
                "{promised_m}"
            );
        }
    }

    /// A street of one or two lanes one way with a parking lane on both sides, and the places at the
    /// kerb on its right for a car of [`plain`].
    fn street_with_places(lanes: crate::roads::Lanes) -> (LaneGraph, Vec<KerbPlace>) {
        let mut r = Roads::default();
        r.parking = true;
        r.street(End::Open(-240.0, 0.0), End::Open(240.0, 0.0), lanes);
        let g = r.graph();
        let mut places = Vec::new();
        let right = lanes.iter().map(|l| l.0).fold(f32::MIN, f32::max);
        for (id, lane) in g.lanes() {
            let at = lane.point_at(0.0);
            if lane.kind() != LaneKind::Parking || at.0.z < f64::from(right) {
                continue;
            }
            let (car_lane, _) = lane_at(&g, at.0.x as f32 + 20.0, right, 1.0, 0.0);
            let mut spots = Vec::new();
            crate::parking::spots_of(lane, [true; 2], &[], &mut spots);
            places.extend(spots.windows(3).filter_map(|three| {
                KerbPlace::in_spots(
                    (id, lane),
                    (car_lane, g.lane(car_lane)?),
                    [&three[0], &three[1], &three[2]],
                    [4.5, 1.8],
                    3.0,
                )
            }));
        }
        assert!(places.len() > 40, "{}", places.len());
        (g, places)
    }

    /// Puts a car at the kerb that is to pull out.
    fn put_at_kerb(flow: &mut TrafficFlow, g: &LaneGraph, id: u64, place: KerbPlace) -> bool {
        if flow
            .insert(g, plain(id, (place.car_lane, place.stands_m), 0.0))
            .is_err()
        {
            return false;
        }
        let at = flow.cars.binary_search_by_key(&AgentId(id), |c| c.id);
        let c = &mut flow.cars[at.unwrap()];
        c.kerb = Some(AtKerb {
            step: Step::Stands,
            stays: false,
            came_m: place.ends_m - kerb::CURVE_M,
            ..AtKerb::coming(place)
        });
        (c.lane, c.s_m) = (place.lane, place.stands_m);
        c.link(g);
        true
    }

    /// Who changes lanes right behind a car that pulls out would have its tail in that one's lane
    /// for as long as it has to stand beside it.
    #[test]
    fn nobody_goes_round_one_that_pulls_out_without_room_to_be_over() {
        let (g, places) = street_with_places(TWO_ONE_WAY);
        for pulls in [true, false] {
            for (behind_m, room) in [(19.0, false), (22.0, true)] {
                let mut flow = TrafficFlow::new(60).unwrap();
                let place = places[20];
                let back_m = place.stands_m - 4.5;
                let own = plain(0, (place.car_lane, back_m - behind_m), 1.0);
                flow.insert(&g, own).unwrap();
                if pulls {
                    assert!(put_at_kerb(&mut flow, &g, 1, place));
                    let c = &flow.cars[1];
                    let kerb = c.kerb.unwrap();
                    flow.cars[1] = c.pulls_out(&g, &kerb, 1).unwrap();
                } else {
                    let stands = plain(1, (place.car_lane, place.stands_m), 0.0);
                    flow.insert(&g, stands).unwrap();
                }
                let may = begin(&mut flow, &g);
                assert_eq!(may, room || !pulls, "{pulls} {behind_m}");
            }
        }
    }

    /// Cars that pull in and out while the ones ahead brake as hard as they can and stand for good,
    /// others change lanes and new ones come: each one that begins gets over.
    #[test]
    fn one_that_begins_gets_over() {
        let towns = [ONE_WAY, TWO_ONE_WAY].map(street_with_places);
        let run = |seed: u64| {
            let (g, places) = &towns[(seed % 2) as usize];
            let mut rng = Rng::stream(seed, StreamId::from_name("kerb"));
            let mut flow = TrafficFlow::new(60).unwrap();
            let mut watch = Watch::default();
            // Some at the kerb, one that comes, and others about them.
            let first = rng.range_u32(0..places.len() as u32 / 2) as usize;
            let mut at = first;
            for id in 0..3 {
                at += 3 + rng.range_u32(0..3) as usize;
                if let Some(place) = places.get(at) {
                    put_at_kerb(&mut flow, g, id, *place);
                }
            }
            let x_of = |place: &KerbPlace| {
                let lane = g.lane(place.car_lane).unwrap();
                lane.point_at(place.begins_m).0.x as f32
            };
            let near_x = x_of(&places[first]);
            let z = if seed.is_multiple_of(2) {
                [0.0; 2]
            } else {
                [-1.75, 1.75]
            };
            let comes = |flow: &mut TrafficFlow, rng: &mut Rng, id: u64| {
                let x = (near_x + rng.f32() * 120.0 - 50.0).clamp(-230.0, 230.0);
                let z = z[rng.range_u32(0..2) as usize];
                let mut car = plain(id, lane_at(g, x, z, 1.0, 0.0), rng.f32() * 13.0);
                car.driver.desired_speed_factor = 0.4 + rng.f32() * 0.8;
                car.driver.min_gap_m = 1.0 + rng.f32() * 3.0;
                car.driver.max_accel_m_s2 = 1.0 + rng.f32() * 2.0;
                flow.insert(g, car).is_ok()
            };
            for id in 3..9 {
                comes(&mut flow, &mut rng, id);
            }
            let stops_at = [0; 2].map(|_| 60 * rng.range_u32(0..20));
            let mut pulls: BTreeMap<AgentId, u32> = BTreeMap::new();
            let (mut over, mut longest) = ([0u32; 2], 0);
            for tick in 0..45 * 60u32 {
                // Whoever drives may be sent to a place ahead.
                if tick % 10 == 0 && !flow.cars.is_empty() {
                    let held = flow.cars.iter().filter_map(|c| c.kerb.as_ref());
                    let held: Vec<SpotKey> = held.flat_map(AtKerb::holds).collect();
                    let i = rng.range_u32(0..flow.cars.len() as u32) as usize;
                    let c = &mut flow.cars[i];
                    let slows_m = (c.speed_mps * c.speed_mps - 9.0).max(6.0) / 4.0;
                    let mut near = places.iter().filter(|place| {
                        c.to_begin_m(g, place)
                            .is_some_and(|m| m > slows_m && m < 60.0)
                            && !AtKerb::coming(**place).holds().any(|s| held.contains(&s))
                    });
                    if c.kerb.is_none() && c.change.is_none() {
                        c.kerb = near.next().map(|place| AtKerb::coming(*place));
                    }
                }
                if tick % 60 == 0 && tick > 0 {
                    comes(&mut flow, &mut rng, 9 + u64::from(tick / 60));
                }
                for c in &mut flow.cars {
                    let stops = stops_at.get(c.id.0 as usize % 7);
                    if stops.is_some_and(|at| tick >= *at) && c.kerb.is_none() {
                        brake(c, 8.0);
                        (c.changes, c.changed) = (1, flow.tick);
                    }
                }
                let before: Vec<_> = flow.cars.iter().map(|c| (c.id, c.is_pulling())).collect();
                flow.step(g);
                for (id, was) in before {
                    let c = flow.cars.iter().find(|c| c.id == id).unwrap();
                    if c.is_pulling() {
                        let took = pulls.entry(id).or_default();
                        *took += 1;
                        assert!(*took <= 600, "{seed}: {id:?} {:?} {:?}", c.kerb, c.change);
                    } else if was {
                        longest = longest.max(pulls.remove(&id).unwrap_or(0));
                        over[usize::from(!c.stands_at_kerb())] += 1;
                    }
                }
                watch.see(g, &flow);
                if tick % 6 == 0 {
                    assert_eq!(watch.touching(&flow), None, "{seed}, tick {tick}");
                }
                for id in flow.at_end.clone() {
                    flow.remove(id);
                }
            }
            (over, longest)
        };
        let results: Vec<_> = std::thread::scope(|scope| {
            let run = &run;
            let part = |k: u64| scope.spawn(move || (0..500).map(|n| run(4 * n + k)).collect());
            let parts: Vec<_> = (0..4).map(part).collect();
            parts
                .into_iter()
                .flat_map(|p| -> Vec<([u32; 2], u32)> { p.join().unwrap() })
                .collect()
        });
        let sum = |k: usize| results.iter().map(|r| r.0[k]).sum::<u32>();
        let longest = results.iter().map(|r| r.1).max().unwrap();
        println!(
            "{} in and {} out, {:.1} s at most",
            sum(0),
            sum(1),
            longest as f32 / 60.0
        );
        assert!(sum(0) >= 2_000 && sum(1) >= 2_000);
    }

    /// A car of the list of parked ones, in the spot `at` of a street.
    #[derive(Clone, Copy, Debug)]
    struct Listed {
        at: usize,
        /// Along the road and to the right of the middle of its lane.
        off_m: [f32; 2],
        length_m: f32,
    }

    /// 2,000 streets in which parked cars pull out (POP-31), with others parked ahead of them. Whoever
    /// drives brakes hard, changes lanes, pulls in ahead or comes alive, and more cars park. Each one
    /// that begins gets over.
    #[test]
    fn one_that_begins_gets_over_from_the_list() {
        const LONG_M: [f32; 2] = [3.9, 5.2];
        let towns = [ONE_WAY, TWO_ONE_WAY].map(|lanes| {
            let (g, places) = street_with_places(lanes);
            // The spots of the lane those places are on, by lane.
            let mut spots = Vec::new();
            for (id, lane) in g.lanes() {
                let place = places.iter().find(|place| place.lane == id);
                let mut own = Vec::new();
                crate::parking::spots_of(lane, [true; 2], &[], &mut own);
                spots.extend(place.iter().flat_map(|place| {
                    let of = |spot: crate::parking::Spot| (id, place.car_lane, spot);
                    own.iter().copied().map(of).collect::<Vec<_>>()
                }));
            }
            spots.sort_by_key(|(_, _, spot)| spot.index);
            (g, places, spots)
        });
        let run = |seed: u64| {
            let (g, places, spots) = &towns[(seed % 2) as usize];
            let mut rng = Rng::stream(seed, StreamId::from_name("leaving"));
            let mut flow = TrafficFlow::new(60).unwrap();
            let mut watch = Watch::default();
            let key = |at: usize| {
                let (lane, _, spot) = &spots[at];
                SpotKey {
                    lane: g.lane(*lane).unwrap().key(),
                    index: spot.index,
                }
            };
            let front_of = |car: &Listed| {
                let (lane, _, spot) = &spots[car.at];
                let middle_m = g.lane(*lane).unwrap().project(spot.middle).0 + car.off_m[0];
                middle_m + car.length_m / 2.0
            };
            let x_of = |car: &Listed| spots[car.at].2.middle.0.x + f64::from(car.off_m[0]);
            // Those that stand there, and half of the time more come where nobody holds the spot.
            let first = rng.range_u32(6..spots.len() as u32 - 26) as usize;
            let share = 0.2 + 0.5 * rng.f32();
            let parks = |rng: &mut Rng, at: usize| {
                let length_m = LONG_M[0] + rng.f32() * (LONG_M[1] - LONG_M[0]);
                let along = ((6.0 - length_m) / 2.0 - 0.3).clamp(0.0, 0.25);
                Listed {
                    at,
                    off_m: [along, 0.2].map(|m| m * (2.0 * rng.f32() - 1.0)),
                    length_m,
                }
            };
            let mut parked: Vec<Listed> = Vec::new();
            for at in first..first + 20 {
                if rng.f32() < share {
                    parked.push(parks(&mut rng, at));
                }
            }
            let near_x = spots[first].2.middle.0.x as f32;
            let z = if seed.is_multiple_of(2) {
                [0.0; 2]
            } else {
                [-1.75, 1.75]
            };
            let comes = |flow: &mut TrafficFlow, rng: &mut Rng, id: u64| {
                let x = (near_x + rng.f32() * 160.0 - 50.0).clamp(-230.0, 230.0);
                let z = z[rng.range_u32(0..2) as usize];
                let mut car = plain(id, lane_at(g, x, z, 1.0, 0.0), rng.f32() * 13.0);
                car.driver.desired_speed_factor = 0.4 + rng.f32() * 0.8;
                car.driver.min_gap_m = 1.0 + rng.f32() * 3.0;
                car.driver.max_accel_m_s2 = 1.0 + rng.f32() * 2.0;
                let _ = flow.insert(g, car);
            };
            for id in 3..9 {
                comes(&mut flow, &mut rng, id);
            }
            let stops_at = [0; 2].map(|_| 60 * rng.range_u32(0..20));
            let mut leaves: BTreeMap<AgentId, u32> = BTreeMap::new();
            let (mut left, mut longest) = (0, 0);
            for tick in 0..30 * 60u32 {
                // One of the list tries.
                if tick % 6 == 0 && !parked.is_empty() {
                    let i = rng.range_u32(0..parked.len() as u32) as usize;
                    let car = parked[i];
                    let (lane, car_lane, spot) = &spots[car.at];
                    let ahead = parked.iter().filter(|other| other.at > car.at);
                    let ahead = ahead.min_by_key(|other| other.at);
                    let nose = x_of(&car) + f64::from(car.length_m / 2.0);
                    let free_m = ahead.map_or(f64::INFINITY, |other| {
                        x_of(other) - f64::from(other.length_m / 2.0) - nose
                    });
                    let mut keeps = [spot.index; 3];
                    let mut is_free = free_m >= f64::from(sweeps_m(car.length_m));
                    for k in 1..3 {
                        if car.at + k >= spots.len() || parked.iter().any(|o| o.at == car.at + k) {
                            break;
                        }
                        is_free &= !flow.holds(key(car.at + k));
                        keeps[k] = spots[car.at + k].2.index;
                    }
                    let new = plain(100 + u64::from(tick), (*lane, front_of(&car)), 0.0);
                    let new = TrafficCar {
                        length_m: car.length_m,
                        ..new
                    };
                    let place = KerbPlace::to_leave(
                        (*lane, g.lane(*lane).unwrap()),
                        (*car_lane, g.lane(*car_lane).unwrap()),
                        keeps,
                        new.s_m,
                        car.length_m,
                        new.driver.min_gap_m + CREEP_M,
                    );
                    if let Some(place) = place.filter(|_| is_free)
                        && let Some(joins) =
                            flow.may_leave_kerb(g, &new, AtKerb::leaving(place), car.off_m[1])
                    {
                        watch.lengths.insert(new.id, f64::from(car.length_m));
                        leaves.insert(new.id, 0);
                        flow.joins(joins);
                        parked.swap_remove(i);
                    }
                }
                // Another one parks.
                if tick % 20 == 0 {
                    let at = first + rng.range_u32(0..20) as usize;
                    if !parked.iter().any(|car| car.at == at) && !flow.holds(key(at)) {
                        parked.push(parks(&mut rng, at));
                    }
                }
                // Whoever drives may be sent to a place ahead that nobody has.
                if tick % 10 == 0 && !flow.cars.is_empty() {
                    let i = rng.range_u32(0..flow.cars.len() as u32) as usize;
                    let c = &flow.cars[i];
                    let slows_m = (c.speed_mps * c.speed_mps - 9.0).max(6.0) / 4.0;
                    let mut near = places.iter().filter(|place| {
                        let is_free = |spot: SpotKey| {
                            !flow.holds(spot) && !parked.iter().any(|car| key(car.at) == spot)
                        };
                        c.to_begin_m(g, place)
                            .is_some_and(|m| m > slows_m && m < 60.0)
                            && AtKerb::coming(**place).holds().all(is_free)
                    });
                    let place = near.next().copied();
                    let c = &mut flow.cars[i];
                    if c.kerb.is_none() && c.change.is_none() && c.length_m == 4.5 {
                        c.kerb = place.map(AtKerb::coming);
                    }
                }
                if tick % 60 == 0 && tick > 0 {
                    comes(&mut flow, &mut rng, 9 + u64::from(tick / 60));
                }
                for c in &mut flow.cars {
                    let stops = stops_at.get(c.id.0 as usize % 7);
                    if stops.is_some_and(|at| tick >= *at) && c.kerb.is_none() {
                        brake(c, 8.0);
                        (c.changes, c.changed) = (1, flow.tick);
                    }
                }
                flow.step(g);
                for (id, took) in std::mem::take(&mut leaves) {
                    let c = flow.cars.iter().find(|c| c.id == id).unwrap();
                    if c.is_pulling() {
                        assert!(took < 480, "{seed}: {id:?} {:?} {:?}", c.kerb, c.change);
                        leaves.insert(id, took + 1);
                    } else {
                        assert_eq!(c.aside_m, 0.0);
                        left += 1;
                        longest = longest.max(took + 1);
                    }
                }
                watch.see(g, &flow);
                if tick % 6 == 0 {
                    assert_eq!(watch.touching(&flow), None, "{seed}, tick {tick}");
                    for car in &parked {
                        let z = spots[car.at].2.middle.0.z + f64::from(car.off_m[1]);
                        let half = f64::from(car.length_m / 2.0);
                        let who = watch.touches(&flow, (x_of(car), z), (1.0, 0.0), half);
                        assert_eq!(who, None, "{seed}, tick {tick}: {car:?}");
                    }
                }
                for id in flow.at_end.clone() {
                    flow.remove(id);
                }
            }
            (left, longest)
        };
        let results: Vec<(u32, u32)> = std::thread::scope(|scope| {
            let run = &run;
            let part = |k: u64| scope.spawn(move || (0..500).map(|n| run(4 * n + k)).collect());
            let parts: Vec<_> = (0..4).map(part).collect();
            parts
                .into_iter()
                .flat_map(|p| -> Vec<(u32, u32)> { p.join().unwrap() })
                .collect()
        });
        let left: u32 = results.iter().map(|r| r.0).sum();
        let longest = results.iter().map(|r| r.1).max().unwrap();
        println!("{left} left, {:.1} s at most", longest as f32 / 60.0);
        assert!(left >= 2_000, "{left}");
    }
}
