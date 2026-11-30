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
//!
//! NARR-16 added branching routes (a gate naming more than one next gate), points from gates
//! and pickups for score challenges, ghosts ([`Ghost`]) recorded beside a result and raced as a
//! slot of a later run, and the scripted racer ([`ScriptedRacer`]) the agent tools drive.
//!
//! NARR-17 saves a run part way ([`ChallengeRun::to_save_bytes`]) and the active challenge
//! with it, through gameplay's saves ([`ActiveChallengeSaves`]).

mod bot;
mod ghost;
mod result;
mod run;
mod saving;
mod system;

pub use bot::{scripted_start, scripted_step, ScriptedRacer};
pub use ghost::{Ghost, GHOST_STEPS_PER_M, GHOST_VERSION, MAX_GHOST_FRAMES};

pub use result::{
    ChallengeRecordSaves, ChallengeRecords, ChallengeResult, RacerResult, ResultStatus,
    CHALLENGE_RESULT_VERSION, RECORDS_SAVE_KEY, RECORDS_VERSION,
};
pub use run::{
    ChallengeEvent, ChallengeRun, OutReason, RaceTime, RacerStatus, RunPhase, Standing,
    CHALLENGE_RUN_VERSION,
};
pub use saving::{
    ActiveChallengeLoaded, ActiveChallengeSaves, ACTIVE_CHALLENGE_SAVE_KEY,
    ACTIVE_CHALLENGE_VERSION,
};
pub use system::{add_challenge_system, start_challenge, ActiveChallenge, Racer, CHALLENGE_SYSTEM};

use euc_math::det::soft;
use euc_math::{DVec3, WorldPos};
use euc_reflect::LocKey;
use euc_world::{MotionModel, SourcePriority, StreamingSource};
use serde::{Deserialize, Serialize};

use crate::quest::{QuestEffect, QuestKey};
use crate::NarrativeError;

/// The challenge format this build reads. Version 2 added routes, points, pickups and score
/// challenges (NARR-16); version 1 files have none of them and still load.
pub const CHALLENGE_VERSION: u16 = 2;
/// The layout of [`Challenge::course_hash`]: kept at 1 so every version 1 course keeps its
/// hash (and the records made on it) under a later source version.
const COURSE_HASH_LAYOUT: u16 = 1;
/// The most racers one run holds. A data limit, not a setting.
pub const MAX_RACERS: usize = 64;
/// The most gates one course holds.
pub const MAX_GATES: usize = 4096;
/// The most tiers and rewards one challenge holds.
pub const MAX_TIERS: usize = 16;
pub const MAX_REWARDS: usize = 64;
/// The most next gates one gate may name.
pub const MAX_BRANCHES: usize = 8;
/// The most pickups one challenge holds.
pub const MAX_PICKUPS: usize = 4096;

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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GateSource {
    pub position: [f64; 3],
    pub shape: GateShape,
    /// Seconds added to the racer's time limit when it takes this gate.
    #[serde(default)]
    pub bonus_s: f64,
    /// The gates that may come next, by index: later gates only, at most [`MAX_BRANCHES`].
    /// Empty is the gate after this one. The last gate closes a lap and names none. A racer
    /// takes whichever named gate it crosses first (NARR-16).
    #[serde(default)]
    pub next: Vec<u32>,
    /// Points the racer scores when it takes this gate.
    #[serde(default)]
    pub points: u32,
}

/// A collectible: an upright cylinder each racer takes once, entering it from outside, at any
/// time while it races and in any order. It does not count as progress through the course.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PickupSource {
    pub position: [f64; 3],
    pub radius_m: f64,
    pub half_height_m: f64,
    #[serde(default)]
    pub points: u32,
    /// Seconds added to the racer's time limit.
    #[serde(default)]
    pub bonus_s: f64,
}

