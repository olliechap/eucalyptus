//! Races and challenges as data (NARR-08): a course of gates, laps, a start grid, a countdown, a
//! time limit gates can extend, a leash, a win condition, time tiers and reward hooks.
//!
//! A [`ChallengeSource`] is versioned RON (`.mchal`). [`ChallengeSource::cook`] checks it and
//! builds a [`Challenge`]: every angle becomes a unit vector here, through `det::soft`, so the
//! cooked course is the same bits on every platform and the evaluator ([`ChallengeRun`]) needs
//! only `+ - * /` and `sqrt` on the fixed tick. One format serves a single time trial, a lapped
//! race against bots, and an open-world chain of events that missions start and wait on (a
//! challenge's `on_win` and `on_lose` are quest events).
//!
//! What a run produced is a [`ChallengeResult`]: compact versioned bytes a save
//! ([`ChallengeRecordSaves`]) and a later leaderboard can carry. Results compare only when their
//! [`Challenge::course_hash`] matches.

mod result;
mod run;
mod system;

pub use result::{
    ChallengeRecordSaves, ChallengeRecords, ChallengeResult, RacerResult, ResultStatus,
    CHALLENGE_RESULT_VERSION, RECORDS_SAVE_KEY,
};
pub use run::{ChallengeEvent, ChallengeRun, OutReason, RaceTime, RacerStatus, RunPhase, Standing};
pub use system::{add_challenge_system, start_challenge, ActiveChallenge, Racer, CHALLENGE_SYSTEM};

use euc_math::det::soft;
use euc_math::{DVec3, WorldPos};
use euc_reflect::LocKey;
use euc_world::{MotionModel, SourcePriority, StreamingSource};
use serde::{Deserialize, Serialize};

use crate::quest::{QuestEffect, QuestKey};
use crate::NarrativeError;

/// The challenge format this build reads.
pub const CHALLENGE_VERSION: u16 = 1;
/// The most racers one run holds. A data limit, not a setting.
pub const MAX_RACERS: usize = 64;
/// The most gates one course holds.
pub const MAX_GATES: usize = 4096;
/// The most tiers and rewards one challenge holds.
pub const MAX_TIERS: usize = 16;
pub const MAX_REWARDS: usize = 64;

/// A challenge's id: its authored name, hashed as quest names are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChallengeId(pub QuestKey);

impl ChallengeId {
    pub const fn from_name(name: &str) -> Self {
        Self(QuestKey::from_name(name))
    }
}

/// How the gates are taken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GateOrder {
    /// Only the next gate counts. The last gate closes a lap; the last lap's last gate is the
    /// finish. A point-to-point race is one lap.
    #[default]
    Sequential,
    /// Every gate once, in any order; the last one taken is the finish. One lap only.
    AnyOrder,
}

/// A gate's shape around its position.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum GateShape {
    /// A rectangle crossed in its facing direction. Yaw 0 faces −Z and grows towards −X
    /// (gameplay's convention, Y up); pitch tilts the facing up.
    Plane {
        yaw_deg: f64,
        #[serde(default)]
        pitch_deg: f64,
        half_width_m: f64,
        half_height_m: f64,
    },
    /// An upright cylinder entered from any side.
    Cylinder { radius_m: f64, half_height_m: f64 },
}

/// One gate as authored.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GateSource {
    pub position: [f64; 3],
    pub shape: GateShape,
    /// Seconds added to the racer's time limit when it takes this gate.
    #[serde(default)]
    pub bonus_s: f64,
}

/// A place on the start grid.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GridSlot {
    pub position: [f64; 3],
    #[serde(default)]
    pub yaw_deg: f64,
}

/// A racer farther than `distance_m` from its next gate for longer than `grace_s` is out.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Leash {
    pub distance_m: f64,
    #[serde(default)]
    pub grace_s: f64,
}

/// What the subject must do to win.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum WinCondition {
    /// Finish at all.
    #[default]
    Finish,
    /// Finish in this place or better (1 is first).
    Place { at_most: u32 },
    /// Finish in under this many seconds.
    Time { under_s: f64 },
}

