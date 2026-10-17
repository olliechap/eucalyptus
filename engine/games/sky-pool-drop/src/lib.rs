//! Sky Pool Drop: climb the tallest crane on Skeleton Row, walk out over the drop in the wind,
//! and jump for the Sky Pool on level forty.
//!
//! The design is in `docs/`. This library is the game's core, headless: the scene as data, the
//! tuning, Troy's moves on top of the engine's character movement, wind, rounds and rules, the
//! crowd, the camera, sound events and the view model the HUD binds to. `client` is the windowed
//! game on top of it.

#![forbid(unsafe_code)]

pub mod bot;
pub mod camera;
pub mod client;
pub mod clips;
pub mod crowd;
pub mod install;
pub mod lattice;
pub mod pie;
pub mod progress;
pub mod round;
pub mod scene;
pub mod score;
pub mod scripts;
pub mod session;
pub mod troy;
pub mod troy_anim;
pub mod tuning;
pub mod wind;

/// Plugin entry. `build` registers the name; the game state lives in a session.
pub struct SkyPoolDropPlugin;

impl mer_kernel::EnginePlugin for SkyPoolDropPlugin {
    fn name(&self) -> &'static str {
        "sky-pool-drop"
    }

    fn build(&self, _app: &mut mer_kernel::App) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use mer_kernel::{App, AppDesc};

    #[test]
    fn plugin_loads() {
        let mut app = App::new(AppDesc::default()).unwrap();
        app.add_plugin(&SkyPoolDropPlugin).unwrap();
        assert_eq!(app.plugins(), &["sky-pool-drop"]);
    }
}
