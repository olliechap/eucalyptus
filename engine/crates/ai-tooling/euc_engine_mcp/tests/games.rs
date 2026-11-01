//! A caller outside the crate, as the studio's New game page, names where a game goes.

use euc_engine_mcp::{create_game, GameTarget};
use euc_knowledge::new_game::{Answers, EngineRef, NewGameError, ENGINE_GIT};

#[test]
fn callers_outside_the_crate_name_a_target() {
    let engine = EngineRef::new(ENGINE_GIT, "0123456789abcdef0123456789abcdef01234567").unwrap();
    let missing = std::env::temp_dir().join(format!("euc_games_target_{}", std::process::id()));
    let target = GameTarget::Repository {
        path: missing.join("lift-shaft"),
        engine,
    };
    // No project there, so nothing is made; the call itself is what this checks.
    let err = create_game(&missing, &Answers::new("Lift Shaft"), "studio", &target).unwrap_err();
    assert!(matches!(err, NewGameError::Io { .. }), "{err}");
    assert!(!missing.exists());
}
