//! How much time cars lose on each lane (POP-20), so that routes lead round full streets: a mean
//! over about 20 s of how many cars are on a lane and how fast they go, and the seconds that makes.

use euc_nav::{LaneGraph, LaneId};

/// How far a mean goes to what is seen now, once a second, and the cars under which a lane counts
/// as empty.
const SMOOTH: f32 = 1.0 / 20.0;
const EMPTY: f32 = 0.01;
/// The part of a car that always seems to drive there freely: it makes an empty lane free, and one
/// car that stops for a moment no jam.
const FREE_CARS: f32 = 0.25;
/// The most seconds that are measured for a lane, and that a game adds.
const MOST_S: f32 = 120.0;
pub(crate) const MOST_DELAY_S: f32 = 600.0;
/// A lane with a lower limit counts as one with this.
const LEAST_MPS: f32 = 0.5;

#[derive(Clone, Copy, Debug)]
struct Jam {
    lane: LaneId,
    limit_mps: f32,
    /// Means of how many cars there are, and of the sum of their speeds.
    cars: f32,
    speeds: f32,
}

impl Jam {
    fn on(lane: LaneId, limit_mps: f32) -> Self {
        Self {
            lane,
            limit_mps: limit_mps.max(LEAST_MPS),
            cars: 0.0,
            speeds: 0.0,
        }
    }

    fn looks(&mut self, cars: f32, speeds: f32) {
        self.cars += (cars - self.cars) * SMOOTH;
        self.speeds += (speeds - self.speeds) * SMOOTH;
    }

    fn mps(&self) -> f32 {
        (self.speeds + FREE_CARS * self.limit_mps) / (self.cars + FREE_CARS)
    }

    /// What it costs to drive along it beside the time a free lane takes.
    fn lost_s(&self, length_m: f32) -> f32 {
        (length_m / self.mps() - length_m / self.limit_mps).clamp(0.0, MOST_S)
    }
}

/// A car on a lane that has its turn, and how fast it goes.
#[derive(Clone, Copy, Debug)]
struct Seen {
    lane: LaneId,
    mps: f32,
}

/// The lanes with cars on them, and those that a game made dearer. Each has its turn once a second,
/// by its slot.
#[derive(Clone, Debug)]
pub(crate) struct Congestion {
    is_on: bool,
    hz: u64,
    tick: u64,
    /// Ascending by lane, as the other two.
    jams: Vec<Jam>,
    delays: Vec<(LaneId, f32)>,
    // Scratch.
    seen: Vec<Seen>,
}

impl Congestion {
    pub(crate) fn new(tick_hz: u32) -> Self {
        Self {
            is_on: false,
            hz: u64::from(tick_hz),
            tick: 0,
            jams: Vec::new(),
            delays: Vec::new(),
            seen: Vec::new(),
        }
    }

    pub(crate) fn turn_on(&mut self, on: bool) {
        self.is_on = on;
    }

    pub(crate) fn set_delay(&mut self, lane: LaneId, seconds: f32) {
        let seconds = if seconds.is_nan() {
            0.0
        } else {
            seconds.clamp(0.0, MOST_DELAY_S)
        };
        match self.delays.binary_search_by_key(&lane, |d| d.0) {
            // One of 0 is taken out at the lane's turn, once that is written.
            Ok(i) => self.delays[i].1 = seconds,
            Err(i) if seconds > 0.0 => self.delays.insert(i, (lane, seconds)),
            Err(_) => {}
        }
    }

    pub(crate) fn of(&self, lane: LaneId) -> f32 {
        if !self.is_on {
            return 0.0;
        }
        let found = self.jams.binary_search_by_key(&lane, |jam| jam.lane);
        found.map_or(0.0, |i| {
            (1.0 - self.jams[i].mps() / self.jams[i].limit_mps).clamp(0.0, 1.0)
        })
    }

    fn has_turn(&self, lane: LaneId) -> bool {
        u64::from(lane.slot()) % self.hz == self.tick % self.hz
    }

    fn delay_of(&self, lane: LaneId) -> f32 {
        let found = self.delays.binary_search_by_key(&lane, |d| d.0);
        found.map_or(0.0, |i| self.delays[i].1)
    }

    /// One tick. `cars` are those that drive on a lane, and how fast each goes.
    pub(crate) fn step(
        &mut self,
        lanes: &mut LaneGraph,
        cars: impl Iterator<Item = (LaneId, f32)>,
    ) {
        if !self.is_on {
            self.take_back(lanes);
            return;
        }
        self.tick += 1;
        // Room for every lane and car at once, so that a warm tick allocates nothing.
        let slots = lanes.slot_count();
        self.jams.reserve(slots.saturating_sub(self.jams.len()));
        let mut seen = std::mem::take(&mut self.seen);
        seen.clear();
        seen.reserve(cars.size_hint().1.unwrap_or(0));
        seen.extend(
            cars.filter(|(lane, _)| self.has_turn(*lane))
                .map(|(lane, mps)| Seen { lane, mps }),
        );
        // By speed too: the order of a sum of floats counts.
        seen.sort_unstable_by_key(|car| (car.lane, car.mps.to_bits()));
        let known = self.jams.len();
        for on_lane in seen.chunk_by(|a, b| a.lane == b.lane) {
            let id = on_lane[0].lane;
            let of_known = self.jams[..known].binary_search_by_key(&id, |jam| jam.lane);
            let Some(lane) = lanes.lane(id) else {
                continue;
            };
            if of_known.is_err() {
                self.jams.push(Jam::on(id, lane.speed_limit_mps()));
            }
        }
        if self.jams.len() > known {
            self.jams.sort_unstable_by_key(|jam| jam.lane);
        }
        let mut jams = std::mem::take(&mut self.jams);
        jams.retain_mut(|jam| {
            if !self.has_turn(jam.lane) {
                return true;
            }
            let Some(length_m) = lanes.lane(jam.lane).map(|lane| lane.length_m()) else {
                return false;
            };
            let from = seen.partition_point(|car| car.lane < jam.lane);
            let on_lane = seen[from..].iter().take_while(|car| car.lane == jam.lane);
            let (cars, speeds) = on_lane.fold((0.0, 0.0), |(cars, speeds), car| {
                (cars + 1.0, speeds + car.mps.min(jam.limit_mps))
            });
            jam.looks(cars, speeds);
            let stays = jam.cars >= EMPTY;
            let lost_s = if stays { jam.lost_s(length_m) } else { 0.0 };
            lanes.set_congestion(jam.lane, lost_s + self.delay_of(jam.lane));
            stays
        });
        self.jams = jams;
        self.seen = seen;
        let mut delays = std::mem::take(&mut self.delays);
        delays.retain(|(lane, seconds)| {
            if !self.has_turn(*lane) {
                return true;
            }
            let is_free = self
                .jams
                .binary_search_by_key(lane, |jam| jam.lane)
                .is_err();
            if is_free {
                lanes.set_congestion(*lane, *seconds);
            }
            *seconds > 0.0 && lanes.lane(*lane).is_some()
        });
        self.delays = delays;
    }

