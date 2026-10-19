//! The traversal bot: rides the hoist, climbs, walks the beam against the wind, jumps and steers
//! for the water. It drives a [`Session`] through the same [`SpdInput`] a player gives.

use euc_gameplay::MovementMode;
use euc_math::{Vec2, Vec3, WorldPos};

use crate::round::{Phase, Round};
use crate::scene::pos;
use crate::session::{Session, Start};
use crate::troy::{beam_push, stick_for_velocity, time_to_drop, SpdInput};

/// The bot looks east the whole time; sticks are worked out against this yaw.
pub const BOT_YAW: f32 = -std::f32::consts::FRAC_PI_2;
const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

/// One step of a route.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leg {
    /// In the cage: press Interact.
    Interact,
    /// Wait for the hoist.
    Ride,
    /// Walk (or run) to a point on the ground plane.
    Walk { x: f64, z: f64 },
    /// Push into the ladder ahead (`into`) and climb until standing on top.
    Ladder { into: Vec3 },
    /// Wait out the camera beat, if it plays.
    Beat,
    /// Walk the beam along +x at z = 0 to `to_x`, countering the wind.
    Beam { to_x: f64 },
    /// Run along +x and jump at `at_x`.
    Jump { at_x: f64 },
    /// Jump off the side of the beam, toward `side`.
    SideJump { side: Vec3 },
}

/// A round's route and the leg a respawn at the checkpoint resumes from.
pub fn route(round: Round) -> (Vec<Leg>, usize) {
    use Leg::*;
    let down = Z * -1.0;
    match round {
        Round::TierOne => (
            vec![
                Interact,
                Ride,
                Walk { x: 1.8, z: 2.6 },
                Ladder { into: down },
                Walk { x: 3.0, z: 0.0 },
                Beam { to_x: 13.0 },
                Walk { x: 13.4, z: 0.0 },
                Walk { x: 13.4, z: 4.6 },
                Walk { x: 20.6, z: 4.6 },
                Walk { x: 20.3, z: 0.0 },
                Jump { at_x: 20.85 },
            ],
            4,
        ),
        Round::TierTwo => (
            vec![
                Interact,
                Ride,
                Walk { x: 2.9, z: 2.6 },
                Ladder { into: down },
                Walk { x: 3.0, z: 0.0 },
                Beam { to_x: 14.6 },
                Walk { x: 15.0, z: 0.0 },
                Jump { at_x: 19.6 },
            ],
            4,
        ),
        Round::TierThree | Round::NightRun => {
            let (to_x, side) = if round == Round::TierThree {
                (30.5, down)
            } else {
                (34.5, Z)
            };
            (
                vec![
                    Interact,
                    Ride,
                    Walk { x: -1.6, z: 2.2 },
                    Walk { x: -2.5, z: 4.3 },
                    Ladder { into: down },
                    Beat,
                    Walk { x: -0.5, z: 2.5 },
                    Ladder { into: down },
                    Walk { x: 1.5, z: 0.0 },
                    Beam { to_x },
                    SideJump { side },
                ],
                8,
            )
        }
    }
}

/// The bot's state.
#[derive(Clone, Debug)]
pub struct Bot {
    pub legs: Vec<Leg>,
    pub leg: usize,
    resume: usize,
    /// Where the fall aims; the pool's centre unless set to miss.
    pub aim: WorldPos,
    pub skip_beat: bool,
    crouching: bool,
    pressed: bool,
    beat_pressed: bool,
    was_slabbed: bool,
    side_ticks: u32,
}

impl Bot {
    pub fn new(round: Round, start: Start) -> Self {
        let (legs, resume) = route(round);
        Self {
            leg: if start == Start::Checkpoint {
                resume
            } else {
                0
            },
            legs,
            resume,
            aim: pos([32.0, 127.7, 0.0]),
            skip_beat: false,
            crouching: false,
            pressed: false,
            beat_pressed: false,
            was_slabbed: false,
            side_ticks: 0,
        }
    }

    /// Aims the fall at `aim` instead of the pool, for deliberate misses.
    pub fn aiming_at(mut self, aim: WorldPos) -> Self {
        self.aim = aim;
        self
    }

