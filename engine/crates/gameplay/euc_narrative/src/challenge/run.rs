//! The challenge evaluator (NARR-08): one run of a [`Challenge`] on the fixed tick.
//!
//! The game hands [`ChallengeRun::tick`] every racer's position once a tick, in slot order.
//! The run counts the countdown down, then follows each racer's segment from last tick's
//! position to this one through the gates, at a sub-tick time, and keeps laps, splits, the
//! time limit and the leash. Everything is integer time ([`RaceTime`]) and `f64` arithmetic
//! with `+ - * /` and `sqrt`, handled in slot order, so the same positions give the same events
//! and the same [`ChallengeResult`] bytes on every machine.

use std::sync::Arc;

use euc_math::WorldPos;
use serde::{Deserialize, Serialize};

pub(super) mod saving;

pub use saving::CHALLENGE_RUN_VERSION;

use super::ghost::{self, Ghost, GhostMove};
use super::{
    dot, lerp, sub, v3, Challenge, ChallengeResult, GateOrder, RacerResult, ResultStatus, Scoring,
    WinCondition, MAX_RACERS, V3,
};
use crate::quest::QuestKey;
use crate::NarrativeError;

/// Sub-tick steps in one tick.
const SUB: u64 = 1 << 16;

/// Time since "go", in 1/65536 of a fixed tick: an integer, so it orders and serialises
/// exactly. Turn it into seconds with the tick rate the result carries.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct RaceTime(pub u64);

impl RaceTime {
    pub const ZERO: Self = Self(0);

    /// `seconds` at `tick_hz`, rounded to the nearest step. Negative or non-finite is zero.
    pub fn from_secs(seconds: f64, tick_hz: u32) -> Self {
        let steps = seconds * f64::from(tick_hz) * SUB as f64;
        if steps.is_finite() && steps > 0.0 {
            Self(steps.round().min(u64::MAX as f64) as u64)
        } else {
            Self::ZERO
        }
    }

    pub fn from_ticks(ticks: u64) -> Self {
        Self(ticks.saturating_mul(SUB))
    }

    pub fn as_secs(self, tick_hz: u32) -> f64 {
        self.0 as f64 / (f64::from(tick_hz.max(1)) * SUB as f64)
    }

    /// Whole milliseconds, rounded down.
    pub fn as_millis(self, tick_hz: u32) -> u64 {
        (u128::from(self.0) * 1000 / (u128::from(tick_hz.max(1)) * u128::from(SUB))) as u64
    }

    fn plus(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }
}

/// Where a run is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunPhase {
    Countdown,
    Running,
    Ended,
}

/// Why a racer is out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutReason {
    TimeLimit,
    Leash,
    Retired,
    /// Still going when the game ended the run.
    Unfinished,
    /// A game rule, by name (wrecked, left the vehicle, a false start).
    Rule(QuestKey),
}

/// A racer's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RacerStatus {
    Racing,
    Finished { place: u32, time: RaceTime },
    Out { reason: OutReason, at: RaceTime },
}

/// What a run tells the game, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChallengeEvent {
    /// A whole second of the countdown is left.
    Countdown {
        seconds_left: u32,
    },
    Go,
    /// `slot` took `gate` during lap `lap` (0-based) at `time` since "go".
    Gate {
        slot: u16,
        gate: u32,
        lap: u32,
        time: RaceTime,
    },
    /// `slot` closed lap `lap` (1-based) in `time` (that lap alone).
    Lap {
        slot: u16,
        lap: u32,
        time: RaceTime,
    },
    /// `slot` is beyond the leash; its grace has started.
    LeashWarning {
        slot: u16,
    },
    Finished {
        slot: u16,
        place: u32,
        time: RaceTime,
    },
    Out {
        slot: u16,
        reason: OutReason,
    },
    /// `slot` scored `points`, `total` so far: from a gate, or from pickup `pickup` (NARR-16).
    Score {
        slot: u16,
        points: u32,
        total: u32,
        pickup: Option<u32>,
    },
    /// Every racer is done. The subject's outcome: whether it won and the tier it reached.
    Ended {
        won: bool,
        tier: Option<u8>,
    },
}

impl euc_ecs::Event for ChallengeEvent {}

/// One racer's place in the standings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standing {
    pub slot: u16,
    pub status: RacerStatus,
    /// Laps closed.
    pub lap: u32,
    /// Gates taken over the whole run.
    pub gates: u32,
}

