//! Traffic signals (POP-02, POP-16): who has green at every loaded junction.
//!
//! The arms of one phase have green together, by default two that face each other. They are
//! green for their time, amber long enough for a car that cannot stop to get in, red for a
//! second, and then red until no part of a car is in the junction; then the next phase gets
//! green. A signal says who may go. That no two cars meet in a junction is
//! [`TrafficFlow`]'s work, whatever the signals say.
//!
//! A plan may be tied to the clock, for lights along a road that turn green one after the other,
//! and a game may ask for a phase out of its turn (POP-19).

use std::collections::BTreeMap;

use euc_math::{mix64, Vec3};
use euc_nav::{ConnectorKind, JunctionId, LaneGraph, LaneId, LaneKey, SignalSlotId, SignalState};

use crate::traffic::{check_tick_hz, TrafficFlow};
use crate::PopulationError;

/// Green for each phase of a junction the game gave no plan.
const DEFAULT_GREEN_S: f32 = 12.0;
/// The greens a plan may ask for.
const GREEN_S: std::ops::RangeInclusive<f32> = 1.0..=120.0;
/// Amber for each m/s of the phase's fastest lane. A car that cannot stop at 3 m/s² is at most
/// v/6 seconds from the line, which at 1.5 times the limit is this.
const AMBER_S_PER_MPS: f32 = 0.25;
const MIN_AMBER_S: f32 = 3.0;
/// Red for every arm after amber, before the junction is looked at.
const ALL_RED_S: f32 = 1.0;

/// The least of the green a junction starts with when it loads, and of one that is late by the
/// clock.
const FIRST_GREEN_S: f32 = 3.0;
/// The offsets a plan may have, and the greens [`TrafficController::force_phase`] gives.
const OFFSET_S: std::ops::RangeInclusive<f32> = 0.0..=3_600.0;
const FORCED_S: std::ops::RangeInclusive<f32> = 1.0..=600.0;
/// The cosine of 150 degrees: two arms whose cars come in at more than that to each other face
/// each other.
const FACING_COS: f32 = -0.866;
/// An [`ArmSet`] holds the arms below this.
const ARMS: u8 = 64;

/// Arms of a junction, 0 to 63.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArmSet(u64);

impl ArmSet {
    pub const fn none() -> Self {
        Self(0)
    }

    /// This set and the arm. None for an arm over 63.
    pub fn with(self, arm: u8) -> Option<Self> {
        (arm < ARMS).then(|| Self(self.0 | 1 << arm))
    }

    /// None if one of the arms is over 63.
    pub fn of(arms: &[u8]) -> Option<Self> {
        arms.iter()
            .try_fold(Self::none(), |set, arm| set.with(*arm))
    }

    pub fn has(self, arm: u8) -> bool {
        arm < ARMS && self.0 >> arm & 1 == 1
    }

    /// Ascending.
    pub fn iter(self) -> impl Iterator<Item = u8> {
        (0..ARMS).filter(move |arm| self.has(*arm))
    }
}

/// The arms that have green together. They may cross: cars give way to each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SignalPhase {
    pub arms: ArmSet,
    /// 1 to 120 s.
    pub green_s: f32,
}

/// The phases of a junction in the order they get green. With no phases the junction has no
/// lights: its slots are `Off`, and cars from the faster road go first. A plan of one phase
/// stays green.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SignalPlan {
    pub phases: Vec<SignalPhase>,
    /// The first phase gets green when the lights have run for so many seconds, 0 to 3,600, and
    /// again after each cycle: all greens, the ambers and a second of red after each. A phase
    /// that starts late, because the junction was not empty, is shorter and ends on time, but has
    /// 3 s at least. None: the first phase gets green whenever its turn comes.
    pub offset_s: Option<f32>,
}

/// The offset of a junction so far along a road, so that cars at that speed find green after
/// green. The plans must have the same phases, with the road's arms in the first one. For one
/// direction; 0 without a speed.
pub fn wave_offset_s(along_m: f32, speed_mps: f32) -> f32 {
    let offset_s = along_m / speed_mps;
    if speed_mps > 0.0 && offset_s.is_finite() {
        offset_s.clamp(*OFFSET_S.start(), *OFFSET_S.end())
    } else {
        0.0
    }
}

