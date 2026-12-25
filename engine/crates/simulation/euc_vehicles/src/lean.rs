//! Two-wheelers: the rider who leans, balances and holds the vehicle (vehicles spec, Two-wheelers).
//!
//! `steer` is what the rider wants: a turn, for which the vehicle must lean first. A turn's tyre
//! forces push at the ground, under the centre of mass, and so tip the vehicle out of it; its
//! weight tips it in. The rider steers the front tyre to the force that brings the lean to what
//! the turn wants, which for a lean to the right is first one to the left: countersteer. What the
//! tyres do not give, their weight does by leaning, as a couple about the way the nose points.
//!
//! Turning, braking and pulling share what the ground holds, and neither wheel is let off it: a
//! rider brakes with both brakes by the load on each.

use euc_math::{det, Vec3};

use crate::assists::most_slip_angle;
use crate::drivetrain::Driveline;
use crate::model::vec3;
use crate::wheels::{finite, within, ChassisForces, ChassisKinematics, Wheels};
use crate::{AssistMask, DamageEffects, VehicleDesc, VehicleInput};

const G: f32 = 9.81;
/// What a turn alone may use of what the rider uses of the ground: the rest holds its speed.
const MOST_ACROSS: f32 = 0.95;
/// What a turn leaves of the lock, above the speeds at which the lock says how it turns.
const LEFT_OF_LOCK: f32 = 0.4;
/// Slower than this along its nose, the way a wheel goes is no angle to go by.
const LEAST_WAY_MPS: f32 = 1.0;

/// What the rider does in a step.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Rider {
    /// The front wheel's angle to the right, and what each axle is braked with, in place of the
    /// input's.
    pub steer_rad: Option<f32>,
    pub brake_nm: Option<[f32; 2]>,
    /// Nobody holds it any more.
    pub fallen: bool,
    couple: Vec3,
    up: Vec3,
    com: Vec3,
}

/// What a rider goes by, of a vehicle that does not go by `carried`.
pub(crate) struct Ridden<'a> {
    pub desc: &'a VehicleDesc,
    pub line: &'a Driveline,
    pub damage: &'a DamageEffects,
    pub on: AssistMask,
    /// Over the ground that carries it.
    pub linear: Vec3,
    pub angular: Vec3,
    pub grips: [f32; 2],
    pub dt: f32,
}

