//! The game build `euc-package package` makes when it is not given `--binary` (PKG-30): the
//! engine's `client-ship` profile through [`euc_build::BuildProfile::plan`], so a pack built
//! here gets what `xtask build --profile client-ship` gives (line tables for file and line in
//! symbolicated crashes, and PKG-15's remap of the build machine's folders, which the pack's
//! path check would otherwise refuse), not a plain `cargo build --release`.

use euc_build::{BuildHost, BuildProfile, BuildSettings, CargoPlan};

/// The profile a pack's own build uses.
pub const RELEASE_PROFILE: &str = "client-ship";
/// The same for a server that players host themselves (`--hosted-server`, ONLN-35).
pub const SERVER_PROFILE: &str = "server-ship";

/// The Cargo invocation for `bin` of `package`: `profile`'s options for `target` (`None` for
/// the host), with the game's `features` added to the profile's.
pub fn release_build_plan(
    profile: &BuildProfile,
    package: &str,
    bin: &str,
    target: Option<&str>,
    features: &[String],
    settings: &BuildSettings,
    host: &BuildHost,
) -> CargoPlan {
    let mut profile = profile.clone();
    profile.target = target.map(String::from);
    profile.features.extend(features.iter().cloned());
    let mut plan = profile.plan(&[package.to_string()], settings, host);
    plan.args.push("--bin".into());
    plan.args.push(bin.into());
    plan
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use euc_build::BuildPaths;

    use super::*;

    fn host() -> BuildHost {
        BuildHost {
            ci: false,
            cores: 4,
            sccache_installed: false,
            paths: BuildPaths {
                home: Some(PathBuf::from("/home/someone")),
                workspace: Some(PathBuf::from("/home/someone/game")),
                ..BuildPaths::default()
            },
        }
    }

    /// PKG-30: the pack's own build is the shipping profile's, with line tables and the
    /// remap, for the game's package, binary, features and target.
    #[test]
    fn the_pack_build_is_the_shipping_profile_with_line_tables_and_the_remap() {
        let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let profile = BuildProfile::get_or_engine(&engine, RELEASE_PROFILE).unwrap();
        assert!(profile.ships);
        let features = vec!["sound".to_string()];
        let plan = release_build_plan(
            &profile,
            "my_game",
            "my_game",
            Some("x86_64-unknown-linux-gnu"),
            &features,
            &BuildSettings::default(),
            &host(),
        );
        let args = plan.args.join(" ");
        for want in [
            "build --release",
            "profile.release.debug=\"line-tables-only\"",
            "--target x86_64-unknown-linux-gnu",
            "-p my_game",
            "--features sound",
            "--bin my_game",
        ] {
            assert!(args.contains(want), "{want} in {args}");
        }
        assert!(!args.contains("--workspace"));
        let rustflags = plan
            .env
            .iter()
            .find(|(k, _)| k == "CARGO_ENCODED_RUSTFLAGS")
            .map(|(_, v)| v.replace('\x1f', " "))
            .unwrap_or_default();
        assert!(
            rustflags.contains("--remap-path-prefix=/home/someone/game=/build"),
            "{rustflags}"
        );
        // A game workspace with no profiles file of its own builds with the engine's.
        let game = std::env::temp_dir();
        assert_eq!(
            BuildProfile::get_or_engine(&game, RELEASE_PROFILE).unwrap(),
            profile
        );
    }
}
