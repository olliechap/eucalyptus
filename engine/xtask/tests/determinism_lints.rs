//! The determinism lints in `engine/clippy.toml` fail a shared crate that reads the wall clock,
//! uses OS randomness or a random hash seed, or uses a default-hasher map (BUILD-04, BUILD-22).

use std::path::Path;
use std::process::Command;

#[test]
fn a_shared_crate_that_reads_the_clock_fails_clippy() {
    let xtask = Path::new(env!("CARGO_MANIFEST_DIR"));
    let fixture = xtask.join("tests/fixtures/clock_read/Cargo.toml");
    let target = xtask.join("../target/xtask-fixtures");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["clippy", "--quiet", "--manifest-path"])
        .arg(&fixture)
        .arg("--target-dir")
        .arg(&target)
        // The fixture must fail on the lint levels in its manifest, not on `-D warnings`.
        .env_remove("RUSTFLAGS")
        .output()
        .expect("run cargo clippy");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "clippy passed the fixture:\n{stderr}"
    );
    assert!(
        stderr.contains("use of a disallowed method `std::time::Instant::now`"),
        "{stderr}"
    );
    assert!(
        stderr.contains("sim code reads time from euc_kernel"),
        "{stderr}"
    );
    assert!(
        stderr.contains("use of a disallowed type `std::collections::HashMap`"),
        "{stderr}"
    );
    // BUILD-22: the wall-clock date, an elapsed read, a random hash seed and OS randomness.
    for denied in [
        "use of a disallowed method `std::time::SystemTime::now`",
        "use of a disallowed method `std::time::Instant::elapsed`",
        "use of a disallowed type `std::collections::hash_map::RandomState`",
        "use of a disallowed method `getrandom::fill`",
    ] {
        assert!(stderr.contains(denied), "{denied}:\n{stderr}");
    }
}