    fn stick_toward(dir: Vec3, len: f32) -> Vec2 {
        let (s, c) = BOT_YAW.sin_cos();
        let forward = Vec3::new(-s, 0.0, -c);
        let right = Vec3::new(c, 0.0, -s);
        let d = Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero() * len.clamp(0.0, 1.0);
        Vec2::new(d.dot(right), d.dot(forward))
    }

    fn input() -> SpdInput {
        SpdInput {
            look_yaw: BOT_YAW,
            ..SpdInput::default()
        }
    }

    /// The input for this tick.
    pub fn act(&mut self, s: &Session) -> SpdInput {
        let mut input = Self::input();
        match s.phase {
            Phase::Falling => return self.steer(s),
            Phase::Slabbed { .. } => {
                self.was_slabbed = true;
                return input;
            }
            Phase::Landed { .. } | Phase::Over => return input,
            Phase::CameraBeat => {
                // The beat can start mid-mantle, before the ladder leg ends.
                if let Some(at) = self.legs[self.leg.min(self.legs.len())..]
                    .iter()
                    .position(|l| *l == Leg::Beat)
                {
                    self.leg += at + 1;
                    self.pressed = false;
                }
                input.jump = self.skip_beat && !self.beat_pressed;
                self.beat_pressed = input.jump;
                return input;
            }
            _ => {}
        }
        if self.was_slabbed {
            self.was_slabbed = false;
            self.leg = if s.checkpoint_reached { self.resume } else { 2 };
            self.crouching = false;
        }
        let Some(leg) = self.legs.get(self.leg).copied() else {
            return input;
        };
        let feet = s.feet();
        let m = s.movement().cloned();
        let mode = m.as_ref().map_or(MovementMode::Walking, |m| m.mode);
        let t = &s.tuning;
        match leg {
            Leg::Interact => {
                if s.phase == Phase::InCage {
                    input.interact = !self.pressed;
                    self.pressed = input.interact;
                } else {
                    self.pressed = false;
                    self.leg += 1;
                }
            }
            Leg::Ride => {
                if s.phase != Phase::Riding && s.phase != Phase::InCage {
                    self.leg += 1;
                }
            }
            Leg::Walk { x, z } => {
                let to = pos([x, feet.0.y, z]).relative_to(feet);
                let flat = Vec3::new(to.x, 0.0, to.z);
                let dist = flat.length();
                if dist < 0.12 && mode.is_grounded() {
                    self.leg += 1;
                } else {
                    let speed = (dist * 3.0).clamp(0.6, t.moves.run_m_s);
                    let v = flat.normalize_or_zero() * speed;
                    input.stick = stick_for_velocity(v, BOT_YAW, t);
                }
            }
            Leg::Ladder { into } => match mode {
                MovementMode::Ladder | MovementMode::Climbing => {
                    input.stick = Vec2::new(0.0, 1.0);
                }
                MovementMode::Mantling => {}
                _ => {
                    let climbed = m.as_ref().is_some_and(|m| m.mode.is_grounded()) && self.pressed;
                    if climbed {
                        self.pressed = false;
                        self.leg += 1;
                    } else {
                        input.stick = Self::stick_toward(into, 1.0);
                    }
                }
            },
            Leg::Beat => {
                // The beat starts on the platform; if it never plays, go on.
                if s.camera.beat_played || s.round != Some(Round::TierThree) {
                    self.leg += 1;
                }
            }
            Leg::Beam { to_x } => {
                let left = to_x - feet.0.x;
                if left <= 0.05 && mode.is_grounded() {
                    self.leg += 1;
                } else {
                    let (stick, crouch) = self.beam_stick(s, feet, left as f32);
                    input.stick = stick;
                    input.crouch = crouch;
                }
            }
            Leg::Jump { at_x } => {
                if !mode.is_grounded() {
                    self.leg += 1;
                } else {
                    input.stick = Self::stick_toward(X, 1.0);
                    input.jump = feet.0.x >= at_x;
                }
            }
            Leg::SideJump { side } => {
                self.side_ticks += 1;
                input.stick = Self::stick_toward(side, 1.0);
                input.jump = self.side_ticks <= 2;
                input.crouch = false;
            }
        }
        if let Leg::Ladder { .. } = leg {
            if matches!(mode, MovementMode::Ladder | MovementMode::Climbing) {
                self.pressed = true;
            }
        }
        input
    }

