//! Traffic signals (POP-02): who has green at every loaded junction.
//!
//! One arm has green at a time. It is green for its time, amber long enough for a car that
//! cannot stop to get in, red for a second, and then red until no part of a car is in the
//! junction; then the next arm gets green. So two arms' cars are never in a junction together.

use std::collections::BTreeMap;

use euc_nav::{ConnectorKind, JunctionId, LaneGraph, SignalSlotId, SignalState};

use crate::traffic::{check_tick_hz, TrafficFlow};
use crate::PopulationError;

/// Green for each arm of a junction the game gave no plan.
const DEFAULT_GREEN_S: f32 = 12.0;
/// The greens a plan may ask for.
const GREEN_S: std::ops::RangeInclusive<f32> = 1.0..=120.0;
/// Amber for each m/s of the arm's fastest lane. A car that cannot stop at 3 m/s² is at most
/// v/6 seconds from the line, which at 1.5 times the limit is this.
const AMBER_S_PER_MPS: f32 = 0.25;
const MIN_AMBER_S: f32 = 3.0;
/// Red for every arm after amber, before the junction is looked at.
const ALL_RED_S: f32 = 1.0;

/// One arm's turn. POP-16 lets a phase hold more than one arm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SignalPhase {
    pub arm: u8,
    /// 1 to 120 s.
    pub green_s: f32,
}

/// The arms of a junction in the order they get green.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SignalPlan {
    pub phases: Vec<SignalPhase>,
}

impl SignalPlan {
    fn even(arms: &[Arm]) -> Self {
        let phase = |a: &Arm| SignalPhase {
            arm: a.arm,
            green_s: DEFAULT_GREEN_S,
        };
        Self {
            phases: arms.iter().map(phase).collect(),
        }
    }

    fn validate(&self) -> Result<(), PopulationError> {
        let bad = |m: String| Err(PopulationError::Invalid(m));
        if self.phases.is_empty() {
            return bad("a signal plan has no phases".into());
        }
        for (i, p) in self.phases.iter().enumerate() {
            if !GREEN_S.contains(&p.green_s) {
                return bad(format!("green_s {} is not 1 to 120 s", p.green_s));
            }
            if self.phases[..i].iter().any(|q| q.arm == p.arm) {
                return bad(format!("arm {} has two phases", p.arm));
            }
        }
        Ok(())
    }

    /// Whether the plan gives each of the junction's arms its green, and no other.
    fn fits(&self, arms: &[Arm]) -> bool {
        self.phases.len() == arms.len()
            && arms
                .iter()
                .all(|a| self.phases.iter().any(|p| p.arm == a.arm))
    }
}

/// An arm as it is loaded: its number and how long its amber lasts.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Arm {
    arm: u8,
    amber_ticks: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Green,
    Amber,
    /// Every arm red, for a time and then until the junction is empty.
    Clearing,
}

