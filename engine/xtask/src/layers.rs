//! Layer rules for the `euc_*` crates, from the layer map in `engine/layers.ron`.
//!
//! A crate may depend on crates in lower layers. Same-layer edges must be listed in its `peers`.
//! Every `euc_*` workspace member must have a layer there, so a new crate cannot skip the check.
//! The edges come from `cargo metadata`, so every form Cargo reads counts: `[dependencies]`,
//! target-specific and build dependencies, table form and renames. Dev-dependencies do not.
//!
//! Starter templates (`templates/`, MCP-18) are not `euc_*` crates and have no layer. Nothing in
//! the workspace may depend on one, in any dependency kind, so a template stays movable.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use euc_agents::LayerMap;
use serde_json::Value;

/// Checks the workspace at `root` (the `engine/` folder) against its layer map.
pub fn check_layers(root: &Path) -> Result<(), String> {
    let map =
        LayerMap::load(&root.join("..")).map_err(|err| format!("read the layer map: {err}"))?;
    let json = crate::server::metadata(root)?;
    let crates = euc_crates(&json)?;
    let layers = check_layers_with(&crates, &map);
    let templates = check_templates(&json);
    match (layers, templates) {
        (Ok(()), Ok(())) => Ok(()),
        (layers, templates) => Err([layers.err(), templates.err()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n")),
    }
}

/// Refuses a workspace member with a dependency of any kind on a starter template: a package
/// whose manifest is under the workspace's `templates/` folder.
fn check_templates(json: &Value) -> Result<(), String> {
    let root = json["workspace_root"]
        .as_str()
        .ok_or("cargo metadata has no workspace_root")?;
    let templates_dir = Path::new(root).join("templates");
    let members: BTreeSet<&str> = json["workspace_members"]
        .as_array()
        .ok_or("cargo metadata has no workspace_members")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let packages = json["packages"]
        .as_array()
        .ok_or("cargo metadata has no packages")?;
    let templates: BTreeSet<&str> = packages
        .iter()
        .filter(|package| {
            package["manifest_path"]
                .as_str()
                .is_some_and(|path| Path::new(path).starts_with(&templates_dir))
        })
        .filter_map(|package| package["name"].as_str())
        .collect();
    let mut errors = Vec::new();
    for package in packages {
        let (Some(id), Some(name)) = (package["id"].as_str(), package["name"].as_str()) else {
            continue;
        };
        if !members.contains(id) {
            continue;
        }
        for dep in package["dependencies"].as_array().into_iter().flatten() {
            if let Some(dep) = dep["name"].as_str().filter(|dep| templates.contains(dep)) {
                errors.push(format!(
                    "{name} depends on {dep}, a starter template; nothing may depend on a template"
                ));
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn check_layers_with(
    manifests: &BTreeMap<String, BTreeSet<String>>,
    map: &LayerMap,
) -> Result<(), String> {
    let layers: BTreeMap<&str, u8> = map.layers.iter().map(|(n, l)| (n.as_str(), *l)).collect();
    let mut errors = Vec::new();
    let mut used_peers = Vec::new();
    for name in manifests.keys() {
        if !layers.contains_key(name.as_str()) {
            errors.push(format!(
                "{name} has no layer; add it to `layers` in engine/layers.ron"
            ));
        }
    }
    for name in layers.keys() {
        if !manifests.contains_key(*name) {
            errors.push(format!(
                "{name} is in engine/layers.ron but not in the workspace"
            ));
        }
    }
    for (name, deps) in manifests {
        let Some(&from) = layers.get(name.as_str()) else {
            continue;
        };
        for dep in deps {
            let Some(&to) = layers.get(dep.as_str()) else {
                errors.push(format!("{name} depends on {dep}, which has no layer"));
                continue;
            };
            let peer = map.peers.iter().find(|(a, b)| a == name && b == dep);
            match (to < from, peer) {
                (true, None) => {}
                (true, Some(_)) => errors.push(format!(
                    "{name} -> {dep} is listed as a peer but points down a layer"
                )),
                (false, Some(edge)) => used_peers.push(edge),
                (false, None) => errors.push(format!(
                    "{name} (L{from}) depends on {dep} (L{to}) without a downward or peer edge"
                )),
            }
        }
    }
    for edge in &map.peers {
        if !used_peers.contains(&edge) {
            errors.push(format!(
                "peer edge {} -> {} is unused; remove it from engine/layers.ron",
                edge.0, edge.1
            ));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

/// Every `euc_*` workspace member from `cargo metadata` output, with the `euc_*` packages it
/// depends on as a normal or build dependency, on any target.
fn euc_crates(json: &Value) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let members: BTreeSet<&str> = json["workspace_members"]
        .as_array()
        .ok_or("cargo metadata has no workspace_members")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut out = BTreeMap::new();
    for package in json["packages"]
        .as_array()
        .ok_or("cargo metadata has no packages")?
    {
        let (Some(id), Some(name)) = (package["id"].as_str(), package["name"].as_str()) else {
            continue;
        };
        if !members.contains(id) || !name.starts_with("euc_") {
            continue;
        }
        let deps = package["dependencies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|dep| dep["kind"].as_str() != Some("dev"))
            .filter_map(|dep| dep["name"].as_str())
            .filter(|dep| dep.starts_with("euc_"))
            .map(str::to_string)
            .collect();
        out.insert(name.to_string(), deps);
    }
    Ok(out)
}

pub(crate) fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|err| format!("read {}: {err}", path.display()))
}

/// Quoted entries of the workspace `members = [...]` array.
pub(crate) fn workspace_members(manifest: &str) -> Vec<String> {
    let Some(start) = manifest.find("members") else {
        return Vec::new();
    };
    let rest = &manifest[start..];
    let Some(end) = rest.find(']') else {
        return Vec::new();
    };
    rest[..end]
        .split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

pub(crate) fn package_name(manifest: &str) -> Option<String> {
    manifest
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("name") && line.contains('='))
        .and_then(|line| line.split('"').nth(1))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_crates_only_depend_downward() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        check_layers(&root).unwrap();
    }

    #[test]
    fn the_layer_map_round_trips() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let map = LayerMap::load(&root).unwrap();
        assert_eq!(map.layers.get("euc_math"), Some(&0));
        assert_eq!(map.layers.get("euc_nav_build"), Some(&3));
        assert!(map
            .peers
            .contains(&("euc_nav_build".into(), "euc_nav".into())));
        assert_eq!(LayerMap::from_ron(&map.to_ron()).unwrap(), map);
    }

    #[test]
    fn a_missing_layer_and_an_unused_peer_are_refused() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut map = LayerMap::load(&root.join("..")).unwrap();
        map.layers.remove("euc_voxel");
        map.peers.insert(("euc_math".into(), "euc_memory".into()));
        let crates = euc_crates(&crate::server::metadata(&root).unwrap()).unwrap();
        let err = check_layers_with(&crates, &map).unwrap_err();
        assert!(err.contains("euc_voxel has no layer"), "{err}");
        assert!(
            err.contains("peer edge euc_math -> euc_memory is unused"),
            "{err}"
        );
    }

    #[test]
    fn no_crate_depends_on_a_template() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let json = crate::server::metadata(&root).unwrap();
        check_templates(&json).unwrap();
        let fixture = serde_json::json!({
            "workspace_root": "/w",
            "workspace_members": ["ui 0.1.0", "t 0.1.0"],
            "packages": [
                {"id": "ui 0.1.0", "name": "euc_ui", "manifest_path": "/w/crates/euc_ui/Cargo.toml",
                 "dependencies": [{"name": "template_2d_top_down", "kind": "dev"}]},
                {"id": "t 0.1.0", "name": "template_2d_top_down",
                 "manifest_path": "/w/templates/2d_top_down/Cargo.toml", "dependencies": []},
            ],
        });
        let err = check_templates(&fixture).unwrap_err();
        assert!(
            err.contains("euc_ui depends on template_2d_top_down, a starter template"),
            "{err}"
        );
    }

    #[test]
    fn manifest_parsing_reads_members_names_and_deps() {
        let workspace =
            "[workspace]\nmembers = [\n    \"xtask\",\n    \"crates/core/euc_math\",\n]\n";
        assert_eq!(
            workspace_members(workspace),
            ["xtask", "crates/core/euc_math"]
        );
        let krate =
            "[package]\nname = \"euc_ecs\"\n\n[dependencies]\neuc_kernel = { workspace = true }\n";
        assert_eq!(package_name(krate).as_deref(), Some("euc_ecs"));
    }

    #[test]
    fn every_dependency_form_but_dev_is_an_edge() {
        // As cargo metadata reports them: a target-specific dependency, a build dependency, a
        // renamed table-form one (`[dependencies.ecs] package = "euc_ecs"`), and a dev one.
        let dep = |name: &str, kind: Value, target: Value, rename: Value| serde_json::json!({"name": name, "kind": kind, "target": target, "rename": rename});
        let json = serde_json::json!({
            "workspace_members": ["math 0.1.0", "ecs 0.1.0"],
            "packages": [
                {"id": "math 0.1.0", "name": "euc_math", "dependencies": [
                    dep("euc_ecs", Value::Null, "cfg(windows)".into(), Value::Null),
                    dep("euc_kernel", "build".into(), Value::Null, Value::Null),
                    dep("euc_ecs", Value::Null, Value::Null, "ecs".into()),
                    dep("euc_world", "dev".into(), Value::Null, Value::Null),
                    dep("serde", Value::Null, Value::Null, Value::Null),
                ]},
                {"id": "ecs 0.1.0", "name": "euc_ecs", "dependencies": []},
                {"id": "kernel 0.1.0", "name": "euc_kernel", "dependencies": []},
            ],
        });
        let crates = euc_crates(&json).unwrap();
        assert_eq!(crates.len(), 2, "only workspace members");
        assert_eq!(
            crates["euc_math"].iter().collect::<Vec<_>>(),
            ["euc_ecs", "euc_kernel"]
        );
        let map = LayerMap {
            layers: [
                ("euc_math".into(), 0),
                ("euc_ecs".into(), 1),
                ("euc_kernel".into(), 1),
            ]
            .into_iter()
            .collect(),
            ..LayerMap::default()
        };
        let err = check_layers_with(&crates, &map).unwrap_err();
        assert!(
            err.contains("euc_math (L0) depends on euc_ecs (L1)"),
            "{err}"
        );
        assert!(
            err.contains("euc_math (L0) depends on euc_kernel (L1)"),
            "{err}"
        );
    }
}
