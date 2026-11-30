//! Crate sides: which build each workspace crate may be linked into, read from
//! `[package.metadata.euc]` in its manifest.
//!
//! ```toml
//! [package.metadata.euc]
//! side = "shared"   # shared | server | client | tool | service
//! ships = true      # false for the studio, tooling, verification, services and xtask
//! ```
//!
//! `shared` crates may be linked by a dedicated server, so they and `server` crates must not
//! depend on a `client` (presentation), `tool` or `service` crate (README §7.1 rule 5).
//! `server` crates are never in a client: a `client` or `shared` crate must not depend on one,
//! and a `client` crate must not reach one through `tool` crates (BUILD-28). Dev and build
//! dependencies are not checked: a client's tests may start a server.
//! `service` crates are the online services (ONLN-02): deployed processes with an async
//! runtime, never in a game package. They may depend only on `shared` and `service` crates,
//! must not ship, and no other crate may depend on one, not even through a dev or build
//! dependency, so tokio stays out of every other crate's tests. `check-server` walks the
//! resolved graph for the external packages; this check covers the workspace edges.
//!
//! A `shared` or `server` crate also denies both determinism lints in `[lints.clippy]`
//! (`disallowed_methods` and `disallowed_types`, README rule 7), unless it is named in
//! [`METHODS_ALLOWED`] (methods only) or is a proc-macro crate (BUILD-22).

use std::collections::BTreeMap;
use std::path::Path;

use crate::layers::{package_name, read, workspace_members};
use crate::manifest::DepKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    Shared,
    Server,
    Client,
    Tool,
    Service,
}

impl Side {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "shared" => Some(Side::Shared),
            "server" => Some(Side::Server),
            "client" => Some(Side::Client),
            "tool" => Some(Side::Tool),
            "service" => Some(Side::Service),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Side::Shared => "shared",
            Side::Server => "server",
            Side::Client => "client",
            Side::Tool => "tool",
            Side::Service => "service",
        }
    }

    /// Shared and server crates end up in a dedicated server build.
    pub fn server_safe(self) -> bool {
        matches!(self, Side::Shared | Side::Server)
    }
}

/// One workspace crate's `[package.metadata.euc]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrateSide {
    pub side: Side,
    pub ships: bool,
}

