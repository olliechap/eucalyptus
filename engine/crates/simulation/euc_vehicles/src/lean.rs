//! Two-wheelers: the rider who balances and leans the vehicle (vehicles spec, Two-wheelers).
//!
//! The rider steers by intent: `steer` asks for a turn, and the vehicle has to lean for it first.
//! The front wheel turns for the lean there is, less for the lean that is missing, so that it is
//! briefly steered the other way: its tyre tips the vehicle over. What the tyre does not do, the
//! rider's body does, as a couple about the way it goes.

use euc_math::{det, Vec3};

use crate::model::vec3;
use crate::wheels::{within, ChassisForces, ChassisKinematics, Wheels};
use crate::{VehicleDesc, VehicleInput};

const G: f32 = 9.81;

/// What the rider does this step.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Rider {
    /// Of the couple, about the way the nose points: to the right.
    torque_nm: f32,
    ahead: Vec3,
    up: Vec3,
    com: Vec3,
}

impl Rider {
    pub fn new(
        desc: &VehicleDesc,
        input: &mut VehicleInput,
        chassis: &ChassisKinematics,
        before: &Wheels,
        (linear, angular): (Vec3, Vec3),
        grip: f32,
        dt: f32,
    ) -> Self {
        let lean = &desc.lean;
        let mut out = Self::default();
        let turn = chassis.rotation;
        let (up, ahead, right) = (
            turn.rotate(Vec3::Y),
            turn.rotate(-Vec3::Z),
            turn.rotate(Vec3::X),
        );
        let flat = Vec3::new(ahead.x, 0.0, ahead.z).normalize_or_zero();
        let side = Vec3::new(-flat.z, 0.0, flat.x);
        let angle = det::atan2(up.dot(side), up.y);
        let [front, rear] = [0, 1].map(|w| before.states.get(w).is_some_and(|s| s.grounded));
        if desc.assists.balance <= 0.0 || angle.abs() > lean.fallen_rad || flat == Vec3::ZERO {
            input.steer = 0.0;
            input.throttle = 0.0;
            return out;
        }
        let speed = linear.dot(flat).abs();
        let axles = &desc.axles;
        let base = (axles[1].position[2] - axles[0].position[2]).max(0.1);
        let lock = axles[0].max_steer_rad;
        let tightest = det::tan(lock.abs()) / base;
        // The sideways acceleration that is asked for: by the lock at a low speed, by the lean and
        // the grip at a high one.
        let most = det::tan(lean.most_rad).min(0.9 * grip * axles[0].wheel.tyre.peak_mu) * G;
        let most = (speed * speed * tightest).min(most);
        let wanted = input.steer * most;
        let aim = det::atan2(wanted, G);
        let missing = aim - angle;
        let rate = angular.dot(ahead);
        // By the lean there is, as it gets too fast for the handlebars alone.
        let by_lean = ((speed - lean.slow_mps) / lean.slow_mps).clamp(0.0, 1.0);
        let bend = |across: f32| across / (speed * speed).max(0.01);
        let has = bend(G * det::tan(angle) ) - lean.counter_steer * missing * bend(G);
        let bent = (1.0 - by_lean) * input.steer * tightest + by_lean * has;
        // The rear slides out a little and the front has to follow.
        if lock > 0.0 {
            input.steer = within(det::atan2(base * bent, 1.0) / lock, -1.0, 1.0);
        }
        let com = turn.rotate(vec3(desc.chassis.com_offset));
        let grounded = front || rear;
        if grounded {
            let [ix, _, iz] = desc.chassis.inertia;
            let _ = ix;
            let height = desc.chassis.com_offset[1] - axles[0].position[1]
                + axles[0].wheel.suspension.rest_length_m
                + axles[0].wheel.radius_m;
            let mass = desc.chassis.mass_kg;
            let about = iz + mass * height * height;
            // What tips it: its weight, less what the turn does.
            let turns = -angular.y * linear.dot(flat);
            let tips = mass * height * (G * det::sin(angle) - turns * det::cos(angle));
            let pace = lean.rate_rad_s;
            let wanted = about * (pace * pace * missing - 2.0 * pace * rate) - tips;
            // Not more than would throw it over within the step.
            let most = lean.most_torque_nm.min(about / (dt * dt));
            out.torque_nm = desc.assists.balance * within(wanted, -most, most);
        } else {
            let wanted = desc.chassis.inertia[2]
                * (lean.rate_rad_s * lean.rate_rad_s * missing - 2.0 * lean.rate_rad_s * rate);
            out.torque_nm = desc.assists.balance * within(wanted, -lean.most_torque_nm, lean.most_torque_nm);
        }
        // The front lifts, or the rear: it goes on turning for a while.
        let normal = before
            .states
            .iter()
            .take(2)
            .filter(|s| s.grounded)
            .fold(Vec3::ZERO, |sum, s| sum + Vec3::new(s.normal[0], s.normal[1], s.normal[2]));
        if let Some(normal) = (normal != Vec3::ZERO).then(|| normal.normalize_or_zero()) {
            let nose = det::atan2(ahead.dot(normal), up.dot(normal));
            let rising = angular.dot(right);
            let soon = nose + lean.look_s * rising;
            if !front {
                input.throttle *= 1.0 - (soon / lean.wheelie_rad).clamp(0.0, 1.0);
            }
            if !rear {
                input.brake *= 1.0 - (-soon / lean.stoppie_rad).clamp(0.0, 1.0);
            }
        }
        out.ahead = ahead;
        out.up = up;
        out.com = com;
        out
    }

    pub fn push(&self, chassis: &ChassisKinematics, out: &mut ChassisForces, dt: f32) {
        let force = self.ahead.cross(self.up) * (0.5 * self.torque_nm * dt);
        if force == Vec3::ZERO || !crate::wheels::finite(force) {
            return;
        }
        for (force, arm) in [(force, self.up), (-force, -self.up)] {
            out.push(force, chassis.position.offset(self.com + arm), None);
        }
    }
}
