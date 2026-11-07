use euc_math::Vec2;
use euc_tilemap::Moved;
use serde::{Deserialize, Serialize};

use crate::{
    body_radius, clamp_length, clean, move_body, move_toward, rate, remove_into, stay, valid_dt,
    Dir8, TopDownWorld,
};

/// How a walker moves: top speed on full-speed ground, and the rates it speeds up and slows
/// down at, in metres a second (a second squared for the rates). Negative or non-finite values
/// count as 0.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WalkerParams {
    pub max_speed: f32,
    pub accel: f32,
    pub brake: f32,
    pub radius: f32,
}

/// A body that walks: position and velocity in metres, an eight-way facing that follows its
/// movement, and an aim kept apart from the facing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walker {
    pub pos: Vec2,
    pub vel: Vec2,
    pub facing: Dir8,
    pub aim: Vec2,
}

impl Walker {
    /// At rest; `aim` starts as `facing.vector()`.
    pub fn new(pos: Vec2, facing: Dir8) -> Self {
        Self {
            pos,
            vel: Vec2::ZERO,
            facing,
            aim: facing.vector(),
        }
    }

    /// One tick; `dt` is the fixed tick's `dt`, never a frame `dt`, and one that is not
    /// positive and finite changes nothing. `wish` is an `axis2d` value (clamped to length 1;
    /// not finite counts as zero). The target velocity is `wish` times `max_speed` times the
    /// ground's `speed` under the walker; velocity moves toward it by at most `accel * dt`, or
    /// `brake * dt` when the wish is zero or opposes the velocity (negative dot product). The
    /// move goes through `move_circle`; when blocked, the velocity into the contact is removed
    /// and the velocity is clamped to the displacement actually made over `dt`, so a walker
    /// pressed into a corner comes to rest. Facing follows a non-zero wish, snapped to eight
    /// directions; movement never changes `aim`.
    pub fn step(
        &mut self,
        params: &WalkerParams,
        wish: Vec2,
        dt: f32,
        world: &(impl TopDownWorld + ?Sized),
    ) -> Moved {
        self.step_scaled(params, wish, 1.0, dt, world)
    }

    /// [`step`](Self::step) with the top speed times `speed_scale`: a sprint (with
    /// [`Stamina`](crate::Stamina) deciding when it is granted), a slow while aiming or carrying.
    /// Acceleration and braking are unchanged. A scale that is negative or not finite counts
    /// as 0; a scale of 1 is exactly `step`.
    pub fn step_scaled(
        &mut self,
        params: &WalkerParams,
        wish: Vec2,
        speed_scale: f32,
        dt: f32,
        world: &(impl TopDownWorld + ?Sized),
    ) -> Moved {
        debug_assert!(
            [params.max_speed, params.accel, params.brake, params.radius]
                .iter()
                .all(|v| v.is_finite()),
            "walker parameters must be finite: {params:?}"
        );
        if !valid_dt(dt) {
            return stay(self.pos);
        }
        let wish = clamp_length(clean(wish), 1.0);
        let ground = rate(world.ground_speed(self.pos));
        let target = wish * (rate(params.max_speed) * rate(speed_scale) * ground);
        let braking = wish == Vec2::ZERO || wish.dot(self.vel) < 0.0;
        let change = if braking {
            rate(params.brake)
        } else {
            rate(params.accel)
        };
        self.vel = move_toward(self.vel, target, change * dt);
        let radius = body_radius(params.radius);
        let moved = move_body(world, self.pos, radius, self.vel * dt);
        if moved.blocked {
            if let Some(normal) = moved.normal {
                self.vel = remove_into(self.vel, normal);
            }
            let made = (moved.pos - self.pos).length() / dt;
            self.vel = clamp_length(self.vel, made);
        }
        self.pos = moved.pos;
        if let Some(facing) = Dir8::from_vector(wish) {
            self.facing = facing;
        }
        moved
    }

    /// Normalises `dir`; zero or a vector that is not finite keeps the last aim.
    pub fn set_aim(&mut self, dir: Vec2) {
        let dir = clean(dir).normalize_or_zero();
        if dir != Vec2::ZERO {
            self.aim = dir;
        }
    }
}