/// A time tier (a medal): finishing in under `time_s` reaches it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tier {
    pub name: QuestKey,
    pub time_s: f64,
}

/// When a reward is given to the subject.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RewardOn {
    Win,
    Lose,
    Finish,
    /// The subject reached this tier or a faster one.
    Tier(QuestKey),
    /// The subject finished in this place or better.
    PlaceAtMost(u32),
}

/// A reward hook: a quest effect sent when the subject's outcome matches.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reward {
    pub on: RewardOn,
    pub effect: QuestEffect,
}

/// A race or challenge as authored (`.mchal`, RON).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChallengeSource {
    pub version: u16,
    /// The authored id; [`ChallengeId::from_name`] of it is the challenge's id.
    pub name: String,
    pub title: LocKey,
    #[serde(default)]
    pub order: GateOrder,
    #[serde(default = "one")]
    pub laps: u32,
    pub gates: Vec<GateSource>,
    #[serde(default)]
    pub grid: Vec<GridSlot>,
    #[serde(default)]
    pub countdown_s: f64,
    #[serde(default)]
    pub time_limit_s: Option<f64>,
    #[serde(default)]
    pub leash: Option<Leash>,
    #[serde(default)]
    pub win: WinCondition,
    /// Fastest first.
    #[serde(default)]
    pub tiers: Vec<Tier>,
    #[serde(default)]
    pub rewards: Vec<Reward>,
    /// Raised as `QuestEvent::Event` when the subject wins or loses.
    #[serde(default)]
    pub on_win: Option<QuestKey>,
    #[serde(default)]
    pub on_lose: Option<QuestKey>,
}

fn one() -> u32 {
    1
}

pub(crate) type V3 = [f64; 3];

pub(crate) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn lerp(a: V3, b: V3, t: f64) -> V3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

pub(crate) fn v3(p: WorldPos) -> V3 {
    [p.0.x, p.0.y, p.0.z]
}

/// A cooked gate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gate {
    pub centre: [f64; 3],
    pub kind: GateKind,
    pub bonus_s: f64,
}

/// A cooked gate's shape: unit axes for a plane, measures for a cylinder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GateKind {
    Plane {
        forward: [f64; 3],
        right: [f64; 3],
        up: [f64; 3],
        half_width_m: f64,
        half_height_m: f64,
    },
    Cylinder {
        radius_m: f64,
        half_height_m: f64,
    },
}

impl Gate {
    /// Where the segment from `a` to `b` takes this gate, as the fraction along it, if it
    /// does. A plane is taken going from behind it to on or in front of it, inside its
    /// extents; a cylinder going from outside to inside, at the first point inside.
    pub fn crossing(&self, a: [f64; 3], b: [f64; 3]) -> Option<f64> {
        let (pa, pb) = (sub(a, self.centre), sub(b, self.centre));
        match self.kind {
            GateKind::Plane {
                forward,
                right,
                up,
                half_width_m,
                half_height_m,
            } => {
                let (da, db) = (dot(pa, forward), dot(pb, forward));
                if !(da < 0.0 && db >= 0.0) {
                    return None;
                }
                let t = da / (da - db);
                let p = lerp(pa, pb, t);
                (dot(p, right).abs() <= half_width_m && dot(p, up).abs() <= half_height_m)
                    .then_some(t.clamp(0.0, 1.0))
            }
            GateKind::Cylinder {
                radius_m,
                half_height_m,
            } => {
                let inside = |p: V3| {
                    p[0] * p[0] + p[2] * p[2] <= radius_m * radius_m && p[1].abs() <= half_height_m
                };
                if inside(pa) || !inside(pb) {
                    return None;
                }
                // The first point inside: the later of entering the circle and entering the
                // slab, both on [0, 1].
                let d = sub(pb, pa);
                let mut t0: f64 = 0.0;
                let qa = d[0] * d[0] + d[2] * d[2];
                if qa > 0.0 {
                    let qb = 2.0 * (pa[0] * d[0] + pa[2] * d[2]);
                    let qc = pa[0] * pa[0] + pa[2] * pa[2] - radius_m * radius_m;
                    if qc > 0.0 {
                        let disc = (qb * qb - 4.0 * qa * qc).max(0.0);
                        t0 = t0.max((-qb - disc.sqrt()) / (2.0 * qa));
                    }
                }
                if pa[1].abs() > half_height_m && d[1] != 0.0 {
                    let edge = if pa[1] > 0.0 {
                        half_height_m
                    } else {
                        -half_height_m
                    };
                    t0 = t0.max((edge - pa[1]) / d[1]);
                }
                Some(t0.clamp(0.0, 1.0))
            }
        }
    }
}