/// Fails a crate with no side, an unknown side or `ships` value, a shared or server crate that
/// depends on a client, tool or service crate, a client or shared crate that depends on a server
/// crate (a client also through tool crates), a service crate that depends on anything but
/// shared and service crates or ships, and any other crate that depends on a service crate.
pub fn check_sides(root: &Path) -> Result<(), String> {
    let manifests = workspace_manifests(root)?;
    let mut errors = side_errors(&manifests);
    errors.extend(lint_errors(&manifests));
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

/// The shared and server crates of the workspace at `root`, by name, with their folders relative
/// to it, proc-macro crates left out: the crates a dedicated server links and runs (VER-41).
pub fn server_safe_crates(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let workspace = read(&root.join("Cargo.toml"))?;
    let mut out = BTreeMap::new();
    for member in workspace_members(&workspace) {
        let text = read(&root.join(&member).join("Cargo.toml"))?;
        let name = package_name(&text).ok_or_else(|| format!("{member} has no package name"))?;
        let side = crate_side(&text).map_err(|err| format!("{name}: {err}"))?;
        if side.side.server_safe() && !proc_macro(&text) {
            out.insert(name, member);
        }
    }
    Ok(out)
}

fn workspace_manifests(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let workspace = read(&root.join("Cargo.toml"))?;
    let mut out = BTreeMap::new();
    for member in workspace_members(&workspace) {
        let text = read(&root.join(&member).join("Cargo.toml"))?;
        let name = package_name(&text).ok_or_else(|| format!("{member} has no package name"))?;
        out.insert(name, text);
    }
    Ok(out)
}

fn side_errors(manifests: &BTreeMap<String, String>) -> Vec<String> {
    let (sides, mut errors) = read_sides(manifests);
    for (name, text) in manifests {
        let Some(from) = sides.get(name) else {
            continue;
        };
        if from.side == Side::Service && from.ships {
            errors.push(format!(
                "{name} is service but ships = true; a service is never in a game package"
            ));
        }
        if from.side != Side::Service {
            for dep in all_deps(text) {
                if sides.get(&dep).is_some_and(|to| to.side == Side::Service) {
                    errors.push(format!(
                        "{name} is {} but depends on {dep}, which is service; only service crates may",
                        from.side.name()
                    ));
                }
            }
        } else {
            for dep in normal_deps(text) {
                let Some(to) = sides.get(&dep) else {
                    continue;
                };
                if !matches!(to.side, Side::Shared | Side::Service) {
                    errors.push(format!(
                        "{name} is service but depends on {dep}, which is {}; a service may depend only on shared and service crates",
                        to.side.name()
                    ));
                }
            }
        }
        if from.side == Side::Client {
            errors.extend(client_server_errors(name, text, manifests, &sides));
        }
        if !from.side.server_safe() {
            continue;
        }
        for dep in normal_deps(text) {
            let Some(to) = sides.get(&dep) else {
                continue;
            };
            if from.side == Side::Shared && to.side == Side::Server {
                errors.push(format!(
                    "{name} is shared but depends on {dep}, which is server; every client links a shared crate, and a server crate is never in a client"
                ));
            }
            if !to.side.server_safe() && to.side != Side::Service {
                errors.push(format!(
                    "{name} is {} but depends on {dep}, which is {}; a server build would link it",
                    from.side.name(),
                    to.side.name()
                ));
            }
        }
    }
    errors
}

/// BUILD-28: a client crate's normal dependency on a server crate, and a path from it to one
/// through tool crates only. A path through a shared or client crate is that crate's own edge,
/// reported once from there; a path through a service crate is already refused.
fn client_server_errors(
    name: &str,
    text: &str,
    manifests: &BTreeMap<String, String>,
    sides: &BTreeMap<String, CrateSide>,
) -> Vec<String> {
    let mut errors = Vec::new();
    for dep in normal_deps(text) {
        match sides.get(&dep).map(|to| to.side) {
            Some(Side::Server) => errors.push(format!(
                "{name} is client but depends on {dep}, which is server; a server crate is never in a client"
            )),
            Some(Side::Tool) => {
                if let Some(path) = server_through_tools(&dep, manifests, sides) {
                    errors.push(format!(
                        "{name} is client but reaches {}, which is server, through tool crates: {name} -> {}; a server crate is never in a client",
                        path.last().map(String::as_str).unwrap_or_default(),
                        path.join(" -> ")
                    ));
                }
            }
            _ => {}
        }
    }
    errors
}

/// The shortest normal-dependency path from the tool crate `start` to a server crate that
/// passes only through tool crates, `start` first and the server crate last.
fn server_through_tools(
    start: &str,
    manifests: &BTreeMap<String, String>,
    sides: &BTreeMap<String, CrateSide>,
) -> Option<Vec<String>> {
    let mut parent: BTreeMap<String, String> = BTreeMap::new();
    let mut queue = std::collections::VecDeque::from([start.to_string()]);
    parent.insert(start.to_string(), String::new());
    while let Some(at) = queue.pop_front() {
        let Some(text) = manifests.get(&at) else {
            continue;
        };
        for dep in normal_deps(text) {
            if parent.contains_key(&dep) {
                continue;
            }
            let side = sides.get(&dep).map(|to| to.side);
            if !matches!(side, Some(Side::Tool | Side::Server)) {
                continue;
            }
            parent.insert(dep.clone(), at.clone());
            if side == Some(Side::Server) {
                let mut path = vec![dep];
                while let Some(up) = parent.get(path.last()?).filter(|up| !up.is_empty()) {
                    path.push(up.clone());
                }
                path.reverse();
                return Some(path);
            }
            queue.push_back(dep);
        }
    }
    None
}

/// The shared crates that own real time, the clocks and randomness the method lint names, so
/// they allow `disallowed_methods`; each still denies `disallowed_types` (BUILD-22).
pub const METHODS_ALLOWED: &[&str] = &[
    "euc_diagnostics",
    "euc_io",
    "euc_kernel",
    "euc_platform",
    "euc_transport",
];

/// A shared or server crate that does not deny both determinism lints, outside the named
/// exceptions. Proc-macro crates run in the compiler, never in a server, and are exempt.
fn lint_errors(manifests: &BTreeMap<String, String>) -> Vec<String> {
    let (sides, _) = read_sides(manifests);
    let mut errors = Vec::new();
    for (name, text) in manifests {
        if !sides.get(name).is_some_and(|side| side.side.server_safe()) || proc_macro(text) {
            continue;
        }
        let side = sides[name].side.name();
        for lint in ["disallowed_methods", "disallowed_types"] {
            if lint == "disallowed_methods" && METHODS_ALLOWED.contains(&name.as_str()) {
                continue;
            }
            let level = clippy_level(text, lint);
            if level.as_deref() != Some("deny") {
                errors.push(format!(
                    "{name} is {side} but its [lints.clippy] {lint} is {}; a crate a server links denies it (README rule 7)",
                    level.as_deref().unwrap_or("not set")
                ));
            }
        }
    }
    errors
}

/// The level `[lints.clippy]` gives `lint`, unquoted.
fn clippy_level(manifest: &str, lint: &str) -> Option<String> {
    let mut in_table = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_table = trimmed == "[lints.clippy]";
            continue;
        }
        if !in_table {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        if key.trim() == lint {
            let value = value.split('#').next().unwrap_or_default().trim();
            return Some(value.trim_matches('"').to_string());
        }
    }
    None
}

