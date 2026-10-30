use std::f32::consts::{PI, TAU};

use euc_math::Vec2;
use euc_tilemap::Moved;
use serde::{Deserialize, Serialize};

use crate::{
    body_radius, finite_or_zero, move_body, rate, remove_into, stay, valid_dt, TopDownWorld,
};

/// One tick's controls, each -1..=1 (clamped; not finite counts as 0).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CarInput {
    pub throttle: f32,
    pub steer: f32,
    pub handbrake: bool,
}

/// How a car drives, in metres, seconds and radians. Negative or non-finite values count as 0.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CarParams {
    pub max_speed: f32,
    pub reverse_speed: f32,
    pub accel: f32,
    pub brake: f32,
    /// Rate a second at which forward speed decays while the throttle is zero (linear per tick,
    /// clamped at zero).
    pub drag: f32,
    /// Yaw rate at full steer once forward speed reaches `turn_speed`, radians a second.
    pub turn_rate: f32,
    pub turn_speed: f32,
    /// Rate a second at which lateral velocity decays (linear per tick, clamped at zero);
    /// `handbrake_grip` while the handbrake is held.
    pub grip: f32,
    pub handbrake_grip: f32,
    pub radius: f32,
}

/// A kinematic genre car: heading apart from velocity, so it drifts. Not the vehicles module.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArcadeCar {
    pub pos: Vec2,
    pub vel: Vec2,
    /// Radians in (-π, π]; `new` and `step` keep it there from a value already in range.
    pub heading: f32,
}

/// `angle` in (-π, π]; not finite gives 0.
fn normalise(angle: f32) -> f32 {
    if !angle.is_finite() {
        return 0.0;
    }
    let wrapped = angle - TAU * ((angle + PI) / TAU).floor();
    // `wrapped` is in [-π, π) up to rounding; fold both ends into (-π, π].
    if wrapped <= -PI {
        wrapped + TAU
    } else if wrapped > PI {
        wrapped - TAU
    } else {
        wrapped
    }
}

impl ArcadeCar {
    /// At rest; the heading is normalised into (-π, π].
    pub fn new(pos: Vec2, heading: f32) -> Self {
        Self {
            pos,
            vel: Vec2::ZERO,
            heading: normalise(heading),
        }
    }

    pub fn forward(&self) -> Vec2 {
        Vec2::new(
            euc_math::det::cos(self.heading),
            euc_math::det::sin(self.heading),
        )
    }

    /// One tick; `dt` is the fixed tick's `dt`, never a frame `dt`, and one that is not
    /// positive and finite changes nothing. The car yaws first, then splits its velocity on the
    /// new heading into forward and lateral speed, so slip builds until grip removes it.
    /// Throttle accelerates along the heading up to `max_speed` times the ground's speed (above
    /// that cap throttle adds nothing and speed falls to it at `brake`); reverse throttle brakes
    /// while moving forward, then reverses up to `reverse_speed`; no throttle lets drag slow it.
    /// Yaw is `steer × turn_rate` scaled by forward speed over `turn_speed` (clamped to ±1), so
    /// it does not turn standing still and steers the other way in reverse. Then `move_circle`;
    /// velocity into a contact is removed. The heading stays in (-π, π].
    pub fn step(
        &mut self,
        params: &CarParams,
        input: CarInput,
        dt: f32,
        world: &(impl TopDownWorld + ?Sized),
    ) -> Moved {
        debug_assert!(
            [
                params.max_speed,
                params.reverse_speed,
                params.accel,
                params.brake,
                params.drag,
                params.turn_rate,
                params.turn_speed,
                params.grip,
                params.handbrake_grip,
                params.radius,
            ]
            .iter()
            .all(|v| v.is_finite()),
            "car parameters must be finite: {params:?}"
        );
        if !valid_dt(dt) {
            return stay(self.pos);
        }
        let throttle = finite_or_zero(input.throttle).clamp(-1.0, 1.0);
        let steer = finite_or_zero(input.steer).clamp(-1.0, 1.0);
        let ground = rate(world.ground_speed(self.pos));
        let (accel, brake) = (rate(params.accel), rate(params.brake));

        // Yaw by the forward speed on the old heading.
        let old_forward = self.vel.dot(self.forward());
        let turn_speed = rate(params.turn_speed);
        let scale = if turn_speed > 0.0 {
            (old_forward / turn_speed).clamp(-1.0, 1.0)
        } else if old_forward > 0.0 {
            1.0
        } else if old_forward < 0.0 {
            -1.0
        } else {
            0.0
        };
        let yaw = (steer * rate(params.turn_rate) * dt * scale).clamp(-PI, PI);
        let mut heading = self.heading + yaw;
        if heading > PI {
            heading -= TAU;
        } else if heading <= -PI {
            heading += TAU;
        }
        self.heading = heading;

        // Split on the new heading; the velocity does not turn with the car.
        let forward_dir = self.forward();
        let side_dir = Vec2::new(-forward_dir.y, forward_dir.x);
        let mut forward = self.vel.dot(forward_dir);
        let mut lateral = self.vel.dot(side_dir);
        let (cap, reverse_cap) = (
            rate(params.max_speed) * ground,
            rate(params.reverse_speed) * ground,
        );
        if throttle > 0.0 {
            forward = if forward <= cap {
                (forward + accel * throttle * dt).min(cap)
            } else {
                (forward - brake * dt).max(cap)
            };
        } else if throttle < 0.0 {
            forward = if forward > 0.0 {
                (forward - brake * -throttle * dt).max(0.0)
            } else if forward >= -reverse_cap {
                (forward - accel * -throttle * dt).max(-reverse_cap)
            } else {
                (forward + brake * dt).min(-reverse_cap)
            };
        } else {
            forward *= (1.0 - rate(params.drag) * dt).max(0.0);
        }
        let grip = if input.handbrake {
            params.handbrake_grip
        } else {
            params.grip
        };
        lateral *= (1.0 - rate(grip) * dt).max(0.0);
        self.vel = forward_dir * forward + side_dir * lateral;

        let moved = move_body(world, self.pos, body_radius(params.radius), self.vel * dt);
        if let Some(normal) = moved.normal.filter(|_| moved.blocked) {
            self.vel = remove_into(self.vel, normal);
        }
        self.pos = moved.pos;
        moved
    }
}

#[cfg(test)]
pub(crate) fn normalise_for_tests(angle: f32) -> f32 {
    normalise(angle)
}