impl SignalPlan {
    /// No lights.
    pub fn none() -> Self {
        Self::default()
    }

    /// Two arms that face each other in one phase, and every other arm in its own.
    fn even(arms: &[Arm]) -> Self {
        let mut plan = Self::none();
        let mut done = ArmSet::none();
        for (i, a) in arms.iter().enumerate() {
            if done.has(a.arm) {
                continue;
            }
            // More arms than a set holds: no lights.
            let Some(mut phase) = ArmSet::none().with(a.arm) else {
                return Self::none();
            };
            let free = arms[i + 1..].iter().filter(|b| !done.has(b.arm));
            let facing = free
                .map(|b| (a.heading.dot(b.heading), b.arm))
                .filter(|(dot, _)| *dot <= FACING_COS)
                .min_by(|x, y| x.0.total_cmp(&y.0));
            if let Some(both) = facing.and_then(|(_, arm)| phase.with(arm)) {
                phase = both;
            }
            done.0 |= phase.0;
            plan.phases.push(SignalPhase {
                arms: phase,
                green_s: DEFAULT_GREEN_S,
            });
        }
        plan
    }

    fn validate(&self) -> Result<(), PopulationError> {
        let bad = |m: String| Err(PopulationError::Invalid(m));
        let mut seen = ArmSet::none();
        for p in &self.phases {
            if !GREEN_S.contains(&p.green_s) {
                return bad(format!("green_s {} is not 1 to 120 s", p.green_s));
            }
            if p.arms == ArmSet::none() {
                return bad("a signal phase has no arms".into());
            }
            if let Some(arm) = p.arms.iter().find(|arm| seen.has(*arm)) {
                return bad(format!("arm {arm} is in two phases"));
            }
            seen.0 |= p.arms.0;
        }
        if let Some(offset_s) = self.offset_s.filter(|s| !OFFSET_S.contains(s)) {
            return bad(format!("offset_s {offset_s} is not 0 to 3,600 s"));
        }
        Ok(())
    }

    /// Whether the plan has no lights, or gives each of the junction's arms its green and no
    /// other.
    fn fits(&self, arms: &[Arm]) -> bool {
        let mine = self.phases.iter().fold(0, |all, p| all | p.arms.0);
        let theirs = arms.iter().try_fold(ArmSet::none(), |s, a| s.with(a.arm));
        self.phases.is_empty() || theirs == Some(ArmSet(mine))
    }
}

/// An arm as it is loaded.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Arm {
    arm: u8,
    /// How long the amber its cars need lasts.
    amber_ticks: u64,
    /// The way its cars come in, on the ground.
    heading: Vec3,
}

/// An arm's fastest lane, and its lane with the lowest key.
#[derive(Clone, Copy, Debug, Default)]
struct Approach {
    fastest_mps: f32,
    lane: Option<(LaneKey, LaneId)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Green,
    Amber,
    /// Every arm red, for a time and then until the junction is empty.
    Clearing,
    /// No lights.
    Off,
}

#[derive(Clone, Debug)]
struct Junction {
    id: JunctionId,
    /// The tick the stage ends; `u64::MAX` where it does not.
    until: u64,
    stage: Stage,
    phase: usize,
    /// The plan that runs, or that starts when the arms that have green are done.
    plan: SignalPlan,
    /// The arms that have green or amber, whatever the plan now says.
    lit: ArmSet,
    /// The plan is new.
    changed: bool,
    /// Nobody has had green yet.
    fresh: bool,
    /// The phase that is next though it is not its turn, and for how many ticks.
    forced: Option<(usize, u64)>,
    /// The green that is on, or was last, was forced.
    out_of_turn: bool,
    arms: Vec<Arm>,
}

/// The signals of every loaded junction.
#[derive(Clone, Debug)]
pub struct TrafficController {
    tick_hz: u32,
    tick: u64,
    /// The graph's revision the junctions were matched to.
    seen: Option<u64>,
    /// The game's plans, for loaded junctions and others.
    plans: BTreeMap<JunctionId, SignalPlan>,
    /// The loaded junctions, ascending.
    junctions: Vec<Junction>,
}

