//! `soak net` and `check-test-hooks` (VER-05, MCP-23).
//!
//! - **`soak net`** runs `net-soak`. Over UDP (`--transport udp`) the server and clients are
//!   `eucalyptus-session` processes beside it, so both binaries are built from one tree (L4):
//!   `eucalyptus-session` first, then `net-soak`, as two cargo invocations into the same target
//!   directory, each with `EUC_BUILD_IDENTITY` set to HEAD (plus `-dirty` for a tree with
//!   uncommitted changes). Two invocations, not one, so `net-soak`'s build resolves its own
//!   features: one build naming both would unify `euc_engine_mcp`'s `tools` features into it. It
//!   is never `--all-targets` or a test build, which would compile the `test-hooks` tap in. Only
//!   `euc_verify_scenes` reads `EUC_BUILD_IDENTITY` (`rerun-if-env-changed`), so a new commit
//!   rebuilds that crate and the crates above it, not the engine below.
//! - **`check-test-hooks`** reads the feature tree of the binaries that host sessions
//!   (`eucalyptus-mcp`, `eucalyptus-session`, `net-soak`, `euc-verify`) as cargo resolves them
//!   for a normal build, and fails if `test-hooks` is on anywhere in it (#440 F3, L7), or if
//!   `net-soak`'s tree turns `tools` on in the engine crates below it.

use std::path::Path;
use std::process::Command;

/// The packages whose binaries host sessions, and the binaries.
const HOSTS: [(&str, &str); 3] = [
    ("euc_engine_mcp", "eucalyptus-mcp, eucalyptus-session"),
    ("euc_verify_bots", "net-soak"),
    ("euc_verify", "euc-verify"),
];

/// Crates `net-soak` must link without their `tools` feature (2b ruling on L4/L8).
const NO_TOOLS_IN_NET_SOAK: [&str; 5] = [
    "euc_transport",
    "euc_replication",
    "euc_physics",
    "euc_ecs",
    "euc_kernel",
];

fn cargo() -> std::ffi::OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