/// A cooked challenge. Immutable; runs share it through an `Arc`.
#[derive(Clone, Debug, PartialEq)]
pub struct Challenge {
    id: ChallengeId,
    source: ChallengeSource,
    gates: Vec<Gate>,
    grid: Vec<(V3, f32)>,
    course_hash: [u8; 32],
}

fn invalid(message: impl Into<String>) -> NarrativeError {
    NarrativeError::Invalid(message.into())
}

fn finite(values: &[f64]) -> bool {
    values.iter().all(|v| v.is_finite())
}

/// Unit facing for `yaw` and `pitch` in degrees, through deterministic trig.
fn facing(yaw_deg: f64, pitch_deg: f64) -> (V3, V3, V3) {
    let (yaw, pitch) = (yaw_deg.to_radians(), pitch_deg.to_radians());
    let (sy, cy) = (soft::sin64(yaw), soft::cos64(yaw));
    let (sp, cp) = (soft::sin64(pitch), soft::cos64(pitch));
    let forward = [-sy * cp, sp, -cy * cp];
    let right = [cy, 0.0, -sy];
    // up = right × forward
    let up = [
        right[1] * forward[2] - right[2] * forward[1],
        right[2] * forward[0] - right[0] * forward[2],
        right[0] * forward[1] - right[1] * forward[0],
    ];
    (forward, right, up)
}

impl ChallengeSource {
    pub fn from_ron(text: &str) -> Result<Self, NarrativeError> {
        euc_reflect::from_ron(text).map_err(|e| NarrativeError::Parse(e.to_string()))
    }

    pub fn to_ron(&self) -> Result<String, NarrativeError> {
        euc_reflect::to_ron(self).map_err(|e| NarrativeError::Parse(e.to_string()))
    }