impl TrafficController {
    /// Signals stepped `tick_hz` times a second (1 to 1,000).
    pub fn new(tick_hz: u32) -> Result<Self, PopulationError> {
        check_tick_hz(tick_hz)?;
        Ok(Self {
            tick_hz,
            tick: 0,
            seen: None,
            plans: BTreeMap::new(),
            junctions: Vec::new(),
        })
    }

    /// The junction's plan: the game's, or the one it was given when it loaded.
    pub fn plan(&self, junction: JunctionId) -> Option<&SignalPlan> {
        match self.junctions.binary_search_by_key(&junction, |j| j.id) {
            Ok(at) => Some(&self.junctions[at].plan),
            Err(_) => self.plans.get(&junction),
        }
    }

    /// Gives a junction the game's plan, kept while the junction is not loaded. In a loaded one
    /// it starts when the arms that have green are done, and at once if they had it for good. A
    /// plan that has phases but leaves out an arm, or names one that is not there, gives way to
    /// the default, which [`Self::plan`] then shows.
    pub fn set_plan(
        &mut self,
        junction: JunctionId,
        plan: SignalPlan,
    ) -> Result<(), PopulationError> {
        plan.validate()?;
        if let Ok(at) = self.junctions.binary_search_by_key(&junction, |j| j.id) {
            let j = &mut self.junctions[at];
            j.plan = if plan.fits(&j.arms) {
                plan.clone()
            } else {
                SignalPlan::even(&j.arms)
            };
            j.changed = true;
            j.forced = None;
            if j.until == u64::MAX {
                j.until = self.tick;
            }
        }
        self.plans.insert(junction, plan);
        Ok(())
    }

    /// Gives a phase of a loaded junction green for 1 to 600 s, for a mission or a siren: once
    /// the one that is on has ended through amber and the junction is empty, or from now if it is
    /// this one. Then the plan goes on with the phase after it or, if it has an offset, with the one
    /// that is due by the clock, which may be the same again. A second call takes the place of
    /// the first. Forgotten with a new plan, and when the junction unloads. In a plan of one
    /// phase, which is always green, it does nothing.
    pub fn force_phase(
        &mut self,
        junction: JunctionId,
        phase: usize,
        duration_s: f32,
    ) -> Result<(), PopulationError> {
        let bad = |m: String| Err(PopulationError::Invalid(m));
        if !FORCED_S.contains(&duration_s) {
            return bad(format!("duration_s {duration_s} is not 1 to 600 s"));
        }
        let Ok(at) = self.junctions.binary_search_by_key(&junction, |j| j.id) else {
            return bad(format!("{junction:?} is not a loaded junction"));
        };
        let j = &mut self.junctions[at];
        let count = j.plan.phases.len();
        if phase >= count {
            return bad(format!("{junction:?} has {count} phases, and no {phase}"));
        }
        if count == 1 {
            return Ok(());
        }
        let long = ticks(duration_s, self.tick_hz);
        let is_green = j.stage == Stage::Green;
        if is_green && !j.changed && j.phase == phase {
            j.until = self.tick + long;
            j.out_of_turn = true;
            j.forced = None;
            return Ok(());
        }
        if is_green {
            j.until = self.tick;
        }
        j.forced = Some((phase, long));
        Ok(())
    }

    /// One tick. Writes the slots that changed.
    pub fn update(&mut self, lanes: &mut LaneGraph, flow: &TrafficFlow) {
        if self.seen != Some(lanes.revision()) {
            self.match_junctions(lanes);
            self.seen = Some(lanes.revision());
        }
        let (tick, hz) = (self.tick, self.tick_hz);
        for j in &mut self.junctions {
            if tick < j.until {
                continue;
            }
            match j.stage {
                Stage::Green => {
                    j.stage = Stage::Amber;
                    j.until = tick + j.amber_ticks();
                }
                Stage::Amber => {
                    j.stage = Stage::Clearing;
                    j.until = tick + ticks(ALL_RED_S, hz);
                }
                Stage::Clearing if flow.occupies(j.id) => continue,
                Stage::Clearing => j.start(tick, hz),
                // Red for all until the junction is empty.
                Stage::Off if !j.plan.phases.is_empty() => {
                    j.stage = Stage::Clearing;
                    j.show(lanes, true);
                    continue;
                }
                Stage::Off => {
                    j.until = u64::MAX;
                    j.changed = false;
                    continue;
                }
            }
            j.show(lanes, j.stage == Stage::Off);
        }
        self.tick += 1;
    }

