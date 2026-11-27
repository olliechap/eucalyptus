//! The one rule for which cargo features exist only for tests (BUILD-24).
//!
//! A feature is test-only when its name starts with [`TEST_FEATURE_PREFIX`] (`test-hooks`,
//! `test-faults`, `test-net`, `test-crash-gate`, `test-scene`, and any a new engine or game crate
//! declares), or when it is one of [`TEST_ONLY_FIXTURES`], the two ECS determinism fixtures that
//! predate the prefix. The prefix marks a feature where it is declared, so a new crate is covered
//! with no list to keep. `xtask check-test-hooks` (the session hosts' normal builds), the shipping
//! check of `xtask build` and `xtask check-ship-features` (any game's build, and `xtask package`
//! before it builds a game) all read it from here. `euc_package::server_image` keeps the same two
//! definitions word for word, pinned by a test in xtask, until it reads them from here.

/// Every feature whose name starts with this exists only for tests.
pub const TEST_FEATURE_PREFIX: &str = "test-";

/// Test-only features whose names do not start with [`TEST_FEATURE_PREFIX`].
pub const TEST_ONLY_FIXTURES: [&str; 2] = ["determinism-fixture", "cross-build-fixture"];

/// Whether `feature` (a name, or `crate/name`) exists only for tests.
pub fn is_test_only_feature(feature: &str) -> bool {
    let name = feature.rsplit('/').next().unwrap_or(feature);
    name.starts_with(TEST_FEATURE_PREFIX) || TEST_ONLY_FIXTURES.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prefix_and_the_fixtures_are_test_only() {
        for feature in [
            "test-net",
            "test-crash-gate",
            "euc_platform/test-net",
            "determinism-fixture",
            "euc_ecs/cross-build-fixture",
        ] {
            assert!(is_test_only_feature(feature), "{feature}");
        }
        for feature in ["tools", "default", "testing", "contest-mode", "euc_x/tests"] {
            assert!(!is_test_only_feature(feature), "{feature}");
        }
    }
}
