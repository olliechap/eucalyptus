//! The game's plugin: a walker on a generated map, seen from above, with a follow camera. A
//! greybox to build the game from: the map, the walker and its sprite are made in code, and the
//! design notes in `docs/` are all Open.
//!
//! [`sim`] is the game's simulation on the fixed tick, with no client or GPU type, so it tests
//! on its own. The plugin steps its own [`Sim`] on the kernel's `Tick` phase, which is what
//! Play's Simulate runs; [`view`] is the window, which steps its own `Sim` from its own clock
//! and draws it on the pixel canvas. The two share only [`Sim::step`].

#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};

use euc_kernel::{App, EnginePlugin, FramePhase};
use euc_math::Vec2;

pub mod sim;
pub mod view;

pub use sim::Sim;

/// The seed the game's map is made from.
pub const SEED: u64 = 1;

/// Plugin entry. `build` adds a `Tick` callback that steps the plugin's [`Sim`].
pub struct Template2dTopDownPlugin {
    sim: Arc<Mutex<Sim>>,
}

impl Template2dTopDownPlugin {
    pub fn new() -> Self {
        Self {
            sim: Arc::new(Mutex::new(Sim::new(SEED))),
        }
    }

    /// The sim the plugin steps, for tests and tools to read.
    pub fn sim(&self) -> Arc<Mutex<Sim>> {
        self.sim.clone()
    }
}

impl Default for Template2dTopDownPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for Template2dTopDownPlugin {
    fn name(&self) -> &'static str {
        "template-2d-top-down"
    }

    fn build(&self, app: &mut App) {
        let sim = self.sim.clone();
        // The kernel's app has no input, so in Play's Simulate the walker stands still; a game
        // that reads input on the tick passes its `move` value here.
        app.frame_loop_mut().add_phase_callback(
            FramePhase::Tick,
            0,
            "template-2d-top-down.sim",
            move |cx| {
                let dt = cx.clock.tick_dt() as f32;
                if let Ok(mut sim) = sim.lock() {
                    sim.step(Vec2::ZERO, dt);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_kernel::AppDesc;

    #[test]
    fn the_plugin_steps_the_sim_on_the_tick() {
        let plugin = Template2dTopDownPlugin::new();
        let mut app = App::new(AppDesc::default()).unwrap();
        app.add_plugin(&plugin).unwrap();
        assert_eq!(app.plugins(), &["template-2d-top-down"]);
        let rate = app.clock().tick_rate();
        app.step_frames(10, 1.0 / f64::from(rate));
        let sim = plugin.sim();
        let sim = sim.lock().unwrap();
        assert_eq!(sim.tick, app.clock().tick().0);
        assert!(sim.tick >= 9, "{}", sim.tick);
        assert_eq!(
            sim.walker.pos,
            Sim::new(SEED).walker.pos,
            "no input, no move"
        );
    }
}