impl Rider {
    pub fn new(
        ridden: &Ridden<'_>,
        input: &mut VehicleInput,
        chassis: &ChassisKinematics,
        before: &Wheels,
    ) -> Self {
        let desc = ridden.desc;
        let lean = &desc.lean;
        let turn = chassis.rotation;
        let [up, nose, right] = [Vec3::Y, -Vec3::Z, Vec3::X].map(|to| turn.rotate(to));
        let com = turn.rotate(vec3(desc.chassis.com_offset));
        let mut out = Self {
            fallen: before.fallen,
            up,
            com,
            ..Self::default()
        };
        let flat = Vec3::new(nose.x, 0.0, nose.z).normalize_or_zero();
        let side = Vec3::new(-flat.z, 0.0, flat.x);
        let angle = det::atan2(up.dot(side), up.y);
        let states = [&before.states[0], &before.states[1]];
        let grounded = states.map(|s| s.grounded && before.count == 2);
        let speed = ridden.linear.dot(flat);
        let sideways = ridden.linear.dot(side);
        // To the right.
        let yaws = -ridden.angular.y;
        let axles = &desc.axles;
        let places = [0, 1].map(|k| desc.chassis.com_offset[2] - axles[k].position[2]);
        let base = (places[0] - places[1]).max(0.1);
        let balances = ridden.on.balance && desc.assists.balance > 0.0;
        if balances {
            let slides = det::atan2(sideways + places[1] * yaws, speed.abs().max(LEAST_WAY_MPS));
            out.fallen |= angle.abs() > lean.fallen_rad
                || grounded[1] && speed.abs() > lean.slow_mps && slides.abs() > lean.slide_rad;
        }
        if out.fallen || !balances || flat == Vec3::ZERO {
            if out.fallen {
                *input = VehicleInput {
                    handbrake: false,
                    ..VehicleInput::default()
                };
            }
            return out;
        }

        let mass = desc.chassis.mass_kg;
        // How high the centre of mass is over the ground, along the vehicle's up.
        let rest = |k: usize| {
            let wheel = &axles[k].wheel;
            desc.chassis.com_offset[1] - axles[k].position[1]
                + wheel.suspension.rest_length_m
                + wheel.radius_m
        };
        let heights = [0, 1].map(|k| match grounded[k] {
            true => (com - vec3(states[k].point)).dot(up),
            false => rest(k),
        });
        let height = (0.5 * (heights[0] + heights[1])).max(0.05);
        let share = |k: usize| (places[1 - k] / base).abs();
        let grip = [0, 1].map(|k| {
            lean.grip_share
                * ridden.grips[k]
                * ridden.damage.tyre_grip(k)
                * axles[k].wheel.tyre.peak_mu
        });
        let holds = G * grip[0].min(grip[1]);

        // One budget: asking for all of two things gets a part of each.
        let whole = (input.steer * input.steer + input.brake * input.brake)
            .sqrt()
            .max(1.0);
        let steer = input.steer / whole;
        let fast = speed.abs();
        let blend = ((fast - lean.slow_mps) / lean.slow_mps).clamp(0.0, 1.0);
        // At a speed at which the ground holds the tightest turn, some of the lock is left to
        // balance with.
        let whole_lock = axles[0].max_steer_rad.abs() * ridden.damage.steering();
        let lock = whole_lock * (1.0 - LEFT_OF_LOCK * blend);
        let tightest = det::tan(lock) / base;
        let most = ((MOST_ACROSS * holds).min(G * det::tan(lean.most_rad))).min(fast * fast * tightest);
        let wanted = steer * most;
        let aim = det::atan2(wanted, G);

        // How the lean is to go on, and the push across at the ground that alone makes it.
        let (missing, rate) = (aim - angle, ridden.angular.dot(nose));
        let pace = lean.pace_rad_s.min(0.5 / ridden.dt);
        let leans = within(0.5 * pace * missing, -lean.rate_rad_s, lean.rate_rad_s);
        let hastens = 2.0 * pace * (leans - rate);
        let about = desc.chassis.inertia[2] + mass * height * height;
        let (sin, cos) = (det::sin(angle), det::cos(angle).max(0.1));
        let holds_lean = G * sin / cos;
        let asks = about * hastens / (mass * height * cos);
        let counter = lean.counter_mps2;
        let across = within(holds_lean - within(asks, -counter, counter), -holds, holds);
        // Steered by hand it must not turn more, or less, than the rider can lean against.
        let turns = |across: f32| det::atan2(across * base, (fast * fast).max(1e-3));
        let follows = |angle: f32| {
            let [least, most] = [holds_lean - counter, holds_lean + counter];
            within(
                angle,
                turns(within(least, -holds, holds)),
                turns(within(most, -holds, holds)),
            )
        };

        // Slowly the lock says how it turns, and fast the front tyre's slip.
        let by_lock = follows(steer * lock);
        // Braking moves load to the front, and pulls at the ground beside a leaned vehicle's centre
        // of mass, which turns it out of its turn: the front makes up for it, and the rear eases.
        let stands = (height * cos).max(0.05);
        // A wheel steered far holds the vehicle back with what it gives across.
        let given = [0, 1].map(|k| {
            let [along, across] = if grounded[k] { states[k].force_n } else { [0.0; 2] };
            let (sin, cos) = (det::sin(states[k].steer_rad), det::cos(states[k].steer_rad));
            [along * cos - across * sin, along * sin + across * cos]
        });
        let slowing = -(given[0][0] + given[1][0]) / mass;
        let given = given[0][1] + given[1][1];
        let carries = [share(0), share(1)];
        let carries = [
            (carries[0] + slowing * stands / (base * G)).clamp(0.05, 1.0),
            (carries[1] - slowing * stands / (base * G)).clamp(0.05, 1.0),
        ];
        let evens = slowing * height * sin / base;
        let needs = |across: f32| [share(0) * across + evens, share(1) * across - evens];
        // The brush's slip for a share of what it holds, from none to where all of it slides.
        let slip = |k: usize| {
            let most = G * carries[k] * grip[k] / lean.grip_share;
            let part = (needs(across)[k] / most.max(1e-3)).clamp(-0.98, 0.98);
            let slip = 1.0 - det::pow(1.0 - part.abs(), 1.0 / 3.0);
            (slip * most_slip_angle(&axles[k].wheel.tyre, ridden.grips[k])).copysign(part)
        };
        // The front wheel's way over the ground, and what it is once the rear has followed.
        let way = det::atan2(sideways + places[0] * yaws, fast.max(LEAST_WAY_MPS));
        let settled = turns(across) - slip(1);
        let turns_at = across / fast.max(lean.slow_mps);
        let by_slip = settled
            + (way - settled) * lean.follow
            + slip(0)
            + lean.steady_s * (turns_at - yaws);
        let angle_rad = by_lock + (by_slip - by_lock) * blend;
        out.steer_rad = Some(within(angle_rad, -whole_lock, whole_lock) + ridden.damage.misaligned_rad());

        // What the tyres gave across in the last step they may give in this one.
        let balance = desc.assists.balance;
        let on_ground = grounded[0] || grounded[1];
        let (wanted, cap) = if on_ground {
            let tips = height * (mass * G * sin - given * cos);
            (about * hastens - tips, lean.couple_share * mass * G * height)
        } else {
            let own = desc.chassis.inertia[2];
            (own * hastens, lean.air_share * mass * G * height)
        };
        out.couple = nose * (balance * within(wanted, -cap, cap));

        // What is left to brake and pull with, and what leaves both wheels on the ground.
        let uses = (G * sin / cos).abs().max((given / mass).abs()).min(holds);
        let left = (holds * holds - uses * uses).max(0.0).sqrt();
        let keep = lean.keep_load.map(|part| 1.0 - part);
        // The more of the ground the turn uses, the more the rear needs to hold it with.
        let eases = 1.0 - lean.ease * uses / holds.max(1e-3);
        let stops = left.min(eases * keep[1] * G * places[0].max(0.0) / stands);
        let pulls = left.min(keep[0] * G * (-places[1]).max(0.0) / stands);
        let slows = input.brake / whole * stops;
        // What the engine holds the rear wheel back with, with the throttle closed.
        let radius = axles[1].wheel.radius_m;
        let gear = before.drivetrain.gear;
        let turning = states[1].spin_rad_s.max(fast / radius.max(0.01));
        let held = ridden.line.held_back(desc, gear, turning) / radius.max(0.01) / mass;
        let output = fast / radius.max(0.01);
        let (pull, turns_with) = ridden
            .line
            .pull(desc, gear.max(1), output)
            .unwrap_or_default();
        let turns_with = [0.0, if gear > 0 { turns_with } else { 0.0 }];
        let loads = [
            (share(0) * G + slows * stands / base) * mass,
            (share(1) * G - slows * stands / base) * mass,
        ];
        let parts = loads.map(|n| n.max(0.0) / (mass * G));
        // The rear brakes with the engine first, and a touch of throttle takes off what is too much.
        let slowed = parts.map(|part| slows * part);
        let may = if input.brake > 0.0 { slowed[1] } else { 0.5 * left * parts[1] };
        let over = (held - may).max(0.0);
        out.brake_nm = Some([0, 1].map(|k| {
            let wheel = &axles[k].wheel;
            let by_engine = if k == 1 { held.min(slowed[1]) } else { 0.0 };
            // What turns with the wheel slows down with it.
            let turns = (wheel.inertia + turns_with[k]) * slowing.clamp(0.0, slows) / wheel.radius_m;
            ((slowed[k] - by_engine) * mass * wheel.radius_m + turns).min(axles[k].brake_torque_nm)
        }));
        if input.throttle > 0.0 || over > 0.0 {
            // A clutch that slips takes what the engine gives at its own speed.
            let slips = ridden.line.slipping(desc, &before.drivetrain);
            let turns: f32 = turns_with[1] + axles[0].wheel.inertia + axles[1].wheel.inertia;
            let pull = pull * slips / radius / (mass + turns / (radius * radius));
            // Over a crest or a bump, or as it is thrown upright, the nose may still rise.
            let pulls = if grounded[1] {
                let from = vec3(states[1].normal);
                let lifts = det::atan2(nose.dot(from), up.dot(from));
                let soon = lifts + lean.look_s * ridden.angular.dot(right);
                pulls * (1.0 - (soon / lean.lift_rad).clamp(0.0, 1.0))
            } else {
                pulls
            };
            // From all of the hold back to all of the pull.
            let range = (pull + held).max(1e-3);
            input.throttle = input
                .throttle
                .min((pulls + held) / range)
                .max((over / range).min(1.0));
        }
        out
    }

    pub fn push(&self, chassis: &ChassisKinematics, out: &mut ChassisForces, dt: f32) {
        let force = self.couple.cross(self.up) * (0.5 * dt);
        if force == Vec3::ZERO || !finite(force) {
            return;
        }
        for (force, arm) in [(force, self.up), (-force, -self.up)] {
            out.push(force, chassis.position.offset(self.com + arm), None);
        }
    }
}
