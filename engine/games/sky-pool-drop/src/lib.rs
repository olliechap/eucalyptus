//! Sky Pool Drop plugin. It loads and does nothing else yet.
//!
//! The design notes are in `docs/`, all Open. The answers it was made with are in `game.ron`.

#![forbid(unsafe_code)]

/// Plugin entry. `build` registers the name and adds no game state.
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
    fn plugin_loads_and_does_nothing() {
        let mut app = App::new(AppDesc::default()).unwrap();
        app.add_plugin(&SkyPoolDropPlugin).unwrap();
        assert_eq!(app.plugins(), &["sky-pool-drop"]);
        app.step_frames(1, 1.0 / 120.0);
        assert_eq!(app.clock().tick().0, 1);
    }
}