#[derive(Clone, Debug)]
struct Junction {
    id: JunctionId,
    /// The tick the stage ends; `u64::MAX` where one arm stays green.
    until: u64,
    stage: Stage,
    phase: usize,
    /// The plan that runs, or that starts when the arm that has green is done.
    plan: SignalPlan,
    /// The arm that has green or amber, whatever the plan now says.
    arm: Arm,
    changed: bool,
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
    /// it starts when the arm that has green is done. A plan that leaves out an arm or names one
    /// that is not there gives way to the default, which [`Self::plan`] then shows.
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
        }
        self.plans.insert(junction, plan);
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
                    j.until = tick + j.arm.amber_ticks;
                    lanes.set_signal_state(j.slot(j.arm), SignalState::Amber);
                }
                Stage::Amber => {
                    j.stage = Stage::Clearing;
                    j.until = tick + ticks(ALL_RED_S, hz);
                    lanes.set_signal_state(j.slot(j.arm), SignalState::Red);
                }
                Stage::Clearing => {
                    if flow.occupies(j.id) {
                        continue;
                    }
                    let next = if j.changed { 0 } else { j.phase + 1 };
                    j.start(next, tick, hz);
                    lanes.set_signal_state(j.slot(j.arm), SignalState::Green);
                }
            }
        }
        self.tick += 1;
    }

    /// Matches the junctions to the ones that are loaded. One that stayed keeps its phase and
    /// its time.
    fn match_junctions(&mut self, lanes: &mut LaneGraph) {
        let mut fastest: BTreeMap<SignalSlotId, f32> =
            lanes.signal_slots().map(|slot| (slot, 0.0)).collect();
        for (id, lane) in lanes.lanes() {
            // Every junction connector out of a lane leaves by the lane's own arm.
            let signal = lanes.successors(id).iter().find_map(|c| match c.kind {
                ConnectorKind::Junction { signal, .. } => Some(signal),
                ConnectorKind::Continue => None,
            });
            if let Some(v) = signal.and_then(|s| fastest.get_mut(&s)) {
                *v = v.max(lane.speed_limit_mps());
            }
        }
        let mut old = std::mem::take(&mut self.junctions).into_iter().peekable();
        let mut slots = fastest.into_iter().peekable();
        while let Some((first, _)) = slots.peek() {
            let id = first.junction;
            let mut arms = Vec::new();
            while let Some((slot, v)) = slots.next_if(|(s, _)| s.junction == id) {
                let amber_s = (v * AMBER_S_PER_MPS).max(MIN_AMBER_S);
                arms.push(Arm {
                    arm: slot.arm,
                    amber_ticks: ticks(amber_s, self.tick_hz),
                });
            }
            while old.next_if(|j| j.id < id).is_some() {}
            let stayed = old.next_if(|j| j.id == id).filter(|j| {
                j.arms.len() == arms.len() && j.arms.iter().zip(&arms).all(|(a, b)| a.arm == b.arm)
            });
            let junction = match stayed {
                Some(mut j) => {
                    if let Some(arm) = arms.iter().find(|a| a.arm == j.arm.arm) {
                        j.arm = *arm;
                    }
                    j.arms = arms;
                    j
                }
                None => {
                    let plan = match self.plans.get(&id) {
                        Some(plan) if plan.fits(&arms) => plan.clone(),
                        _ => SignalPlan::even(&arms),
                    };
                    // As if the phase before had just gone red: green comes in this update,
                    // or once cars that were here before the signals have left.
                    let count = plan.phases.len();
                    Junction {
                        id,
                        until: self.tick,
                        stage: Stage::Clearing,
                        phase: (id.0 as usize + count - 1) % count,
                        arm: arms[0],
                        plan,
                        changed: false,
                        arms,
                    }
                }
            };
            // A chunk that came again came with its slots `Off`.
            for arm in &junction.arms {
                let state = match junction.stage {
                    Stage::Green if arm.arm == junction.arm.arm => SignalState::Green,
                    Stage::Amber if arm.arm == junction.arm.arm => SignalState::Amber,
                    _ => SignalState::Red,
                };
                lanes.set_signal_state(junction.slot(*arm), state);
            }
            self.junctions.push(junction);
        }
    }
}

impl Junction {
    fn slot(&self, arm: Arm) -> SignalSlotId {
        SignalSlotId {
            junction: self.id,
            arm: arm.arm,
        }
    }

    /// Gives the phase's arm green from `tick`.
    fn start(&mut self, phase: usize, tick: u64, tick_hz: u32) {
        self.phase = phase % self.plan.phases.len();
        self.changed = false;
        let p = self.plan.phases[self.phase];
        // A plan that runs fits the arms, so its arm is one of them.
        if let Some(arm) = self.arms.iter().find(|a| a.arm == p.arm) {
            self.arm = *arm;
        }
        self.stage = Stage::Green;
        self.until = if self.arms.len() == 1 {
            u64::MAX
        } else {
            tick + ticks(p.green_s, tick_hz)
        };
    }
}

/// Whole ticks that last at least `seconds`.
fn ticks(seconds: f32, tick_hz: u32) -> u64 {
    (seconds * tick_hz as f32).ceil() as u64
}
