//! Cars on the lane graph (POP-02): who is where, who may enter a junction and how fast each
//! one goes.
//!
//! The model has no entities. It reads a [`LaneGraph`] and keeps its own cars, each a front on
//! a lane or on a junction's connector, a length, a speed and the way it has drawn ahead. The
//! Intelligent Driver Model keeps the distance to the car in front. Every car's acceleration
//! comes from where all of them were when the tick began, and then all move: nothing else keeps
//! two cars apart.

use euc_ecs::Resource;
use euc_math::{mix64, Rng, StreamId, Vec3, WorldPos};
use euc_nav::{ConnectorKind, JunctionId, LaneConnector, LaneGraph, LaneId, LaneKind, SignalState};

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
}

impl Hop {
    fn is_junction(&self) -> bool {
        matches!(self.connector.kind, ConnectorKind::Junction { .. })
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
    /// How far along its piece the front is.
    s_m: f32,
    /// How far the front went in the last step.
    moved_m: f32,
    /// Connectors passed, which is also the stream of the next draw.
    turns: u64,
    /// How long it has stood waiting for room since it last moved.
    waited_s: f32,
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

/// A car on its way to the lane behind a junction.
#[derive(Clone, Copy, Debug)]
struct Joining {
    /// From the front to where the lane begins.
    to_join_m: f32,
    /// From the front to the line; 0 on the connector.
    to_line_m: f32,
    lane: LaneId,
    id: AgentId,
    car: u32,
    hop: u32,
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
}

/// What a car's place in the junctions ahead comes to.
#[derive(Clone, Copy, Debug)]
struct Entry {
    /// The hop whose line it must stop at.
    held: Option<(usize, Hold)>,
    /// The most it may speed up behind a car that joins the same lane from beside it.
    beside_mps2: f32,
}

/// The cars. Ascending by id, whatever order they came in.
#[derive(Clone, Debug)]
pub struct TrafficFlow {
    dt: f32,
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
}

impl TrafficFlow {
    /// No cars, stepped `tick_hz` times a second (1 to 1,000).
    pub fn new(tick_hz: u32) -> Result<Self, PopulationError> {
        check_tick_hz(tick_hz)?;
        Ok(Self {
            dt: 1.0 / tick_hz as f32,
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
            s_m: car.s_m,
            // As if it had driven here.
            moved_m: car.speed_mps * self.dt,
            turns: 0,
            waited_s: 0.0,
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
            for hop in c.ahead.iter().flatten() {
                add(u64::from(hop.connector.to.to_bits()));
            }
        }
        h
    }

    /// One fixed tick. Allocates nothing once its scratch has grown to the cars.
    pub fn step(&mut self, lanes: &LaneGraph) {
        self.lost.clear();
        if self.seen != lanes.revision() {
            self.seen = lanes.revision();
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
        for (car, v) in self.cars.iter_mut().zip(&self.speeds) {
            let moved = (car.speed_mps + v) * 0.5 * self.dt;
            car.speed_mps = *v;
            car.advance(moved, lanes);
        }
        for (car, e) in self.cars.iter_mut().zip(&self.entries) {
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
            },
        );
        self.promised.clear();
        self.promised.resize(lanes.slot_count(), 0.0);
        self.joining.clear();
        for (i, c) in self.cars.iter().enumerate() {
            let look = c.look_m();
            let mut to_line_m = c.to_piece_end_m();
            for (hop, h) in c.ahead.iter().flatten().enumerate() {
                let crossing = hop == 0 && c.crossing;
                let to_join_m = if crossing {
                    to_line_m
                } else {
                    to_line_m + h.connector.length_m
                };
                if h.is_junction() {
                    if !crossing && to_line_m > look {
                        break;
                    }
                    self.joining.push(Joining {
                        to_join_m,
                        to_line_m: if crossing { 0.0 } else { to_line_m },
                        lane: h.connector.to,
                        id: c.id,
                        car: i as u32,
                        hop: hop as u32,
                    });
                    if crossing {
                        self.promised[h.connector.to.slot() as usize] += c.needs_m();
                    }
                }
                to_line_m = to_join_m + h.lane_length_m;
            }
        }
        self.joining.sort_unstable_by(|a, b| {
            a.to_join_m
                .total_cmp(&b.to_join_m)
                .then(a.id.cmp(&b.id))
                .then(a.hop.cmp(&b.hop))
        });

        let joining = std::mem::take(&mut self.joining);
        for j in &joining {
            let i = j.car as usize;
            let c = &self.cars[i];
            // Past a line it stops at, a car takes nobody's place. One that crosses is in.
            if self.entries[i].held.is_some() || (j.hop == 0 && c.crossing) {
                continue;
            }
            let Some(hop) = &c.ahead[j.hop as usize] else {
                continue;
            };
            let stops = stopping_m(c.speed_mps) <= j.to_line_m;
            let slot = j.lane.slot() as usize;
            let hold = match hop.connector.kind {
                ConnectorKind::Junction { signal, .. }
                    if matches!(
                        lanes.signal_state(signal),
                        SignalState::Amber | SignalState::Red
                    ) =>
                {
                    Some(Hold::Signal)
                }
                _ if !self.fits(lanes, c, j.lane, self.promised[slot]) => Some(Hold::Room),
                _ => None,
            };
            if hold.is_some() && stops {
                self.entries[i].held = hold.map(|h| (j.hop as usize, h));
            } else {
                self.promised[slot] += c.needs_m();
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
        for pair in self.joining.windows(2) {
            let (front, behind) = (&pair[0], &pair[1]);
            // A way that comes round to a lane again has the car in the list twice.
            if front.lane != behind.lane || front.car == behind.car {
                continue;
            }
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
        let mut most = f32::INFINITY;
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
        self.stats = TrafficStats {
            cars: self.cars.len() as u32,
            standing: self.cars.iter().filter(standing).count() as u32,
            held_by_signal: held(Hold::Signal),
            held_by_room: held(Hold::Room),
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
    fn advance(&mut self, moved_m: f32, lanes: &LaneGraph) {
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
