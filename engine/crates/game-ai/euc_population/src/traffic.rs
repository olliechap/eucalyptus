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

use euc_ecs::Resource;
use euc_math::{mix64, Rng, StreamId, Vec3, WorldPos};
use euc_nav::{
    ConnectorKind, JunctionId, LaneConnector, LaneGraph, LaneId, LaneKind, SignalSlotId,
    SignalState,
};

use crate::junctions::{
    has_waited_enough, near_m, takes_s, Curve, Place, Shared, SLACK_M, SPARE_S,
};
use crate::signals::TrafficController;
use crate::{AgentId, DriverParams, PopulationError};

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
const CREEP_M: f32 = 1.0;
/// Slower than this is standing.
const STANDING_MPS: f32 = 0.1;
/// A lane's limit counts as this at least, so a car leaves a lane without one.
const MIN_SPEED_MPS: f32 = 0.5;
/// A car that has stood this long at a green light, waiting for room behind the junction,
/// draws another way. With the first draw kept, cars that wait for each other round a block
/// would wait for ever.
const PATIENCE_S: f32 = 2.0;
/// No index.
const NONE: u32 = u32::MAX;
/// How far a car looks, in the distances its driver wants to a standing car.
const LOOK: f32 = 4.0;
/// How far apart the points of a connector's curve are in a [`Road`].
const CURVE_STEP_M: f32 = 1.0;
pub(crate) const CAR_LENGTH_M: std::ops::RangeInclusive<f32> = 1.0..=25.0;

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
}

#[derive(Clone, Debug)]
struct Car {
    id: AgentId,
    seed: u64,
    length_m: f32,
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

/// What a car's [`Road`] is made of. It changes when the front passes onto another piece, and
/// when the car draws another way.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct RoadKey {
    turns: u64,
    crossing: bool,
    next: Option<LaneId>,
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
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    Signal,
    Room,
    /// Behind a car that is held at the same line.
    Behind,
    /// Another car's way crosses its own.
    Way,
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
    tick: u64,
    seen: u64,
    cars: Vec<Car>,
    lost: Vec<AgentId>,
    at_end: Vec<AgentId>,
    /// The junctions a car is in, ascending.
    occupied: Vec<JunctionId>,
    stats: TrafficStats,
    // Scratch the step reuses.
    pieces: Vec<OnPiece>,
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
}

impl TrafficFlow {
    /// No cars, stepped `tick_hz` times a second (1 to 1,000).
    pub fn new(tick_hz: u32) -> Result<Self, PopulationError> {
        check_tick_hz(tick_hz)?;
        Ok(Self {
            dt: 1.0 / tick_hz as f32,
            tick: 0,
            seen: 0,
            cars: Vec::new(),
            lost: Vec::new(),
            at_end: Vec::new(),
            occupied: Vec::new(),
            stats: TrafficStats::default(),
            pieces: Vec::new(),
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
        })
    }

