//! The driver assists and the air (vehicles spec, What to build items 7 and 8).
//!
//! No assist keeps anything between steps: each is worked out from how the vehicle moves now, so
//! a step stays a pure function and prediction has nothing more to restore.
//!
//! - **ABS** gives a braked wheel a speed its brake does not take it below ([`crate::drivetrain`]
//!   solves it with the wheel's spin), so the brake is exactly as strong as the slip allows.
//! - **Traction control** is the same from above: the clutch carries, and the engine turns, only
//!   as much as brings the driven wheels to that slip.
//! - **Steering assist** keeps the steered wheels within the angle to their way over the ground
//!   at which their tyres hold the most.
//! - **Stability assist** and **counter-steer** act on one measure, how far the rear axle slides
//!   sideways past `stability_slip_rad`. The first brakes the outer front wheel and closes the
//!   throttle, the second turns the wheels the way the vehicle goes.

use euc_math::{det, Vec3};

use crate::desc::{sample_curve, AssistDesc, AxleDesc, TyreParams};
use crate::tyre_models::FULL_SLIDE;
use crate::{AssistMask, VehicleDesc, VehicleInput};

/// Slower than this along the vehicle or a wheel, a slip is measured as if at this speed: a
/// wheel may then lock as the vehicle comes to rest, and no assist reads the direction of a
/// vehicle that hardly moves.
pub(crate) const LEAST_ASSISTED_MPS: f32 = 2.0;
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
    /// How hard the outer front wheels are braked, as a share of their brakes.
    pub brake: f32,
}

impl Stability {
    /// `linear` and `angular` are the motion of the centre of mass in the chassis' frame.
    pub fn new(desc: &VehicleDesc, on: AssistMask, linear: Vec3, angular: Vec3) -> Self {
        let mut out = Self {
            right_mps: linear.x,
            ahead_mps: -linear.z,
            yaw_rad_s: angular.y,
            ..Self::default()
        };
        if !(on.esc || on.countersteer) || out.ahead_mps <= 0.0 {
            return out;
        }
        let rear = desc.axles.iter().map(|axle| axle.position[2]);
        let slip = out.way(desc, rear.fold(f32::NEG_INFINITY, f32::max));
        let free = desc.assists.stability_slip_rad;
        out.slide_rad = slip - slip.clamp(-free, free);
        if on.esc {
            out.brake = (desc.assists.stability_gain * out.slide_rad.abs()).min(1.0);
        }
        out
    }

    /// The angle to the right of the vehicle's nose at which its place at `z` goes over the ground.
    fn way(&self, desc: &VehicleDesc, z: f32) -> f32 {
        let right = self.right_mps + self.yaw_rad_s * (z - desc.chassis.com_offset[2]);
        det::atan2(right, self.ahead_mps.max(LEAST_ASSISTED_MPS))
    }

    /// The angle an axle's wheels are steered by, to the right.
    pub fn steer(&self, desc: &VehicleDesc, axle: &AxleDesc, on: AssistMask, steer: f32) -> f32 {
        let mut angle = steer * axle.max_steer_rad;
        if axle.max_steer_rad == 0.0 || self.ahead_mps <= 0.0 {
            return angle;
        }
        if on.steering && self.ahead_mps > LEAST_ASSISTED_MPS {
            let way = self.way(desc, axle.position[2]);
            let most = most_slip_angle(&axle.wheel.tyre);
            angle = angle.clamp(way - most, way + most);
        }
        // An axle that steers against the input is behind; turned into the slide it would feed it.
        if on.countersteer && axle.max_steer_rad > 0.0 {
            angle += self.slide_rad;
        }
        let lock = axle.max_steer_rad.abs();
        angle.clamp(-lock, lock)
    }

    /// True for a wheel the stability assist brakes: ahead of the centre of mass, on the side the
    /// rear slides to, which is the outside of the turn.
    pub fn brakes(&self, desc: &VehicleDesc, axle: &AxleDesc, sideways: f32) -> bool {
        self.brake > 0.0
            && axle.position[2] < desc.chassis.com_offset[2]
            && sideways * self.slide_rad > 0.0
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
