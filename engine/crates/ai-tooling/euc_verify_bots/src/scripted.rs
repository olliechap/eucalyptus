//! Scripted bots: walk a waypoint script, in order, pressing toward each in turn.

use serde::{Deserialize, Serialize};

use crate::{move_frame, BotObservation, BotSetup, InputFrame, PlaytestBot};

/// One stop on a route.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Waypoint {
    /// World position in metres; the bot steers in X and Z.
    pub at: [f64; 3],
    /// Reached within this many metres (horizontally).
    #[serde(default = "default_radius")]
    pub radius: f64,
    /// Ticks to stand still once reached.
    #[serde(default)]
    pub wait_ticks: u32,
}

fn default_radius() -> f64 {
    0.5
}

/// A route, as `verify/bots/*.ron` holds it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BotScript {
    pub name: String,
    pub waypoints: Vec<Waypoint>,
    /// Start again from the first waypoint after the last.
    #[serde(default)]
    pub looped: bool,
}

impl BotScript {
    pub fn from_ron(text: &str) -> Result<Self, String> {
        ron::from_str(text).map_err(|err| err.to_string())
    }
}

/// Walks a [`BotScript`]: full input toward the next waypoint, nothing once the route is done.
pub struct ScriptedBot {
    script: BotScript,
    next: usize,
    waiting: u32,
    setup: Option<BotSetup>,
}

impl ScriptedBot {
    pub fn new(script: BotScript) -> Self {
        Self {
            script,
            next: 0,
            waiting: 0,
            setup: None,
        }
    }

    /// Waypoints reached so far.
    pub fn reached(&self) -> usize {
        self.next
    }

    /// Whether the route is done (never, when it loops).
    pub fn finished(&self) -> bool {
        !self.script.looped && self.next >= self.script.waypoints.len()
    }
}

impl PlaytestBot for ScriptedBot {
    fn kind(&self) -> &'static str {
        "scripted"
    }

    fn reset(&mut self, _seed: u64, setup: &BotSetup) {
        self.next = 0;
        self.waiting = 0;
        self.setup = Some(setup.clone());
    }

    fn act(&mut self, obs: &BotObservation, tick: u64) -> InputFrame {
        let Some(setup) = &self.setup else {
            return InputFrame::new(tick, 0);
        };
        let count = self.script.waypoints.len();
        if count == 0 || self.finished() {
            return InputFrame::new(tick, setup.axes);
        }
        if self.waiting > 0 {
            self.waiting -= 1;
            return InputFrame::new(tick, setup.axes);
        }
        let point = &self.script.waypoints[self.next % count];
        let (dx, dz) = (point.at[0] - obs.pose.0.x, point.at[2] - obs.pose.0.z);
        let distance = (dx * dx + dz * dz).sqrt();
        if distance <= point.radius {
            self.waiting = point.wait_ticks;
            self.next += 1;
            if self.script.looped && self.next >= count {
                self.next = 0;
            }
            return InputFrame::new(tick, setup.axes);
        }
        move_frame(setup, tick, (dx / distance) as f32, (dz / distance) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_read_from_ron_with_defaults() {
        let script = BotScript::from_ron(
            r#"(name: "lap", waypoints: [(at: (1.0, 0.0, 2.0)), (at: (3.0, 0.0, 2.0), radius: 0.25, wait_ticks: 4)], looped: true)"#,
        )
        .unwrap();
        assert_eq!(script.waypoints[0].radius, 0.5);
        assert_eq!(script.waypoints[1].wait_ticks, 4);
        assert!(script.looped);
        assert!(BotScript::from_ron("(name: 1)").is_err());
    }
}
