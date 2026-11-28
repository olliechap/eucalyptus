//! `check-ship-features` (BUILD-24): the feature graph of a build that ships, from any
//! workspace, refused when it turns on a dev-only or test-only feature of an engine or workspace
//! crate, naming the crate or crate feature that turned each one on.
//!
//! A game lives in its own repository and depends on the engine's crates by git
//! (`docs/games.md`), so the check takes the game workspace's manifest (`--manifest-path`) and
//! runs `cargo tree` there: it reads the game's own lock and resolves features as the game's
//! build does. The rule is `euc_build::check_shipped_features`, which `xtask build --profile
//! <shipping>` applies to this workspace and `xtask package` applies before it packages a game.
//! A game's own xtask or CI can call it directly with its own `cargo` runner, or run this
//! command from an engine checkout.
//!
//! The default target is `all`: every platform's dependencies, so a test-only feature a game
//! turns on for one platform is refused whatever it is packaged for.

use std::path::{Path, PathBuf};
use std::process::Command;

pub const USAGE: &str = "cargo run -p xtask -- check-ship-features [--manifest-path <Cargo.toml>] -p <crate>... [--features <a,b>] [--no-default-features] [--target <triple>|all]";

#[derive(Debug, Default, PartialEq)]
pub struct Args {
    /// The workspace (or member) manifest; `None` is the engine's.
    pub manifest: Option<PathBuf>,
    pub packages: Vec<String>,
    pub features: Vec<String>,
    pub no_default_features: bool,
    pub target: String,
}

impl Args {
    pub fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut out = Self {
            target: "all".into(),
            ..Self::default()
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let (flag, inline) = match arg.split_once('=') {
                Some((flag, value)) if flag.starts_with("--") => {
                    (flag.to_string(), Some(value.to_string()))
                }
                _ => (arg.clone(), None),
            };
            let mut value = |name: &str| {
                inline
                    .clone()
                    .or_else(|| args.next())
                    .ok_or_else(|| format!("{name} needs a value"))
            };
            match flag.as_str() {
                "--manifest-path" => out.manifest = Some(value("--manifest-path")?.into()),
                "-p" | "--package" => out.packages.push(value("-p")?),
                "--features" => out.features.extend(
                    value("--features")?
                        .split(',')
                        .map(str::trim)
                        .filter(|f| !f.is_empty())
                        .map(String::from),
                ),
                "--no-default-features" => out.no_default_features = true,
                "--target" => out.target = value("--target")?,
                other => return Err(format!("check-ship-features: unknown argument {other}")),
            }
        }
        if out.packages.is_empty() {
            return Err("check-ship-features: name the crate that ships with -p".into());
        }
        Ok(out)
    }
}

/// Runs the check; `Ok` carries the line to print.
pub fn check(engine: &Path, args: &Args) -> Result<String, String> {
    let manifest = args
        .manifest
        .clone()
        .unwrap_or_else(|| engine.join("Cargo.toml"));
    // The build's own lock is read and never rewritten when there is one; a fixture or a new
    // game without one resolves as its first build would.
    let locked = manifest
        .parent()
        .is_some_and(|dir| dir.join("Cargo.lock").is_file());
    let what = args.packages.join(", ");
    euc_build::check_shipped_features(
        &euc_build::ShipTree {
            manifest: Some(&manifest),
            packages: &args.packages,
            target: Some(&args.target),
            features: &args.features,
            no_default_features: args.no_default_features,
            locked,
        },
        cargo_tree(engine),
    )?;
    Ok(format!(
        "ship features ok: {what} turns on no dev-only or test-only engine or workspace feature (target {})",
        args.target
    ))
}

