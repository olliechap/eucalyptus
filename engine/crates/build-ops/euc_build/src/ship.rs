//! The feature rule every build that ships keeps, whoever makes it (BUILD-16, BUILD-24): no
//! dev-only ([`DEV_ONLY_FEATURES`]) or test-only ([`crate::is_test_only_feature`]) feature of an
//! engine or workspace crate anywhere in its resolved feature graph.
//!
//! [`check_shipped_features`] reads two `cargo tree` listings of the build, run by the caller
//! (this crate runs nothing itself): one line per package with the features cargo turns on for
//! it, which finds every such feature however it was turned on, then the inverted feature graph
//! of the crates that have one, whose edges name what turned each on: a crate, a crate's own
//! feature (a game's `default`, say), or the build's `--features`. The plain feature graph
//! alone does not show a feature the root crate's own features turn on.
//!
//! An engine or workspace crate is one listed with a path, or one named `euc_*` from any source,
//! as a game that depends on the engine by git sees it (R7). A registry crate's own `tools` or
//! `test-*` feature is that crate's business.

use std::collections::BTreeMap;
use std::path::Path;

use crate::{is_test_only_feature, DEV_ONLY_FEATURES};

/// The build a shipping check lists: the crates it compiles in one Cargo invocation, so
/// features unify across them as they do in the build, and how.
#[derive(Clone, Copy, Debug, Default)]
pub struct ShipTree<'a> {
    /// The workspace (or member) manifest; `None` runs in the current folder.
    pub manifest: Option<&'a Path>,
    pub packages: &'a [String],
    /// A rustc triple, or `all` for every target's dependencies; `None` is the host.
    pub target: Option<&'a str>,
    pub features: &'a [String],
    pub no_default_features: bool,
    /// `--locked`: the build's own `Cargo.lock` is read, never rewritten.
    pub locked: bool,
}

impl ShipTree<'_> {
    fn args(&self) -> Vec<String> {
        let mut args: Vec<String> = vec!["tree".into(), "-q".into()];
        if self.locked {
            args.push("--locked".into());
        }
        if let Some(manifest) = self.manifest {
            args.push("--manifest-path".into());
            args.push(manifest.display().to_string());
        }
        for package in self.packages {
            args.extend(["-p".to_string(), package.clone()]);
        }
        // A cross build is checked against its own target's dependencies (R6).
        if let Some(target) = self.target {
            args.extend(["--target".to_string(), target.to_string()]);
        }
        if self.no_default_features {
            args.push("--no-default-features".into());
        }
        if !self.features.is_empty() {
            args.extend(["--features".to_string(), self.features.join(",")]);
        }
        args
    }

    /// `cargo tree` arguments for one line per package with its features on.
    pub fn listing_args(&self) -> Vec<String> {
        let mut args = self.args();
        args.extend(["-e", "normal", "--prefix", "none", "-f", "{p}|{f}"].map(String::from));
        args
    }

    /// `cargo tree` arguments for the inverted feature graph of `packages` (`name@version`).
    pub fn enabler_args(&self, packages: &[String]) -> Vec<String> {
        let mut args = self.args();
        args.extend(["-e", "normal,features", "--prefix", "depth", "-f", "{p}"].map(String::from));
        for package in packages {
            args.extend(["-i".to_string(), package.clone()]);
        }
        args
    }
}

/// Whether a shipped build may not turn `feature` on.
fn forbidden(feature: &str) -> bool {
    DEV_ONLY_FEATURES.contains(&feature) || is_test_only_feature(feature)
}

/// Each `(name@version, crate/feature)` in a [`ShipTree::listing_args`] listing that a shipped
/// build may not turn on, for engine and workspace crates only, in the order first seen.
pub fn forbidden_features(listing: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for line in listing.lines() {
        let Some((package, features)) = line.split_once('|') else {
            continue;
        };
        let mut words = package.split_whitespace();
        let (Some(name), Some(version)) = (words.next(), words.next()) else {
            continue;
        };
        if !(has_path(package) || name.starts_with("euc_")) {
            continue;
        }
        let spec = format!("{name}@{}", version.trim_start_matches('v'));
        for feature in features.trim().trim_end_matches("(*)").split(',') {
            let feature = feature.trim();
            let entry = (spec.clone(), format!("{name}/{feature}"));
            if forbidden(feature) && !found.contains(&entry) {
                found.push(entry);
            }
        }
    }
    found
}