    /// Matches the junctions to the ones that are loaded. One that stayed keeps its phase and
    /// its time.
    fn match_junctions(&mut self, lanes: &mut LaneGraph) {
        // Ascending by the slot.
        let mut approaches: Vec<(SignalSlotId, Approach)> = lanes
            .signal_slots()
            .map(|slot| (slot, Approach::default()))
            .collect();
        for (id, lane) in lanes.lanes() {
            // Every junction connector out of a lane leaves by the lane's own arm.
            let signal = lanes.successors(id).iter().find_map(|c| match c.kind {
                ConnectorKind::Junction { signal, .. } => Some(signal),
                ConnectorKind::Continue => None,
            });
            let Some(signal) = signal else { continue };
            if let Ok(at) = approaches.binary_search_by_key(&signal, |a| a.0) {
                let a = &mut approaches[at].1;
                a.fastest_mps = a.fastest_mps.max(lane.speed_limit_mps());
                let this = (lane.key(), id);
                a.lane = Some(a.lane.map_or(this, |first| first.min(this)));
            }
        }
        // Never more than one for each change of junction among the slots.
        let count = approaches
            .chunk_by(|a, b| a.0.junction == b.0.junction)
            .count();
        let made = Vec::with_capacity(count);
        let mut old = std::mem::replace(&mut self.junctions, made)
            .into_iter()
            .peekable();
        let mut slots = approaches.into_iter().peekable();
        let mut first: Vec<Option<LaneId>> = Vec::new();
        while let Some((slot, _)) = slots.peek() {
            let id = slot.junction;
            let mut arms = Vec::new();
            first.clear();
            while let Some((slot, a)) = slots.next_if(|(s, _)| s.junction == id) {
                let amber_s = (a.fastest_mps * AMBER_S_PER_MPS).max(MIN_AMBER_S);
                first.push(a.lane.map(|(_, lane)| lane));
                arms.push(Arm {
                    arm: slot.arm,
                    amber_ticks: ticks(amber_s, self.tick_hz),
                    heading: Vec3::ZERO,
                });
            }
            while old.next_if(|j| j.id < id).is_some() {}
            let stayed = old.next_if(|j| j.id == id).filter(|j| {
                j.arms.len() == arms.len() && j.arms.iter().zip(&arms).all(|(a, b)| a.arm == b.arm)
            });
            let junction = match stayed {
                Some(mut j) => {
                    for (arm, now) in j.arms.iter_mut().zip(&arms) {
                        arm.amber_ticks = now.amber_ticks;
                    }
                    j
                }
                None => {
                    for (arm, lane) in arms.iter_mut().zip(&first) {
                        if let Some(l) = lane.and_then(|id| lanes.lane(id)) {
                            let d = l.direction_at(l.length_m());
                            arm.heading = Vec3::new(d.x, 0.0, d.z).normalize_or_zero();
                        }
                    }
                    let plan = match self.plans.get(&id) {
                        Some(plan) if plan.fits(&arms) => plan.clone(),
                        _ => SignalPlan::even(&arms),
                    };
                    // As if the phase before had just gone red: green comes in this update,
                    // or once cars that were here before the signals have left.
                    Junction {
                        id,
                        until: self.tick,
                        stage: Stage::Clearing,
                        phase: 0,
                        plan,
                        lit: ArmSet::none(),
                        changed: false,
                        fresh: true,
                        forced: None,
                        out_of_turn: false,
                        arms,
                    }
                }
            };
            // A chunk that came again came with its slots `Off`.
            junction.show(lanes, true);
            self.junctions.push(junction);
        }
    }
}

impl Junction {
    /// Writes the slots of the arms that are lit, or of all.
    fn show(&self, lanes: &mut LaneGraph, all: bool) {
        for a in &self.arms {
            let lit = self.lit.has(a.arm);
            if !(lit || all) {
                continue;
            }
            let state = match self.stage {
                Stage::Off => SignalState::Off,
                Stage::Green if lit => SignalState::Green,
                Stage::Amber if lit => SignalState::Amber,
                _ => SignalState::Red,
            };
            let slot = SignalSlotId {
                junction: self.id,
                arm: a.arm,
            };
            lanes.set_signal_state(slot, state);
        }
    }

