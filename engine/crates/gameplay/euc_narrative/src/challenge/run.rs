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

use super::{
    dot, lerp, sub, v3, Challenge, ChallengeResult, GateOrder, RacerResult, ResultStatus,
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
    /// The next gate in a sequential course.
    next: u32,
    laps_done: u32,
    /// Gates taken, for a course in any order.
    taken: Vec<bool>,
    gates_done: u32,
    bonus: RaceTime,
    lap_start: RaceTime,
    laps: Vec<RaceTime>,
    splits: Vec<RaceTime>,
    status: RacerStatus,
    /// The tick the racer went beyond the leash.
    leash_since: Option<u64>,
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
    finishing: Vec<(RaceTime, u16)>,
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
            next: 0,
            laps_done: 0,
            taken: if any { vec![false; gates] } else { Vec::new() },
            gates_done: 0,
            bonus: RaceTime::ZERO,
            lap_start: RaceTime::ZERO,
            laps: Vec::new(),
            splits: Vec::new(),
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
            finishing: Vec::new(),
            challenge,
        })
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

    /// The gate `slot` is heading for: the next in order, or in any order the nearest not yet
    /// taken. None once it is done.
    pub fn next_gate(&self, slot: u16) -> Option<u32> {
        let racer = self.racers.get(usize::from(slot))?;
        if racer.status != RacerStatus::Racing {
            return None;
        }
        self.target(racer).map(|(g, _)| g)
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
                let g = racer.next as usize;
                Some((racer.next, dist2(g)))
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
        match self.phase {
            RunPhase::Ended => Ok(()),
            RunPhase::Countdown => {
                for (racer, p) in self.racers.iter_mut().zip(positions) {
                    racer.last = Some(v3(*p));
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
                Ok(())
            }
            RunPhase::Running => {
                self.ticks += 1;
                for (slot, p) in positions.iter().enumerate() {
                    self.step_racer(slot, v3(*p));
                }
                self.place_finishers();
                self.check_end();
                Ok(())
            }
        }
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
        match challenge.order() {
            GateOrder::Sequential => {
                let mut from = 0.0;
                let mut at = a;
                loop {
                    let next = self.racers[slot].next as usize;
                    let Some(f) = gates[next].crossing(at, b) else {
                        break;
                    };
                    let t = from + (1.0 - from) * f;
                    at = lerp(a, b, t);
                    from = t;
                    if !self.take(slot, next as u32, time_at(t)) {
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
                    if !self.take(slot, g, time_at(f)) {
                        break;
                    }
                }
                self.scratch = crossed;
            }
        }
        self.racers[slot].last = Some(b);
        if self.racers[slot].status != RacerStatus::Racing {
            return;
        }
        let now = self.elapsed();
        if let Some(limit) = self.limit {
            let limit = limit.plus(self.racers[slot].bonus);
            if now > limit {
                self.out(slot, OutReason::TimeLimit, limit);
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

    /// `slot` takes `gate` at `time`. Returns whether it is still racing.
    fn take(&mut self, slot: usize, gate: u32, time: RaceTime) -> bool {
        if let Some(limit) = self.limit {
            let limit = limit.plus(self.racers[slot].bonus);
            if time > limit {
                self.out(slot, OutReason::TimeLimit, limit);
                return false;
            }
        }
        let bonus =
            RaceTime::from_secs(self.challenge.gates()[gate as usize].bonus_s, self.tick_hz);
        let gate_count = self.challenge.gates().len() as u32;
        let laps = self.challenge.laps();
        let order = self.challenge.order();
        let racer = &mut self.racers[slot];
        racer.splits.push(time);
        racer.gates_done += 1;
        racer.bonus = racer.bonus.plus(bonus);
        self.events.push(ChallengeEvent::Gate {
            slot: slot as u16,
            gate,
            lap: racer.laps_done,
            time,
        });
        let finished = match order {
            GateOrder::Sequential => {
                racer.next += 1;
                if racer.next < gate_count {
                    false
                } else {
                    racer.next = 0;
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
            // Placed once every racer has moved this tick.
            racer.status = RacerStatus::Finished { place: 0, time };
            self.finishing.push((time, slot as u16));
        }
        !finished
    }

    fn place_finishers(&mut self) {
        if self.finishing.is_empty() {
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

    /// Ends the run now: racers still going are out as unfinished.
    pub fn end(&mut self) {
        if self.phase == RunPhase::Ended {
            return;
        }
        let at = self.elapsed();
        for i in 0..self.racers.len() {
            if self.racers[i].status == RacerStatus::Racing {
                self.out(i, OutReason::Unfinished, at);
            }
        }
        self.check_end();
    }

    fn check_end(&mut self) {
        if self.phase == RunPhase::Ended
            || self.racers.iter().any(|r| r.status == RacerStatus::Racing)
        {
            return;
        }
        self.phase = RunPhase::Ended;
        let (won, tier) = match self.racers[usize::from(self.subject)].status {
            RacerStatus::Finished { place, time } => {
                let won = match self.challenge.source().win {
                    WinCondition::Finish => true,
                    WinCondition::Place { at_most } => place <= at_most,
                    WinCondition::Time { under_s } => {
                        time < RaceTime::from_secs(under_s, self.tick_hz)
                    }
                };
                (won, self.challenge.tier_for(time, self.tick_hz))
            }
            _ => (false, None),
        };
        self.outcome = Some((won, tier));
        self.events.push(ChallengeEvent::Ended { won, tier });
    }

    /// The standings: finishers by place, then racers still going by gates taken and distance
    /// to their next gate, then those out, each tie by slot.
    pub fn standings(&self, out: &mut Vec<Standing>) {
        out.clear();
        let mut keyed: Vec<(u8, u64, u32, f64, u16)> = self
            .racers
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let slot = i as u16;
                match r.status {
                    RacerStatus::Finished { place, .. } => (0, u64::from(place), 0, 0.0, slot),
                    RacerStatus::Racing => {
                        let d = self.target(r).map_or(0.0, |t| t.1);
                        (1, 0, u32::MAX - r.gates_done, d, slot)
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
        })
    }
}