/// `(package, features)` for every package in `package`'s normal feature tree.
fn feature_tree(workspace: &Path, package: &str) -> Result<Vec<(String, Vec<String>)>, String> {
    let out = Command::new(cargo())
        .arg("tree")
        .arg("--manifest-path")
        .arg(workspace.join("Cargo.toml"))
        .args(["-q", "-e", "no-dev", "--prefix", "none", "-p", package])
        .args(["-f", "{p}|{f}"])
        .output()
        .map_err(|err| format!("could not run cargo tree: {err}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo tree -p {package} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(parse_tree(&String::from_utf8_lossy(&out.stdout)))
}

fn parse_tree(text: &str) -> Vec<(String, Vec<String>)> {
    text.lines()
        .filter_map(|line| {
            let (package, features) = line.split_once('|')?;
            let name = package.split_whitespace().next()?.to_string();
            let features = features
                .trim()
                .trim_end_matches("(*)")
                .split(',')
                .map(str::trim)
                .filter(|f| !f.is_empty())
                .map(str::to_string)
                .collect();
            Some((name, features))
        })
        .collect()
}

/// What is wrong with one host package's tree.
fn problems(host: &str, tree: &[(String, Vec<String>)]) -> Vec<String> {
    let mut found = Vec::new();
    for (package, features) in tree {
        if features.iter().any(|f| f == "test-hooks") {
            found.push(format!(
                "{host}: {package} has test-hooks in a normal build"
            ));
        }
        if host == "euc_verify_bots"
            && NO_TOOLS_IN_NET_SOAK.contains(&package.as_str())
            && features.iter().any(|f| f == "tools")
        {
            found.push(format!(
                "{host} (net-soak): {package} has its tools feature on"
            ));
        }
    }
    found.sort();
    found.dedup();
    found
}

/// `check-test-hooks`: prints each host's checked tree and fails on any problem.
pub fn check_test_hooks(workspace: &Path) -> Result<(), String> {
    let mut found = Vec::new();
    for (package, bins) in HOSTS {
        let tree = feature_tree(workspace, package)?;
        if !tree.iter().any(|(p, _)| p == package) {
            return Err(format!("cargo tree -p {package} did not list {package}"));
        }
        println!(
            "{package} ({bins}): {} packages in the normal feature tree",
            tree.len()
        );
        found.extend(problems(package, &tree));
    }
    if found.is_empty() {
        println!("no test-hooks in a session host's build; no tools below net-soak");
        Ok(())
    } else {
        Err(found.join("\n"))
    }
}

/// `HEAD`'s commit, short, plus `-dirty` when the tree has uncommitted changes.
fn build_identity(workspace: &Path) -> Result<String, String> {
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(workspace)
            .args(args)
            .output()
            .map_err(|err| format!("could not run git: {err}"))
    };
    let head = git(&["rev-parse", "--short=12", "HEAD"])?;
    if !head.status.success() {
        return Err("git rev-parse HEAD failed".into());
    }
    let status = git(&["status", "--porcelain", "--untracked-files=no"])?;
    let dirty = !status.stdout.is_empty();
    Ok(format!(
        "{}{}",
        String::from_utf8_lossy(&head.stdout).trim(),
        if dirty { "-dirty" } else { "" }
    ))
}

/// `soak net [net-soak's arguments]`.
pub fn soak(workspace: &Path, args: &[String]) -> Result<i32, String> {
    let release = !cfg!(debug_assertions);
    let profile_dir = if release { "release" } else { "debug" };
    let udp = args
        .windows(2)
        .any(|w| w[0] == "--transport" && w[1] == "udp");
    let manifest = workspace.join("Cargo.toml");
    let build = |package: &str, bin: &str, identity: Option<&str>| -> Result<(), String> {
        let mut command = Command::new(cargo());
        command.args(["build", "-q"]);
        if release {
            command.arg("--release");
        }
        command
            .arg("--manifest-path")
            .arg(&manifest)
            .args(["-p", package, "--bin", bin]);
        if let Some(identity) = identity {
            command.env("EUC_BUILD_IDENTITY", identity);
        }
        let status = command
            .status()
            .map_err(|err| format!("could not run cargo: {err}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("building {bin} failed"))
        }
    };
    let identity = if udp {
        let identity = build_identity(&workspace.join(".."))?;
        println!("building eucalyptus-session, then net-soak, from {identity}");
        build("euc_engine_mcp", "eucalyptus-session", Some(&identity))?;
        Some(identity)
    } else {
        None
    };
    build("euc_verify_bots", "net-soak", identity.as_deref())?;
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| workspace.join("target"), std::path::PathBuf::from);
    let exe = target
        .join(profile_dir)
        .join(format!("net-soak{}", std::env::consts::EXE_SUFFIX));
    let status = Command::new(&exe)
        .args(args)
        .status()
        .map_err(|err| format!("could not run {}: {err}", exe.display()))?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_hook_or_a_tool_below_net_soak_is_found() {
        let tree = parse_tree(
            "euc_verify_bots v0.1.0 (/x)|\neuc_verify_scenes v0.1.0 (/y)|test-hooks\neuc_transport v0.1.0 (/z)|default,tools (*)\neuc_anticheat v0.1.0 (/w)|tools\n",
        );
        assert_eq!(tree[2].1, ["default", "tools"]);
        assert_eq!(
            problems("euc_verify_bots", &tree),
            [
                "euc_verify_bots (net-soak): euc_transport has its tools feature on",
                "euc_verify_bots: euc_verify_scenes has test-hooks in a normal build",
            ]
        );
        // euc_engine_mcp turns transport's tools on, as the MCP server always has.
        assert_eq!(
            problems("euc_engine_mcp", &tree),
            ["euc_engine_mcp: euc_verify_scenes has test-hooks in a normal build"]
        );
        let clean = parse_tree("euc_verify_scenes v0.1.0 (/y)|\neuc_anticheat v0.1.0 (/w)|tools\n");
        assert!(problems("euc_verify_bots", &clean).is_empty());
    }
}