#[derive(Clone, Debug)]
struct RacerState {
    last: Option<V3>,
    /// The last gate taken this lap in a sequential course; none at a lap's start, when the
    /// racer heads for gate 0.
    from: Option<u32>,
    laps_done: u32,
    /// Gates taken, for a course in any order.
    taken: Vec<bool>,
    gates_done: u32,
    bonus: RaceTime,
    lap_start: RaceTime,
    laps: Vec<RaceTime>,
    splits: Vec<RaceTime>,
    /// The gate of each split.
    route: Vec<u32>,
    /// Pickups taken, by index.
    picked: Vec<bool>,
    score: u32,
    status: RacerStatus,
    /// The tick the racer went beyond the leash.
    leash_since: Option<u64>,
}

/// A slot whose positions are kept as a ghost.
#[derive(Clone, Debug)]
struct Recording {
    slot: u16,
    frames: Vec<[i64; 3]>,
    moves: Vec<GhostMove>,
    /// Still recording: the racer has not stopped racing.
    live: bool,
}

/// One run of a challenge.
#[derive(Clone, Debug)]
pub struct ChallengeRun {
    challenge: Arc<Challenge>,
    tick_hz: u32,
    subject: u16,
    phase: RunPhase,
    countdown_left: u64,
    /// Running ticks since "go".
    ticks: u64,
    racers: Vec<RacerState>,
    limit: Option<RaceTime>,
    leash: Option<(f64, u64)>,
    events: Vec<ChallengeEvent>,
    outcome: Option<(bool, Option<u8>)>,
    finished: u32,
    scratch: Vec<(f64, u32)>,
    pickups_crossed: Vec<(f64, u32)>,
    finishing: Vec<(RaceTime, u16)>,
    /// Ticks taken since the run began, the countdown in.
    frame: u64,
    recordings: Vec<Recording>,
    ghosts: Vec<(u16, Arc<Ghost>)>,
    inputs: Vec<V3>,
}

impl ChallengeRun {
    /// A run of `challenge` for `racers` racers (slots `0..racers`), judged for `subject`, on a
    /// tick of `tick_hz`. With a grid, there are at most as many racers as slots.
    pub fn new(
        challenge: Arc<Challenge>,
        racers: u16,
        subject: u16,
        tick_hz: u32,
    ) -> Result<Self, NarrativeError> {
        let count = usize::from(racers);
        if count == 0 || count > MAX_RACERS {
            return Err(NarrativeError::Invalid(format!(
                "a run has 1 to {MAX_RACERS} racers"
            )));
        }
        let grid = challenge.source().grid.len();
        if grid > 0 && count > grid {
            return Err(NarrativeError::Invalid(format!(
                "{count} racers on a grid of {grid}"
            )));
        }
        if subject >= racers || tick_hz == 0 {
            return Err(NarrativeError::Invalid(
                "the subject is a racer and the tick rate is above 0".into(),
            ));
        }
        let source = challenge.source();
        let ticks_for = |s: f64| (s * f64::from(tick_hz)).ceil() as u64;
        let any = challenge.order() == GateOrder::AnyOrder;
        let gates = challenge.gates().len();
        let state = RacerState {
            last: None,
            from: None,
            laps_done: 0,
            taken: if any { vec![false; gates] } else { Vec::new() },
            gates_done: 0,
            bonus: RaceTime::ZERO,
            lap_start: RaceTime::ZERO,
            laps: Vec::new(),
            splits: Vec::new(),
            route: Vec::new(),
            picked: vec![false; challenge.pickups().len()],
            score: 0,
            status: RacerStatus::Racing,
            leash_since: None,
        };
        Ok(Self {
            tick_hz,
            subject,
            phase: RunPhase::Countdown,
            countdown_left: ticks_for(source.countdown_s),
            ticks: 0,
            racers: vec![state; count],
            limit: source.time_limit_s.map(|s| RaceTime::from_secs(s, tick_hz)),
            leash: source
                .leash
                .map(|l| (l.distance_m * l.distance_m, ticks_for(l.grace_s))),
            events: Vec::new(),
            outcome: None,
            finished: 0,
            scratch: Vec::new(),
            pickups_crossed: Vec::new(),
            finishing: Vec::new(),
            frame: 0,
            recordings: Vec::new(),
            ghosts: Vec::new(),
            inputs: Vec::with_capacity(count),
            challenge,
        })
    }

