//! Parked cars that drive off (POP-31): who wishes to and for how long, what must be free round it,
//! how many a street keeps, and which spots a car left. The change-over is in `parked_cars.rs`.

use euc_math::{mix64, Rng, StreamId, Vec3, WorldPos};

use crate::parking::{apart_m, SpotKey};
use crate::RoadUser;

/// Cars that wish to leave at a time, at most, and for how long each does, in s.
const MOST_WISHES: usize = 4;
const WISHES_S: u64 = 20;
/// How many times a second one tries at most.
const TRIES_PER_S: u64 = 10;
/// Nobody may be nearer to a car that starts than this, nor within this height of it.
const NOBODY_WITHIN_M: f32 = 1.5;
const SAME_ROAD_M: f32 = 3.0;
/// The spot of a car that drove off stays empty for this long, in s, and how many are remembered.
const EMPTY_S: u64 = 120;
const MOST_LEFT: usize = 256;

/// Whether the car in a spot wishes to leave in the look with this number. `per_h` is how often it
/// does in an hour, and `look_s` how long it is from one look to the next.
pub(crate) fn wishes_now(
    world_seed: u64,
    spot: SpotKey,
    look: u64,
    per_h: f32,
    look_s: f32,
) -> bool {
    if per_h <= 0.0 {
        return false;
    }
    let lane = u64::from(spot.lane.road) << 32
        | u64::from(spot.lane.lane) << 1
        | u64::from(spot.lane.reverse);
    let seed = mix64(mix64(world_seed ^ 0x6472_6976_6573_6f66) ^ lane) ^ u64::from(spot.index);
    Rng::stream(mix64(seed), StreamId(look)).f32() < per_h * look_s / 3600.0
}

#[derive(Clone, Copy, Debug)]
struct Wish {
    spot: SpotKey,
    until: u64,
    /// It does not try again before this tick.
    tries_from: u64,
}

/// The parked cars that wait to pull out, the one that waits longest first.
#[derive(Clone, Debug, Default)]
pub(crate) struct Wishes(Vec<Wish>);

impl Wishes {
    /// Dropped while there are as many as may be.
    pub(crate) fn add(&mut self, spot: SpotKey, tick: u64, hz: u64) {
        if self.0.len() < MOST_WISHES && !self.0.iter().any(|wish| wish.spot == spot) {
            self.0.push(Wish {
                spot,
                until: tick + WISHES_S * hz,
                tries_from: tick,
            });
        }
    }

    /// The one whose turn it is in this tick: of those that may try, the one that has not for longest.
    pub(crate) fn next(&mut self, tick: u64, hz: u64) -> Option<SpotKey> {
        self.0.retain(|wish| wish.until > tick);
        let due = self.0.iter_mut().filter(|wish| wish.tries_from <= tick);
        let wish = due.min_by_key(|wish| wish.tries_from)?;
        wish.tries_from = tick + (hz / TRIES_PER_S).max(1);
        Some(wish.spot)
    }

    pub(crate) fn forget(&mut self, spot: SpotKey) {
        self.0.retain(|wish| wish.spot != spot);
    }
}

/// How many cars a piece of lane keeps where the hour wants so many.
pub(crate) fn keeps(wanted: usize) -> usize {
    wanted * 3 / 4
}

/// A spot that cars drove off from.
#[derive(Clone, Copy, Debug)]
struct Left {
    spot: SpotKey,
    at: WorldPos,
    times: u32,
    empty_until: u64,
}

/// The spots that cars drove off from, the one left longest ago first.
#[derive(Clone, Debug, Default)]
pub(crate) struct LeftSpots(Vec<Left>);

impl LeftSpots {
    fn of(&self, spot: SpotKey) -> Option<&Left> {
        self.0.iter().find(|left| left.spot == spot)
    }

    /// How many cars drove off from a spot. None while the next may not come.
    pub(crate) fn times(&self, spot: SpotKey, tick: u64) -> Option<u32> {
        match self.of(spot) {
            None => Some(0),
            Some(left) => (left.empty_until <= tick).then_some(left.times),
        }
    }

    pub(crate) fn note(&mut self, spot: SpotKey, at: WorldPos, tick: u64, hz: u64) {
        let times = self.of(spot).map_or(0, |left| left.times).wrapping_add(1);
        self.0.retain(|left| left.spot != spot);
        if self.0.len() == MOST_LEFT {
            self.0.remove(0);
        }
        self.0.push(Left {
            spot,
            at,
            times,
            empty_until: tick + EMPTY_S * hz,
        });
    }

    /// Keeps those that are in reach.
    pub(crate) fn keep(&mut self, is_in_reach: impl Fn(WorldPos) -> bool) {
        self.0.retain(|left| is_in_reach(left.at));
    }
}

/// Whether somebody is so near to the box of a vehicle that it had better not start.
pub(crate) fn is_at(user: &RoadUser, pos: WorldPos, ahead: Vec3, aside: Vec3) -> bool {
    let off = user.pos.relative_to(pos);
    if off.y.abs() >= SAME_ROAD_M {
        return false;
    }
    let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z);
    let [ahead, aside, off] = [ahead, aside, off].map(flat);
    let other = [user.ahead, user.aside].map(flat);
    let reach_m = |a: Vec3, b: Vec3| a.length() + b.length();
    if off.length() > reach_m(ahead, aside) + reach_m(other[0], other[1]) + NOBODY_WITHIN_M {
        return false;
    }
    let box_of = |at: Vec3, ahead: Vec3, aside: Vec3| {
        [
            at + ahead + aside,
            at + ahead - aside,
            at - ahead - aside,
            at - ahead + aside,
        ]
    };
    let boxes = [
        box_of(Vec3::ZERO, ahead, aside),
        box_of(off, other[0], other[1]),
    ];
    let edges = |of: &[Vec3; 4]| [0, 1, 2, 3].map(|k| [of[k], of[(k + 1) % 4]]);
    let near = |a: [Vec3; 2], b: [Vec3; 2]| apart_m(a, b) < NOBODY_WITHIN_M;
    let is_over = |at: Vec3, [ahead, aside]: [Vec3; 2]| {
        let within = |way: Vec3| at.dot(way).abs() <= way.dot(way);
        within(ahead) && within(aside)
    };
    let edges = [edges(&boxes[0]), edges(&boxes[1])];
    edges[0]
        .iter()
        .any(|a| edges[1].iter().any(|b| near(*a, *b)))
        || is_over(off, [ahead, aside])
        || is_over(off * -1.0, other)
}

