//! Two-Up plugin. It loads and does nothing else.
//!
//! The game is not written yet. Design: `docs/game-engine/roadmap/phase-1-two-up.md`.

/// Plugin entry. `build` registers the name and adds no game state.
pub struct TwoUpPlugin;

impl euc_kernel::EnginePlugin for TwoUpPlugin {
    fn name(&self) -> &'static str {
        "two-up"
    }

    fn build(&self, _app: &mut euc_kernel::App) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_kernel::{App, AppDesc};

    #[test]
    fn plugin_loads_and_does_nothing() {
        let mut app = App::new(AppDesc::default()).unwrap();
        app.add_plugin(&TwoUpPlugin).unwrap();
        assert_eq!(app.plugins(), &["two-up"]);
        app.step_frames(1, 1.0 / 120.0);
        assert_eq!(app.clock().tick().0, 1);
    }
}
