//! How a vehicle rides at rest: where its springs carry its weight, on flat ground for a Kinematic
//! vehicle, and on the ground that is there for one that is about to get a body.

use euc_math::Vec3;

use crate::desc::VehicleDesc;
use crate::model::vec3;
use crate::wheels::{spring_force, spring_rate};
use crate::{DamageEffects, MAX_WHEELS};

const STANDARD_GRAVITY: f32 = 9.81;
/// Newton's steps to the springs' balance, and how near to it, in metres, is near enough.
const ROUNDS: usize = 12;
const NEAR_M: f32 = 1e-5;
/// Wheels that stand closer together than this do not hold the chassis level that way.
const LEAST_SPREAD_M: f32 = 0.1;

/// A chassis over the ground: how high its origin is, and how much higher each metre to its rear
/// and to its right.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Ride {
    pub height_m: f32,
    pub rear: f32,
    pub right: f32,
}

/// Where each wheel's suspension meets the chassis, in the chassis' axes, and its axle.
pub(crate) fn mounts(desc: &VehicleDesc) -> impl Iterator<Item = (usize, Vec3)> + '_ {
    desc.axles.iter().enumerate().flat_map(|(index, axle)| {
        let sides: &[f32] = if axle.wheel_count() == 1 {
            &[0.0]
        } else {
            &[-1.0, 1.0]
        };
        sides.iter().map(move |side| {
            let across = Vec3::new(side * axle.half_track_m, 0.0, 0.0);
            (index, vec3(axle.position) + across)
        })
    })
}

/// The front and the rear axle's places along the chassis: the ends of the box without two axles.
pub(crate) fn ends(desc: &VehicleDesc) -> [f32; 2] {
    let along = desc.axles.iter().map(|axle| axle.position[2]);
    let front = along.clone().fold(f32::INFINITY, f32::min);
    let rear = along.fold(f32::NEG_INFINITY, f32::max);
    if rear - front >= LEAST_SPREAD_M {
        [front, rear]
    } else {
        let half = desc.chassis.half_extents_m[2].max(LEAST_SPREAD_M);
        [-half, half]
    }
}

/// The stiffest corner's spring rate over the mass it moves, which also turns the chassis.
pub(crate) fn stiffest(desc: &VehicleDesc) -> f32 {
    let com = vec3(desc.chassis.com_offset);
    let [ix, _, iz] = desc.chassis.inertia;
    mounts(desc).fold(0.0, |most, (axle, mount)| {
        let suspension = &desc.axles[axle].wheel.suspension;
        let arm = mount - com;
        let per_kg = 1.0 / desc.chassis.mass_kg + arm.z * arm.z / ix + arm.x * arm.x / iz;
        most.max(suspension.spring_n_per_m * (1.0 + suspension.progression) * per_kg)
    })
}