    /// The longest amber of the arms that are lit.
    fn amber_ticks(&self) -> u64 {
        self.amber_of(self.lit)
    }

    fn amber_of(&self, lit: ArmSet) -> u64 {
        let lit = self.arms.iter().filter(|a| lit.has(a.arm));
        lit.map(|a| a.amber_ticks).max().unwrap_or(0)
    }

    /// Gives the next phase green from `tick`, or puts the lights out.
    fn start(&mut self, tick: u64, tick_hz: u32) {
        let count = self.plan.phases.len();
        if count == 0 {
            self.stage = Stage::Off;
            self.until = u64::MAX;
            self.lit = ArmSet::none();
            return;
        }
        let was_forced = std::mem::take(&mut self.out_of_turn);
        if let Some((phase, long)) = self.forced.take() {
            (self.fresh, self.changed) = (false, false);
            self.out_of_turn = true;
            self.light(phase, tick + long);
            return;
        }
        if let Some(offset_s) = self.plan.offset_s.filter(|_| count > 1) {
            let is_new = self.fresh || self.changed || was_forced;
            (self.fresh, self.changed) = (false, false);
            let (phase, green) = self.by_the_clock(tick, tick_hz, offset_s, is_new);
            self.light(phase, tick + green);
            return;
        }
        // Junctions that load together start in different phases and at different times.
        let h = mix64(u64::from(self.id.0));
        let fresh = std::mem::take(&mut self.fresh) && !self.changed;
        let phase = if fresh {
            (h % count as u64) as usize
        } else if self.changed {
            0
        } else {
            (self.phase + 1) % count
        };
        self.changed = false;
        let mut green_s = self.plan.phases[phase].green_s;
        if fresh && green_s > FIRST_GREEN_S {
            let share = (h >> 32) as f32 / (1u64 << 32) as f32;
            green_s = FIRST_GREEN_S + (green_s - FIRST_GREEN_S) * share;
        }
        let until = if count == 1 {
            u64::MAX
        } else {
            tick + ticks(green_s, tick_hz)
        };
        self.light(phase, until);
    }

    fn light(&mut self, phase: usize, until: u64) {
        self.phase = phase;
        self.lit = self.plan.phases[phase].arms;
        self.stage = Stage::Green;
        self.until = until;
    }

    /// The phase that gets green now in a plan with an offset, and for how many ticks. `is_new`:
    /// there is no phase before it, and the clock alone says which.
    fn by_the_clock(&self, tick: u64, tick_hz: u32, offset_s: f32, is_new: bool) -> (usize, u64) {
        let green = |phase: usize| ticks(self.plan.phases[phase].green_s, tick_hz) as i64;
        let red = ticks(ALL_RED_S, tick_hz) as i64;
        let long =
            |phase: usize| green(phase) + self.amber_of(self.plan.phases[phase].arms) as i64 + red;
        // Where in the cycle a phase begins.
        let from = |phase: usize| (0..phase).map(long).sum::<i64>();
        let count = self.plan.phases.len();
        let cycle = from(count);
        let offset = (offset_s * tick_hz as f32).round() as i64;
        let now = (tick as i64 - offset).rem_euclid(cycle);
        let least = |phase: usize| green(phase).min(ticks(FIRST_GREEN_S, tick_hz) as i64);
        let mut next = (self.phase + 1) % count;
        if is_new {
            let on = (0..count).rfind(|phase| from(*phase) <= now).unwrap_or(0);
            let left = from(on) + green(on) - now;
            if left >= least(on) {
                return (on, left as u64);
            }
            next = (on + 1) % count;
        }
        // Up to half a cycle late, or else early.
        let mut late = (now - from(next)).rem_euclid(cycle);
        if late * 2 > cycle {
            late -= cycle;
        }
        (next, (green(next) - late).max(least(next)) as u64)
    }
}

/// Whole ticks that last at least `seconds`.
fn ticks(seconds: f32, tick_hz: u32) -> u64 {
    (seconds * tick_hz as f32).ceil() as u64
}
