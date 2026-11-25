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
//!   for a normal build on every target (`--target all`), and fails if any test-only feature is
//!   on anywhere in it: a feature named `test-*` (`test-hooks`, `test-faults`, `test-net`,
//!   `test-crash-gate`, `test-scene`; #440 F3, L7, #465 F7, PLAT-02, NETC-44 H10) or `euc_ecs`'s
//!   determinism fixtures (`determinism-fixture`, `cross-build-fixture`), the rule a server
//!   image applies too (PKG-18),
//!   or if `net-soak`'s tree turns `tools` on in the engine crates below it.

use std::path::{Path, PathBuf};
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
        .args([
            "-q", "-e", "no-dev", "--target", "all", "--prefix", "none", "-p", package,
        ])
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

/// Whether `feature` exists only for tests: a name starting with `test-`, or one of the ECS
/// determinism fixtures (VER-01, VER-14). The same rule as `euc_package::server_image::
/// is_test_only_feature`, which refuses them in a server image (PKG-18).
fn is_test_only_feature(feature: &str) -> bool {
    feature.starts_with(TEST_FEATURE_PREFIX) || TEST_ONLY_FIXTURES.contains(&feature)
}

/// The same two definitions as `euc_package::server_image`, word for word; a test pins them
/// (PR #706 review, N1).
const TEST_FEATURE_PREFIX: &str = "test-";
const TEST_ONLY_FIXTURES: [&str; 2] = ["determinism-fixture", "cross-build-fixture"];

/// Test-only features a crate's own `tools` feature turns on, so a tools host has them on
/// purpose: the renderer's shared test scene backs its `render_*` agent surface (REND-08). A
/// server image refuses them with `tools` itself.
const TURNED_ON_BY_TOOLS: [(&str, &str); 1] = [("euc_renderer", "test-scene")];

