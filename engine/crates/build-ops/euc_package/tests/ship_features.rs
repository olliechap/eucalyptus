//! `euc-package package` checks the build it makes (PKG-29): a game whose build turns on a
//! test-only feature of an engine crate is refused by name before anything is built, whether
//! the game turns it on or the packer is asked for it with `--features`; a clean game passes
//! the check. The game workspace is written here: an engine-like crate with a `test-net`
//! feature and a game with a binary. No game content.

use std::path::{Path, PathBuf};
use std::process::Command;

use euc_package::sign::SigningKey;
use euc_package::KeyKind;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "euc-package-ship-features-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A game workspace at `<dir>/project/engine` whose game turns on `game_features` of the
/// engine part, and a dev key outside the project.
fn fixture(dir: &Path, game_features: &str) -> (PathBuf, PathBuf) {
    let engine = dir.join("project/engine");
    write(
        &engine.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"engine_part\", \"fixture_game\"]\n",
    );
    write(
        &engine.join("engine_part/Cargo.toml"),
        "[package]\nname = \"fixture_engine\"\nversion = \"0.0.0\"\nedition = \"2021\"\npublish = false\n\n[features]\ntest-net = []\ntest-crash-gate = []\n",
    );
    write(&engine.join("engine_part/src/lib.rs"), "");
    write(
        &engine.join("fixture_game/Cargo.toml"),
        &format!(
            "[package]\nname = \"fixture_game\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n\n[dependencies]\nfixture_engine = {{ path = \"../engine_part\", features = [{game_features}] }}\n"
        ),
    );
    write(&engine.join("fixture_game/src/main.rs"), "fn main() {}\n");
    let key = dir.join("keys/dev.key");
    SigningKey::from_seed(KeyKind::Dev, [7; 32])
        .save(&key, None)
        .unwrap();
    (engine, key)
}

/// Runs `euc-package package` on the fixture game; returns success and both streams.
fn package(dir: &Path, engine: &Path, key: &Path, features: &[&str]) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_euc-package"));
    command
        .args(["package", "--game", "fixture_game", "--engine"])
        .arg(engine)
        .arg("--key")
        .arg(key)
        .arg("--out")
        .arg(dir.join("out"))
        .arg("--no-symbols")
        .env("CARGO_TARGET_DIR", dir.join("target"));
    if !features.is_empty() {
        command.args(["--features", &features.join(",")]);
    }
    let out = command.output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

#[test]
fn a_game_that_turns_on_a_test_only_feature_is_refused_by_name() {
    let dir = temp_dir("refused");
    let (engine, key) = fixture(&dir, "\"test-net\"");
    let (ok, text) = package(&dir, &engine, &key, &[]);
    assert!(!ok, "{text}");
    assert!(
        text.contains("fixture_engine/test-net (turned on by fixture_game)"),
        "{text}"
    );
    // Refused before the build: nothing was compiled.
    assert!(!text.contains("build: cargo build"), "{text}");
    assert!(!dir.join("target").exists(), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_test_only_feature_asked_for_on_the_command_line_is_refused() {
    let dir = temp_dir("command-line");
    let (engine, key) = fixture(&dir, "");
    let (ok, text) = package(&dir, &engine, &key, &["fixture_engine/test-crash-gate"]);
    assert!(!ok, "{text}");
    assert!(
        text.contains("fixture_engine/test-crash-gate (turned on by --features)"),
        "{text}"
    );
    assert!(!dir.join("target").exists(), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_clean_game_passes_the_check_and_is_built() {
    let dir = temp_dir("clean");
    let (engine, key) = fixture(&dir, "");
    let (_, text) = package(&dir, &engine, &key, &[]);
    assert!(
        text.contains("ship features ok: fixture_game turns on no dev-only or test-only"),
        "{text}"
    );
    // Through the shipping profile's plan (PKG-30): line tables, and the game's package.
    assert!(text.contains("build: cargo build --release"), "{text}");
    assert!(
        text.contains("-p fixture_game --bin fixture_game (profile client-ship)"),
        "{text}"
    );
    assert!(text.contains("debug=\"line-tables-only\""), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// ONLN-35: a server that players host is packed from a server crate, and one that links a client crate
/// is refused by name.
#[test]
fn a_hosted_server_is_packed_and_one_with_a_client_crate_is_refused() {
    let dir = temp_dir("hosted");
    let (engine, key) = fixture(&dir, "");
    let run = |more: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_euc-package"))
            .args(["package", "--hosted-server", "--game", "fixture_game"])
            .arg("--engine")
            .arg(&engine)
            .arg("--key")
            .arg(&key)
            .arg("--out")
            .arg(dir.join("out"))
            .arg("--runtime")
            .arg(dir.join("store"))
            .arg("--no-symbols")
            .args(more)
            .env("CARGO_TARGET_DIR", dir.join("target"))
            .output()
            .unwrap();
        let text = [out.stdout, out.stderr].concat();
        (
            out.status.success(),
            String::from_utf8_lossy(&text).into_owned(),
        )
    };
    for package in ["engine_part", "fixture_game"] {
        let manifest = engine.join(package).join("Cargo.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        let text = text.replace("publish = false", "publish = false\nlicense = \"MIT\"");
        write(&manifest, &text);
    }
    write(&dir.join("store/libstore.so"), "the store's library");
    let (ok, said) = run(&[]);
    assert!(ok, "{said}");
    assert!(said.contains("profile server-ship"), "{said}");
    let image = std::fs::read_dir(dir.join("out"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "image"))
        .unwrap();
    assert!(image.join("libstore.so").is_file());
    assert!(image.join("NOTICES.txt").is_file());

    let (ok, said) = run(&["--pso", "nowhere"]);
    assert!(!ok && said.contains("does not take --pso"), "{said}");
    let (ok, said) = run(&["--platform", "macos"]);
    assert!(!ok && said.contains("linux and windows"), "{said}");

    let part = engine.join("engine_part/Cargo.toml");
    let text = std::fs::read_to_string(&part).unwrap();
    write(
        &part,
        &format!("{text}\n[package.metadata.euc]\nside = \"client\"\n"),
    );
    let (ok, said) = run(&[]);
    assert!(!ok && said.contains("fixture_engine (client)"), "{said}");
    std::fs::remove_dir_all(&dir).unwrap();
}
