//! Troy's moves on top of the engine's character movement: the stick curve, the beam walk
//! (speed cap, wind push, edge falls) and the game's own fall (steer, tuck, spread, wind drift,
//! tilt), with its water and slab landings.

use euc_gameplay::MovementParams;
use euc_math::{Vec2, Vec3, WorldPos};
use euc_physics::{move_and_slide, BodyHandle, QueryFilter, Ray, SceneQuery};

use crate::scene::{BeamTop, Surface};
use crate::tuning::{Beam, Fall, Tuning};

/// One tick of player (or bot) input.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpdInput {
    /// Move stick, x right and y forward, length 0 to 1.
    pub stick: Vec2,
    /// Camera yaw the stick is read against, radians.
    pub look_yaw: f32,
    pub look_pitch: f32,
    pub jump: bool,
    pub crouch: bool,
    pub sprint: bool,
    pub interact: bool,
    /// Pause toggles on the press.
    pub pause: bool,
}

impl SpdInput {
    /// The stick as a world direction on the ground plane, length 0 to 1.
    pub fn world_stick(&self) -> Vec3 {
        let (s, c) = self.look_yaw.sin_cos();
        let forward = Vec3::new(-s, 0.0, -c);
        let right = Vec3::new(c, 0.0, -s);
        let v = right * self.stick.x + forward * self.stick.y;
        if v.length() > 1.0 {
            v.normalize_or_zero()
        } else {
            v
        }
    }
}

/// Applies the stick curve so half stick walks at `walk_half_stick_m_s` and full stick runs.
pub fn curve_stick(stick: Vec2, exponent: f32) -> Vec2 {
    let len = stick.length();
    if len < 1e-6 {
        return Vec2::new(0.0, 0.0);
    }
    let len_c = len.min(1.0);
    let scale = len_c.powf(exponent) / len;
    Vec2::new(stick.x * scale, stick.y * scale)
}

/// The stick that asks the engine for `velocity` (world, horizontal) when looking along `yaw`,
/// before the stick curve. A bot's way to say "move at this velocity".
pub fn stick_for_velocity(velocity: Vec3, yaw: f32, tuning: &Tuning) -> Vec2 {
    let run = tuning.moves.run_m_s;
    let speed = Vec3::new(velocity.x, 0.0, velocity.z).length();
    if speed < 1e-4 {
        return Vec2::new(0.0, 0.0);
    }
    let engine_len = (speed / run).min(1.0);
    let len = engine_len.powf(1.0 / tuning.stick_exponent());
    let dir = Vec3::new(velocity.x, 0.0, velocity.z) * (1.0 / speed);
    let (s, c) = yaw.sin_cos();
    let forward = Vec3::new(-s, 0.0, -c);
    let right = Vec3::new(c, 0.0, -s);
    Vec2::new(dir.dot(right) * len, dir.dot(forward) * len)
}

/// Caps an engine stick to the beam's top speed.
pub fn beam_stick(stick: Vec2, run_m_s: f32, beam: &Beam) -> Vec2 {
    let cap = (beam.max_speed_m_s / run_m_s).clamp(0.0, 1.0);
    let len = stick.length();
    if len > cap && len > 0.0 {
        Vec2::new(stick.x * cap / len, stick.y * cap / len)
    } else {
        stick
    }
}

/// The wind's sideways push on a beam, as a velocity across it.
pub fn beam_push(top: &BeamTop, wind: Vec3, crouched: bool, beam: &Beam) -> Vec3 {
    let across = top.across();
    let cross = wind.dot(across);
    let scale = if crouched {
        beam.crouch_push_scale
    } else {
        1.0
    };
    across * (cross * beam.wind_push_per_m_s * scale)
}

/// The game's fall state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FallState {
    pub velocity: Vec3,
    /// Lean from upright, degrees.
    pub tilt_deg: f32,
    /// Horizontal direction of the lean.
    pub tilt_dir: Vec3,
    pub time_s: f32,
    /// A body to pass through, such as the beam just slipped off, for `ignore_left` seconds.
    pub ignore: Option<BodyHandle>,
    pub ignore_left: f32,
    pub tuck: bool,
    pub spread: bool,
}