    /// Checks the source and builds the challenge.
    pub fn cook(&self) -> Result<Challenge, NarrativeError> {
        if self.version > CHALLENGE_VERSION {
            return Err(NarrativeError::BadVersion(self.version));
        }
        if self.name.trim().is_empty() {
            return Err(invalid("challenge has no name"));
        }
        if self.gates.is_empty() || self.gates.len() > MAX_GATES {
            return Err(invalid(format!(
                "a course has 1 to {MAX_GATES} gates, not {}",
                self.gates.len()
            )));
        }
        if self.laps == 0 {
            return Err(invalid("laps must be at least 1"));
        }
        if self.order == GateOrder::AnyOrder && self.laps != 1 {
            return Err(invalid("a course in any order has one lap"));
        }
        if self.grid.len() > MAX_RACERS {
            return Err(invalid(format!("a grid has at most {MAX_RACERS} slots")));
        }
        if !finite(&[self.countdown_s]) || self.countdown_s < 0.0 {
            return Err(invalid("countdown must be finite and not negative"));
        }
        if let Some(limit) = self.time_limit_s
            && !(limit.is_finite() && limit > 0.0)
        {
            return Err(invalid("time limit must be finite and above 0"));
        }
        if let Some(leash) = self.leash
            && !(finite(&[leash.distance_m, leash.grace_s])
                && leash.distance_m > 0.0
                && leash.grace_s >= 0.0)
        {
            return Err(invalid(
                "leash distance must be above 0 and grace not negative",
            ));
        }
        match self.win {
            WinCondition::Finish => {}
            WinCondition::Place { at_most } if at_most >= 1 => {}
            WinCondition::Time { under_s } if under_s.is_finite() && under_s > 0.0 => {}
            _ => return Err(invalid("bad win condition")),
        }
        if self.tiers.len() > MAX_TIERS || self.rewards.len() > MAX_REWARDS {
            return Err(invalid("too many tiers or rewards"));
        }
        let mut last = 0.0;
        for (i, tier) in self.tiers.iter().enumerate() {
            if !(tier.time_s.is_finite() && tier.time_s > 0.0) || (i > 0 && tier.time_s <= last) {
                return Err(invalid(format!(
                    "tier {i}: times must be above 0 and slower than the tier before"
                )));
            }
            last = tier.time_s;
        }
        for (i, reward) in self.rewards.iter().enumerate() {
            match reward.on {
                RewardOn::Tier(name) if !self.tiers.iter().any(|t| t.name == name) => {
                    return Err(invalid(format!("reward {i} names no tier")));
                }
                RewardOn::PlaceAtMost(0) => {
                    return Err(invalid(format!("reward {i}: places start at 1")));
                }
                _ => {}
            }
        }
        let mut gates = Vec::with_capacity(self.gates.len());
        for (i, g) in self.gates.iter().enumerate() {
            let bad = || invalid(format!("gate {i}"));
            if !finite(&g.position) || !finite(&[g.bonus_s]) || g.bonus_s < 0.0 {
                return Err(bad());
            }
            let kind = match g.shape {
                GateShape::Plane {
                    yaw_deg,
                    pitch_deg,
                    half_width_m,
                    half_height_m,
                } => {
                    if !finite(&[yaw_deg, pitch_deg, half_width_m, half_height_m])
                        || half_width_m <= 0.0
                        || half_height_m <= 0.0
                        || pitch_deg.abs() > 89.0
                    {
                        return Err(bad());
                    }
                    let (forward, right, up) = facing(yaw_deg, pitch_deg);
                    GateKind::Plane {
                        forward,
                        right,
                        up,
                        half_width_m,
                        half_height_m,
                    }
                }
                GateShape::Cylinder {
                    radius_m,
                    half_height_m,
                } => {
                    if !finite(&[radius_m, half_height_m])
                        || radius_m <= 0.0
                        || half_height_m <= 0.0
                    {
                        return Err(bad());
                    }
                    GateKind::Cylinder {
                        radius_m,
                        half_height_m,
                    }
                }
            };
            gates.push(Gate {
                centre: g.position,
                kind,
                bonus_s: g.bonus_s,
            });
        }
        let mut grid = Vec::with_capacity(self.grid.len());
        for (i, slot) in self.grid.iter().enumerate() {
            if !finite(&slot.position) || !slot.yaw_deg.is_finite() {
                return Err(invalid(format!("grid slot {i}")));
            }
            grid.push((slot.position, slot.yaw_deg.to_radians() as f32));
        }
        let mut challenge = Challenge {
            id: ChallengeId::from_name(&self.name),
            source: self.clone(),
            gates,
            grid,
            course_hash: [0; 32],
        };
        challenge.course_hash = challenge.hash_course();
        Ok(challenge)
    }
}

impl Challenge {
    pub fn id(&self) -> ChallengeId {
        self.id
    }

    /// The blake3 of the cooked course and rules, in a fixed byte order: results compare only
    /// when this matches. Titles and rewards are not in it.
    pub fn course_hash(&self) -> [u8; 32] {
        self.course_hash
    }

    pub fn source(&self) -> &ChallengeSource {
        &self.source
    }

    pub fn gates(&self) -> &[Gate] {
        &self.gates
    }

    pub fn laps(&self) -> u32 {
        self.source.laps
    }

    pub fn order(&self) -> GateOrder {
        self.source.order
    }

    /// Where grid slot `slot` stands and which way it faces (yaw in radians).
    pub fn grid_pose(&self, slot: u16) -> Option<(WorldPos, f32)> {
        self.grid
            .get(usize::from(slot))
            .map(|&(p, yaw)| (WorldPos(DVec3::new(p[0], p[1], p[2])), yaw))
    }