    /// Turned off, no lane costs more than its road. What the game set stays for the next time.
    fn take_back(&mut self, lanes: &mut LaneGraph) {
        if self.tick == 0 {
            return;
        }
        self.tick = 0;
        for jam in self.jams.drain(..) {
            lanes.set_congestion(jam.lane, 0.0);
        }
        for (lane, _) in &self.delays {
            lanes.set_congestion(*lane, 0.0);
        }
    }

    /// What it holds, for the hash of a tick. Nothing while it is off.
    pub(crate) fn hashed(&self) -> impl Iterator<Item = u64> + '_ {
        let two = |a: u32, b: u32| u64::from(a) << 32 | u64::from(b);
        let is_on = self.is_on;
        let jams = self.jams.iter().flat_map(move |jam| {
            [
                u64::from(jam.lane.to_bits()),
                two(jam.cars.to_bits(), jam.speeds.to_bits()),
            ]
        });
        let delays = self
            .delays
            .iter()
            .map(move |(lane, seconds)| two(lane.to_bits(), seconds.to_bits()));
        jams.chain(delays).filter(move |_| is_on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roads::{grid, LIMIT_MPS};

    fn jam(limit_mps: f32) -> Jam {
        let lanes = grid(3, 100.0).graph();
        let (id, _) = lanes.lanes().next().unwrap();
        Jam::on(id, limit_mps)
    }

    /// After so many seconds with `cars` on it that go so fast each.
    fn after(mut jam: Jam, seconds: u32, cars: f32, mps: f32) -> Jam {
        for _ in 0..seconds {
            jam.looks(cars, cars * mps);
        }
        jam
    }

    #[test]
    fn what_a_lane_costs() {
        let free = jam(LIMIT_MPS);
        assert_eq!(free.lost_s(100.0), 0.0);
        // One car that stands for good, and four.
        let one = after(free, 1_200, 1.0, 0.0).lost_s(100.0);
        assert!((28.0..29.0).contains(&one), "{one}");
        let four = after(free, 1_200, 4.0, 0.0);
        let s = four.lost_s(100.0);
        assert!((114.0..116.0).contains(&s), "{s}");
        // One at nine tenths of the limit, and one that stops for 5 s.
        assert!(after(free, 1_200, 1.0, 0.9 * LIMIT_MPS).lost_s(100.0) < 1.0);
        let stops = after(free, 5, 1.0, 0.0).lost_s(100.0);
        assert!((6.0..7.0).contains(&stops), "{stops}");
        // The jam goes.
        let gone = after(four, 360, 0.0, 0.0);
        assert!(gone.lost_s(100.0) < 1.0, "{}", gone.lost_s(100.0));
        assert!(after(four, 420, 0.0, 0.0).cars < EMPTY);
        // It is never less than none, nor without end.
        for limit in [0.0, 0.1, LIMIT_MPS, 60.0] {
            for length_m in [0.5, 100.0, 5_000.0] {
                for (cars, mps) in [(0.0, 0.0), (1.0, 0.0), (300.0, 0.0), (8.0, limit)] {
                    let s = after(jam(limit), 600, cars, mps).lost_s(length_m);
                    assert!(
                        (0.0..=MOST_S).contains(&s),
                        "{limit} {length_m} {cars}: {s}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_delay_is_kept_in_bounds() {
        let mut lanes = grid(3, 100.0).graph();
        let id = lanes.lanes().map(|(id, _)| id).nth(3).unwrap();
        let mut all = Congestion::new(4);
        all.turn_on(true);
        let mut costs = |all: &mut Congestion, seconds: f32| {
            all.set_delay(id, seconds);
            for _ in 0..4 {
                all.step(&mut lanes, std::iter::empty());
            }
            lanes.congestion(id)
        };
        assert_eq!(costs(&mut all, 1.0e9), MOST_DELAY_S);
        assert_eq!(costs(&mut all, f32::NAN), 0.0);
        assert!(all.delays.is_empty());
        assert_eq!(costs(&mut all, f32::INFINITY), MOST_DELAY_S);
        assert_eq!(costs(&mut all, -5.0), 0.0);
        assert_eq!(costs(&mut all, 30.0), 30.0);
        // Turned off it goes, and turned on it is there again.
        all.turn_on(false);
        assert_eq!(costs(&mut all, 30.0), 0.0);
        all.turn_on(true);
        assert_eq!(costs(&mut all, 30.0), 30.0);
    }
}