impl FallState {
    pub fn new(velocity: Vec3) -> Self {
        Self {
            velocity,
            tilt_deg: 0.0,
            tilt_dir: Vec3::ZERO,
            time_s: 0.0,
            ignore: None,
            ignore_left: 0.0,
            tuck: false,
            spread: false,
        }
    }
}

/// How a fall tick ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FallOutcome {
    Falling,
    /// Into the water at `at` with this velocity and lean.
    Water {
        at: WorldPos,
        velocity: Vec3,
        tilt_deg: f32,
    },
    /// Onto something hard at more than the slab speed.
    Slab {
        at: WorldPos,
        speed: f32,
        surface: Option<Surface>,
    },
    /// Onto footing slowly enough to walk on.
    Footing {
        at: WorldPos,
    },
}

/// What the fall reads besides its own state.
pub struct FallStep<'a> {
    pub query: &'a SceneQuery,
    pub params: &'a MovementParams,
    pub fall: &'a Fall,
    pub slab_speed: f32,
    /// Excludes Troy's own body.
    pub filter: QueryFilter,
    pub dt: f32,
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// Advances the fall by one tick. `steer` is the stick in world space (length 0 to 1).
pub fn fall_step(
    s: &FallStep,
    state: &mut FallState,
    feet: WorldPos,
    steer: Vec3,
    tuck: bool,
    spread: bool,
    wind: Vec3,
) -> (WorldPos, FallOutcome) {
    let f = s.fall;
    let dt = s.dt;
    let spread = spread && !tuck;
    state.tuck = tuck;
    state.spread = spread;
    state.time_s += dt;
    let steer = flat(steer);
    let steer = if steer.length() > 1.0 {
        steer.normalize_or_zero()
    } else {
        steer
    };
    let steer_scale = if tuck {
        f.tuck_scale
    } else if spread {
        f.spread_steer_scale
    } else {
        1.0
    };
    let wind_scale = if tuck { f.tuck_scale } else { 1.0 };
    // Horizontal: steering up to the drift limit, plus drift toward the wind's speed.
    let mut h = flat(state.velocity);
    let dir = steer.normalize_or_zero();
    if steer.length() > 1e-4 && h.dot(dir) < f.max_drift_m_s {
        h = h + steer * (f.steer_accel_m_s2 * steer_scale * dt);
    }
    h = h + (flat(wind) - h) * (f.wind_drift_per_m_s * wind_scale * dt);
    let hl = h.length();
    if hl > f.max_horizontal_m_s {
        h = h * (f.max_horizontal_m_s / hl);
    }
    // Vertical: gravity, then the cap for the pose.
    let vy0 = state.velocity.y;
    let mut vy = vy0 - f.gravity_m_s2 * dt;
    let cap = if spread {
        f.spread_cap_m_s
    } else if tuck {
        f.tuck_terminal_m_s
    } else {
        f.terminal_m_s
    };
    if -vy > cap {
        vy = (vy + f.spread_brake_m_s2 * dt).min(-cap);
    }
    // Lean toward the steer, back to upright without it.
    let target = f.max_tilt_deg * steer.length();
    if steer.length() > 1e-3 {
        state.tilt_dir = dir;
    }
    state.tilt_deg = if target > state.tilt_deg {
        (state.tilt_deg + f.tilt_rate_deg_s * dt).min(target)
    } else {
        (state.tilt_deg - f.upright_rate_deg_s * dt).max(target)
    };
    state.velocity = Vec3::new(h.x, vy, h.z);
    let desired = Vec3::new(h.x * dt, (vy0 + vy) * 0.5 * dt, h.z * dt);
    // Bodies to pass through.
    let mut filter = s.filter;
    if state.ignore_left > 0.0 {
        if let Some(body) = state.ignore {
            filter = filter.exclude_body(body);
        }
        state.ignore_left -= dt;
    }
    // Water: the feet crossing the water's top along this move.
    let len = desired.length();
    let water = if len > 1e-6 {
        let water_filter = QueryFilter {
            exclude: filter.exclude,
            ..QueryFilter::default()
                .sensors_only()
                .any_tags(Surface::Water.bit())
        };
        s.query
            .raycast(&Ray::new(feet, desired * (1.0 / len), len), &water_filter)
    } else {
        None
    };
    let r = move_and_slide(
        s.query,
        &s.params.shape(false),
        feet,
        desired,
        &s.params.free_settings(),
        &filter,
    );
    if let Some(hit) = water {
        if r.position.0.y <= hit.position.0.y + 0.05 {
            return (
                hit.position,
                FallOutcome::Water {
                    at: hit.position,
                    velocity: state.velocity,
                    tilt_deg: state.tilt_deg,
                },
            );
        }
    }
    let speed = -state.velocity.y;
    for hit in r.hits.iter() {
        let d = state.velocity.dot(hit.normal);
        if d < 0.0 {
            state.velocity = state.velocity - hit.normal * d;
        }
    }
    if let Some(g) = r.grounded {
        let at = if g.distance > s.params.skin {
            r.position
                .offset(Vec3::new(0.0, -(g.distance - s.params.skin), 0.0))
        } else {
            r.position
        };
        if vy0 <= 0.0 || vy <= 0.0 {
            return if speed > s.slab_speed {
                (
                    at,
                    FallOutcome::Slab {
                        at,
                        speed,
                        surface: Surface::from_tag(g.user_tag),
                    },
                )
            } else {
                (at, FallOutcome::Footing { at })
            };
        }
    }
    (r.position, FallOutcome::Falling)
}

