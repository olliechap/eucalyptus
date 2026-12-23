//! The driver assists and the air (vehicles spec, What to build items 7 and 8).
//!
//! The assists keep one number between steps, the yaw rate the stability assist expects, and it is
//! in [`crate::Wheels`] with the rest of the state: a step stays a pure function.
//!
//! - **ABS** gives a braked wheel a speed its brake does not take it below ([`crate::drivetrain`]
//!   solves it with the wheel's spin), so the brake is exactly as strong as the slip allows.
//! - **Traction control** is the same from above: the clutch carries, and the engine turns, only
//!   as much as brings the driven wheels to that slip.
//! - **Steering assist** keeps the steered wheels within the angle to their way over the ground
//!   at which their tyres hold the most.
//! - **Stability assist** brakes the outer front wheel and closes the throttle as the rear axle
//!   slides sideways past `stability_slip_rad`, and brakes that wheel as the vehicle turns faster
//!   than its steer asks for. What it asks for is the steady turn of the vehicle's own weights and
//!   tyres, reached as quickly as they reach it.
//! - **Counter-steer** turns the wheels towards the way they go over the ground, by as much as the
//!   rear slides past the same angle.

use euc_math::{det, Vec3};

use crate::desc::{sample_curve, AssistDesc, AxleDesc, TyreParams};
use crate::tyre_models::{brush_share, FULL_SLIDE};
use crate::{AssistMask, VehicleDesc, VehicleInput};

/// Slower than this along the vehicle or a wheel, a slip is measured as if at this speed: a
/// wheel may then lock as the vehicle comes to rest, and no assist reads the direction of a
/// vehicle that hardly moves.
pub(crate) const LEAST_ASSISTED_MPS: f32 = 2.0;
/// Turns a tyre's stiffness by its load into one by acceleration: what vehicles are laid out for.
const STANDARD_GRAVITY: f32 = 9.81;
/// Air at sea level and 15 °C, in kg/m³.
const AIR_DENSITY: f32 = 1.225;

/// The assists that work in this step.
pub(crate) fn switched_on(
    desc: &AssistDesc,
    allowed: AssistMask,
    input: &VehicleInput,
) -> AssistMask {
    input.assists_override.unwrap_or(AssistMask {
        abs: desc.abs && allowed.abs,
        tcs: desc.tcs && allowed.tcs,
        esc: desc.esc && allowed.esc,
        steering: desc.steering && allowed.steering,
        countersteer: desc.countersteer && allowed.countersteer,
    })
}

/// What the assists that watch the whole vehicle make of its motion.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Stability {
    /// The vehicle's motion in its own frame: to the right and ahead at the centre of mass, and
    /// the yaw rate to the left.
    right_mps: f32,
    ahead_mps: f32,
    yaw_rad_s: f32,
    /// How far the rear axle's way over the ground is to the right of where the vehicle points,
    /// past the angle it may slide by.
    slide_rad: f32,
    /// How hard the outer front wheels are braked beyond the driver's own braking, as a share of
    /// their brakes, and how much of the throttle is left.
    pub brake: f32,
    pub throttle: f32,
    /// The yaw rate to the left that the steer asks for by now.
    pub expected_rad_s: f32,
}

impl Stability {
    /// `linear` and `angular` are the motion of the centre of mass in the chassis' frame, and
    /// `expected_rad_s` what the last step answered.
    pub fn new(
        desc: &VehicleDesc,
        turning: &Turning,
        on: AssistMask,
        steer: f32,
        (linear, angular): (Vec3, Vec3),
        expected_rad_s: f32,
        dt: f32,
    ) -> Self {
        let mut out = Self {
            right_mps: linear.x,
            ahead_mps: -linear.z,
            yaw_rad_s: angular.y,
            throttle: 1.0,
            expected_rad_s: angular.y,
            ..Self::default()
        };
        if !(on.esc || on.countersteer) || out.ahead_mps <= LEAST_ASSISTED_MPS {
            return out;
        }
        let rear = desc.axles.iter().map(|axle| axle.position[2]);
        let slip = out.way(desc, rear.fold(f32::NEG_INFINITY, f32::max));
        let free = desc.assists.stability_slip_rad;
        out.slide_rad = slip - slip.clamp(-free, free);
        if on.esc {
            let sliding = (desc.assists.stability_gain * out.slide_rad.abs()).min(1.0);
            out.throttle = 1.0 - sliding;
            // To the left, as the yaw rate is.
            let asked = -turning.steady(desc, &out, on, steer);
            let lag = turning.lag_s_per_mps * out.ahead_mps + turning.bends_m / out.ahead_mps;
            let follows = dt / (dt + lag);
            let most = turning.most_rad_s2 * dt;
            out.expected_rad_s =
                expected_rad_s + ((asked - expected_rad_s) * follows).clamp(-most, most);
            let over = (out.yaw_rad_s - out.expected_rad_s) * out.yaw_rad_s.signum();
            // While the steer still asks for something else than it has by now, as in a change of
            // direction, how much is only an estimate.
            let unsure = (asked - out.expected_rad_s).abs();
            let over = (over - unsure - desc.assists.stability_yaw_rad_s).max(0.0);
            out.brake = (sliding + desc.assists.stability_yaw_gain * over).min(1.0);
        }
        out
    }