/// Runs `cargo` in `dir` with the arguments it is given and returns its standard output, for
/// [`euc_build::check_shipped_features`].
pub fn cargo_tree(dir: &Path) -> impl FnMut(Vec<String>) -> Result<String, String> + '_ {
    move |args| {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let out = Command::new(cargo)
            .args(&args)
            .current_dir(dir)
            .output()
            .map_err(|err| format!("could not run cargo tree: {err}"))?;
        if !out.status.success() {
            return Err(format!(
                "cargo {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        String::from_utf8(out.stdout).map_err(|err| format!("cargo tree: {err}"))
    }
}

/// The check `xtask package` runs before the packer builds or packs `--game`, from the
/// packer's own arguments: its `--engine` workspace (always set by then) and `--features`.
/// `None` when there is nothing to check here: no `--game`, or a server image (`--target`),
/// which `euc_package::server_image` proves from its own build closure (PKG-18).
pub fn package_args(package_args: &[String]) -> Option<Args> {
    let get = |name: &str| {
        let flag = format!("--{name}");
        let mut found = None;
        let mut iter = package_args.iter();
        while let Some(arg) = iter.next() {
            if *arg == flag {
                found = iter.next().cloned();
            } else if let Some(value) = arg.strip_prefix(&format!("{flag}=")) {
                found = Some(value.to_string());
            }
        }
        found
    };
    if get("target").is_some() {
        return None;
    }
    let game = get("game")?;
    let features = get("features")
        .map(|list| {
            list.split(',')
                .map(str::trim)
                .filter(|f| !f.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    Some(Args {
        manifest: get("engine").map(|dir| PathBuf::from(dir).join("Cargo.toml")),
        packages: vec![game],
        features,
        no_default_features: false,
        target: "all".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ship_features/Cargo.toml")
    }

    fn run(package: &str, features: &[&str]) -> Result<String, String> {
        let args = Args {
            manifest: Some(fixture()),
            packages: vec![package.into()],
            features: features.iter().map(|f| f.to_string()).collect(),
            no_default_features: false,
            target: "all".into(),
        };
        check(Path::new(env!("CARGO_MANIFEST_DIR")), &args)
    }

    #[test]
    fn a_game_that_turns_on_a_test_only_feature_is_refused_by_name() {
        let err = run("fixture_game_test_net", &[]).unwrap_err();
        assert!(
            err.contains("fixture_engine/test-net (turned on by fixture_game_test_net)"),
            "{err}"
        );
        // Through the game's own default feature, and a determinism fixture by its own name.
        let err = run("fixture_game_by_default", &[]).unwrap_err();
        assert!(
            err.contains(
                "fixture_engine/determinism-fixture (turned on by fixture_game_by_default/default)"
            ),
            "{err}"
        );
        // A feature the packager is asked for on the command line.
        let err = run("fixture_game_clean", &["fixture_engine/test-crash-gate"]).unwrap_err();
        assert!(err.contains("fixture_engine/test-crash-gate"), "{err}");
    }

    #[test]
    fn a_game_with_no_test_only_feature_passes() {
        let ok = run("fixture_game_clean", &[]).unwrap();
        assert!(
            ok.starts_with("ship features ok: fixture_game_clean"),
            "{ok}"
        );
    }

    #[test]
    fn the_arguments_parse() {
        let args = Args::parse(
            [
                "--manifest-path=/g/Cargo.toml",
                "-p",
                "my_game",
                "--features",
                "a, b",
                "--no-default-features",
            ]
            .map(String::from)
            .to_vec(),
        )
        .unwrap();
        assert_eq!(args.manifest, Some(PathBuf::from("/g/Cargo.toml")));
        assert_eq!(args.packages, ["my_game"]);
        assert_eq!(args.features, ["a", "b"]);
        assert!(args.no_default_features);
        assert_eq!(args.target, "all");
        assert!(Args::parse(vec![]).is_err());
    }

    #[test]
    fn packaging_a_game_checks_its_build_but_a_server_image_proves_its_own() {
        let args = package_args(
            &[
                "--game",
                "my_game",
                "--features=x,my_game/y",
                "--out",
                "o",
                "--engine",
                "/g",
            ]
            .map(String::from),
        )
        .unwrap();
        assert_eq!(args.packages, ["my_game"]);
        assert_eq!(args.features, ["x", "my_game/y"]);
        assert_eq!(args.manifest, Some(PathBuf::from("/g/Cargo.toml")));
        assert!(
            package_args(&["--target", "linux-server", "--game", "g"].map(String::from)).is_none()
        );
        assert!(package_args(&["--out", "o"].map(String::from)).is_none());
    }
}
