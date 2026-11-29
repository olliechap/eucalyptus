//! `check-graphs` (SCRIPT-24): a build that ships carries graphs compiled to Rust from their
//! current sources, and refuses missing or stale code rather than falling back to the
//! interpreter.
//!
//! A crate declares the graph sets it ships in its manifest, each `graphs.ron` relative to the
//! crate's folder:
//!
//! ```toml
//! [package.metadata.euc]
//! script_graphs = ["content/scripts/graphs.ron"]
//! ```
//!
//! The check reads those declarations with `cargo metadata` (from the game's workspace with
//! `--manifest-path`, as `check-ship-features` does) and runs `euc-script-graphs check` from
//! `euc_script_bindgen` on them, which needs no game code: it compares each graph's source,
//! module and back end version with the lock the game's graph build wrote. xtask stays light:
//! that tool builds only when a crate declares a set. `xtask build --profile <shipping>` and
//! `xtask package --game` run it before they build; a game's own xtask can run the tool
//! directly.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

pub const USAGE: &str =
    "cargo run -p xtask -- check-graphs [--manifest-path <Cargo.toml>] -p <crate>...";

#[derive(Debug, Default, PartialEq)]
pub struct Args {
    /// The workspace (or member) manifest; `None` is the engine's.
    pub manifest: Option<PathBuf>,
    pub packages: Vec<String>,
}

impl Args {
    pub fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut out = Self::default();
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
                other => return Err(format!("check-graphs: unknown argument {other}")),
            }
        }
        if out.packages.is_empty() {
            return Err(format!(
                "check-graphs: name the crate that ships with -p\n{USAGE}"
            ));
        }
        Ok(out)
    }
}

/// The graph sets the named crates declare, in crate then declaration order. A crate that is
/// not a member of the workspace `metadata` describes is an error when `strict`, and declares
/// none otherwise (a shipping build may name a dependency).
pub fn declared(
    metadata: &Value,
    packages: &[String],
    strict: bool,
) -> Result<Vec<PathBuf>, String> {
    let members = metadata["packages"].as_array().cloned().unwrap_or_default();
    let mut sets = Vec::new();
    for name in packages {
        let Some(package) = members.iter().find(|p| p["name"] == name.as_str()) else {
            if strict {
                return Err(format!(
                    "check-graphs: {name} is not a crate of this workspace"
                ));
            }
            continue;
        };
        let dir = package["manifest_path"]
            .as_str()
            .and_then(|path| Path::new(path).parent())
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let declared = &package["metadata"]["euc"]["script_graphs"];
        let paths: Vec<&str> = match declared {
            Value::Null => Vec::new(),
            Value::String(path) => vec![path.as_str()],
            Value::Array(list) => list
                .iter()
                .map(|v| {
                    v.as_str().ok_or_else(|| {
                        format!("{name}: package.metadata.euc.script_graphs lists a non-string")
                    })
                })
                .collect::<Result<_, _>>()?,
            _ => {
                return Err(format!(
                    "{name}: package.metadata.euc.script_graphs is a path or a list of paths"
                ))
            }
        };
        sets.extend(paths.into_iter().map(|path| dir.join(path)));
    }
    Ok(sets)
}

/// Runs the check; `Ok` carries the line to print.
pub fn check(engine: &Path, args: &Args, strict: bool) -> Result<String, String> {
    let manifest = args
        .manifest
        .clone()
        .unwrap_or_else(|| engine.join("Cargo.toml"));
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = Command::new(&cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--manifest-path",
        ])
        .arg(&manifest)
        .current_dir(engine)
        .output()
        .map_err(|err| format!("could not run cargo metadata: {err}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let metadata: Value = serde_json::from_slice(&out.stdout)
        .map_err(|err| format!("cargo metadata output: {err}"))?;
    let sets = declared(&metadata, &args.packages, strict)?;
    let what = args.packages.join(", ");
    if sets.is_empty() {
        return Ok(format!("graphs ok: {what} declares no script graphs"));
    }
    let out = Command::new(&cargo)
        .args(tool_args(engine))
        .args(&sets)
        .current_dir(engine)
        .output()
        .map_err(|err| format!("could not run euc-script-graphs: {err}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() {
        Ok(format!("{stdout} ({what})"))
    } else {
        Err(
            format!("{}\n{stdout}", String::from_utf8_lossy(&out.stderr).trim())
                .trim()
                .to_string(),
        )
    }
}

/// `cargo run` for the shipping check tool of the engine workspace at `engine`, before the
/// manifests.
pub fn tool_args(engine: &Path) -> Vec<String> {
    vec![
        "run".into(),
        "-q".into(),
        "--manifest-path".into(),
        engine.join("Cargo.toml").display().to_string(),
        "-p".into(),
        "euc_script_bindgen".into(),
        "--bin".into(),
        "euc-script-graphs".into(),
        "--".into(),
        "check".into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn metadata() -> Value {
        json!({ "packages": [
            { "name": "game", "manifest_path": "/w/game/Cargo.toml",
              "metadata": { "euc": { "script_graphs": ["content/graphs.ron", "dlc/graphs.ron"] } } },
            { "name": "one", "manifest_path": "/w/one/Cargo.toml",
              "metadata": { "euc": { "script_graphs": "graphs.ron" } } },
            { "name": "plain", "manifest_path": "/w/plain/Cargo.toml", "metadata": null },
            { "name": "bad", "manifest_path": "/w/bad/Cargo.toml",
              "metadata": { "euc": { "script_graphs": 3 } } },
        ]})
    }

    #[test]
    fn crates_declare_graph_sets_beside_their_manifests() {
        let m = metadata();
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            declared(&m, &names(&["game", "plain", "one"]), true).unwrap(),
            [
                PathBuf::from("/w/game/content/graphs.ron"),
                PathBuf::from("/w/game/dlc/graphs.ron"),
                PathBuf::from("/w/one/graphs.ron"),
            ]
        );
        assert!(declared(&m, &names(&["plain"]), true).unwrap().is_empty());
        assert!(declared(&m, &names(&["bad"]), true).is_err());
        assert!(declared(&m, &names(&["missing"]), true).is_err());
        assert!(declared(&m, &names(&["missing"]), false)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn arguments_parse_and_the_tool_runs_from_the_engine() {
        let args = Args::parse(
            ["--manifest-path=/g/Cargo.toml", "-p", "game"]
                .map(String::from)
                .to_vec(),
        )
        .unwrap();
        assert_eq!(args.manifest, Some(PathBuf::from("/g/Cargo.toml")));
        assert_eq!(args.packages, ["game"]);
        assert!(Args::parse(vec![]).is_err());
        assert!(Args::parse(vec!["--fast".into()]).is_err());
        let tool = tool_args(Path::new("/e"));
        assert_eq!(
            tool[4..8],
            ["-p", "euc_script_bindgen", "--bin", "euc-script-graphs"]
        );
        assert_eq!(tool.last().unwrap(), "check");
    }

    #[test]
    fn the_engine_crates_that_ship_declare_no_graphs() {
        // No cargo run of the tool: only a crate that declares a set runs it.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let args = Args {
            manifest: None,
            packages: vec!["euc_script".into()],
        };
        let line = check(&root, &args, true).unwrap();
        assert_eq!(line, "graphs ok: euc_script declares no script graphs");
    }
}