    /// The angle to the right of the vehicle's nose at which its place at `z` goes over the ground.
    fn way(&self, desc: &VehicleDesc, z: f32) -> f32 {
        let right = self.right_mps + self.yaw_rad_s * (z - desc.chassis.com_offset[2]);
        det::atan2(right, self.ahead_mps.max(LEAST_ASSISTED_MPS))
    }

    /// The angle the driver steers an axle's wheels by, to the right, as far as the steering
    /// assist lets him.
    fn asked(&self, desc: &VehicleDesc, axle: &AxleDesc, on: AssistMask, steer: f32) -> f32 {
        let mut angle = steer * axle.max_steer_rad;
        if on.steering && axle.max_steer_rad != 0.0 && self.ahead_mps > LEAST_ASSISTED_MPS {
            let way = self.way(desc, axle.position[2]);
            let most = most_slip_angle(&axle.wheel.tyre);
            angle = angle.clamp(way - most, way + most);
        }
        angle
    }

    /// The angle an axle's wheels are steered by, to the right.
    pub fn steer(&self, desc: &VehicleDesc, axle: &AxleDesc, on: AssistMask, steer: f32) -> f32 {
        let mut angle = self.asked(desc, axle, on, steer);
        // An axle that steers against the input is behind; turned into the slide it would feed it.
        if on.countersteer && axle.max_steer_rad > 0.0 {
            // Never past the way those wheels go: a driver who steers into the slide himself would
            // be thrown into the next one.
            let way = self.way(desc, axle.position[2]);
            angle = if self.slide_rad > 0.0 {
                angle.max(way.min(angle + self.slide_rad))
            } else {
                angle.min(way.max(angle + self.slide_rad))
            };
        }
        let lock = axle.max_steer_rad.abs();
        angle.clamp(-lock, lock)
    }

    /// True for a wheel the stability assist brakes: ahead of the centre of mass, on the outside of
    /// the turn.
    pub fn brakes(&self, desc: &VehicleDesc, axle: &AxleDesc, sideways: f32) -> bool {
        self.brake > 0.0
            && axle.position[2] < desc.chassis.com_offset[2]
            && sideways * self.yaw_rad_s > 0.0
    }
}

/// How a vehicle turns by its weights and tyres, worked out once per model: what the stability
/// assist measures it against. It is the bicycle model on tyres that give way as the brush does.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Turning {
    /// Between the foremost and the rearmost axle.
    base_m: f32,
    /// How much more the front tyres slip than the rear ones for each m/s² across: understeer.
    /// Never negative: a vehicle that oversteers is held to turning neutrally.
    understeer: f32,
    /// How long the yaw rate takes to follow the steer, for each m/s of speed.
    lag_s_per_mps: f32,
    /// How far its front tyres roll before they hold what they are steered to.
    bends_m: f32,
    /// The most its tyres hold across on a surface of grip 1, in m/s².
    most_mps2: f32,
    /// How fast its front tyres alone can then change the yaw rate.
    most_rad_s2: f32,
}