/// What ranks the racers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scoring {
    /// The faster finish places higher.
    #[default]
    Time,
    /// The higher score places higher, then the faster time. The time limit running out (or
    /// the game ending the run) finishes a racer instead of putting it out, and places are
    /// given when the run ends.
    Points,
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
    /// Finish with at least this score (a points challenge).
    Score { at_least: u32 },
}

/// A tier (a medal): in a time challenge finishing in under `time_s` reaches it, in a points
/// challenge finishing with at least `points`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tier {
    pub name: QuestKey,
    #[serde(default)]
    pub time_s: f64,
    #[serde(default)]
    pub points: u32,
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
    /// Best first: the fastest time, or the most points.
    #[serde(default)]
    pub tiers: Vec<Tier>,
    #[serde(default)]
    pub rewards: Vec<Reward>,
    /// Raised as `QuestEvent::Event` when the subject wins or loses.
    #[serde(default)]
    pub on_win: Option<QuestKey>,
    #[serde(default)]
    pub on_lose: Option<QuestKey>,
    #[serde(default)]
    pub scoring: Scoring,
    #[serde(default)]
    pub pickups: Vec<PickupSource>,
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
    pub points: u32,
}

/// A cooked pickup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pickup {
    pub centre: [f64; 3],
    pub radius_m: f64,
    pub half_height_m: f64,
    pub points: u32,
    pub bonus_s: f64,
}

impl Pickup {
    /// Where the segment from `a` to `b` first touches the pickup, as the fraction along it, if
    /// it starts outside: a racer passing right through it in one tick takes it too.
    pub fn crossing(&self, a: [f64; 3], b: [f64; 3]) -> Option<f64> {
        let (r, h) = (self.radius_m, self.half_height_m);
        let pa = sub(a, self.centre);
        if pa[0] * pa[0] + pa[2] * pa[2] <= r * r && pa[1].abs() <= h {
            return None;
        }
        cylinder_entry(pa, sub(b, a), r, h)
    }
}

