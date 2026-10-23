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

/// The package names in every `[...dependencies]` section of a manifest.
fn dependencies(manifest: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_deps = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_deps = line.trim_end_matches(']').ends_with("dependencies");
            continue;
        }
        if !in_deps || line.starts_with('#') || line.is_empty() {
            continue;
        }
        let key = line.split('=').next().unwrap_or_default().trim();
        // `package = "real-name"` renames a dependency.
        let real = line
            .split("package")
            .nth(1)
            .and_then(|rest| rest.split('"').nth(1))
            .unwrap_or(key);
        out.push(real.to_string());
    }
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
        assert!(!hit.contains("euc_math"));
    }
}