    /// A streaming source on the grid (or the first gate with no grid), so the start's cells
    /// load before the racers are placed there.
    pub fn start_source(&self) -> StreamingSource {
        let p = self.grid.first().map_or(self.gates[0].centre, |g| g.0);
        let mut source = StreamingSource::new(
            WorldPos(DVec3::new(p[0], p[1], p[2])),
            SourcePriority::Player,
        );
        source.motion = MotionModel::Static;
        source
    }

    /// The reward effects a subject's run earns, in authored order: `won` and `tier` are the
    /// run's outcome ([`ChallengeResult::rewards`] passes them).
    pub fn outcome_rewards(
        &self,
        result: &RacerResult,
        won: bool,
        tier: Option<u8>,
        out: &mut Vec<QuestEffect>,
    ) {
        let place = match result.status {
            ResultStatus::Finished { place, .. } => Some(place),
            ResultStatus::Out { .. } => None,
        };
        let tier_rank = |name: QuestKey| self.source.tiers.iter().position(|t| t.name == name);
        for reward in &self.source.rewards {
            let earned = match reward.on {
                RewardOn::Win => won,
                RewardOn::Lose => !won,
                RewardOn::Finish => place.is_some(),
                RewardOn::PlaceAtMost(at_most) => place.is_some_and(|p| p <= at_most),
                RewardOn::Tier(name) => match (tier_rank(name), tier) {
                    (Some(want), Some(got)) => usize::from(got) <= want,
                    _ => false,
                },
            };
            if earned {
                out.push(reward.effect);
            }
        }
    }

    /// The best tier `time` reaches, by index (0 is the fastest).
    pub(crate) fn tier_for(&self, time: RaceTime, tick_hz: u32) -> Option<u8> {
        self.source
            .tiers
            .iter()
            .position(|t| time < RaceTime::from_secs(t.time_s, tick_hz))
            .map(|i| i as u8)
    }

    fn hash_course(&self) -> [u8; 32] {
        let mut h = blake3::Hasher::new();
        let f = |h: &mut blake3::Hasher, v: f64| {
            h.update(&v.to_bits().to_le_bytes());
        };
        h.update(b"MCHC");
        h.update(&CHALLENGE_VERSION.to_le_bytes());
        h.update(&self.id.0 .0.to_le_bytes());
        h.update(&[match self.source.order {
            GateOrder::Sequential => 0,
            GateOrder::AnyOrder => 1,
        }]);
        h.update(&self.source.laps.to_le_bytes());
        h.update(&(self.gates.len() as u32).to_le_bytes());
        for g in &self.gates {
            g.centre.iter().for_each(|&v| f(&mut h, v));
            f(&mut h, g.bonus_s);
            match g.kind {
                GateKind::Plane {
                    forward,
                    right,
                    up,
                    half_width_m,
                    half_height_m,
                } => {
                    h.update(&[0]);
                    for v in forward.iter().chain(&right).chain(&up) {
                        f(&mut h, *v);
                    }
                    f(&mut h, half_width_m);
                    f(&mut h, half_height_m);
                }
                GateKind::Cylinder {
                    radius_m,
                    half_height_m,
                } => {
                    h.update(&[1]);
                    f(&mut h, radius_m);
                    f(&mut h, half_height_m);
                }
            }
        }
        h.update(&(self.grid.len() as u32).to_le_bytes());
        for (p, yaw) in &self.grid {
            p.iter().for_each(|&v| f(&mut h, v));
            h.update(&yaw.to_bits().to_le_bytes());
        }
        f(&mut h, self.source.countdown_s);
        let opt = |h: &mut blake3::Hasher, v: Option<f64>| match v {
            Some(v) => {
                h.update(&[1]);
                h.update(&v.to_bits().to_le_bytes());
            }
            None => {
                h.update(&[0]);
            }
        };
        opt(&mut h, self.source.time_limit_s);
        opt(&mut h, self.source.leash.map(|l| l.distance_m));
        opt(&mut h, self.source.leash.map(|l| l.grace_s));
        *h.finalize().as_bytes()
    }
}
