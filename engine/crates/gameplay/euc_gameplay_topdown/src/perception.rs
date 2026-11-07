//! What a top-down NPC knows of one target (GAME-37): whether it sees it (range, a view cone
//! and line of sight), whether it heard a sound, how long it takes to react, and where it last
//! knew the target to be, a memory that fades. It steps on the fixed tick with plain arithmetic
//! and the world's sight test, so it is deterministic. The 3D brains in `euc_behavior` keep
//! their own perception over physics; this one is for games on the ground plane.

use euc_math::Vec2;
use euc_tilemap::CollisionWorld;
use serde::{Deserialize, Serialize};

use crate::{clean, rate, valid_dt};

/// The sight test perception asks of the world: true when nothing that blocks sight lies
/// between `a` and `b`. [`CollisionWorld`] answers it with its `line_of_sight`.
pub trait TopDownSight {
    fn line_of_sight(&self, a: Vec2, b: Vec2) -> bool;
}

impl TopDownSight for CollisionWorld {
    fn line_of_sight(&self, a: Vec2, b: Vec2) -> bool {
        CollisionWorld::line_of_sight(self, a, b)
    }
}

/// How an NPC senses. Distances are metres, times seconds, the half angle radians; negative or
/// non-finite values count as 0.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PerceptionParams {
    /// How far it sees inside its view cone.
    pub sight_range: f32,
    /// Half the view cone's opening, either side of the facing (π or more sees all round).
    pub sight_half_angle: f32,
    /// How near a target is noticed in any direction (still needing line of sight).
    pub near_range: f32,
    /// How long a target must stay in sight before the NPC is aware of it.
    pub reaction_s: f32,
    /// How long the last-known position is kept after the target was last sensed.
    pub memory_s: f32,
}

impl Default for PerceptionParams {
    /// 12 m sight in a 120-degree cone, 1.5 m all round, a 0.4 s reaction, 6 s of memory.
    fn default() -> Self {
        Self {
            sight_range: 12.0,
            sight_half_angle: std::f32::consts::FRAC_PI_3,
            near_range: 1.5,
            reaction_s: 0.4,
            memory_s: 6.0,
        }
    }
}

/// A noise this tick: heard by every listener within `radius` of `pos`. Walls do not stop it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoundEvent {
    pub pos: Vec2,
    pub radius: f32,
}

/// How aware an NPC is of its target.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum Awareness {
    /// Nothing sensed, or forgotten.
    #[default]
    Unaware,
    /// Sensed but not reacted to yet: seen for less than the reaction time, or heard. A game
    /// usually turns toward [`Perception::last_known`] or goes to look.
    Noticing,
    /// Seen for the reaction time: the NPC acts on it until the memory fades.
    Aware,
}

/// One NPC's knowledge of one target.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Perception {
    awareness: Awareness,
    /// Seconds the target has stayed in sight.
    seen_s: f32,
    /// Seconds since the target was last sensed.
    since_s: f32,
    last_known: Option<Vec2>,
    sees: bool,
}

impl Perception {
    pub fn new() -> Self {
        Self::default()
    }

    /// True when an eye at `eye` facing `facing` (any length; zero sees only within
    /// `near_range`) sees `target`: within `near_range`, or within `sight_range` and the cone,
    /// and with line of sight. Uses only `+ − × ÷` and `sqrt` besides the world's test.
    pub fn can_see(
        params: &PerceptionParams,
        world: &(impl TopDownSight + ?Sized),
        eye: Vec2,
        facing: Vec2,
        target: Vec2,
    ) -> bool {
        let to = target - eye;
        if !(to.x.is_finite() && to.y.is_finite()) {
            return false;
        }
        let d2 = to.dot(to);
        let near = rate(params.near_range);
        let range = rate(params.sight_range);
        let in_view = if d2 <= near * near {
            true
        } else if d2 <= range * range {
            let half = rate(params.sight_half_angle);
            if half >= std::f32::consts::PI {
                true
            } else {
                let f = clean(facing).normalize_or_zero();
                f != Vec2::ZERO && to.dot(f) >= euc_math::det::cos(half) * d2.sqrt()
            }
        } else {
            false
        };
        in_view && world.line_of_sight(eye, target)
    }