    /// Puts a car on a lane. Refused when the lane is not a loaded car lane, when the whole car
    /// is not on it, when a number is out of range or the car could not stop by the lane's end,
    /// and when there is no room: the car ahead must be `min_gap_m` off, and neither the new
    /// car nor one behind it may have to brake harder than 3 m/s².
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
        let mut new = Car {
            id: car.id,
            seed: car.seed,
            length_m: car.length_m,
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
            moved_m: car.speed_mps * self.dt,
            turns: 0,
            waited_s: 0.0,
            gave_way_s: 0.0,
            held_at: None,
            given_up: 0,
            ahead: [None; WAY],
            dead_end: false,
            covers: [None; BODY],
        };
        new.link(lanes);
        let clear = |behind: &Car, front: &Car| {
            behind.gap_to(front).is_none_or(|gap| {
                gap >= behind.driver.min_gap_m
                    && stopping_m(behind.speed_mps) <= gap + stopping_m(front.speed_mps)
            })
        };
        if !self.cars.iter().all(|c| clear(c, &new) && clear(&new, c)) {
            return Err(PopulationError::NoRoom(car.id));
        }
        self.cars.insert(at, new);
        Ok(())
    }

    /// Takes a car out. False if it is not there.
    pub fn remove(&mut self, id: AgentId) -> bool {
        let Ok(at) = self.cars.binary_search_by_key(&id, |c| c.id) else {
            return false;
        };
        self.cars.remove(at);
        self.at_end.retain(|other| *other != id);
        self.note_occupied();
        true
    }

    /// Where the car's front is. None for a car that is not here, or whose road has gone since
    /// the last step.
    pub fn pose(&self, lanes: &LaneGraph, id: AgentId) -> Option<TrafficPose> {
        let at = self.cars.binary_search_by_key(&id, |c| c.id).ok()?;
        let car = &self.cars[at];
        let (pos, forward) = match &car.ahead[0] {
            Some(hop) if car.crossing => lanes.connector_at(&hop.connector, car.s_m)?,
            _ => {
                let lane = lanes.lane(car.lane)?;
                (lane.point_at(car.s_m), lane.direction_at(car.s_m))
            }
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
        }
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
                    c.link(lanes);
                } else {
                    lost.push(c.id);
                }
                kept
            });
        }
        self.note_pieces();
        self.decide_entries(lanes);
        let decel = lanes.settings().stop_decel_mps2;
        self.speeds.clear();
        for i in 0..self.cars.len() {
            let v = self.next_speed(i, decel);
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
            car.advance(moved, self.tick, lanes);
        }
        for (car, e) in self.cars.iter_mut().zip(&self.entries) {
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
            } else if e.held == Some((0, Hold::Room)) {
                car.waited_s += self.dt;
                if car.waited_s >= PATIENCE_S {
                    car.draw_again(lanes);
                }
            }
        }
        self.note_occupied();
        self.note_stats();
    }

    /// Who is where: every car on every piece its body touches.
    fn note_pieces(&mut self) {
        self.pieces.clear();
        for (i, c) in self.cars.iter().enumerate() {
            let (id, car) = (c.id, i as u32);
            self.pieces
                .extend(c.touches().map(|(piece, front_m)| OnPiece {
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

    /// The car just ahead of car `i` on the piece its front is on.
    fn next_on(&self, i: usize) -> Option<&OnPiece> {
        let c = &self.cars[i];
        let piece = c.piece();
        let at = self.pieces.partition_point(|p| {
            let place = p.piece.cmp(&piece).then(p.front_m.total_cmp(&c.s_m));
            place.then(p.id.cmp(&c.id)).is_le()
        });
        self.pieces.get(at).filter(|p| p.piece == piece)
    }

    /// The hindmost car on a piece that begins `at` metres ahead of car `i`, other than itself,
    /// and how far ahead its front is.
    fn last_on(&self, piece: Piece, i: usize, at_m: f32) -> Option<(u32, f32)> {
        let at = self.pieces.partition_point(|p| p.piece < piece);
        let mut on = self.pieces[at..].iter().take_while(|p| p.piece == piece);
        on.find(|p| p.car as usize != i)
            .map(|p| (p.car, at_m + p.front_m))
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
            let line = &mut self.lines[j.from.slot() as usize];
            let first = !std::mem::replace(&mut line.began, true);
            let behind = line.held;
            let c = &self.cars[i];
            let lit = matches!(j.state, SignalState::Amber | SignalState::Red);
            // The first at the line, if it has given way through the green, still goes at amber.
            let late = first && c.gave_way_s > 0.0 && j.state == SignalState::Amber;
            let promised_m = self.promised[j.lane.slot() as usize];
            let hold = if lit && !late {
                Some(Hold::Signal)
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
            let needs_m = c.needs_m();
            let mut comes_s = None;
            if let Some(hold) = hold {
                self.entries[i].held = Some((j.hop as usize, hold));
                self.lines[j.from.slot() as usize].held = true;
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
            self.lines[j.from.slot() as usize] = Line::default();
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
            for (hop, h) in c.ahead.iter().flatten().enumerate() {
                let crossing = hop == 0 && c.crossing;
                let to_join_m = if crossing {
                    to_line_m
                } else {
                    to_line_m + h.connector.length_m
                };
                if let Some(signal) = h.signal() {
                    if !crossing && to_line_m > look {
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
    /// which `promised_m` goes to cars that are nearer. The road runs on through continuations.
    fn fits(&self, lanes: &LaneGraph, car: &Car, lane: LaneId, promised_m: f32) -> bool {
        let (mut id, mut start_m) = (lane, 0.0);
        let mut room_m = None;
        for _ in 0..WAY {
            let Some(l) = lanes.lane(id) else { break };
            let piece = Piece::lane(id);
            let at = self.pieces.partition_point(|p| p.piece < piece);
            if let Some(last) = self.pieces.get(at).filter(|p| p.piece == piece) {
                let c = &self.cars[last.car as usize];
                let rear_m = start_m + last.front_m - c.length_m + stopping_m(c.speed_mps);
                room_m = Some(rear_m);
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
        promised_m + car.needs_m() <= room_m.map_or(start_m, |r| r.min(start_m))
    }

    /// The speed car `i` ends the tick with. The car in front, the line it is held at, the end
    /// of its way and every slower piece ahead all count, and the hardest braking wins: a car in
    /// front must not hide a line or a bend behind it.
    fn next_speed(&self, i: usize, decel: f32) -> f32 {
        let c = &self.cars[i];
        let e = &self.entries[i];
        let look = c.look_m();
        let mut most = stopping_speed(e.stop_m);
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
        if seen {
            a = a.min(c.stop_mps2(at));
        }
        if let Some((car, front_m)) = lead {
            let lead = &self.cars[car as usize];
            let gap = front_m - lead.length_m;
            a = a.min(c.follow_mps2(gap, lead.speed_mps, CAR_COMFORT_MPS2));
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
        self.stats = TrafficStats {
            cars: self.cars.len() as u32,
            standing: self.cars.iter().filter(standing).count() as u32,
            held_by_signal: held(Hold::Signal),
            held_by_room: held(Hold::Room),
            held_by_way: held(Hold::Way),
            standing_inside: self.cars.iter().filter(standing).filter(inside).count() as u32,
        };
        self.at_end.clear();
        for c in self.cars.iter().filter(standing) {
            let last = c.dead_end && c.ahead[0].is_none();
            if last && c.to_piece_end_m() <= c.driver.min_gap_m + CREEP_M {
                self.at_end.push(c.id);
            }
        }
    }
}

impl Car {
    fn road_key(&self) -> RoadKey {
        RoadKey {
            turns: self.turns,
            crossing: self.crossing,
            next: self.ahead[0].map(|h| h.connector.to),
        }
    }

    /// The road from the rear to the lane after the next connector.
    fn road(&self, lanes: &LaneGraph, out: &mut Road) {
        out.points.clear();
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
        for b in self.covers.iter().rev().flatten() {
            match b.connector {
                None => lane(b.lane, out),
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
            _ => lane(self.lane, out),
        }
        out.next = out.points.len();
        if let Some(hop) = &self.ahead[0] {
            if !self.crossing {
                connector(&hop.connector, out);
            }
            lane(hop.connector.to, out);
        }
        out.piece_m = self.piece_length_m();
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

    /// Every piece the body touches and how far along it the front is, or has gone past.
    fn touches(&self) -> impl Iterator<Item = (Piece, f32)> + '_ {
        let mut past = self.s_m;
        let behind = self.covers.iter().flatten().map(move |b| {
            past += b.length_m;
            (b.piece, past)
        });
        std::iter::once((self.piece(), self.s_m)).chain(behind)
    }

    /// The road the car takes up standing in a street, with what it keeps in front and behind.
    fn needs_m(&self) -> f32 {
        self.length_m + self.driver.min_gap_m + CREEP_M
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

    /// The model's acceleration on an empty road.
    fn free_mps2(&self) -> f32 {
        let x = self.speed_mps / self.wants_mps();
        let x2 = x * x;
        self.driver.max_accel_m_s2 * (1.0 - x2 * x2)
    }

    /// The model's acceleration `gap` behind a car.
    fn follow_mps2(&self, gap: f32, lead_mps: f32, most_comfort: f32) -> f32 {
        let x = self.wants_m(lead_mps, most_comfort) / gap.max(0.01);
        self.free_mps2() - self.driver.max_accel_m_s2 * x * x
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

    /// The road between this car's front and the back of `other`, along this car's way. None
    /// if `other` is not on it.
    fn gap_to(&self, other: &Car) -> Option<f32> {
        let on = |piece: Piece, past_m: f32| {
            let ahead = other
                .touches()
                .find(|(p, front)| *p == piece && *front >= past_m);
            ahead.map(|(_, front)| front - other.length_m)
        };
        if let Some(rear) = on(self.piece(), self.s_m) {
            return Some(rear - self.s_m);
        }
        let mut at = self.to_piece_end_m();
        let mut from = self.lane;
        for (n, h) in self.ahead.iter().flatten().enumerate() {
            if !(n == 0 && self.crossing) {
                if let Some(rear) = on(Piece::out_of(from), 0.0) {
                    return Some(at + rear);
                }
                at += h.connector.length_m;
            }
            from = h.connector.to;
            if let Some(rear) = on(Piece::lane(from), 0.0) {
                return Some(at + rear);
            }
            at += h.lane_length_m;
        }
        None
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
            headings: [a.direction_at(a.length_m()), b.direction_at(0.0)],
        })
    }

    /// Gives up the way ahead for want of room.
    fn draw_again(&mut self, lanes: &LaneGraph) {
        self.waited_s = 0.0;
        self.given_up = self.given_up.wrapping_add(1);
        self.ahead.fill(None);
        self.dead_end = false;
        self.draw(lanes);
    }

    /// Draws the way until it is full or ends.
    fn draw(&mut self, lanes: &LaneGraph) {
        let drawn = self.ahead.iter().flatten().count();
        let mut from = match drawn {
            0 => self.lane,
            n => self.ahead[n - 1].map_or(self.lane, |h| h.connector.to),
        };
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
            let open = lanes.successors(from).iter().filter(for_cars);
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
                });
            }
            if self.crossing || hop.connector.length_m <= 0.0 {
                self.crossing = false;
                self.lane = hop.connector.to;
                self.lane_length_m = hop.lane_length_m;
                self.lane_mps = hop.lane_mps;
                self.ahead[0] = None;
                self.ahead.rotate_left(1);
                self.turns += 1;
                self.draw(lanes);
            } else {
                self.crossing = true;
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
    }
}

/// The road a car needs to stop at 3 m/s².
fn stopping_m(speed_mps: f32) -> f32 {
    speed_mps * speed_mps / (2.0 * STOP_DECEL_MPS2)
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

    /// One fixed tick: signals, then cars.
    pub fn step(&mut self, lanes: &mut LaneGraph) {
        self.signals.update(lanes, &self.flow);
        self.flow.step(lanes);
    }
}

#[cfg(test)]
#[path = "../tests/support/roads.rs"]
mod roads;

#[cfg(test)]
mod tests {
    use super::roads::{cross, lane_at, End, Roads, ONE_WAY, TWO_ONE_WAY};
    use super::*;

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
}
