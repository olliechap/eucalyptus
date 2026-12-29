//! Who goes through a junction (POP-16): which ways cross, how near a car is to its line, how
//! long it takes, and who goes first.
//!
//! These are the parts [`TrafficFlow`](crate::TrafficFlow) decides with. They hold no state.

use std::cmp::Ordering;

use euc_math::Vec3;
use euc_nav::{LaneConnector, LaneGraph, LaneId};

/// Points that stand for a connector's curve.
const POINTS: usize = 9;
/// Two ways whose middle lines are nearer than this conflict: a lorry of 2.5 m and half a metre.
const APART_M: f64 = 3.0;
/// And in narrow lanes, this share of a lane.
const APART_WIDTHS: f64 = 0.9;
/// Each piece between two points is cut in this many to find where a shared place begins and
/// ends: under a metre on a connector of 28 m.
const CUTS: usize = 4;
/// Room kept free at both ends of a shared place, for what nine points and a stiff body leave
/// out.
pub(crate) const SLACK_M: f32 = 0.5;
/// The first car should be past the shared place this long before the next one could be there.
pub(crate) const SPARE_S: f32 = 0.5;
/// How many seconds ahead of its line a car asks for its way.
const NEAR_S: f32 = 4.0;
/// A car asks before it is this many stopping distances from its line, whatever its speed.
const NEAR_STOPS: f32 = 1.5;
/// A car that has given way this long in all goes first.
const GIVEN_WAY_S: f32 = 20.0;
/// The cosine of 30 degrees: a way that bends less goes straight on.
const STRAIGHT_COS: f32 = 0.866;
/// A way that ends this much against the way it began turns back.
const BACK_COS: f32 = -0.7;

type P = (f64, f64);

/// The part of a way where a car on it could touch one on the other, in metres from the line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shared {
    pub start_m: f32,
    pub end_m: f32,
}

/// The middle line of a connector on the ground.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Curve {
    points: [P; POINTS],
    length_m: f64,
    min_radius_m: f64,
    /// The width of the lane it leaves.
    width_m: f64,
}

impl Curve {
    /// None where the connector's chunk or lane has gone.
    pub fn of(lanes: &LaneGraph, from: LaneId, connector: &LaneConnector) -> Option<Self> {
        let mut points = [(0.0, 0.0); POINTS];
        for (k, p) in points.iter_mut().enumerate() {
            let s_m = connector.length_m * k as f32 / (POINTS - 1) as f32;
            let (pos, _) = lanes.connector_at(connector, s_m)?;
            *p = (pos.0.x, pos.0.z);
        }
        Some(Self {
            points,
            length_m: f64::from(connector.length_m),
            min_radius_m: f64::from(connector.min_radius_m),
            width_m: f64::from(lanes.lane(from)?.width_m()),
        })
    }

    /// How far the middle of a body of `length_m` cuts the tightest bend.
    fn bend_m(&self, length_m: f32) -> f64 {
        let l = f64::from(length_m);
        l * l / (8.0 * self.min_radius_m)
    }

    pub fn length_m(&self) -> f32 {
        self.length_m as f32
    }

    /// Where the rear of a body counts whose front is `front_m` along: a stiff one lies further
    /// back in a bend than its length.
    pub fn rear_m(&self, front_m: f32, length_m: f32) -> f32 {
        let (l, r) = (f64::from(length_m), self.min_radius_m);
        front_m - length_m - (l * l * l / (24.0 * r * r)) as f32
    }

    /// The part of this way and that of `other` where a car on the one and a car on the other
    /// could touch, or None where the ways stay apart.
    pub fn shared(&self, length_m: f32, other: &Self, other_length_m: f32) -> Option<[Shared; 2]> {
        let widths = APART_WIDTHS * (self.width_m + other.width_m) * 0.5;
        let apart = APART_M.min(widths) + self.bend_m(length_m) + other.bend_m(other_length_m);
        let (a, b) = (self.bounds(), other.bounds());
        if a.0 .0 - b.1 .0 >= apart
            || b.0 .0 - a.1 .0 >= apart
            || a.0 .1 - b.1 .1 >= apart
            || b.0 .1 - a.1 .1 >= apart
        {
            return None;
        }
        // Which pieces of the other way each piece is near to, a bit for each, and back.
        let mut mine = [0_u32; POINTS - 1];
        let mut theirs = [0_u32; POINTS - 1];
        for (i, p) in self.points.windows(2).enumerate() {
            for (k, q) in other.points.windows(2).enumerate() {
                if nearer(p[0], p[1], q[0], q[1], apart) {
                    mine[i] |= 1 << k;
                    theirs[k] |= 1 << i;
                }
            }
        }
        Some([
            self.part(&mine, other, apart)?,
            other.part(&theirs, self, apart)?,
        ])
    }