    /// Along the beam at z = 0, holding the line against the wind's push.
    fn beam_stick(&mut self, s: &Session, feet: WorldPos, left: f32) -> (Vec2, bool) {
        let t = &s.tuning;
        let wind = s.troy_wind;
        let top = s
            .beam
            .and_then(|i| s.scene.pieces.get(i))
            .and_then(|p| p.beam_top());
        let standing_push = top.map_or(Vec3::ZERO, |b| beam_push(&b, wind, false, &t.beam));
        let gust_room = 1.0 + s.scripts.ctx.gust_max;
        let worst = standing_push.length() * gust_room;
        let warned = s.gusts.next_push_in(s.time_s()).is_some();
        self.crouching = worst > 0.75 * t.beam.max_speed_m_s
            || (warned && standing_push.length() * gust_room > 0.6 * t.beam.max_speed_m_s);
        let push = top.map_or(Vec3::ZERO, |b| beam_push(&b, wind, self.crouching, &t.beam));
        let cap = if self.crouching {
            t.moves.crouch_m_s.min(t.beam.max_speed_m_s)
        } else {
            t.beam.max_speed_m_s
        } * 0.97;
        let off = feet.0.z as f32;
        let lateral = (-push.z - 3.0 * off).clamp(-cap, cap);
        let along = (cap * cap - lateral * lateral)
            .max(0.0)
            .sqrt()
            .min(left.max(0.0) * 3.0 + 0.2);
        let v = Vec3::new(along, 0.0, lateral);
        let full = if self.crouching {
            t.moves.crouch_m_s
        } else {
            t.moves.run_m_s
        };
        let len = (v.length() / full).min(1.0);
        // The session's stick curve maps len^e to engine speed; invert it here.
        let stick_len = len.powf(1.0 / t.stick_exponent());
        (Self::stick_toward(v, stick_len), self.crouching)
    }

    /// The fall: steer to arrive over the aim point at rest, then let go to come upright.
    fn steer(&mut self, s: &Session) -> SpdInput {
        let mut input = Self::input();
        let Some(f) = s.fall else { return input };
        let t = &s.tuning.fall;
        let feet = s.feet();
        let drop = (feet.0.y - self.aim.0.y) as f32;
        let t_rem = time_to_drop(drop, f.velocity.y, t.gravity_m_s2);
        let release = f.tilt_deg / t.upright_rate_deg_s.max(1.0) + 0.12;
        let v = Vec3::new(f.velocity.x, 0.0, f.velocity.z);
        let w = Vec3::new(s.troy_wind.x, 0.0, s.troy_wind.z);
        let wind_acc = (w - v) * t.wind_drift_per_m_s;
        if t_rem <= release {
            return input;
        }
        let ts = (t_rem - release).max(0.35);
        // Where the coast after letting go will carry him.
        let coast = v * release + wind_acc * (0.5 * release * release);
        let target = self.aim.relative_to(feet) - coast;
        let e = Vec3::new(target.x, 0.0, target.z);
        let want = e * (6.0 / (ts * ts)) - v * (4.0 / ts);
        let steer = (want - wind_acc) * (1.0 / t.steer_accel_m_s2);
        let len = steer.length();
        if len > 0.04 {
            input.stick = Self::stick_toward(steer, len.min(1.0));
        }
        input
    }
}

/// What one bot round did.
#[derive(Clone, Debug, PartialEq)]
pub struct BotRun {
    pub round: Round,
    pub result: Option<crate::session::RoundResult>,
    pub ticks: u64,
    pub slabs: u32,
    pub hangs: u32,
    pub events: Vec<crate::session::GameEvent>,
}

/// Plays `round` from `start` with `bot` until the round is over or `max_ticks` pass.
pub fn play_round(
    s: &mut Session,
    round: Round,
    start: Start,
    mut bot: Bot,
    max_ticks: u64,
) -> Result<BotRun, crate::session::SessionError> {
    s.start_round(round, start)?;
    let mut events = std::mem::take(&mut s.events);
    let from = s.tick;
    while s.tick - from < max_ticks {
        let input = bot.act(s);
        s.step(input);
        events.extend(s.events.iter().cloned());
        if s.phase == Phase::Over {
            break;
        }
    }
    Ok(BotRun {
        round,
        result: (s.phase == Phase::Over)
            .then(|| s.results.last().cloned())
            .flatten(),
        ticks: s.tick - from,
        slabs: s.stats.slabs,
        hangs: s.stats.hangs,
        events,
    })
}
