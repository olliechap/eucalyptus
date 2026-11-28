//! PKG-23 (S5 of the #706 review): C code a build script compiles with `cc`, as ring and zstd's
//! is (and libopus and SDL3's through the `cmake` crate, which takes its flags from `cc`, and its
//! compiler too on a Windows host under the plan's Ninja generator), built with a shipping plan's
//! environment, names no build folder, so the pack check
//! passes; without the plan's C flags it names one, and the pack check refuses it. The fixture
//! crate is `tests/fixtures/c_build_script`, built offline against the engine lock's `cc`.

use std::path::{Path, PathBuf};
use std::process::Command;

use euc_build::{BuildHost, BuildPaths, BuildProfile, BuildSettings};
use euc_package::machine_paths::{check_no_machine_paths, MachinePaths};

/// The fixture copied to a fresh `<tmp>/home/ana/game`, standing in for a crate in a person's
/// home; returns the copy.
fn fixture_in_a_home() -> PathBuf {
    let base = std::env::temp_dir().join(format!("euc_pkg_c_build_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let game = base.join("home").join("ana").join("game");
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/c_build_script");
    for file in ["Cargo.toml", "build.rs", "src/main.rs", "src/where.c"] {
        let to = game.join(file);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(from.join(file), &to).unwrap();
    }
    // The engine's lock, which Cargo trims to the fixture's packages: `cc` and its
    // dependencies at the engine's versions, so the build needs no network.
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Cargo.lock"),
        game.join("Cargo.lock"),
    )
    .unwrap();
    game
}

/// Builds the fixture in `game` with `env` added, into `target`, and returns the binary.
fn build(game: &Path, target: &Path, env: &[(String, String)]) -> Vec<u8> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut command = Command::new(cargo);
    command
        .args([
            "build",
            "--release",
            "--offline",
            "--quiet",
            "--manifest-path",
        ])
        .arg(game.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(target)
        .current_dir(game);
    // Only the plan's flags: none this test's own build was run with.
    for key in [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CFLAGS",
        "CXXFLAGS",
        "CC_SHELL_ESCAPED_FLAGS",
        "CARGO_TARGET_DIR",
        "CARGO_BUILD_TARGET",
    ] {
        command.env_remove(key);
    }
    command.envs(env.iter().map(|(k, v)| (k, v)));
    let output = command.output().expect("cargo runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let name = format!("c_build_script_fixture{}", std::env::consts::EXE_SUFFIX);
    std::fs::read(target.join("release").join(name)).unwrap()
}

#[test]
fn c_code_a_build_script_compiles_with_the_shipping_plan_names_no_build_folder() {
    let game = fixture_in_a_home();
    let home = game.parent().unwrap().to_path_buf();
    let target = home.parent().unwrap().parent().unwrap().join("target");
    let host = BuildHost {
        paths: BuildPaths {
            home: Some(home.clone()),
            workspace: Some(game.clone()),
            target_dir: Some(target.clone()),
            ..BuildPaths::default()
        },
        ci: false,
        cores: 4,
        sccache_installed: false,
    };
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let ship = BuildProfile::get(&engine, "client-ship").unwrap();
    let plan = ship.plan(&[], &BuildSettings::default(), &host);
    assert!(
        plan.env.iter().any(|(key, _)| key == "CFLAGS"),
        "{:?}",
        plan.env
    );
    let check = MachinePaths::new([&home, &game]);

    let shipped = build(&game, &target.join("ship"), &plan.env);
    check_no_machine_paths(&shipped, &check).unwrap();

    // The same plan without its C flags: the Rust is remapped, the C is not, and the pack check
    // names the C file.
    let rust_only: Vec<(String, String)> = plan
        .env
        .iter()
        .filter(|(key, _)| !matches!(key.as_str(), "CFLAGS" | "CXXFLAGS" | "CC" | "CXX"))
        .cloned()
        .collect();
    let leaky = build(&game, &target.join("leaky"), &rust_only);
    let err = check_no_machine_paths(&leaky, &check)
        .unwrap_err()
        .to_string();
    assert!(err.contains("where.c"), "{err}");
    let _ = std::fs::remove_dir_all(home.parent().unwrap().parent().unwrap());
}
