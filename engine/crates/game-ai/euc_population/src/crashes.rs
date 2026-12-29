//! Whether something strikes a car of the traffic, and hard enough that the car is thrown (POP-29).
//! It is asked a little ahead: then the car has a dynamic body when they touch, and physics makes of
//! it what it makes of any two cars.

use euc_math::{Vec3, WorldPos};

use crate::RoadUser;

/// A blow that changes the car's own speed by this much takes it out of the traffic.
const CRASH_MPS: f32 = 1.0;
/// Somebody this much higher or lower is on another road.
const SAME_ROAD_M: f32 = 3.0;
/// How far a car reaches from about its middle, of its length and beside that: half its length, what
/// its width adds, two ticks of its way, and how far off that middle is in a bend.
const SPARE_LENGTH: f32 = 0.6;
const SPARE_M: f32 = 2.0;
/// How much wider each box is all round, for what turns and what comes faster.
const WIDER_M: f32 = 0.05;

/// A vehicle that may strike another.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Striker {
    pub user: RoadUser,
    mass_kg: f32,
    /// How far from its middle any of it comes by the end of the next tick.
    reach_m: f32,
}

impl Striker {
    pub fn new(user: RoadUser, mass_kg: f32, dt: f32) -> Self {
        let corner = user.ahead.dot(user.ahead) + user.aside.dot(user.aside);
        let goes_m = user.velocity_mps.length() * 2.0 * dt;
        Self {
            user,
            mass_kg,
            reach_m: corner.sqrt() + goes_m + 2.0 * WIDER_M,
        }
    }

    /// Whether it may reach a car whose middle is about there, before anybody looks closer.
    pub fn may_reach(&self, middle: WorldPos, length_m: f32) -> bool {
        let off = middle.relative_to(self.user.pos);
        let near = self.reach_m + SPARE_LENGTH * length_m + SPARE_M;
        off.dot(off) < near * near
    }
}

/// Whether `other` strikes `car` by the end of the next tick, so that the car would change its speed
/// by [`CRASH_MPS`] or more.
pub(crate) fn strikes(car: &Striker, other: &Striker, dt: f32) -> bool {
    let off = car.user.pos.relative_to(other.user.pos);
    let near = car.reach_m + other.reach_m;
    let is_near = off.y.abs() < SAME_ROAD_M && off.dot(off) < near * near;
    if !is_near {
        return false;
    }
    let mass_kg = car.mass_kg + other.mass_kg;
    let car = &car.user;
    let comes = other.user.velocity_mps - car.velocity_mps;
    let (_, way) = gap(car, &other.user, off);
    if comes.dot(way) * other.mass_kg < CRASH_MPS * mass_kg {
        return false;
    }
    let touches = |after_s: f32| gap(car, &other.user, off - comes * after_s).0 < 2.0 * WIDER_M;
    touches(dt) || touches(2.0 * dt)
}

/// How far apart two boxes are on the ground along the side of either that has them furthest apart,
/// less than 0 if they overlap, and which way that is, from the other to the car. `off` is from the
/// other's middle to the car's.
fn gap(car: &RoadUser, other: &RoadUser, off: Vec3) -> (f32, Vec3) {
    let sides = [car.ahead, car.aside, other.ahead, other.aside];
    let mut furthest = (f32::NEG_INFINITY, Vec3::ZERO);
    for side in sides {
        let way = Vec3::new(side.x, 0.0, side.z).normalize_or_zero();
        let way = if off.dot(way) < 0.0 { -way } else { way };
        let apart = off.dot(way) - car.half_m(way) - other.half_m(way);
        if apart > furthest.0 {
            furthest = (apart, way);
        }
    }
    furthest
}

#[cfg(test)]
mod tests {
    use euc_math::DVec3;

    use super::*;

    const DT: f32 = 1.0 / 60.0;

    /// 4 m long and 2 m wide, facing `way` and going that way.
    fn car(x: f64, z: f64, way: Vec3, mps: f32) -> RoadUser {
        RoadUser {
            pos: WorldPos(DVec3::new(x, 0.0, z)),
            ahead: way * 2.0,
            aside: way.cross(Vec3::Y),
            velocity_mps: way * mps,
        }
    }

    fn hit(car: RoadUser, by: RoadUser, by_kg: f32) -> bool {
        let [car, by] = [(car, 1_000.0), (by, by_kg)].map(|(u, kg)| Striker::new(u, kg, DT));
        strikes(&car, &by, DT)
    }

    #[test]
    fn a_blow_counts_by_the_cars_own_change_of_speed() {
        let stands = car(0.0, 0.0, Vec3::X, 0.0);
        let behind = |mps: f32| car(-4.05, 0.0, Vec3::X, mps);
        // Equal ones share what they close at.
        assert!(!hit(stands, behind(1.9), 1_000.0));
        assert!(hit(stands, behind(2.1), 1_000.0));
        // A heavy one gives all of it, a light one little.
        assert!(hit(stands, behind(1.2), 9_000.0));
        assert!(!hit(stands, behind(5.0), 200.0));
        // It drives away as fast, or faster.
        assert!(!hit(car(0.0, 0.0, Vec3::X, 14.0), behind(14.0), 9_000.0));
        assert!(!hit(car(0.0, 0.0, Vec3::X, 14.0), behind(8.0), 9_000.0));
        // Whichever of the two it is that comes.
        assert!(hit(car(0.0, 0.0, -Vec3::X, 8.0), behind(0.0), 1_000.0));
    }

    #[test]
    fn it_is_seen_two_ticks_ahead_and_no_more() {
        let stands = car(0.0, 0.0, Vec3::X, 0.0);
        let from = |m: f64| car(-4.0 - m, 0.0, Vec3::X, 30.0);
        // A metre in two ticks, and the 5 cm of each.
        assert!(hit(stands, from(1.05), 1_000.0));
        assert!(!hit(stands, from(1.15), 1_000.0));
        // One that is past already does not strike it again.
        let past = car(4.05, 0.0, Vec3::X, 30.0);
        assert!(!hit(stands, past, 1_000.0));
    }

    #[test]
    fn past_its_side_is_no_blow() {
        let stands = car(0.0, 0.0, Vec3::X, 0.0);
        let beside = |z: f64| car(-3.0, z, Vec3::X, 20.0);
        assert!(!hit(stands, beside(2.3), 1_000.0));
        // Along its side it does not close, though they all but touch.
        assert!(!hit(stands, beside(2.02), 1_000.0));
        // Into its side.
        let across = car(0.0, -3.1, Vec3::Z, 8.0);
        assert!(hit(stands, across, 1_000.0));
        // Over a bridge.
        let mut over = across;
        over.pos.0.y = 3.5;
        assert!(!hit(stands, over, 1_000.0));
        // What is not a number is nobody.
        over.pos.0.y = f64::NAN;
        assert!(!hit(stands, over, 1_000.0));
    }
}