/// Where the springs carry the chassis, over ground that is `ground` high under each wheel,
/// measured along the chassis' up from one level, and how far each is compressed. For a vehicle that
/// has all its wheels, burst or not.
pub(crate) fn settled(
    desc: &VehicleDesc,
    damage: &DamageEffects,
    ground: &[f32],
) -> (Ride, [f32; MAX_WHEELS]) {
    let com = vec3(desc.chassis.com_offset);
    let weight = desc.chassis.mass_kg * STANDARD_GRAVITY;
    let mut squeezed = [0.0; MAX_WHEELS];
    let count = desc.wheel_count();
    if count == 0 {
        let height_m = desc.chassis.half_extents_m[1] + ground.first().copied().unwrap_or(0.0);
        let ride = Ride {
            height_m,
            ..Ride::default()
        };
        return (ride, squeezed);
    }
    let spread = |of: fn(Vec3) -> f32| {
        let (low, high) = mounts(desc).fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), m| {
            (l.min(of(m.1)), h.max(of(m.1)))
        });
        high - low >= LEAST_SPREAD_M
    };
    let (long, wide) = (spread(|m| m.z), spread(|m| m.x));
    let level = |index: usize| ground.get(index).copied().unwrap_or(0.0);
    // How far a wheel's spring is compressed.
    let squeeze = |ride: &Ride, index: usize, axle: usize, mount: Vec3| {
        let wheel = &desc.axles[axle].wheel;
        let up = ride.height_m + mount.y + ride.rear * mount.z + ride.right * mount.x;
        wheel.suspension.rest_length_m + damage.radius_m(index, wheel) - (up - level(index))
    };
    // To start, every wheel a third into its travel.
    let mut ride = Ride::default();
    for (index, (axle, mount)) in mounts(desc).enumerate() {
        let free = squeeze(&Ride::default(), index, axle, mount);
        ride.height_m += (free - desc.axles[axle].wheel.suspension.travel_m / 3.0) / count as f32;
    }
    for _ in 0..ROUNDS {
        // What is missing of the weight and of the moments about the centre of mass, and how each
        // changes with the ride.
        let mut missing = [weight, 0.0, 0.0];
        let mut rates = [[0.0f32; 3]; 3];
        for (index, (axle, mount)) in mounts(desc).enumerate() {
            let suspension = &desc.axles[axle].wheel.suspension;
            let compression = squeeze(&ride, index, axle, mount);
            let force = spring_force(suspension, compression);
            let rate = spring_rate(suspension, compression.max(0.0));
            let arm = [1.0, mount.z - com.z, mount.x - com.x];
            let moves = [1.0, mount.z, mount.x];
            for row in 0..3 {
                missing[row] -= force * arm[row];
                for column in 0..3 {
                    rates[row][column] += rate * arm[row] * moves[column];
                }
            }
        }
        // The anti-roll bars hold the sides together.
        let mut first = 0;
        for (axle_index, axle) in desc.axles.iter().enumerate() {
            if axle.wheel_count() == 2 {
                let x = axle.half_track_m;
                let mount = vec3(axle.position);
                let at = |side: f32| mount + Vec3::new(side * x, 0.0, 0.0);
                let lean = squeeze(&ride, first, axle_index, at(-1.0))
                    - squeeze(&ride, first + 1, axle_index, at(1.0));
                missing[2] -= axle.anti_roll_n_per_m * lean * (-2.0 * x);
                rates[2][2] += axle.anti_roll_n_per_m * 4.0 * x * x;
            }
            first += axle.wheel_count();
        }
        for (held, free) in [(1, long), (2, wide)] {
            if !free {
                rates[held] = [0.0; 3];
                rates[held][held] = 1.0;
                missing[held] = 0.0;
            }
        }
        // More height compresses the springs less.
        let Some(by) = solve(rates, missing) else {
            break;
        };
        ride.height_m -= by[0];
        ride.rear -= by[1];
        ride.right -= by[2];
        if by.iter().all(|by| by.abs() < NEAR_M) {
            break;
        }
    }
    for (index, (axle, mount)) in mounts(desc).enumerate() {
        squeezed[index] = squeeze(&ride, index, axle, mount).max(0.0);
    }
    (ride, squeezed)
}

/// `a * x = b`, by Cramer's rule.
pub(crate) fn solve(a: [[f32; 3]; 3], b: [f32; 3]) -> Option<[f32; 3]> {
    let determinant = |m: &[[f32; 3]; 3]| {
        let [r, s, t] = m.map(vec3);
        r.dot(s.cross(t))
    };
    let whole = determinant(&a);
    let by = [0, 1, 2].map(|column| {
        let mut with = a;
        for row in 0..3 {
            with[row][column] = b[row];
        }
        determinant(&with) / whole
    });
    by.iter().all(|x| x.is_finite()).then_some(by)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::examples;

    #[test]
    fn the_springs_carry_the_weight_on_level_and_on_uneven_ground() {
        let examples = [
            examples::car(),
            examples::gravity_cart(),
            examples::motorbike(),
        ];
        for desc in examples.map(Result::unwrap) {
            println!("{} {}", desc.name, stiffest(&desc) / 900.0);
            for ground in [[0.0; 4], [0.03, 0.0, 0.0, 0.0], [0.0, 0.05, 0.0, 0.05]] {
                let (ride, squeezed) = settled(&desc, &DamageEffects::default(), &ground);
                let com = vec3(desc.chassis.com_offset);
                let (mut force, mut pitch) = (0.0, 0.0);
                for (index, (axle, mount)) in mounts(&desc).enumerate() {
                    let f = spring_force(&desc.axles[axle].wheel.suspension, squeezed[index]);
                    force += f;
                    pitch += f * (mount.z - com.z);
                }
                let weight = desc.chassis.mass_kg * STANDARD_GRAVITY;
                assert!(
                    (force / weight - 1.0).abs() < 1e-3,
                    "{} {ride:?}",
                    desc.name
                );
                assert!(pitch.abs() < 1e-3 * weight, "{} {ride:?}", desc.name);
            }
        }
    }
}