/// Whether `[lib]` says `proc-macro = true`.
fn proc_macro(manifest: &str) -> bool {
    let mut in_lib = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_lib = trimmed == "[lib]";
            continue;
        }
        if in_lib
            && let Some((key, value)) = trimmed.split_once('=')
            && key.trim() == "proc-macro"
        {
            return value.split('#').next().unwrap_or_default().trim() == "true";
        }
    }
    false
}

fn read_sides(manifests: &BTreeMap<String, String>) -> (BTreeMap<String, CrateSide>, Vec<String>) {
    let mut sides = BTreeMap::new();
    let mut errors = Vec::new();
    for (name, text) in manifests {
        match crate_side(text) {
            Ok(side) => {
                sides.insert(name.clone(), side);
            }
            Err(err) => errors.push(format!("{name}: {err}")),
        }
    }
    (sides, errors)
}

/// The `[package.metadata.euc]` table of one manifest.
fn crate_side(manifest: &str) -> Result<CrateSide, String> {
    let mut in_table = false;
    let mut side = None;
    let mut ships = None;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_table = trimmed == "[package.metadata.euc]";
            continue;
        }
        if !in_table {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        let value = value.split('#').next().unwrap_or_default().trim();
        match key.trim() {
            "side" => {
                let text = value.trim_matches('"');
                side = Some(Side::parse(text).ok_or_else(|| {
                    format!("side = {value} is not one of shared, server, client, tool, service")
                })?);
            }
            "ships" => {
                ships = Some(match value {
                    "true" => true,
                    "false" => false,
                    _ => return Err(format!("ships = {value} is not true or false")),
                });
            }
            _ => {}
        }
    }
    let side = side.ok_or("no side in [package.metadata.euc]; add side = \"shared\" | \"server\" | \"client\" | \"tool\" | \"service\"")?;
    let ships = ships.ok_or("no ships in [package.metadata.euc]; add ships = true or false")?;
    Ok(CrateSide { side, ships })
}

/// The packages in `[dependencies]` and `[target.*.dependencies]`, optional ones included, in
/// any form Cargo reads ([`crate::manifest`]). Dev and build dependencies never reach a shipped
/// binary, so they are not checked.
fn normal_deps(manifest: &str) -> Vec<String> {
    crate::manifest::dependencies(manifest)
        .into_iter()
        .filter(|dep| dep.kind == DepKind::Normal)
        .map(|dep| dep.package)
        .collect()
}