    /// One fixed tick for an NPC at `eye` facing `facing`, with its target at `target` and this
    /// tick's `sounds`. Sight: the time in sight grows, the last-known position follows the
    /// target, and once it reaches `reaction_s` the NPC is [`Awareness::Aware`]; before that it
    /// is `Noticing`. Out of sight, the reaction time restarts. A heard sound (the nearest, ties
    /// in slice order) moves the last-known position to it and makes an unaware NPC `Noticing`.
    /// When nothing is sensed for `memory_s`, the NPC forgets: `Unaware`, no last-known
    /// position. A `dt` that is not positive and finite changes nothing. Returns the awareness.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        params: &PerceptionParams,
        world: &(impl TopDownSight + ?Sized),
        eye: Vec2,
        facing: Vec2,
        target: Vec2,
        sounds: &[SoundEvent],
        dt: f32,
    ) -> Awareness {
        if !valid_dt(dt) {
            return self.awareness;
        }
        self.sees = Self::can_see(params, world, eye, facing, target);
        if self.sees {
            self.seen_s += dt;
            self.since_s = 0.0;
            self.last_known = Some(target);
            if self.awareness != Awareness::Aware {
                self.awareness = if self.seen_s >= rate(params.reaction_s) {
                    Awareness::Aware
                } else {
                    Awareness::Noticing
                };
            }
            return self.awareness;
        }
        self.seen_s = 0.0;
        if let Some(sound) = nearest_heard(eye, sounds) {
            self.since_s = 0.0;
            self.last_known = Some(sound);
            if self.awareness == Awareness::Unaware {
                self.awareness = Awareness::Noticing;
            }
            return self.awareness;
        }
        self.since_s += dt;
        if self.awareness != Awareness::Unaware && self.since_s >= rate(params.memory_s) {
            self.forget();
        }
        self.awareness
    }

    pub fn awareness(&self) -> Awareness {
        self.awareness
    }

    /// Whether the target was in sight on the last step.
    pub fn sees(&self) -> bool {
        self.sees
    }

    /// Where the target was last seen, or the last sound heard.
    pub fn last_known(&self) -> Option<Vec2> {
        self.last_known
    }

    /// Seconds since the target was last sensed.
    pub fn since_sensed_s(&self) -> f32 {
        self.since_s
    }

    /// How much the last-known position is still trusted: 1 when just sensed, falling to 0
    /// over `memory_s`, and 0 with nothing known.
    pub fn confidence(&self, params: &PerceptionParams) -> f32 {
        if self.last_known.is_none() {
            return 0.0;
        }
        let memory = rate(params.memory_s);
        if memory <= 0.0 {
            return if self.since_s <= 0.0 { 1.0 } else { 0.0 };
        }
        (1.0 - self.since_s / memory).clamp(0.0, 1.0)
    }

    /// Makes the NPC aware of the target at `pos` at once: hit by it, or told by an ally.
    pub fn alert(&mut self, pos: Vec2) {
        self.awareness = Awareness::Aware;
        self.last_known = Some(pos);
        self.since_s = 0.0;
    }

    /// Forgets the target.
    pub fn forget(&mut self) {
        *self = Self {
            sees: self.sees,
            ..Self::default()
        };
    }
}

/// The nearest sound `at` hears, ties in slice order.
fn nearest_heard(at: Vec2, sounds: &[SoundEvent]) -> Option<Vec2> {
    let mut best: Option<(f32, Vec2)> = None;
    for s in sounds {
        let r = rate(s.radius);
        let d = s.pos - at;
        let d2 = d.dot(d);
        if d2.is_finite() && d2 <= r * r && best.is_none_or(|(b, _)| d2 < b) {
            best = Some((d2, s.pos));
        }
    }
    best.map(|(_, p)| p)
}

/// Who heard `sound`: pushes the index of every listener within its radius, in slice order.
/// `out` is cleared first.
pub fn heard_by(sound: &SoundEvent, listeners: &[Vec2], out: &mut Vec<usize>) {
    out.clear();
    let r = rate(sound.radius);
    for (i, &p) in listeners.iter().enumerate() {
        let d = p - sound.pos;
        if d.dot(d) <= r * r {
            out.push(i);
        }
    }
}