    /// Ticks taken since the run began, the countdown in: the frame a ghost is at.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    fn before_first_tick(&self, slot: u16) -> Result<(), NarrativeError> {
        if self.frame != 0 {
            return Err(NarrativeError::Invalid(
                "ghosts are set before the run's first tick".into(),
            ));
        }
        if usize::from(slot) >= self.racers.len() {
            return Err(NarrativeError::Invalid(format!("no slot {slot}")));
        }
        if self.recordings.iter().any(|r| r.slot == slot) || self.ghosts.iter().any(|g| g.0 == slot)
        {
            return Err(NarrativeError::Invalid(format!(
                "slot {slot} already records or races a ghost"
            )));
        }
        Ok(())
    }

    /// Keeps `slot`'s position on every tick, from the countdown until it stops racing, as a
    /// ghost (NARR-16). The slot is judged on the position the ghost keeps (snapped to
    /// 1/[`super::GHOST_STEPS_PER_M`] m), so a replay of the ghost takes its gates at the same
    /// times. Call before the first tick.
    pub fn record_ghost(&mut self, slot: u16) -> Result<(), NarrativeError> {
        self.before_first_tick(slot)?;
        self.recordings.push(Recording {
            slot,
            frames: Vec::new(),
            moves: Vec::new(),
            live: true,
        });
        Ok(())
    }

    /// The ghost recorded for `slot` so far.
    pub fn ghost(&self, slot: u16) -> Option<Ghost> {
        let r = self.recordings.iter().find(|r| r.slot == slot)?;
        Ghost::new(
            self.challenge.id(),
            self.challenge.course_hash(),
            self.tick_hz,
            slot,
            r.frames.clone(),
            r.moves.clone(),
        )
        .ok()
    }

    /// Races `ghost` as `slot`: each tick its frame takes the place of the position the game
    /// gives for that slot (its last frame after its end). The ghost must be of this challenge,
    /// course and tick rate. Call before the first tick.
    pub fn race_ghost(&mut self, slot: u16, ghost: Arc<Ghost>) -> Result<(), NarrativeError> {
        self.before_first_tick(slot)?;
        if ghost.challenge() != self.challenge.id()
            || ghost.course_hash() != self.challenge.course_hash()
            || ghost.tick_hz() != self.tick_hz
        {
            return Err(NarrativeError::Invalid(
                "the ghost is of another challenge, course or tick rate".into(),
            ));
        }
        self.ghosts.push((slot, ghost));
        Ok(())
    }

    /// The position the run takes for `slot` this tick: a ghost's frame, or the game's
    /// position snapped when the slot is recorded.
    fn prepare_inputs(&mut self, positions: &[WorldPos]) {
        self.inputs.clear();
        self.inputs.extend(positions.iter().map(|p| v3(*p)));
        for (slot, g) in &self.ghosts {
            if let Some(from) = g.moved_before(self.frame) {
                let racer = &mut self.racers[usize::from(*slot)];
                racer.last = racer.last.map(|_| from);
                racer.leash_since = None;
            }
            if let Some(p) = g.position(self.frame) {
                self.inputs[usize::from(*slot)] = v3(p);
            }
        }
        for r in &mut self.recordings {
            if !r.live {
                continue;
            }
            let q = ghost::snap(self.inputs[usize::from(r.slot)]);
            self.inputs[usize::from(r.slot)] = ghost::unsnap(q);
            if r.frames.len() < super::MAX_GHOST_FRAMES {
                r.frames.push(q);
            }
        }
    }

    fn after_tick(&mut self) {
        self.frame += 1;
        for r in &mut self.recordings {
            if r.live && self.racers[usize::from(r.slot)].status != RacerStatus::Racing {
                r.live = false;
            }
        }
    }

    pub fn challenge(&self) -> &Arc<Challenge> {
        &self.challenge
    }

    pub fn phase(&self) -> RunPhase {
        self.phase
    }

    pub fn tick_hz(&self) -> u32 {
        self.tick_hz
    }

    pub fn subject(&self) -> u16 {
        self.subject
    }

    pub fn racer_count(&self) -> u16 {
        self.racers.len() as u16
    }

    /// Time since "go" at the end of the last tick.
    pub fn elapsed(&self) -> RaceTime {
        RaceTime::from_ticks(self.ticks)
    }

    pub fn status(&self, slot: u16) -> Option<RacerStatus> {
        self.racers.get(usize::from(slot)).map(|r| r.status)
    }

    /// Time left before `slot`'s limit (with the bonuses it took), if the challenge has one.
    pub fn time_left(&self, slot: u16) -> Option<RaceTime> {
        let racer = self.racers.get(usize::from(slot))?;
        let limit = self.limit?.plus(racer.bonus);
        Some(RaceTime(limit.0.saturating_sub(self.elapsed().0)))
    }

    /// Whether `slot` is a ghost's ([`Self::race_ghost`]).
    pub fn is_ghost(&self, slot: u16) -> bool {
        self.ghosts.iter().any(|(ghost, _)| *ghost == slot)
    }

    /// The gate `slot` took last, over all its laps.
    pub fn last_gate(&self, slot: u16) -> Option<u32> {
        self.route(slot).last().copied()
    }

    /// The gates `slot` took, in turn, over all its laps.
    pub fn route(&self, slot: u16) -> &[u32] {
        self.racers
            .get(usize::from(slot))
            .map_or(&[], |racer| &racer.route)
    }

    /// The game put `slot` at `position`, a respawn or a reset: its next segment starts there, so
    /// that it takes no gate and no pickup on the way, and its leash starts anew. Its ghost, when
    /// it records one, keeps the move. Refuses a slot that a ghost races, and a position that is
    /// not finite.
    pub fn moved(&mut self, slot: u16, position: WorldPos) -> Result<(), NarrativeError> {
        let p = position.0;
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return Err(NarrativeError::Invalid("a position is not finite".into()));
        }
        if self.is_ghost(slot) {
            return Err(NarrativeError::Invalid(format!("slot {slot} is a ghost")));
        }
        let Some(racer) = self.racers.get_mut(usize::from(slot)) else {
            return Err(NarrativeError::Invalid(format!("no slot {slot}")));
        };
        let mut to = v3(position);
        let recording = self.recordings.iter_mut().find(|r| r.slot == slot);
        if let Some(r) = recording.filter(|r| r.live && r.frames.len() < super::MAX_GHOST_FRAMES) {
            let q = ghost::snap(to);
            to = ghost::unsnap(q);
            // Before the first tick there is no segment yet.
            if racer.last.is_some() {
                let frame = r.frames.len() as u32;
                r.moves.retain(|m| m.frame != frame);
                r.moves.push(GhostMove { frame, to: q });
            }
        }
        racer.last = racer.last.map(|_| to);
        racer.leash_since = None;
        Ok(())
    }

    /// The gate `slot` is heading for: the next in order (the nearest of them at a branch), or
    /// in any order the nearest not yet taken. None once it is done.
    pub fn next_gate(&self, slot: u16) -> Option<u32> {
        let racer = self.racers.get(usize::from(slot))?;
        if racer.status != RacerStatus::Racing {
            return None;
        }
        self.target(racer).map(|(g, _)| g)
    }

    /// The gates `slot` may take next: in order, the next gate or every branch of it in
    /// authored order; in any order, every gate not yet taken by index. Empty once it is done.
    pub fn next_gates(&self, slot: u16, out: &mut Vec<u32>) {
        out.clear();
        let Some(racer) = self.racers.get(usize::from(slot)) else {
            return;
        };
        if racer.status != RacerStatus::Racing {
            return;
        }
        match self.challenge.order() {
            GateOrder::Sequential => out.extend_from_slice(candidates(&self.challenge, racer.from)),
            GateOrder::AnyOrder => out.extend(
                racer
                    .taken
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| !**t)
                    .map(|(g, _)| g as u32),
            ),
        }
    }

    /// `slot`'s score so far: points from gates and pickups.
    pub fn score(&self, slot: u16) -> Option<u32> {
        self.racers.get(usize::from(slot)).map(|r| r.score)
    }

    /// The next gate and the squared distance to it from the racer's last position.
    fn target(&self, racer: &RacerState) -> Option<(u32, f64)> {
        let gates = self.challenge.gates();
        let dist2 = |g: usize| {
            racer.last.map_or(0.0, |p| {
                let d = sub(p, gates[g].centre);
                dot(d, d)
            })
        };
        match self.challenge.order() {
            GateOrder::Sequential => {
                let mut best: Option<(u32, f64)> = None;
                for &g in candidates(&self.challenge, racer.from) {
                    let d = dist2(g as usize);
                    if best.is_none_or(|(_, b)| d < b) {
                        best = Some((g, d));
                    }
                }
                best
            }
            GateOrder::AnyOrder => {
                let mut best: Option<(u32, f64)> = None;
                for (g, taken) in racer.taken.iter().enumerate() {
                    if *taken {
                        continue;
                    }
                    let d = dist2(g);
                    if best.is_none_or(|(_, b)| d < b) {
                        best = Some((g as u32, d));
                    }
                }
                best
            }
        }
    }

    /// One fixed tick: `positions` holds every racer's position, by slot. A position that is
    /// not finite refuses the whole tick and changes nothing.
    pub fn tick(&mut self, positions: &[WorldPos]) -> Result<(), NarrativeError> {
        if positions.len() != self.racers.len() {
            return Err(NarrativeError::Invalid(format!(
                "{} positions for {} racers",
                positions.len(),
                self.racers.len()
            )));
        }
        if positions
            .iter()
            .any(|p| !(p.0.x.is_finite() && p.0.y.is_finite() && p.0.z.is_finite()))
        {
            return Err(NarrativeError::Invalid("a position is not finite".into()));
        }
        if self.phase == RunPhase::Ended {
            return Ok(());
        }
        self.prepare_inputs(positions);
        let inputs = std::mem::take(&mut self.inputs);
        match self.phase {
            RunPhase::Ended => {}
            RunPhase::Countdown => {
                for (racer, p) in self.racers.iter_mut().zip(&inputs) {
                    racer.last = Some(*p);
                }
                let left = self.countdown_left;
                let hz = u64::from(self.tick_hz);
                if left == 0 {
                    self.phase = RunPhase::Running;
                    self.events.push(ChallengeEvent::Go);
                } else {
                    if left.is_multiple_of(hz) {
                        self.events.push(ChallengeEvent::Countdown {
                            seconds_left: (left / hz) as u32,
                        });
                    }
                    self.countdown_left -= 1;
                }
            }
            RunPhase::Running => {
                self.ticks += 1;
                for (slot, p) in inputs.iter().enumerate() {
                    self.step_racer(slot, *p);
                }
                self.place_finishers();
                self.check_end();
            }
        }
        self.inputs = inputs;
        self.after_tick();
        Ok(())
    }

    fn step_racer(&mut self, slot: usize, b: V3) {
        if self.racers[slot].status != RacerStatus::Racing {
            self.racers[slot].last = Some(b);
            return;
        }
        let a = self.racers[slot].last.unwrap_or(b);
        let start = RaceTime::from_ticks(self.ticks - 1);
        let time_at = |f: f64| RaceTime(start.0 + (f * SUB as f64).round() as u64);
        let challenge = self.challenge.clone();
        let gates = challenge.gates();
        // Pickups on this segment, taken in turn with the gates: at the same point, the
        // pickup first.
        let mut pickups = std::mem::take(&mut self.pickups_crossed);
        pickups.clear();
        for (i, pickup) in challenge.pickups().iter().enumerate() {
            if !self.racers[slot].picked[i]
                && let Some(f) = pickup.crossing(a, b)
            {
                pickups.push((f, i as u32));
            }
        }
        pickups.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        let mut next_pickup = 0;
        match challenge.order() {
            GateOrder::Sequential => {
                let mut from = 0.0;
                let mut at = a;
                // A straight way takes a gate once; a lap of one gate has it next again.
                let mut taken = None;
                loop {
                    // The candidate this segment crosses first; a tie goes to the earlier named.
                    let mut best: Option<(f64, u32)> = None;
                    for &g in candidates(&challenge, self.racers[slot].from) {
                        if taken != Some(g)
                            && let Some(f) = gates[g as usize].crossing(at, b)
                            && best.is_none_or(|(bf, _)| f < bf)
                        {
                            best = Some((f, g));
                        }
                    }
                    let Some((f, next)) = best else {
                        break;
                    };
                    let t = from + (1.0 - from) * f;
                    if !self.pickups_until(slot, &pickups, &mut next_pickup, t, &time_at) {
                        break;
                    }
                    at = lerp(a, b, t);
                    from = t;
                    taken = Some(next);
                    if !self.take(slot, next, time_at(t)) {
                        break;
                    }
                }
            }
            GateOrder::AnyOrder => {
                let mut crossed = std::mem::take(&mut self.scratch);
                crossed.clear();
                for (g, gate) in gates.iter().enumerate() {
                    if !self.racers[slot].taken[g]
                        && let Some(f) = gate.crossing(a, b)
                    {
                        crossed.push((f, g as u32));
                    }
                }
                crossed.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
                for &(f, g) in &crossed {
                    if !self.pickups_until(slot, &pickups, &mut next_pickup, f, &time_at) {
                        break;
                    }
                    if !self.take(slot, g, time_at(f)) {
                        break;
                    }
                }
                self.scratch = crossed;
            }
        }
        if self.racers[slot].status == RacerStatus::Racing {
            self.pickups_until(slot, &pickups, &mut next_pickup, 1.0, &time_at);
        }
        self.pickups_crossed = pickups;
        self.racers[slot].last = Some(b);
        if self.racers[slot].status != RacerStatus::Racing {
            return;
        }
        let now = self.elapsed();
        if let Some(limit) = self.limit {
            let limit = limit.plus(self.racers[slot].bonus);
            if now > limit {
                self.time_up(slot, limit);
                return;
            }
        }
        if let Some((max2, grace)) = self.leash {
            let far = self
                .target(&self.racers[slot])
                .is_some_and(|(_, d2)| d2 > max2);
            let ticks = self.ticks;
            let racer = &mut self.racers[slot];
            match (far, racer.leash_since) {
                (false, _) => racer.leash_since = None,
                (true, None) => {
                    racer.leash_since = Some(ticks);
                    self.events
                        .push(ChallengeEvent::LeashWarning { slot: slot as u16 });
                    if grace == 0 {
                        self.out(slot, OutReason::Leash, now);
                    }
                }
                (true, Some(since)) => {
                    if ticks - since >= grace {
                        self.out(slot, OutReason::Leash, now);
                    }
                }
            }
        }
    }

    /// `slot`'s time ran out at `limit`: out in a time challenge, finished in a points one.
    fn time_up(&mut self, slot: usize, limit: RaceTime) {
        match self.challenge.scoring() {
            Scoring::Time => self.out(slot, OutReason::TimeLimit, limit),
            Scoring::Points => self.finish(slot, limit),
        }
    }

    fn finish(&mut self, slot: usize, time: RaceTime) {
        // Placed once every racer has moved this tick, or in a points challenge at the end.
        self.racers[slot].status = RacerStatus::Finished { place: 0, time };
        self.finishing.push((time, slot as u16));
    }

    /// Whether `time` is past `slot`'s limit; if so its time is up.
    fn past_limit(&mut self, slot: usize, time: RaceTime) -> bool {
        if let Some(limit) = self.limit {
            let limit = limit.plus(self.racers[slot].bonus);
            if time > limit {
                self.time_up(slot, limit);
                return true;
            }
        }
        false
    }

    fn add_points(&mut self, slot: usize, points: u32, pickup: Option<u32>) {
        if points == 0 {
            return;
        }
        let racer = &mut self.racers[slot];
        racer.score = racer.score.saturating_add(points);
        self.events.push(ChallengeEvent::Score {
            slot: slot as u16,
            points,
            total: racer.score,
            pickup,
        });
    }

    /// Takes the pickups in `crossed` from `*next` up to fraction `until`. Returns whether the
    /// racer is still racing.
    fn pickups_until(
        &mut self,
        slot: usize,
        crossed: &[(f64, u32)],
        next: &mut usize,
        until: f64,
        time_at: &dyn Fn(f64) -> RaceTime,
    ) -> bool {
        while let Some(&(f, i)) = crossed.get(*next) {
            if f > until {
                break;
            }
            *next += 1;
            let time = time_at(f);
            if self.past_limit(slot, time) {
                return false;
            }
            let pickup = self.challenge.pickups()[i as usize];
            let bonus = RaceTime::from_secs(pickup.bonus_s, self.tick_hz);
            let racer = &mut self.racers[slot];
            racer.picked[i as usize] = true;
            racer.bonus = racer.bonus.plus(bonus);
            self.add_points(slot, pickup.points, Some(i));
        }
        true
    }

    /// `slot` takes `gate` at `time`. Returns whether it is still racing.
    fn take(&mut self, slot: usize, gate: u32, time: RaceTime) -> bool {
        if self.past_limit(slot, time) {
            return false;
        }
        let g = self.challenge.gates()[gate as usize];
        let bonus = RaceTime::from_secs(g.bonus_s, self.tick_hz);
        let gate_count = self.challenge.gates().len() as u32;
        let laps = self.challenge.laps();
        let order = self.challenge.order();
        let racer = &mut self.racers[slot];
        racer.splits.push(time);
        racer.route.push(gate);
        racer.gates_done += 1;
        racer.bonus = racer.bonus.plus(bonus);
        self.events.push(ChallengeEvent::Gate {
            slot: slot as u16,
            gate,
            lap: racer.laps_done,
            time,
        });
        self.add_points(slot, g.points, None);
        let racer = &mut self.racers[slot];
        let finished = match order {
            GateOrder::Sequential => {
                if gate + 1 < gate_count {
                    racer.from = Some(gate);
                    false
                } else {
                    racer.from = None;
                    racer.laps_done += 1;
                    let lap_time = RaceTime(time.0 - racer.lap_start.0);
                    racer.laps.push(lap_time);
                    racer.lap_start = time;
                    self.events.push(ChallengeEvent::Lap {
                        slot: slot as u16,
                        lap: racer.laps_done,
                        time: lap_time,
                    });
                    racer.laps_done >= laps
                }
            }
            GateOrder::AnyOrder => {
                racer.taken[gate as usize] = true;
                if racer.gates_done < gate_count {
                    false
                } else {
                    racer.laps_done = 1;
                    racer.laps.push(time);
                    self.events.push(ChallengeEvent::Lap {
                        slot: slot as u16,
                        lap: 1,
                        time,
                    });
                    true
                }
            }
        };
        if finished {
            self.finish(slot, time);
        }
        !finished
    }

    fn place_finishers(&mut self) {
        if self.finishing.is_empty() {
            return;
        }
        if self.challenge.scoring() == Scoring::Points {
            // Placed by score when the run ends.
            self.finishing.clear();
            return;
        }
        self.finishing.sort_unstable();
        for i in 0..self.finishing.len() {
            let (time, slot) = self.finishing[i];
            self.finished += 1;
            let place = self.finished;
            self.racers[usize::from(slot)].status = RacerStatus::Finished { place, time };
            self.events
                .push(ChallengeEvent::Finished { slot, place, time });
        }
        self.finishing.clear();
    }

    fn out(&mut self, slot: usize, reason: OutReason, at: RaceTime) {
        self.racers[slot].status = RacerStatus::Out { reason, at };
        self.events.push(ChallengeEvent::Out {
            slot: slot as u16,
            reason,
        });
    }

    /// A game rule put `slot` out (named by `rule`): a wreck, leaving the vehicle, a false
    /// start during the countdown.
    pub fn fail(&mut self, slot: u16, rule: QuestKey) {
        self.out_by_game(slot, OutReason::Rule(rule));
    }

    /// `slot` gave up.
    pub fn retire(&mut self, slot: u16) {
        self.out_by_game(slot, OutReason::Retired);
    }

    fn out_by_game(&mut self, slot: u16, reason: OutReason) {
        let i = usize::from(slot);
        if self.phase == RunPhase::Ended
            || self
                .racers
                .get(i)
                .is_none_or(|r| r.status != RacerStatus::Racing)
        {
            return;
        }
        let at = self.elapsed();
        self.out(i, reason, at);
        self.check_end();
    }

    /// Ends the run now: racers still going are out as unfinished (in a points challenge,
    /// finished with the score they have).
    pub fn end(&mut self) {
        if self.phase == RunPhase::Ended {
            return;
        }
        let at = self.elapsed();
        let points = self.challenge.scoring() == Scoring::Points;
        for i in 0..self.racers.len() {
            if self.racers[i].status == RacerStatus::Racing {
                if points {
                    self.finish(i, at);
                } else {
                    self.out(i, OutReason::Unfinished, at);
                }
            }
        }
        self.finishing.clear();
        self.check_end();
    }

    /// A points challenge's places, once nobody races: by score (higher first), then time,
    /// then slot; each `Finished` event in place order.
    fn place_by_score(&mut self) {
        let mut order: Vec<(std::cmp::Reverse<u32>, RaceTime, u16)> = self
            .racers
            .iter()
            .enumerate()
            .filter_map(|(i, r)| match r.status {
                RacerStatus::Finished { time, .. } => {
                    Some((std::cmp::Reverse(r.score), time, i as u16))
                }
                _ => None,
            })
            .collect();
        order.sort_unstable();
        for (k, (_, time, slot)) in order.into_iter().enumerate() {
            let place = k as u32 + 1;
            self.racers[usize::from(slot)].status = RacerStatus::Finished { place, time };
            self.events
                .push(ChallengeEvent::Finished { slot, place, time });
        }
    }

    fn check_end(&mut self) {
        if self.phase == RunPhase::Ended
            || self.racers.iter().any(|r| r.status == RacerStatus::Racing)
        {
            return;
        }
        self.phase = RunPhase::Ended;
        if self.challenge.scoring() == Scoring::Points {
            self.place_by_score();
        }
        let subject = &self.racers[usize::from(self.subject)];
        let score = subject.score;
        let (won, tier) = match subject.status {
            RacerStatus::Finished { place, time } => {
                let won = match self.challenge.source().win {
                    WinCondition::Finish => true,
                    WinCondition::Place { at_most } => place <= at_most,
                    WinCondition::Time { under_s } => {
                        time < RaceTime::from_secs(under_s, self.tick_hz)
                    }
                    WinCondition::Score { at_least } => score >= at_least,
                };
                (won, self.challenge.tier_for(time, score, self.tick_hz))
            }
            _ => (false, None),
        };
        self.outcome = Some((won, tier));
        self.events.push(ChallengeEvent::Ended { won, tier });
    }

    /// The standings: finishers by place, then racers still going by gates taken and distance
    /// to their next gate, then those out, each tie by slot. In a points challenge finishers are
    /// ranked as their places will be (score, higher first, then time), so a finisher not yet
    /// placed already stands where it will be placed (NARR-19).
    pub fn standings(&self, out: &mut Vec<Standing>) {
        out.clear();
        let points = self.challenge.scoring() == Scoring::Points;
        let mut keyed: Vec<(u8, u64, u64, f64, u16)> = self
            .racers
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let slot = i as u16;
                match r.status {
                    RacerStatus::Finished { time, .. } if points => {
                        (0, u64::from(u32::MAX - r.score), time.0, 0.0, slot)
                    }
                    RacerStatus::Finished { place, .. } => (0, u64::from(place), 0, 0.0, slot),
                    RacerStatus::Racing => {
                        let d = self.target(r).map_or(0.0, |t| t.1);
                        (1, 0, u64::from(u32::MAX - r.gates_done), d, slot)
                    }
                    RacerStatus::Out { .. } => (2, 0, 0, 0.0, slot),
                }
            })
            .collect();
        keyed.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.cmp(&b.1))
                .then(a.2.cmp(&b.2))
                .then(a.3.total_cmp(&b.3))
                .then(a.4.cmp(&b.4))
        });
        out.extend(keyed.into_iter().map(|k| {
            let r = &self.racers[usize::from(k.4)];
            Standing {
                slot: k.4,
                status: r.status,
                lap: r.laps_done,
                gates: r.gates_done,
            }
        }));
    }

    /// Moves the events so far into `out`.
    pub fn drain_events(&mut self, out: &mut Vec<ChallengeEvent>) {
        out.append(&mut self.events);
    }

    /// What the run produced, once it has ended.
    pub fn result(&self) -> Option<ChallengeResult> {
        let (won, tier) = self.outcome?;
        let racers = self
            .racers
            .iter()
            .enumerate()
            .map(|(i, r)| RacerResult {
                slot: i as u16,
                status: match r.status {
                    RacerStatus::Finished { place, time } => ResultStatus::Finished { place, time },
                    RacerStatus::Out { reason, at } => ResultStatus::Out { reason, at },
                    // Not reached: the run ends only when nobody is racing.
                    RacerStatus::Racing => ResultStatus::Out {
                        reason: OutReason::Unfinished,
                        at: self.elapsed(),
                    },
                },
                laps: r.laps.clone(),
                splits: r.splits.clone(),
                gates: r.route.clone(),
                score: r.score,
            })
            .collect();
        Some(ChallengeResult {
            challenge: self.challenge.id(),
            course_hash: self.challenge.course_hash(),
            tick_hz: self.tick_hz,
            subject: self.subject,
            won,
            tier,
            racers,
            scoring: self.challenge.scoring(),
        })
    }
}

/// The gates a sequential racer may take next, having last taken `from` this lap.
fn candidates(challenge: &Challenge, from: Option<u32>) -> &[u32] {
    match from {
        None => &[0],
        Some(g) => challenge.next_gates(g),
    }
}