/// Normal, dev and build dependencies: the edges the service rule checks.
fn all_deps(manifest: &str) -> Vec<String> {
    let mut deps: Vec<String> = crate::manifest::dependencies(manifest)
        .into_iter()
        .map(|dep| dep.package)
        .collect();
    deps.dedup();
    deps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(name: &str, side: Option<&str>, deps: &[&str]) -> (String, String) {
        let mut text = format!("[package]\nname = \"{name}\"\n\n");
        if let Some(side) = side {
            text.push_str(&format!(
                "[package.metadata.euc]\nside = \"{side}\"\nships = true\n\n"
            ));
        }
        text.push_str("[dependencies]\n");
        for dep in deps {
            text.push_str(&format!("{dep} = {{ workspace = true }}\n"));
        }
        text.push_str("\n[dev-dependencies]\neuc_tool = { workspace = true }\n");
        (name.to_string(), text)
    }

    fn check(manifests: &[(String, String)]) -> Vec<String> {
        side_errors(&manifests.iter().cloned().collect())
    }

    #[test]
    fn workspace_crates_all_have_sides() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        check_sides(&root).unwrap();
        let (sides, errors) = read_sides(&workspace_manifests(&root).unwrap());
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(sides["euc_ecs"].side, Side::Shared);
        assert_eq!(sides["euc_rhi"].side, Side::Client);
        assert!(!sides["xtask"].ships);
    }

    /// BUILD-22: a shared or server crate denies both determinism lints, outside the named
    /// exceptions and proc-macro crates.
    #[test]
    fn a_server_crate_must_deny_the_determinism_lints() {
        let lints = |methods: &str, types: &str| {
            format!("\n[lints.clippy]\ndisallowed_methods = \"{methods}\"\ndisallowed_types = \"{types}\"\n")
        };
        let with = |name: &str, side: &str, extra: &str| {
            let (name, text) = manifest(name, Some(side), &[]);
            (name, text + extra)
        };
        let manifests: BTreeMap<String, String> = [
            with("euc_sim", "shared", &lints("deny", "deny")),
            with("euc_srv", "server", &lints("allow", "deny")),
            with("euc_unset", "shared", ""),
            with("euc_kernel", "shared", &lints("allow", "deny")),
            with("euc_platform", "shared", &lints("allow", "allow")),
            with("euc_render", "client", &lints("allow", "allow")),
            with(
                "euc_macros",
                "shared",
                &("\n[lib]\nproc-macro = true\n".to_string() + &lints("allow", "allow")),
            ),
        ]
        .into_iter()
        .collect();
        let errors = lint_errors(&manifests);
        assert_eq!(errors.len(), 4, "{errors:#?}");
        assert!(
            errors[0].contains(
                "euc_platform is shared but its [lints.clippy] disallowed_types is allow"
            ),
            "{errors:#?}"
        );
        assert!(
            errors[1]
                .contains("euc_srv is server but its [lints.clippy] disallowed_methods is allow"),
            "{errors:#?}"
        );
        assert!(
            errors[2].contains(
                "euc_unset is shared but its [lints.clippy] disallowed_methods is not set"
            ),
            "{errors:#?}"
        );
        assert!(
            errors[3]
                .contains("euc_unset is shared but its [lints.clippy] disallowed_types is not set"),
            "{errors:#?}"
        );
    }

    #[test]
    fn a_crate_without_a_side_fails() {
        let errors = check(&[manifest("euc_a", None, &[])]);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("euc_a: no side"), "{errors:?}");
    }

    #[test]
    fn an_unknown_side_fails() {
        let errors = check(&[manifest("euc_a", Some("backend"), &[])]);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("not one of shared"), "{errors:?}");
        let (name, text) = manifest("euc_b", Some("shared"), &[]);
        let text = text.replace("ships = true", "ships = maybe");
        let errors = check(&[(name, text)]);
        assert!(errors[0].contains("not true or false"), "{errors:?}");
    }

    #[test]
    fn shared_to_client_edge_is_rejected() {
        let errors = check(&[
            manifest("euc_sim", Some("shared"), &["euc_render", "serde"]),
            manifest("euc_render", Some("client"), &[]),
            manifest("euc_tool", Some("tool"), &[]),
        ]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("euc_sim is shared but depends on euc_render, which is client"));
        let errors = check(&[
            manifest("euc_srv", Some("server"), &["euc_tool"]),
            manifest("euc_tool", Some("tool"), &[]),
        ]);
        assert_eq!(errors.len(), 1, "{errors:?}");
    }

    #[test]
    fn client_to_shared_edge_is_accepted() {
        let errors = check(&[
            manifest("euc_sim", Some("shared"), &[]),
            manifest("euc_render", Some("client"), &["euc_sim"]),
            manifest("euc_tool", Some("tool"), &["euc_render", "euc_sim"]),
        ]);
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn every_dependency_form_is_checked() {
        // BUILD-21: a dotted key, a table of its own and a rename each reach the check.
        let tool = manifest("euc_tool", Some("tool"), &[]);
        let forms = [
            "[dependencies]\neuc_tool.workspace = true\n",
            "[dependencies.euc_tool]\nworkspace = true\n",
            "[target.'cfg(unix)'.dependencies.euc_tool]\nworkspace = true\n",
            "[dependencies]\nhelper = { package = \"euc_tool\", path = \"../tool\" }\n",
            "[dependencies.helper]\npackage = \"euc_tool\"\npath = \"../tool\"\n",
        ];
        for form in forms {
            let shared = format!(
                "[package]\nname = \"euc_shared\"\n\n[package.metadata.euc]\nside = \"shared\"\nships = true\n\n{form}"
            );
            let errors = check(&[tool.clone(), ("euc_shared".to_string(), shared)]);
            assert_eq!(errors.len(), 1, "{form}: {errors:?}");
            assert!(
                errors[0].contains("euc_shared is shared but depends on euc_tool"),
                "{form}: {errors:?}"
            );
        }
        // The same forms as dev-dependencies stay out of it.
        let shared = "[package]\nname = \"euc_shared\"\n\n[package.metadata.euc]\nside = \"shared\"\nships = true\n\n[dev-dependencies]\neuc_tool.workspace = true\n\n[dev-dependencies.helper]\npackage = \"euc_tool\"\n";
        assert_eq!(
            check(&[tool, ("euc_shared".to_string(), shared.to_string())]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn dev_dependencies_do_not_count() {
        // Every fixture has a dev-dependency on euc_tool.
        let errors = check(&[
            manifest("euc_sim", Some("shared"), &[]),
            manifest("euc_tool", Some("tool"), &[]),
        ]);
        assert!(errors.is_empty(), "{errors:?}");
    }

    fn ships(manifest: (String, String), ships: bool) -> (String, String) {
        (
            manifest.0,
            manifest
                .1
                .replace("ships = true", &format!("ships = {ships}")),
        )
    }

    fn with_dev(manifest: (String, String), dep: &str) -> (String, String) {
        (
            manifest.0,
            format!("{}{dep} = {{ workspace = true }}\n", manifest.1),
        )
    }

    #[test]
    fn side_service_rules() {
        let svc = || ships(manifest("euc_svc", Some("service"), &["euc_sim"]), false);
        let sim = || manifest("euc_sim", Some("shared"), &[]);
        // A service on shared crates, shipping nothing, is fine.
        assert!(check(&[svc(), sim(), manifest("euc_tool", Some("tool"), &[])]).is_empty());
        // A service that ships.
        let errors = check(&[
            manifest("euc_svc", Some("service"), &["euc_sim"]),
            sim(),
            manifest("euc_tool", Some("tool"), &[]),
        ]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("euc_svc is service but ships = true"));
        // A service on a client or tool crate.
        for side in ["client", "tool", "server"] {
            let errors = check(&[
                ships(manifest("euc_svc", Some("service"), &["euc_x"]), false),
                manifest("euc_x", Some(side), &[]),
                manifest("euc_tool", Some("tool"), &[]),
            ]);
            assert_eq!(errors.len(), 1, "{side}: {errors:?}");
            assert!(errors[0].contains(&format!("depends on euc_x, which is {side}")));
        }
        // Every other side depending on a service, through a normal or a dev dependency.
        for side in ["shared", "server", "client", "tool"] {
            let errors = check(&[
                svc(),
                sim(),
                manifest("euc_x", Some(side), &["euc_svc"]),
                manifest("euc_tool", Some("tool"), &[]),
            ]);
            assert_eq!(errors.len(), 1, "{side} normal: {errors:?}");
            assert!(errors[0].contains("which is service; only service crates may"));
            let errors = check(&[
                svc(),
                sim(),
                with_dev(manifest("euc_x", Some(side), &[]), "euc_svc"),
                manifest("euc_tool", Some("tool"), &[]),
            ]);
            assert_eq!(errors.len(), 1, "{side} dev: {errors:?}");
        }
        // A service may depend on another service.
        let errors = check(&[
            svc(),
            sim(),
            ships(manifest("euc_svc2", Some("service"), &["euc_svc"]), false),
            manifest("euc_tool", Some("tool"), &[]),
        ]);
        assert!(errors.is_empty(), "{errors:?}");
    }

    /// BUILD-28: a client crate on disk that depends on a server crate fails the check
    /// `check-deps` runs, naming both; as a dev-dependency it passes.
    #[test]
    fn a_client_crate_depending_on_a_server_crate_fails_check_deps() {
        let root = std::env::temp_dir().join(format!("euc-sides-build28-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let lints =
            "\n[lints.clippy]\ndisallowed_methods = \"deny\"\ndisallowed_types = \"deny\"\n";
        write("Cargo.toml", "[workspace]\nmembers = [\"srv\", \"app\"]\n");
        write(
            "srv/Cargo.toml",
            &format!("[package]\nname = \"euc_srv\"\n\n[package.metadata.euc]\nside = \"server\"\nships = true\n{lints}"),
        );
        let app = |table: &str| {
            format!("[package]\nname = \"euc_app\"\n\n[package.metadata.euc]\nside = \"client\"\nships = true\n\n[{table}]\neuc_srv = {{ path = \"../srv\" }}\n")
        };
        write("app/Cargo.toml", &app("dependencies"));
        let normal = check_sides(&root);
        write("app/Cargo.toml", &app("dev-dependencies"));
        let dev = check_sides(&root);
        let _ = std::fs::remove_dir_all(&root);
        let err = normal.unwrap_err();
        assert_eq!(
            err,
            "euc_app is client but depends on euc_srv, which is server; a server crate is never in a client"
        );
        dev.unwrap();
    }

    #[test]
    fn client_or_shared_to_server_edge_is_rejected() {
        let srv = || manifest("euc_srv", Some("server"), &[]);
        let tool = || manifest("euc_tool", Some("tool"), &[]);
        let errors = check(&[
            manifest("euc_app", Some("client"), &["euc_srv"]),
            srv(),
            tool(),
        ]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("euc_app is client but depends on euc_srv, which is server"));
        let errors = check(&[
            manifest("euc_sim", Some("shared"), &["euc_srv"]),
            srv(),
            tool(),
        ]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("euc_sim is shared but depends on euc_srv, which is server"),
            "{errors:?}"
        );
        // A client reaching a server only through a shared crate is reported once, at the
        // shared crate's edge.
        let errors = check(&[
            manifest("euc_app", Some("client"), &["euc_sim"]),
            manifest("euc_sim", Some("shared"), &["euc_srv"]),
            srv(),
            tool(),
        ]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].starts_with("euc_sim is shared"), "{errors:?}");
        // Server and tool crates may depend on a server crate; a client's dev-dependency may.
        let errors = check(&[
            manifest("euc_srv2", Some("server"), &["euc_srv"]),
            manifest("euc_cook", Some("tool"), &["euc_srv"]),
            with_dev(manifest("euc_app", Some("client"), &[]), "euc_srv"),
            srv(),
            tool(),
        ]);
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn a_client_reaching_a_server_through_tool_crates_is_rejected() {
        let errors = check(&[
            manifest("euc_app", Some("client"), &["euc_cook"]),
            manifest("euc_cook", Some("tool"), &["euc_bake"]),
            manifest("euc_bake", Some("tool"), &["euc_srv"]),
            manifest("euc_srv", Some("server"), &[]),
            manifest("euc_tool", Some("tool"), &[]),
        ]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains(
                "euc_app is client but reaches euc_srv, which is server, through tool crates: euc_app -> euc_cook -> euc_bake -> euc_srv"
            ),
            "{errors:?}"
        );
        // Without the server crate at the end the path is fine.
        let errors = check(&[
            manifest("euc_app", Some("client"), &["euc_cook"]),
            manifest("euc_cook", Some("tool"), &[]),
            manifest("euc_tool", Some("tool"), &[]),
        ]);
        assert!(errors.is_empty(), "{errors:?}");
    }
}
