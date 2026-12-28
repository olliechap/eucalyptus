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

/// The middle line of a connector on the ground.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Curve {
    points: [P; POINTS],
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
            min_radius_m: f64::from(connector.min_radius_m),
            width_m: f64::from(lanes.lane(from)?.width_m()),
        })
    }

    /// How far the middle of a body of `length_m` cuts the tightest bend.
    fn bend_m(&self, length_m: f32) -> f64 {
        let l = f64::from(length_m);
        l * l / (8.0 * self.min_radius_m)
    }

    /// Whether a car on this way and one on `other` could touch.
    pub fn conflicts(&self, length_m: f32, other: &Self, other_length_m: f32) -> bool {
        let widths = APART_WIDTHS * (self.width_m + other.width_m) * 0.5;
        let apart = APART_M.min(widths) + self.bend_m(length_m) + other.bend_m(other_length_m);
        let (a, b) = (self.bounds(), other.bounds());
        if a.0 .0 - b.1 .0 >= apart
            || b.0 .0 - a.1 .0 >= apart
            || a.0 .1 - b.1 .1 >= apart
            || b.0 .1 - a.1 .1 >= apart
        {
            return false;
        }
        self.points.windows(2).any(|p| {
            let near = |q: &[P]| nearer(p[0], p[1], q[0], q[1], apart);
            other.points.windows(2).any(near)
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
                assert_eq!(x.conflicts(length_m, &y, length_m), want, "{what}");
                assert_eq!(y.conflicts(length_m, &x, length_m), want, "{what}");
            }
        }
        // Two streets that cross.
        let (x, y) = (way((1.0, 0.0), 0.0, 14.0), way((0.0, 1.0), 0.0, 14.0));
        assert!(x.conflicts(4.5, &y, 4.5));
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
