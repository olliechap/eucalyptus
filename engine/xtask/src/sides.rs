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
//! `service` crates are the online services (ONLN-02): deployed processes with an async
//! runtime, never in a game package. They may depend only on `shared` and `service` crates,
//! must not ship, and no other crate may depend on one, not even through a dev or build
//! dependency, so tokio stays out of every other crate's tests. `check-server` walks the
//! resolved graph for the external packages; this check covers the workspace edges.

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
/// depends on a client, tool or service crate, a service crate that depends on anything but
/// shared and service crates or ships, and any other crate that depends on a service crate.
pub fn check_sides(root: &Path) -> Result<(), String> {
    let manifests = workspace_manifests(root)?;
    let errors = side_errors(&manifests);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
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
        if !from.side.server_safe() {
            continue;
        }
        for dep in normal_deps(text) {
            let Some(to) = sides.get(&dep) else {
                continue;
            };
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
}