/// Fall time from height `drop` (positive, metres) with upward speed `vy`, under gravity only.
pub fn time_to_drop(drop: f32, vy: f32, gravity: f32) -> f32 {
    let disc = vy * vy + 2.0 * gravity * drop.max(0.0);
    (vy + disc.sqrt()) / gravity
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::pos;

    #[test]
    fn stick_curve_walks_at_half_and_runs_at_full() {
        let t = Tuning::default();
        let e = t.stick_exponent();
        let half = curve_stick(Vec2::new(0.0, 0.5), e);
        assert!((half.length() * t.moves.run_m_s - 2.0).abs() < 1e-4);
        let full = curve_stick(Vec2::new(1.0, 0.0), e);
        assert!((full.length() - 1.0).abs() < 1e-6);
        let v = Vec3::new(1.2, 0.0, -0.4);
        let stick = stick_for_velocity(v, 0.3, &t);
        let world = SpdInput {
            stick: curve_stick(stick, e),
            look_yaw: 0.3,
            ..SpdInput::default()
        }
        .world_stick()
            * t.moves.run_m_s;
        assert!((world - v).length() < 1e-3, "{world:?}");
    }

    #[test]
    fn beam_push_is_across_and_halves_when_crouched() {
        let top = BeamTop {
            from: pos([0.0, 10.0, 0.0]),
            to: pos([10.0, 10.0, 0.0]),
            half_width: 0.3,
        };
        let b = Beam::default();
        let wind = Vec3::new(5.0, 0.0, 10.0);
        let push = beam_push(&top, wind, false, &b);
        assert!(push.x.abs() < 1e-6);
        assert!((push.z - 1.2).abs() < 1e-5);
        let crouched = beam_push(&top, wind, true, &b);
        assert!((crouched.z - 0.6).abs() < 1e-5);
        let capped = beam_stick(Vec2::new(0.0, 1.0), 4.5, &b);
        assert!((capped.length() * 4.5 - 2.0).abs() < 1e-5);
    }

    #[test]
    fn drop_time_matches_free_fall() {
        let t = time_to_drop(19.62, 0.0, 9.81);
        assert!((t - 2.0).abs() < 1e-5);
    }
}