impl Turning {
    pub fn new(desc: &VehicleDesc) -> Self {
        let by = |a: &&AxleDesc, b: &&AxleDesc| a.position[2].total_cmp(&b.position[2]);
        let (Some(front), Some(rear)) =
            (desc.axles.iter().min_by(by), desc.axles.iter().max_by(by))
        else {
            return Self::default();
        };
        let slip = |axle: &AxleDesc| {
            let tyre = &axle.wheel.tyre;
            tyre.nominal_load_n / tyre.cornering_stiffness / STANDARD_GRAVITY
        };
        let com = desc.chassis.com_offset[2];
        let (ahead, behind) = (com - front.position[2], rear.position[2] - com);
        let base = ahead + behind;
        let holds = STANDARD_GRAVITY * front.wheel.tyre.peak_mu.min(rear.wheel.tyre.peak_mu);
        // Each axle's hold on the yaw rate: its stiffness under its share of the weight.
        let hold = desc.chassis.mass_kg * ahead * behind / base
            * (ahead / slip(front) + behind / slip(rear));
        Self {
            base_m: base,
            bends_m: front.wheel.tyre.relaxation_length_m,
            most_mps2: holds,
            most_rad_s2: holds * desc.chassis.mass_kg * ahead.max(0.0) * behind.max(0.0)
                / (base * desc.chassis.inertia[1]).max(f32::MIN_POSITIVE),
            understeer: (slip(front) - slip(rear)).max(0.0),
            lag_s_per_mps: if hold > 0.0 {
                desc.chassis.inertia[1] / hold
            } else {
                0.0
            },
        }
    }

    /// The yaw rate to the right that a steer settles at.
    fn steady(&self, desc: &VehicleDesc, now: &Stability, on: AssistMask, steer: f32) -> f32 {
        // What the axles differ by: one that steers against the input turns the vehicle too.
        let (mut most, mut least) = (0.0f32, 0.0f32);
        for axle in &desc.axles {
            let angle = now.asked(desc, axle, on, steer);
            most = most.max(angle);
            least = least.min(angle);
        }
        let speed = now.ahead_mps;
        let reach = self.base_m + self.understeer * speed * speed;
        if reach <= 0.0 {
            return 0.0;
        }
        let across = speed * speed * (most + least) / reach;
        let held = self.most_mps2 * brush_share(across.abs() / self.most_mps2);
        held.copysign(across) / speed
    }
}

/// The slip angle from which a tyre holds no more, on a surface of grip 1.
fn most_slip_angle(tyre: &TyreParams) -> f32 {
    det::atan2(
        FULL_SLIDE * tyre.peak_mu * tyre.nominal_load_n,
        tyre.cornering_stiffness,
    )
}

/// The slip ratio ABS and traction control hold a wheel to, as a speed of its rim over the ground.
/// A tyre slides sooner where the ground holds less, and what it holds sideways it cannot hold
/// along, so the target falls with the grip and with the slip across.
pub(crate) fn slip_speed(target: f32, tyre: &TyreParams, grip: f32, went_mps: [f32; 2]) -> f32 {
    let target = target * grip.min(1.0);
    let speed = went_mps[0].abs().max(LEAST_ASSISTED_MPS);
    let along = tyre.longitudinal_stiffness * target;
    let across = tyre.cornering_stiffness * went_mps[1] / speed;
    let size = (along * along + across * across).sqrt();
    if size > 0.0 {
        target * speed * (along / size)
    } else {
        0.0
    }
}

/// The air's impulse over a step on a vehicle whose centre of pressure moves at `velocity` through
/// it, in the axes that `ahead` and `up` are given in. `moved_kg` is the mass a push there moves.
/// Drag is against the motion and never turns it round; lift is at right angles to it and takes no
/// energy. The lift curve is read at the speed ahead, so a vehicle sliding sideways has none.
pub(crate) fn air(
    desc: &VehicleDesc,
    velocity: Vec3,
    ahead: Vec3,
    up: Vec3,
    moved_kg: f32,
    dt: f32,
) -> Vec3 {
    let speed = velocity.length();
    if speed.is_nan() || speed <= 0.0 {
        return Vec3::ZERO;
    }
    let aero = &desc.aero;
    let pressed = 0.5 * AIR_DENSITY * aero.frontal_area_m2;
    let drag = pressed * aero.drag_coefficient * speed;
    let mut force = velocity * (-drag / (1.0 + drag * dt / moved_kg));
    let onto = velocity.dot(ahead).max(0.0);
    if onto > 0.0 && !aero.lift_by_speed.is_empty() {
        let way = velocity * (1.0 / speed);
        let across = (up - way * up.dot(way)).normalize_or_zero();
        let lift = pressed * sample_curve(&aero.lift_by_speed, onto) * onto * onto;
        force += across * lift;
    }
    force * dt
}