/// Where a segment starting at `pa` (outside an upright cylinder of radius `r` and half height
/// `h` at the origin) and moving by `d` first touches the cylinder, as the fraction along it,
/// if it does on `[0, 1]`: the later of entering the circle and entering the slab, if that is
/// before leaving either. A segment touching only the rim touches it. Only `+ - * /` and `sqrt`.
fn cylinder_entry(pa: V3, d: V3, r: f64, h: f64) -> Option<f64> {
    let (mut lo, mut hi): (f64, f64) = (0.0, 1.0);
    // The circle, in the ground plane.
    let qa = d[0] * d[0] + d[2] * d[2];
    let qc = pa[0] * pa[0] + pa[2] * pa[2] - r * r;
    if qa > 0.0 {
        let qb = 2.0 * (pa[0] * d[0] + pa[2] * d[2]);
        let disc = qb * qb - 4.0 * qa * qc;
        if disc < 0.0 {
            return None;
        }
        let root = disc.sqrt();
        lo = lo.max((-qb - root) / (2.0 * qa));
        hi = hi.min((-qb + root) / (2.0 * qa));
    } else if qc > 0.0 {
        return None;
    }
    // The slab between its top and bottom.
    if d[1] != 0.0 {
        let (t1, t2) = ((-h - pa[1]) / d[1], (h - pa[1]) / d[1]);
        lo = lo.max(t1.min(t2));
        hi = hi.min(t1.max(t2));
    } else if pa[1].abs() > h {
        return None;
    }
    (lo <= hi).then_some(lo)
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
    /// extents; a cylinder by a segment that starts outside it and enters it, at the first
    /// point inside, whether the segment ends inside or passes right through (NARR-19).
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
                if inside(pa) {
                    return None;
                }
                if !inside(pb) {
                    // Passing right through in one tick: where the segment first touches it.
                    // A segment ending inside keeps NARR-08's arithmetic below, bit for bit.
                    return cylinder_entry(pa, sub(pb, pa), radius_m, half_height_m);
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
    /// Each gate's next gates; empty after the last.
    routes: Vec<Vec<u32>>,
    pickups: Vec<Pickup>,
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
        if self.version < 2 && self.uses_version_2() {
            return Err(invalid(
                "routes, points, pickups and score challenges need version 2",
            ));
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
        let points = self.scoring == Scoring::Points;
        match self.win {
            WinCondition::Finish => {}
            WinCondition::Place { at_most } if at_most >= 1 => {}
            WinCondition::Time { under_s } if under_s.is_finite() && under_s > 0.0 => {}
            WinCondition::Score { at_least } if points && at_least >= 1 => {}
            _ => return Err(invalid("bad win condition")),
        }
        if self.tiers.len() > MAX_TIERS || self.rewards.len() > MAX_REWARDS {
            return Err(invalid("too many tiers or rewards"));
        }
        if points {
            let mut last = u32::MAX;
            for (i, tier) in self.tiers.iter().enumerate() {
                if tier.points == 0 || (i > 0 && tier.points >= last) {
                    return Err(invalid(format!(
                        "tier {i}: points must be above 0 and fewer than the tier before"
                    )));
                }
                last = tier.points;
            }
        } else {
            let mut last = 0.0;
            for (i, tier) in self.tiers.iter().enumerate() {
                if !(tier.time_s.is_finite() && tier.time_s > 0.0) || (i > 0 && tier.time_s <= last)
                {
                    return Err(invalid(format!(
                        "tier {i}: times must be above 0 and slower than the tier before"
                    )));
                }
                last = tier.time_s;
            }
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
                points: g.points,
            });
        }
        let routes = self.routes()?;
        if self.pickups.len() > MAX_PICKUPS {
            return Err(invalid(format!(
                "a challenge has at most {MAX_PICKUPS} pickups"
            )));
        }
        let mut pickups = Vec::with_capacity(self.pickups.len());
        for (i, p) in self.pickups.iter().enumerate() {
            if !finite(&p.position)
                || !finite(&[p.radius_m, p.half_height_m, p.bonus_s])
                || p.radius_m <= 0.0
                || p.half_height_m <= 0.0
                || p.bonus_s < 0.0
            {
                return Err(invalid(format!("pickup {i}")));
            }
            pickups.push(Pickup {
                centre: p.position,
                radius_m: p.radius_m,
                half_height_m: p.half_height_m,
                points: p.points,
                bonus_s: p.bonus_s,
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
            routes,
            pickups,
            grid,
            course_hash: [0; 32],
        };
        challenge.course_hash = challenge.hash_course();
        Ok(challenge)
    }
}

impl ChallengeSource {
    /// Whether the source uses anything a version 1 file cannot hold.
    fn uses_version_2(&self) -> bool {
        self.scoring != Scoring::Time
            || !self.pickups.is_empty()
            || matches!(self.win, WinCondition::Score { .. })
            || self.tiers.iter().any(|t| t.points != 0)
            || self
                .gates
                .iter()
                .any(|g| !g.next.is_empty() || g.points != 0)
    }

    /// Each gate's next gates, checked: later gates only, no repeats, none on the last gate,
    /// and every gate on some route from gate 0. Names point forward only, so every route ends
    /// at the last gate and a lap always ends.
    fn routes(&self) -> Result<Vec<Vec<u32>>, NarrativeError> {
        let count = self.gates.len();
        let branches = self.gates.iter().any(|g| !g.next.is_empty());
        if branches && self.order != GateOrder::Sequential {
            return Err(invalid("routes need gates in order"));
        }
        let mut routes = Vec::with_capacity(count);
        for (i, g) in self.gates.iter().enumerate() {
            let bad = |why: &str| invalid(format!("gate {i}: {why}"));
            if i + 1 == count {
                if !g.next.is_empty() {
                    return Err(bad("the last gate closes the lap and names no next gate"));
                }
                routes.push(Vec::new());
                continue;
            }
            if g.next.is_empty() {
                routes.push(vec![i as u32 + 1]);
                continue;
            }
            if g.next.len() > MAX_BRANCHES {
                return Err(bad("too many next gates"));
            }
            for (k, &n) in g.next.iter().enumerate() {
                if n as usize <= i || n as usize >= count {
                    return Err(bad("a next gate must be a later gate of the course"));
                }
                if g.next[..k].contains(&n) {
                    return Err(bad("a next gate is named twice"));
                }
            }
            routes.push(g.next.clone());
        }
        // Forward edges only: one pass in index order finds every reachable gate.
        let mut reached = vec![false; count];
        reached[0] = true;
        for i in 0..count {
            if reached[i] {
                for &n in &routes[i] {
                    reached[n as usize] = true;
                }
            }
        }
        if let Some(i) = reached.iter().position(|r| !r) {
            return Err(invalid(format!(
                "gate {i}: no route from gate 0 reaches it"
            )));
        }
        Ok(routes)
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

    /// The gates that may follow `gate`, in authored order; empty after the last gate (it closes
    /// the lap) and for a gate out of range.
    pub fn next_gates(&self, gate: u32) -> &[u32] {
        self.routes.get(gate as usize).map_or(&[], Vec::as_slice)
    }

    /// Whether any gate names more than one next gate.
    pub fn branches(&self) -> bool {
        self.routes.iter().any(|r| r.len() > 1)
    }

    pub fn pickups(&self) -> &[Pickup] {
        &self.pickups
    }

    pub fn scoring(&self) -> Scoring {
        self.source.scoring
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

    /// The best tier a finish at `time` with `score` reaches, by index (0 is the best).
    pub(crate) fn tier_for(&self, time: RaceTime, score: u32, tick_hz: u32) -> Option<u8> {
        let tiers = self.source.tiers.iter();
        match self.source.scoring {
            Scoring::Time => tiers
                .clone()
                .position(|t| time < RaceTime::from_secs(t.time_s, tick_hz)),
            Scoring::Points => tiers.clone().position(|t| score >= t.points),
        }
        .map(|i| i as u8)
    }

    fn hash_course(&self) -> [u8; 32] {
        let mut h = blake3::Hasher::new();
        let f = |h: &mut blake3::Hasher, v: f64| {
            h.update(&v.to_bits().to_le_bytes());
        };
        h.update(b"MCHC");
        h.update(&COURSE_HASH_LAYOUT.to_le_bytes());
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
        // NARR-16: only what a version 1 course cannot have, so its hash stays as it was.
        let routed = self.routes.iter().enumerate().any(|(i, r)| {
            let plain = if i + 1 == self.routes.len() {
                r.is_empty()
            } else {
                r.as_slice() == [i as u32 + 1]
            };
            !plain
        });
        let scored = self.gates.iter().any(|g| g.points != 0);
        if routed || scored || !self.pickups.is_empty() || self.source.scoring != Scoring::Time {
            h.update(b"NARR16");
            h.update(&[match self.source.scoring {
                Scoring::Time => 0,
                Scoring::Points => 1,
            }]);
            for (g, route) in self.gates.iter().zip(&self.routes) {
                h.update(&g.points.to_le_bytes());
                h.update(&(route.len() as u32).to_le_bytes());
                route.iter().for_each(|n| {
                    h.update(&n.to_le_bytes());
                });
            }
            h.update(&(self.pickups.len() as u32).to_le_bytes());
            for p in &self.pickups {
                p.centre.iter().for_each(|&v| f(&mut h, v));
                f(&mut h, p.radius_m);
                f(&mut h, p.half_height_m);
                f(&mut h, p.bonus_s);
                h.update(&p.points.to_le_bytes());
            }
        }
        *h.finalize().as_bytes()
    }
}
