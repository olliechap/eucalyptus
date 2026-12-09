//! The crates a change reaches, for `ci --affected`: changed paths from git, matched to workspace
//! members, then every member that depends on one of them (build-system spec, item 7).

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use euc_build::{affected_crates, Member};

use crate::layers::{package_name, read, workspace_members};

/// The members that depend on others, from each manifest's dependency sections (normal, dev,
/// build and target-specific).
pub fn members(workspace: &Path) -> Result<Vec<Member>, String> {
    let manifest = read(&workspace.join("Cargo.toml"))?;
    let mut found = Vec::new();
    for dir in workspace_members(&manifest) {
        let text = read(&workspace.join(&dir).join("Cargo.toml"))?;
        if let Some(name) = package_name(&text) {
            found.push((name, format!("engine/{dir}"), text));
        }
    }
    let names: BTreeSet<String> = found.iter().map(|(n, _, _)| n.clone()).collect();
    Ok(found
        .into_iter()
        .map(|(name, dir, text)| Member {
            deps: dependencies(&text)
                .into_iter()
                .filter(|d| names.contains(d) && *d != name)
                .collect(),
            name,
            dir,
        })
        .collect())
}

/// The packages a manifest depends on, in any dependency table (normal, dev, build and
/// target-specific) and any form Cargo reads ([`crate::manifest`]).
fn dependencies(manifest: &str) -> Vec<String> {
    let mut out: Vec<String> = crate::manifest::dependencies(manifest)
        .into_iter()
        .map(|dep| dep.package)
        .collect();
    out.dedup();
    out
}

/// Paths changed since `base`'s merge base with HEAD, committed or not, and files git does not
/// track yet; relative to the repository root.
pub fn changed_paths(repo: &Path, base: &str) -> Result<Vec<String>, String> {
    let git = |args: &[&str]| -> Result<String, String> {
        let out = Command::new("git")
            .args(args)
            .current_dir(repo)
            .output()
            .map_err(|e| format!("git: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let merge_base = git(&["merge-base", "HEAD", base])?;
    let mut paths: BTreeSet<String> = BTreeSet::new();
    for listing in [
        git(&["diff", "--name-only", merge_base.trim()])?,
        git(&["ls-files", "--others", "--exclude-standard"])?,
    ] {
        paths.extend(
            listing
                .lines()
                .filter(|l| !l.is_empty())
                .map(str::to_string),
        );
    }
    Ok(paths.into_iter().collect())
}

/// The crates to test, or `None` for all of them.
pub fn select(workspace: &Path, base: &str) -> Result<Option<BTreeSet<String>>, String> {
    let members = members(workspace)?;
    let changed = changed_paths(&workspace.join(".."), base)?;
    Ok(affected_crates(&members, &changed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_dependency_section_counts() {
        let manifest = r#"
[package]
name = "euc_a"

[dependencies]
euc_b = { workspace = true }
renamed = { package = "euc_c", path = "../c" }

[dev-dependencies]
euc_d = { workspace = true }

[target.'cfg(windows)'.dependencies]
euc_e = "1"

[features]
euc_f = []
"#;
        assert_eq!(dependencies(manifest), ["euc_b", "euc_c", "euc_d", "euc_e"]);
    }

    #[test]
    fn the_workspace_members_have_folders_and_edges() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let members = members(&workspace).unwrap();
        let math = members.iter().find(|m| m.name == "euc_math").unwrap();
        assert_eq!(math.dir, "engine/crates/core/euc_math");
        let xtask = members.iter().find(|m| m.name == "xtask").unwrap();
        assert!(xtask.deps.contains(&"euc_build".to_string()));
        let changed = vec!["engine/crates/build-ops/euc_build/src/ci.rs".to_string()];
        let hit = affected_crates(&members, &changed).unwrap();
        assert!(hit.contains("euc_build") && hit.contains("xtask"));
        // The packer checks its build with euc_build's feature rule (PKG-29), so a change
        // there reaches euc_package and, through dev edges, most of the workspace.
        assert!(hit.contains("euc_package"));
        let changed = vec!["engine/xtask/src/affected.rs".to_string()];
        let hit = affected_crates(&members, &changed).unwrap();
        assert!(hit.contains("xtask"));
        assert!(!hit.contains("euc_math") && !hit.contains("euc_build"));
    }

    #[test]
    fn a_change_to_euc_package_reaches_the_crates_that_use_it() {
        // `euc_engine_mcp` takes `euc_package` with `features = ["tools"]`, the line the old
        // parse read as a rename to `tools` (BUILD-08, B1).
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let members = members(&workspace).unwrap();
        let mcp = members.iter().find(|m| m.name == "euc_engine_mcp").unwrap();
        assert!(mcp.deps.contains(&"euc_package".to_string()));
        let changed = vec!["engine/crates/build-ops/euc_package/src/lib.rs".to_string()];
        let hit = affected_crates(&members, &changed).unwrap();
        assert!(hit.contains("euc_package") && hit.contains("euc_engine_mcp"));
    }
}