/// For each `crate/feature` node of a [`ShipTree::enabler_args`] listing, what turned it on: the
/// nodes one level below it, each a crate, a `crate/feature`, or `--features` for the build's
/// command line.
pub fn enablers(inverted: &str) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in inverted.lines() {
        let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let Ok(depth) = line[..digits].parse::<usize>() else {
            continue;
        };
        let text = line[digits..].trim().trim_end_matches("(*)").trim();
        let command_line = text.ends_with("(command-line)");
        let text = text.trim_end_matches("(command-line)").trim();
        let label = match text.split_once(" feature \"") {
            Some((name, feature)) => format!("{name}/{}", feature.trim_end_matches('"')),
            None => text.split(' ').next().unwrap_or(text).to_string(),
        };
        let mut add = |node: &str, by: String| {
            let list = out.entry(node.to_string()).or_default();
            if !list.contains(&by) {
                list.push(by);
            }
        };
        match depth {
            1 => {
                if command_line {
                    add(&label, "--features".into());
                }
                current = Some(label);
            }
            2 => {
                if let Some(node) = &current {
                    add(node, label);
                }
            }
            0 => current = None,
            _ => {}
        }
    }
    out
}

/// The shipping feature rule for `tree`'s build. `cargo_tree` runs `cargo` with the arguments
/// it is given and returns its standard output. The error names each refused feature and what
/// turned it on.
pub fn check_shipped_features(
    tree: &ShipTree,
    mut cargo_tree: impl FnMut(Vec<String>) -> Result<String, String>,
) -> Result<(), String> {
    let found = forbidden_features(&cargo_tree(tree.listing_args())?);
    if found.is_empty() {
        return Ok(());
    }
    let mut specs: Vec<String> = found.iter().map(|(spec, _)| spec.clone()).collect();
    specs.dedup();
    let by = enablers(&cargo_tree(tree.enabler_args(&specs))?);
    let entries: Vec<String> = found
        .iter()
        .map(|(_, feature)| match by.get(feature) {
            Some(list) if !list.is_empty() => {
                format!("{feature} (turned on by {})", list.join(" and "))
            }
            _ => format!("{feature} (turned on by the build)"),
        })
        .collect();
    Err(format!(
        "a shipped build of {} turns on no dev-only ({}) or test-only ({}*, {}) feature of an engine or workspace crate, but it turns on {}",
        tree.packages.join(", "),
        DEV_ONLY_FEATURES.join(", "),
        crate::TEST_FEATURE_PREFIX,
        crate::TEST_ONLY_FIXTURES.join(", "),
        entries.join("; ")
    ))
}