/// What is wrong with one host package's tree.
fn problems(host: &str, tree: &[(String, Vec<String>)]) -> Vec<String> {
    let mut found = Vec::new();
    for (package, features) in tree {
        let tools = features.iter().any(|f| f == "tools");
        let by_tools =
            |feature: &str| tools && TURNED_ON_BY_TOOLS.contains(&(package.as_str(), feature));
        for feature in features
            .iter()
            .filter(|f| is_test_only_feature(f) && !by_tools(f))
        {
            found.push(format!("{host}: {package} has {feature} in a normal build"));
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
        println!(
            "no test-only feature (test-*, the ECS fixtures) in a session host's build, but for what a crate's own tools turns on; no tools below net-soak"
        );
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

/// The `executable` of the `compiler-artifact` message for binary `bin` in cargo's JSON output.
fn built_exe(json_lines: &str, bin: &str) -> Option<PathBuf> {
    json_lines.lines().find_map(|line| {
        let message: serde_json::Value = serde_json::from_str(line).ok()?;
        (message["reason"] == "compiler-artifact" && message["target"]["name"] == bin)
            .then(|| message["executable"].as_str().map(PathBuf::from))
            .flatten()
    })
}

/// `soak net [net-soak's arguments]`.
pub fn soak(workspace: &Path, args: &[String]) -> Result<i32, String> {
    let release = !cfg!(debug_assertions);
    let udp = args
        .windows(2)
        .any(|w| w[0] == "--transport" && w[1] == "udp");
    let manifest = workspace.join("Cargo.toml");
    // Returns the binary cargo built, from its JSON messages: the one this run starts, never a
    // file a path guess could find from another build (#465 F2).
    let build = |package: &str, bin: &str, identity: Option<&str>| -> Result<PathBuf, String> {
        let mut command = Command::new(cargo());
        command.args(["build", "-q", "--message-format=json-render-diagnostics"]);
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
        let out = command
            .stderr(std::process::Stdio::inherit())
            .output()
            .map_err(|err| format!("could not run cargo: {err}"))?;
        if !out.status.success() {
            return Err(format!("building {bin} failed"));
        }
        built_exe(&String::from_utf8_lossy(&out.stdout), bin)
            .ok_or_else(|| format!("cargo built no {bin} executable"))
    };
    let identity = if udp {
        let identity = build_identity(&workspace.join(".."))?;
        println!("building eucalyptus-session, then net-soak, from {identity}");
        build("euc_engine_mcp", "eucalyptus-session", Some(&identity))?;
        Some(identity)
    } else {
        None
    };
    let exe = build("euc_verify_bots", "net-soak", identity.as_deref())?;
    let mut command = Command::new(&exe);
    command.args(args);
    // net-soak over UDP refuses to be any build but this one (#465 F2).
    if let Some(identity) = &identity {
        command.env("EUC_EXPECT_BUILD", identity);
    }
    let status = command
        .status()
        .map_err(|err| format!("could not run {}: {err}", exe.display()))?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {

    /// The rule is the server image's, character for character (PR #706 review, N1).
    #[test]
    fn the_rule_matches_the_server_images() {
        let source = include_str!("../../crates/build-ops/euc_package/src/server_image.rs");
        for line in [
            format!("pub const TEST_FEATURE_PREFIX: &str = {TEST_FEATURE_PREFIX:?};"),
            format!(
                "pub const TEST_ONLY_FIXTURES: [&str; 2] = [{:?}, {:?}];",
                TEST_ONLY_FIXTURES[0], TEST_ONLY_FIXTURES[1]
            ),
        ] {
            assert!(
                source.contains(&line),
                "server_image.rs no longer has: {line}"
            );
        }
    }

    use super::*;

    #[test]
    fn the_built_binary_is_read_from_cargo() {
        let json = concat!(
            r#"{"reason":"compiler-artifact","target":{"name":"euc_verify_bots"},"executable":null}"#,
            "\n",
            r#"{"reason":"compiler-artifact","target":{"name":"net-soak"},"executable":"/t/release/net-soak"}"#,
            "\n",
            r#"{"reason":"build-finished","success":true}"#,
        );
        assert_eq!(
            built_exe(json, "net-soak"),
            Some(PathBuf::from("/t/release/net-soak"))
        );
        assert_eq!(built_exe(json, "eucalyptus-session"), None);
    }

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
        // #465 F7: the fault switches and the platform's test sockets are refused too.
        let faults = parse_tree(
            "euc_physics v0.1.0 (/p)|tools,test-faults\neuc_platform v0.1.0 (/q)|test-net\neuc_transport v0.1.0 (/t)|test-net\n",
        );
        assert_eq!(
            problems("euc_engine_mcp", &faults),
            [
                "euc_engine_mcp: euc_physics has test-faults in a normal build",
                "euc_engine_mcp: euc_platform has test-net in a normal build",
                "euc_engine_mcp: euc_transport has test-net in a normal build",
            ]
        );
        // NETC-44 H10 (#553 P6): netcode's forced too-old snap is refused on its own.
        let snap = parse_tree("euc_netcode v0.1.0 (/n)|test-net\neuc_gameplay_net v0.1.0 (/g)|\n");
        assert_eq!(
            problems("net-soak", &snap),
            ["net-soak: euc_netcode has test-net in a normal build"]
        );
        // PLAT-02: so is the crash handler's test gate.
        let gate = parse_tree("euc_platform v0.1.0 (/q)|gamepads,test-crash-gate\n");
        assert_eq!(
            problems("euc_verify", &gate),
            ["euc_verify: euc_platform has test-crash-gate in a normal build"]
        );
        // VER-01, VER-14: the determinism step's fixtures never reach a session host. PKG-18:
        // the rule is by name on any crate, as the server image applies it.
        let fixtures = parse_tree(
            "euc_ecs v0.1.0 (/e)|cross-build-fixture,determinism-fixture,tools\neuc_other v0.1.0 (/o)|cross-build-fixture\n",
        );
        assert_eq!(
            problems("euc_engine_mcp", &fixtures),
            [
                "euc_engine_mcp: euc_ecs has cross-build-fixture in a normal build",
                "euc_engine_mcp: euc_ecs has determinism-fixture in a normal build",
                "euc_engine_mcp: euc_other has cross-build-fixture in a normal build",
            ]
        );
        // Any `test-*` feature, including the renderer's test scene and one added later.
        let scene = parse_tree(
            "euc_renderer v0.1.0 (/r)|test-scene
euc_new v0.1.0 (/n)|test-seam
",
        );
        assert_eq!(
            problems("euc_verify", &scene),
            [
                "euc_verify: euc_new has test-seam in a normal build",
                "euc_verify: euc_renderer has test-scene in a normal build",
            ]
        );
        let clean = parse_tree("euc_verify_scenes v0.1.0 (/y)|\neuc_anticheat v0.1.0 (/w)|tools\n");
        assert!(problems("euc_verify_bots", &clean).is_empty());
    }
}