#[cfg(test)]
mod tests {
    use euc_math::DVec3;
    use euc_nav::LaneKey;

    use super::*;

    fn spot(index: u32) -> SpotKey {
        SpotKey {
            lane: LaneKey {
                road: 1,
                lane: 2,
                reverse: false,
            },
            index,
        }
    }

    #[test]
    fn it_wishes_as_often_as_it_is_told() {
        let mut wishes = 0;
        for index in 0..200 {
            for look in 0..7_200 {
                assert!(!wishes_now(3, spot(index), look, 0.0, 0.5));
                wishes += u32::from(wishes_now(3, spot(index), look, 4.0, 0.5));
            }
        }
        // 200 cars for an hour, 4 times each.
        assert!((720..880).contains(&wishes), "{wishes}");
    }

    #[test]
    fn four_wish_at_a_time_and_take_turns() {
        let mut wishes = Wishes::default();
        for index in 0..6 {
            wishes.add(spot(index), 0, 60);
            wishes.add(spot(index), 0, 60);
        }
        assert_eq!(wishes.0.len(), 4);
        let mut tries = [0u32; 4];
        let mut last = None;
        for tick in 0..1_200 {
            if let Some(spot) = wishes.next(tick, 60) {
                assert_ne!(last, Some(spot));
                last = Some(spot);
                tries[spot.index as usize] += 1;
            }
        }
        // Ten times a second for 20 s.
        assert_eq!(tries, [200; 4]);
        wishes.forget(spot(2));
        assert_eq!(wishes.0.len(), 3);
        assert_eq!(wishes.next(1_200, 60), None);
        assert_eq!(wishes.0.len(), 0);
    }

    #[test]
    fn a_street_keeps_three_of_four() {
        assert_eq!([0, 1, 2, 3, 4, 5, 8].map(keeps), [0, 0, 1, 2, 3, 3, 6]);
    }

    #[test]
    fn a_spot_is_empty_for_two_minutes() {
        let mut left = LeftSpots::default();
        assert_eq!(left.times(spot(1), 5), Some(0));
        left.note(spot(1), WorldPos::ORIGIN, 10, 60);
        assert_eq!(left.times(spot(1), 7_209), None);
        assert_eq!(left.times(spot(1), 7_210), Some(1));
        left.note(spot(1), WorldPos::ORIGIN, 8_000, 60);
        assert_eq!(left.times(spot(1), 15_200), Some(2));
        // Of more than 256 the oldest is forgotten.
        for index in 2..=257 {
            left.note(spot(index), WorldPos::ORIGIN, 9_000, 60);
        }
        assert_eq!(left.times(spot(1), 9_000), Some(0));
        assert_eq!(left.times(spot(2), 9_000), None);
        left.keep(|_| false);
        assert_eq!(left.times(spot(2), 9_000), Some(0));
    }

    #[test]
    fn it_does_not_go_from_under_anybody() {
        // A car of 4.5 by 1.8 m, on a street that runs at 30 degrees.
        let turn = euc_math::Quat::from_axis_angle(Vec3::Y, 0.52);
        let (ahead, aside) = (
            turn.rotate(Vec3::new(0.0, 0.0, -2.25)),
            turn.rotate(Vec3::new(0.9, 0.0, 0.0)),
        );
        let at = |x: f32, y: f32, z: f32| {
            WorldPos(DVec3::new(500.0, 20.0, -300.0)).offset(turn.rotate(Vec3::new(x, y, z)))
        };
        let person = |x: f32, y: f32, z: f32| RoadUser {
            pos: at(x, y, z),
            ahead: turn.rotate(Vec3::Z * 0.3),
            aside: turn.rotate(Vec3::X * 0.3),
            velocity_mps: Vec3::ZERO,
        };
        for (user, is) in [
            // At its door, on its roof, in it, before it and behind it.
            (person(1.9, -0.6, 0.0), true),
            (person(0.0, 0.8, 0.0), true),
            (person(0.0, -0.6, 0.0), true),
            (person(0.0, -0.6, -4.0), true),
            (person(-0.5, -0.6, 4.0), true),
            (person(2.65, -0.6, 0.0), true),
            (person(2.75, -0.6, 0.0), false),
            (person(0.0, -0.6, 4.1), false),
            // Off a corner the way is longer.
            (person(2.2, -0.6, 3.55), true),
            (person(2.4, -0.6, 3.75), false),
            // On a bridge over it.
            (person(0.0, 5.0, 0.0), false),
        ] {
            assert_eq!(
                is_at(&user, at(0.0, 0.0, 0.0), ahead, aside),
                is,
                "{user:?}"
            );
        }
        // Somebody large, with no corner and no edge near.
        let lorry = RoadUser {
            ahead: ahead * 5.0,
            aside: aside * 8.0,
            ..person(0.0, 0.0, 0.0)
        };
        assert!(is_at(&lorry, at(0.0, 0.0, 0.0), ahead, aside));
    }
}