/// Whether a package line names a path, as a workspace or path crate's does: `name v1.0 (/dir)`.
fn has_path(text: &str) -> bool {
    text.split('(')
        .skip(1)
        .any(|part| part.starts_with('/') || part.get(1..3) == Some(":\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTING: &str = "\
my_game v0.1.0 (/games/my_game)|default
euc_diagnostics v0.1.0 (/engine/crates/core/euc_diagnostics)|default,tools
euc_memory v0.1.0 (/engine/crates/core/euc_memory)|default,leak-sampling
serde v1.0.0|derive,tools
tokio v1.0.0|test-util
euc_platform v0.1.0 (https://github.com/olliechap/eucalyptus?rev=9430e13#9430e134)|test-net
euc_ecs v0.1.0 (/engine/crates/core/euc_ecs)|determinism-fixture (*)
euc_memory v0.1.0 (/engine/crates/core/euc_memory)|default,leak-sampling (*)
";

    const INVERTED: &str = "\
0euc_diagnostics v0.1.0 (/engine/crates/core/euc_diagnostics)
1euc_diagnostics feature \"tools\"
2my_game v0.1.0 (/games/my_game)
3my_game feature \"default\" (command-line)
0euc_memory v0.1.0 (/engine/crates/core/euc_memory)
1euc_memory feature \"leak-sampling\"
2euc_diagnostics feature \"tools\"
3euc_diagnostics v0.1.0 (/engine/crates/core/euc_diagnostics) (*)
0euc_platform v0.1.0 (https://github.com/olliechap/eucalyptus?rev=9430e13#9430e134)
1euc_platform feature \"test-net\" (command-line)
0euc_ecs v0.1.0 (/engine/crates/core/euc_ecs)
1euc_ecs feature \"default\"
2my_game v0.1.0 (/games/my_game) (*)
1euc_ecs feature \"determinism-fixture\"
2my_game feature \"default\" (command-line)
2my_game feature \"cheats\"
";

    #[test]
    fn every_dev_or_test_feature_of_an_engine_crate_is_found() {
        assert_eq!(
            forbidden_features(LISTING),
            [
                (
                    "euc_diagnostics@0.1.0".into(),
                    "euc_diagnostics/tools".into()
                ),
                ("euc_memory@0.1.0".into(), "euc_memory/leak-sampling".into()),
                ("euc_platform@0.1.0".into(), "euc_platform/test-net".into()),
                ("euc_ecs@0.1.0".into(), "euc_ecs/determinism-fixture".into()),
            ] as [(String, String); 4],
            "an engine crate from git counts; a registry crate's own tools or test-util does not"
        );
    }

    #[test]
    fn a_shipped_game_that_keeps_the_graph_interpreter_is_refused() {
        // A game that takes euc_script with its default features keeps the interpreter
        // (SCRIPT-25): a shipped build runs graphs only as compiled code.
        let listing = "\
my_game v0.1.0 (/games/my_game)|default
euc_script v0.1.0 (/engine/crates/gameplay/euc_script)|default,interpreter
";
        assert_eq!(
            forbidden_features(listing),
            [(
                "euc_script@0.1.0".to_string(),
                "euc_script/interpreter".to_string()
            )]
        );
        assert!(
            forbidden_features("euc_script v0.1.0 (/engine/crates/gameplay/euc_script)|\n")
                .is_empty()
        );
    }

    #[test]
    fn a_refused_feature_names_what_turned_it_on() {
        let tree = ShipTree {
            packages: &["my_game".to_string()],
            ..ShipTree::default()
        };
        let mut calls = Vec::new();
        let err = check_shipped_features(&tree, |args| {
            calls.push(args.join(" "));
            Ok(if args.contains(&"-i".to_string()) {
                INVERTED
            } else {
                LISTING
            }
            .to_string())
        })
        .unwrap_err();
        for entry in [
            "euc_diagnostics/tools (turned on by my_game)",
            "euc_memory/leak-sampling (turned on by euc_diagnostics/tools)",
            "euc_platform/test-net (turned on by --features)",
            "euc_ecs/determinism-fixture (turned on by my_game/default and my_game/cheats)",
        ] {
            assert!(err.contains(entry), "{entry}: {err}");
        }
        assert!(
            err.starts_with("a shipped build of my_game turns on no"),
            "{err}"
        );
        assert_eq!(
            calls[1],
            "tree -q -p my_game -e normal,features --prefix depth -f {p} -i euc_diagnostics@0.1.0 -i euc_memory@0.1.0 -i euc_platform@0.1.0 -i euc_ecs@0.1.0"
        );
    }

    #[test]
    fn a_clean_build_runs_one_listing() {
        let tree = ShipTree {
            packages: &["my_game".to_string()],
            ..ShipTree::default()
        };
        let mut calls = 0;
        let clean = "my_game v0.1.0 (/games/my_game)|default\neuc_platform v0.1.0 (/e/p)|default\n";
        assert!(check_shipped_features(&tree, |_| {
            calls += 1;
            Ok(clean.to_string())
        })
        .is_ok());
        assert_eq!(calls, 1);
    }

    #[test]
    fn the_listing_is_the_build_as_one_invocation() {
        let packages = ["a".to_string(), "b".to_string()];
        let features = ["x/y".to_string(), "z".to_string()];
        let tree = ShipTree {
            manifest: Some(Path::new("/g/Cargo.toml")),
            packages: &packages,
            target: Some("all"),
            features: &features,
            no_default_features: true,
            locked: true,
        };
        assert_eq!(
            tree.listing_args().join(" "),
            "tree -q --locked --manifest-path /g/Cargo.toml -p a -p b --target all --no-default-features --features x/y,z -e normal --prefix none -f {p}|{f}"
        );
    }
}
