//! `#[euc_test]` on real tests: options, return values, attributes kept, and the test log.

use std::time::Duration;

// The fixtures need the ECS; crates below it take this crate without them (APIPE-41).
#[cfg(feature = "fixtures")]
use euc_verify_harness::fixtures::{seeded_world, state_hash, SyntheticWorldDesc};
use euc_verify_harness::{euc_test, run_test_logged, TestMeta};

#[cfg(feature = "fixtures")]
#[euc_test(tags = ["fixtures", "ecs"], invariant = "VER-HARNESS-1", deterministic, timeout_ms = 20_000)]
fn a_seeded_world_ticks_to_the_same_hash_twice() -> u64 {
    let mut world = seeded_world(
        11,
        &SyntheticWorldDesc {
            entities: 300,
            ..SyntheticWorldDesc::default()
        },
    );
    world.run_fixed_ticks(30);
    state_hash(&world)
}

#[euc_test]
fn a_plain_test_runs() {
    assert_eq!(1 + 1, 2);
}

#[euc_test(tags = ["result"])]
fn a_test_may_return_a_result() -> Result<(), String> {
    "7".parse::<u32>()
        .map(|_| ())
        .map_err(|err| err.to_string())
}

/// Attributes after `#[euc_test]` stay on the generated test.
#[euc_test(timeout_ms = 1)]
#[should_panic(expected = "\"check\":\"timeout\"")]
fn a_slow_test_fails_its_timeout() {
    std::thread::sleep(Duration::from_millis(30));
}

#[test]
fn the_test_log_gets_one_json_line_per_run() {
    let dir = std::env::temp_dir().join(format!("euc_verify_harness_log_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tests.jsonl");
    // The path is given to the harness, not written to the environment, which other threads of
    // this test binary may be reading.
    let meta = TestMeta {
        name: "harness::logged",
        tags: &["log"],
        invariant: Some("VER-HARNESS-2"),
        deterministic: false,
        timeout_ms: None,
    };
    assert_eq!(run_test_logged(&meta, Some(path.clone()), || 5), 5);
    let text = std::fs::read_to_string(&path).unwrap();
    let line = text
        .lines()
        .find(|line| line.contains("harness::logged"))
        .expect("a line for the test");
    assert!(line.contains("\"invariant\":\"VER-HARNESS-2\""), "{line}");
    assert!(line.contains("\"outcome\":\"pass\""), "{line}");
    let _ = std::fs::remove_dir_all(&dir);
}