    /// From the first cut that is near the other way to the last.
    fn part(&self, near: &[u32; POINTS - 1], other: &Self, apart: f64) -> Option<Shared> {
        let first = near.iter().position(|bits| *bits != 0)?;
        let last = near.iter().rposition(|bits| *bits != 0)?;
        let cut = |piece: usize, n: usize| {
            let (a, b) = (self.points[piece], self.points[piece + 1]);
            let at = |n: usize| {
                let t = n as f64 / CUTS as f64;
                (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
            };
            let (from, to) = (at(n), at(n + 1));
            (0..POINTS - 1)
                .filter(|k| near[piece] >> k & 1 == 1)
                .any(|k| nearer(from, to, other.points[k], other.points[k + 1], apart))
        };
        // Rounding may find none in a piece that is only just near: then all of it counts.
        let from = (0..CUTS).find(|n| cut(first, *n)).unwrap_or(0);
        let to = (0..CUTS).rfind(|n| cut(last, *n)).unwrap_or(CUTS - 1) + 1;
        let cut_m = self.length_m / ((POINTS - 1) * CUTS) as f64;
        Some(Shared {
            start_m: ((first * CUTS + from) as f64 * cut_m) as f32,
            end_m: ((last * CUTS + to) as f64 * cut_m) as f32,
        })
    }

    fn bounds(&self) -> (P, P) {
        let first = (self.points[0], self.points[0]);
        self.points.iter().fold(first, |(least, most), p| {
            (
                (least.0.min(p.0), least.1.min(p.1)),
                (most.0.max(p.0), most.1.max(p.1)),
            )
        })
    }
}

/// Whether two pieces cross or come nearer than `apart`.
fn nearer(a: P, b: P, c: P, d: P, apart: f64) -> bool {
    let cross = |o: P, p: P, q: P| (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0);
    let sides = |o: P, p: P, x: P, y: P| cross(o, p, x) * cross(o, p, y) < 0.0;
    if sides(a, b, c, d) && sides(c, d, a, b) {
        return true;
    }
    let ends = [(a, c, d), (b, c, d), (c, a, b), (d, a, b)];
    ends.iter()
        .any(|(p, q, r)| off2(*p, *q, *r) < apart * apart)
}

/// The square of the distance from `p` to the piece from `a` to `b`.
fn off2(p: P, a: P, b: P) -> f64 {
    let (d, e) = ((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1));
    let len2 = d.0 * d.0 + d.1 * d.1;
    let t = if len2 > 0.0 {
        ((e.0 * d.0 + e.1 * d.1) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let off = (e.0 - d.0 * t, e.1 - d.1 * t);
    off.0 * off.0 + off.1 * off.1
}

/// Nearer to its line than this, a car asks for its way: where it can be in about
/// [`NEAR_S`]. More than it needs to stop, so no car is past stopping before it has asked.
pub(crate) fn near_m(speed_mps: f32, accel_mps2: f32, stopping_m: f32) -> f32 {
    let soon = NEAR_S * speed_mps + 0.5 * NEAR_S * NEAR_S * accel_mps2;
    soon.max(NEAR_STOPS * stopping_m + 1.0)
}

/// The time a car takes over `dist_m`, and its speed there, if it speeds up to `most_mps`.
pub(crate) fn takes_s(dist_m: f32, speed_mps: f32, accel_mps2: f32, most_mps: f32) -> (f32, f32) {
    if speed_mps >= most_mps {
        return (dist_m / most_mps, most_mps);
    }
    let there = (speed_mps * speed_mps + 2.0 * accel_mps2 * dist_m).sqrt();
    if there <= most_mps {
        return ((there - speed_mps) / accel_mps2, there);
    }
    let speeds_s = (most_mps - speed_mps) / accel_mps2;
    let left_m = dist_m - (speed_mps + most_mps) * 0.5 * speeds_s;
    (speeds_s + left_m / most_mps, most_mps)
}

/// Whether a car has given way for so long that it goes first, and the others wait for it.
pub(crate) fn has_waited_enough(gave_way_s: f32) -> bool {
    gave_way_s >= GIVEN_WAY_S
}

/// Who goes first at a junction: the smaller one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Place {
    /// Less than 0 for a car that has given way long enough, the longer the less.
    gave_way: f32,
    /// Less for a faster road, where there are no lights.
    road: f32,
    /// 0 straight on, 1 a turn, 2 a turn back.
    turn: u8,
}

impl Place {
    /// `limit_mps` is that of the lane it comes from, where the junction has no lights. The
    /// headings are those the way begins and ends with.
    pub fn new(gave_way_s: f32, limit_mps: Option<f32>, [begins, ends]: [Vec3; 2]) -> Self {
        let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z).normalize_or_zero();
        let along = flat(begins).dot(flat(ends));
        Self {
            gave_way: if has_waited_enough(gave_way_s) {
                -gave_way_s
            } else {
                0.0
            },
            road: -limit_mps.unwrap_or(0.0),
            turn: if along >= STRAIGHT_COS {
                0
            } else if along >= BACK_COS {
                1
            } else {
                2
            },
        }
    }

    pub fn order(&self, other: &Self) -> Ordering {
        self.gave_way
            .total_cmp(&other.gave_way)
            .then(self.road.total_cmp(&other.road))
            .then(self.turn.cmp(&other.turn))
    }

    /// The one that goes later.
    pub fn later(self, other: Self) -> Self {
        if self.order(&other).is_lt() {
            other
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A turn as the road cook makes them: straight, or a corner of a circle of the lines'
    /// distance less the lane's, between lines `r` from the centre. Comes the way of (dx, dz).
    fn way((dx, dz): P, turn: f64, r: f64) -> Curve {
        // In the frame of a car that comes along +x with its right at +z: it enters at
        // (-r, 1.75).
        let local = |t: f64| -> P {
            if turn == 0.0 {
                return (-r + 2.0 * r * t, 1.75);
            }
            // To the right the corner is nearer than to the left.
            let radius = r - 1.75 * turn;
            let a = t * std::f64::consts::FRAC_PI_2;
            (
                -r + radius * a.sin(),
                1.75 + turn * radius * (1.0 - a.cos()),
            )
        };
        let mut points = [(0.0, 0.0); POINTS];
        for (k, p) in points.iter_mut().enumerate() {
            let (x, z) = local(k as f64 / (POINTS - 1) as f64);
            *p = (x * dx - z * dz, x * dz + z * dx);
        }
        Curve {
            points,
            length_m: if turn == 0.0 {
                2.0 * r
            } else {
                (r - 1.75 * turn) * std::f64::consts::FRAC_PI_2
            },
            min_radius_m: if turn == 0.0 {
                10_000.0
            } else {
                r - 1.75 * turn
            },
            width_m: 3.5,
        }
    }

    const NEAR_TURN: f64 = 1.0;
    const ACROSS: f64 = -1.0;

    #[test]
    fn a_lorry_takes_more_room() {
        // Two opposite arms, one lane each way: the ways, the lines' distance, and whether two
        // cars of 4.5 m and two lorries of 12 m conflict.
        for (a, b, r, cars, lorries) in [
            (0.0, 0.0, 14.0, false, false),
            (0.0, 0.0, 8.0, false, false),
            (0.0, NEAR_TURN, 14.0, false, true),
            (0.0, NEAR_TURN, 8.0, false, true),
            (0.0, ACROSS, 14.0, true, true),
            (0.0, ACROSS, 8.0, true, true),
            (NEAR_TURN, ACROSS, 14.0, true, true),
            (NEAR_TURN, NEAR_TURN, 8.0, false, false),
            (ACROSS, ACROSS, 14.0, false, false),
            (ACROSS, ACROSS, 8.0, true, true),
        ] {
            let (x, y) = (way((1.0, 0.0), a, r), way((-1.0, 0.0), b, r));
            for (length_m, want) in [(4.5, cars), (12.0, lorries)] {
                let what = format!("{a} and {b}, lines at {r} m, {length_m} m long");
                assert_eq!(x.shared(length_m, &y, length_m).is_some(), want, "{what}");
                assert_eq!(y.shared(length_m, &x, length_m).is_some(), want, "{what}");
            }
        }
        // Two streets that cross.
        let (x, y) = (way((1.0, 0.0), 0.0, 14.0), way((0.0, 1.0), 0.0, 14.0));
        assert!(x.shared(4.5, &y, 4.5).is_some());
    }

    /// The least distance of the cut of `way` from `from_m` to `to_m` from the whole of `other`.
    fn least_m(way: &Curve, from_m: f32, to_m: f32, other: &Curve) -> f64 {
        let at = |s_m: f32| {
            let t = f64::from(s_m) / way.length_m * (POINTS - 1) as f64;
            let k = (t as usize).min(POINTS - 2);
            let (a, b, t) = (way.points[k], way.points[k + 1], t - k as f64);
            (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
        };
        let far = |p: P, q: &[P]| off2(p, q[0], q[1]).sqrt();
        (0..=40)
            .map(|k| at(from_m + (to_m - from_m) * k as f32 / 40.0))
            .flat_map(|p| other.points.windows(2).map(move |q| far(p, q)))
            .fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn shared_places() {
        let east = |turn| way((1.0, 0.0), turn, 14.0);
        let west = |turn| way((-1.0, 0.0), turn, 14.0);
        let south = |turn| way((0.0, 1.0), turn, 14.0);
        // Two straight ways cross 12.25 m and 15.75 m from their lines.
        let [a, b] = east(0.0).shared(4.5, &south(0.0), 4.5).unwrap();
        for (s, cross_m) in [(a, 12.25), (b, 15.75)] {
            assert!(s.start_m < cross_m && cross_m < s.end_m, "{s:?}");
            assert!((5.5..=8.0).contains(&(s.end_m - s.start_m)), "{s:?}");
        }
        // Outside its place each way keeps the distance, and one cut further in it does not.
        for (x, y, long_m) in [
            (east(0.0), south(0.0), 4.5),
            (east(0.0), west(ACROSS), 4.5),
            (east(ACROSS), south(0.0), 12.0),
            (east(ACROSS), south(ACROSS), 4.5),
        ] {
            let [a, b] = x.shared(long_m, &y, long_m).unwrap();
            assert_eq!(y.shared(long_m, &x, long_m), Some([b, a]));
            let apart = APART_M + x.bend_m(long_m) + y.bend_m(long_m);
            for (w, other, s) in [(&x, &y, a), (&y, &x, b)] {
                let whole_m = w.length_m as f32;
                let cut_m = whole_m / ((POINTS - 1) * CUTS) as f32;
                let near_m = apart - 1.0e-4;
                if s.start_m > 0.0 {
                    assert!(least_m(w, 0.0, s.start_m, other) >= near_m, "{s:?}");
                    assert!(least_m(w, 0.0, s.start_m + cut_m, other) < apart);
                }
                if s.end_m < whole_m - 0.01 {
                    assert!(least_m(w, s.end_m, whole_m, other) >= near_m, "{s:?}");
                    assert!(least_m(w, s.end_m - cut_m, whole_m, other) < apart);
                }
            }
        }
        // A long body on a turn takes more of both ways, and one that joins never leaves.
        let long = |m| {
            let [a, b] = east(ACROSS).shared(m, &south(0.0), 4.5).unwrap();
            (a.end_m - a.start_m, b.end_m - b.start_m)
        };
        let (car, lorry) = (long(4.5), long(12.0));
        assert!(car.0 < lorry.0 && car.1 < lorry.1, "{car:?} {lorry:?}");
        let (across, near) = (east(ACROSS), west(NEAR_TURN));
        let [a, b] = across.shared(4.5, &near, 4.5).unwrap();
        assert!((f64::from(a.end_m) - across.length_m).abs() < 0.01);
        assert!((f64::from(b.end_m) - near.length_m).abs() < 0.01);
        assert_eq!(east(0.0).shared(4.5, &west(0.0), 4.5), None);
    }

    #[test]
    fn a_stiff_rear_lies_further_back_in_a_bend() {
        assert!((way((1.0, 0.0), 0.0, 14.0).rear_m(20.0, 12.0) - 8.0).abs() < 0.001);
        let bend = way((1.0, 0.0), NEAR_TURN, 11.75);
        assert!((bend.rear_m(20.0, 12.0) - 7.28).abs() < 0.001);
        assert!((bend.rear_m(20.0, 4.5) - 15.462).abs() < 0.001);
    }

    #[test]
    fn a_car_asks_before_it_is_too_near_to_stop() {
        for speed in 0..=60 {
            let v = speed as f32;
            let stopping = v * v / 6.0;
            assert!(near_m(v, 0.3, stopping) > stopping + v / 30.0);
        }
    }

    #[test]
    fn a_car_takes_its_time() {
        // From standing at 2 m/s²: 9 m in 3 s, and at most 4 m/s after 2 s and 4 m.
        assert_eq!(takes_s(9.0, 0.0, 2.0, 20.0), (3.0, 6.0));
        assert_eq!(takes_s(12.0, 0.0, 2.0, 4.0), (4.0, 4.0));
        assert_eq!(takes_s(12.0, 6.0, 2.0, 4.0), (3.0, 4.0));
    }

    #[test]
    fn who_goes_first() {
        let (east, south) = (Vec3::X, Vec3::Z);
        let place =
            |gave: f32, limit: Option<f32>, ends: Vec3| Place::new(gave, limit, [east, ends]);
        let first_to_last = [
            place(30.0, Some(8.0), -east),
            place(20.0, Some(8.0), south),
            place(0.0, Some(14.0), -east),
            place(19.9, Some(8.0), east),
            place(0.0, Some(8.0), south),
            place(0.0, Some(8.0), -east),
        ];
        for pair in first_to_last.windows(2) {
            assert!(pair[0].order(&pair[1]).is_lt(), "{pair:?}");
            assert_eq!(pair[0].later(pair[1]), pair[1]);
            assert_eq!(pair[1].later(pair[0]), pair[1]);
        }
    }
}
