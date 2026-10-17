//! The workspace's crates and who depends on whom, from `cargo metadata`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::VerifyError;

/// One workspace crate.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrateNode {
    /// Its folder relative to the project root, with `/` separators: `engine/crates/core/mer_ecs`.
    pub dir: String,
    /// Workspace crates it depends on, of any kind (normal, dev and build).
    pub deps: BTreeSet<String>,
}

/// The workspace crate graph.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrateGraph {
    crates: BTreeMap<String, CrateNode>,
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_members: Vec<String>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    id: String,
    manifest_path: String,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    #[serde(default)]
    path: Option<String>,
}

impl CrateGraph {
    /// A graph from `(name, folder, deps)` rows, for tests and fixtures.
    pub fn from_rows(rows: &[(&str, &str, &[&str])]) -> Self {
        let crates = rows
            .iter()
            .map(|(name, dir, deps)| {
                (
                    name.to_string(),
                    CrateNode {
                        dir: dir.trim_end_matches('/').to_string(),
                        deps: deps.iter().map(|dep| dep.to_string()).collect(),
                    },
                )
            })
            .collect();
        Self { crates }
    }

    /// Runs `cargo metadata --no-deps` on `<root>/engine` and reads the workspace graph.
    pub fn load(project_root: &Path) -> Result<Self, VerifyError> {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let output = Command::new(cargo)
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ])
            .arg("--manifest-path")
            .arg(project_root.join("engine/Cargo.toml"))
            .output()
            .map_err(|err| VerifyError::tool("cargo metadata", err))?;
        if !output.status.success() {
            return Err(VerifyError::tool(
                "cargo metadata",
                String::from_utf8_lossy(&output.stderr).trim(),
            ));
        }
        let json = String::from_utf8_lossy(&output.stdout);
        // Metadata paths are absolute; a relative root (`--root ..`) would match none of them.
        Self::from_metadata(&json, &absolute(project_root))
    }

    /// Reads `cargo metadata --format-version 1` output. Only workspace members are kept, and
    /// only edges between them.
    pub fn from_metadata(json: &str, project_root: &Path) -> Result<Self, VerifyError> {
        let metadata: Metadata =
            serde_json::from_str(json).map_err(|err| VerifyError::tool("cargo metadata", err))?;
        let root = normalise(&project_root.to_string_lossy());
        let members: BTreeSet<&str> = metadata
            .workspace_members
            .iter()
            .map(String::as_str)
            .collect();
        let packages: Vec<&Package> = metadata
            .packages
            .iter()
            .filter(|package| members.contains(package.id.as_str()))
            .collect();
        let names: BTreeSet<&str> = packages.iter().map(|p| p.name.as_str()).collect();
        let mut crates = BTreeMap::new();
        for package in packages {
            let manifest = normalise(&package.manifest_path);
            let dir = manifest
                .strip_suffix("/Cargo.toml")
                .unwrap_or(&manifest)
                .to_string();
            let dir = dir
                .strip_prefix(&root)
                .map(|rest| rest.trim_start_matches('/').to_string())
                .unwrap_or(dir);
            let deps = package
                .dependencies
                .iter()
                .filter(|dep| dep.path.is_some() && names.contains(dep.name.as_str()))
                .map(|dep| dep.name.clone())
                .collect();
            crates.insert(package.name.clone(), CrateNode { dir, deps });
        }
        Ok(Self { crates })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.crates.keys().map(String::as_str)
    }

    pub fn get(&self, name: &str) -> Option<&CrateNode> {
        self.crates.get(name)
    }

    pub fn len(&self) -> usize {
        self.crates.len()
    }

    pub fn is_empty(&self) -> bool {
        self.crates.is_empty()
    }

    /// The crate whose folder holds `path` (relative to the project root), the deepest one when
    /// folders nest.
    pub fn crate_of(&self, path: &str) -> Option<&str> {
        let path = normalise(path);
        self.crates
            .iter()
            .filter(|(_, node)| {
                path == node.dir
                    || path
                        .strip_prefix(&node.dir)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
            .max_by_key(|(_, node)| node.dir.len())
            .map(|(name, _)| name.as_str())
    }

    /// Every crate that depends on `krate`, directly or through others. `krate` is not in it.
    pub fn reverse_closure(&self, krate: &str) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut frontier = vec![krate.to_string()];
        while let Some(current) = frontier.pop() {
            for (name, node) in &self.crates {
                if node.deps.contains(&current) && name != krate && found.insert(name.clone()) {
                    frontier.push(name.clone());
                }
            }
        }
        found
    }
}

fn normalise(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_string()
}

/// `path` made absolute against the current folder, with `.` and `..` resolved by name (no
/// symlinks followed, and no `\\?\` prefix on Windows), so it compares with the paths
/// `cargo metadata` prints.
pub fn absolute(path: &Path) -> PathBuf {
    use std::path::Component;
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for part in full.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_root_resolves_by_name() {
        let here = std::env::current_dir().unwrap();
        assert_eq!(absolute(Path::new("..")), here.parent().unwrap());
        assert_eq!(absolute(Path::new("./a/../b")), here.join("b"));
        assert_eq!(absolute(&here), here);
    }

    #[test]
    fn metadata_gives_folders_and_workspace_edges() {
        let json = r#"{
            "workspace_members": ["a 0.1.0 (path+file:///p/engine/a)", "b 0.1.0 (path+file:///p/engine/b)"],
            "packages": [
                {"name": "a", "id": "a 0.1.0 (path+file:///p/engine/a)", "manifest_path": "/p/engine/a/Cargo.toml",
                 "dependencies": [{"name": "serde", "kind": null}]},
                {"name": "b", "id": "b 0.1.0 (path+file:///p/engine/b)", "manifest_path": "/p/engine/b/Cargo.toml",
                 "dependencies": [{"name": "a", "kind": "dev", "path": "/p/engine/a"}]}
            ]
        }"#;
        let graph = CrateGraph::from_metadata(json, Path::new("/p")).unwrap();
        assert_eq!(graph.get("a").unwrap().dir, "engine/a");
        assert_eq!(graph.crate_of("engine/b/src/lib.rs"), Some("b"));
        assert_eq!(graph.crate_of("engine/bb/x.rs"), None);
        assert_eq!(
            graph.reverse_closure("a").into_iter().collect::<Vec<_>>(),
            ["b"]
        );
    }

    #[test]
    fn reverse_closure_is_transitive_and_nested_folders_pick_the_deepest() {
        let graph = CrateGraph::from_rows(&[
            ("core", "engine/core", &[]),
            ("mid", "engine/mid", &["core"]),
            ("top", "engine/top", &["mid"]),
            ("game", "engine/top/game", &[]),
        ]);
        let closure: Vec<String> = graph.reverse_closure("core").into_iter().collect();
        assert_eq!(closure, ["mid", "top"]);
        assert_eq!(graph.crate_of("engine/top/game/src/lib.rs"), Some("game"));
        assert_eq!(graph.crate_of("engine/top/src/lib.rs"), Some("top"));
    }
}
