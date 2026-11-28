//! The scripted racer (NARR-16): a racer that steers straight at its next gate at a set speed,
//! for the `narrative_run_challenge` tool and for tests and games that need an opponent with no
//! physics. It uses only `+ - * /` and `sqrt`, so its path is the same on every machine.

use euc_math::{DVec3, WorldPos};

use super::run::{ChallengeRun, RacerStatus, RunPhase};
use super::{dot, sub, v3, Challenge, GateKind, GateOrder};

/// How far behind gate 0 a racer with no grid slot starts, in metres.
const START_BACK_M: f64 = 5.0;

/// One scripted racer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScriptedRacer {
    /// Metres a second.
    pub speed_mps: f64,
    /// At a branch, which next gate it takes, by its place in the gate's `next` (clamped to the
    /// last).
    pub branch: u32,
}

impl Default for ScriptedRacer {
    fn default() -> Self {
        Self {
            speed_mps: 20.0,
            branch: 0,
        }
    }
}

fn wp(p: [f64; 3]) -> WorldPos {
    WorldPos(DVec3::new(p[0], p[1], p[2]))
}

/// Where a scripted racer starts: its grid slot, or with no grid 5 m behind gate 0 (behind its
/// plane, or outside its cylinder on +X).
pub fn scripted_start(challenge: &Challenge, slot: u16) -> WorldPos {
    if let Some((p, _)) = challenge.grid_pose(slot) {
        return p;
    }
    let gate = challenge.gates()[0];
    let c = gate.centre;
    match gate.kind {
        GateKind::Plane { forward, .. } => wp([
            c[0] - forward[0] * START_BACK_M,
            c[1] - forward[1] * START_BACK_M,
            c[2] - forward[2] * START_BACK_M,
        ]),
        GateKind::Cylinder { radius_m, .. } => wp([c[0] + radius_m + START_BACK_M, c[1], c[2]]),
    }
}

/// Moves each scripted racer one tick: straight at the centre of its next gate (the one at
/// `branch` at a branch; in any order the nearest not taken) at its speed, carrying on through
/// the centre in the same direction with the step left over. Racers stand still during the
/// countdown and once they stop racing. `positions` holds every slot's position and is moved
/// in place; slots past `racers` stay where they are.
pub fn scripted_step(run: &ChallengeRun, racers: &[ScriptedRacer], positions: &mut [WorldPos]) {
    if run.phase() != RunPhase::Running {
        return;
    }
    let challenge = run.challenge();
    let step_scale = 1.0 / f64::from(run.tick_hz());
    let mut next = Vec::new();
    for (slot, (racer, position)) in racers.iter().zip(positions.iter_mut()).enumerate() {
        let slot = slot as u16;
        if run.status(slot) != Some(RacerStatus::Racing) {
            continue;
        }
        let gate = match challenge.order() {
            GateOrder::Sequential => {
                run.next_gates(slot, &mut next);
                let Some(last) = next.len().checked_sub(1) else {
                    continue;
                };
                next[(racer.branch as usize).min(last)]
            }
            GateOrder::AnyOrder => match run.next_gate(slot) {
                Some(g) => g,
                None => continue,
            },
        };
        let target = challenge.gates()[gate as usize].centre;
        let p = v3(*position);
        let d = sub(target, p);
        let dist = dot(d, d).sqrt();
        let step = racer.speed_mps.max(0.0) * step_scale;
        if !dist.is_finite() || dist <= 0.0 || !step.is_finite() {
            continue;
        }
        // Past the centre the racer carries on in the same direction.
        let along = step / dist;
        *position = wp([
            p[0] + d[0] * along,
            p[1] + d[1] * along,
            p[2] + d[2] * along,
        ]);
    }
}
