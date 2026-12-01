//! Layer rules for the `euc_*` crates, from the layer map in `engine/layers.ron`.
//!
//! A crate may depend on crates in lower layers. Same-layer edges must be listed in its `peers`.
//! Every `euc_*` workspace member must have a layer there, so a new crate cannot skip the check.
//! The edges come from `cargo metadata`, so every form Cargo reads counts: `[dependencies]`,
//! target-specific and build dependencies, table form and renames. Dev-dependencies do not.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use euc_agents::LayerMap;
use serde_json::Value;

/// Checks the workspace at `root` (the `engine/` folder) against its layer map.
pub fn check_layers(root: &Path) -> Result<(), String> {
    let map =
        LayerMap::load(&root.join("..")).map_err(|err| format!("read the layer map: {err}"))?;
    let metadata = crate::server::metadata(root)?;
    let crates = euc_crates(&metadata)?;
    let mut errors: Vec<String> = check_layers_with(&crates, &map).err().into_iter().collect();
    errors.extend(test_features_outside_tests(&metadata)?);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

/// A crate feature that turns on the same crate's test-only feature by its bare name, allowed
/// with the reason: `(crate, feature, test-only feature, why)`.
const OWN_TEST_FEATURES_ALLOWED: [(&str, &str, &str, &str); 1] = [(
    "euc_renderer",
    "tools",
    "test-scene",
    "the render_* agent surface (REND-08) draws the test scene; tools builds never ship, which the shipping-features check enforces",
)];

/// Each place a workspace member turns on an engine crate's test-only feature
/// ([`euc_build::is_test_only_feature`], such as `euc_rhi/test-support`) outside its
/// dev-dependencies: a normal or build dependency's `features`, on any target, or a feature of its
/// own that is not itself test-only, naming another crate's (`euc_rhi/test-support`) or its own
/// by bare name (`default = ["test-support"]`), but for [`OWN_TEST_FEATURES_ALLOWED`]
/// (REND-47's K1, and C2 of its review). A test-only hook, such as
/// `Device::simulate_page`, then never reaches a build that is not a test.
fn test_features_outside_tests(json: &Value) -> Result<Vec<String>, String> {
    let members: BTreeSet<&str> = json["workspace_members"]
        .as_array()
        .ok_or("cargo metadata has no workspace_members")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut found = Vec::new();
    for package in json["packages"]
        .as_array()
        .ok_or("cargo metadata has no packages")?
    {
        let (Some(id), Some(name)) = (package["id"].as_str(), package["name"].as_str()) else {
            continue;
        };
        if !members.contains(id) {
            continue;
        }
        for dep in package["dependencies"].as_array().into_iter().flatten() {
            let dep_name = dep["name"].as_str().unwrap_or_default();
            if dep["kind"].as_str() == Some("dev") || !dep_name.starts_with("euc_") {
                continue;
            }
            for feature in dep["features"].as_array().into_iter().flatten() {
                let feature = feature.as_str().unwrap_or_default();
                if euc_build::is_test_only_feature(feature) {
                    found.push(format!(
                        "{name} turns on {dep_name}/{feature} in a {} dependency; a test-only feature belongs under [dev-dependencies]",
                        dep["kind"].as_str().unwrap_or("normal")
                    ));
                }
            }
        }
        for (own, enables) in package["features"].as_object().into_iter().flatten() {
            if euc_build::is_test_only_feature(own) {
                continue;
            }
            for enabled in enables.as_array().into_iter().flatten() {
                let enabled = enabled.as_str().unwrap_or_default();
                let Some((krate, feature)) = enabled.split_once('/') else {
                    // Its own feature by bare name; `dep:` names a dependency, not a feature.
                    if !enabled.starts_with("dep:")
                        && euc_build::is_test_only_feature(enabled)
                        && !OWN_TEST_FEATURES_ALLOWED
                            .iter()
                            .any(|(k, f, t, _)| (*k, *f, *t) == (name, own.as_str(), enabled))
                    {
                        found.push(format!(
                            "{name}'s feature {own} turns on its own test-only feature {enabled}; a test-only feature belongs under [dev-dependencies]"
                        ));
                    }
                    continue;
                };
                let krate = krate.trim_start_matches("dep:").trim_end_matches('?');
                if krate.starts_with("euc_") && euc_build::is_test_only_feature(feature) {
                    found.push(format!(
                        "{name}'s feature {own} turns on {krate}/{feature}; a test-only feature belongs under [dev-dependencies]"
                    ));
                }
            }
        }
    }
    found.sort();
    Ok(found)
}

fn check_layers_with(
    manifests: &BTreeMap<String, BTreeSet<String>>,
    map: &LayerMap,
) -> Result<(), String> {
    let layers: BTreeMap<&str, u8> = map.layers.iter().map(|(n, l)| (n.as_str(), *l)).collect();
    // The map's own rule first, as `LayerMap::load` applies it (BUILD-25).
    let mut errors: Vec<String> = map
        .check()
        .err()
        .map(|err| err.lines().map(str::to_string).collect())
        .unwrap_or_default();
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
                // `LayerMap::check` has refused a peer across layers, so this one joins two
                // crates on one layer.
                (false, Some(edge)) if to == from => used_peers.push(edge),
                (false, Some(_)) => errors.push(format!(
                    "{name} (L{from}) depends on {dep} (L{to}) up a layer; a peer edge cannot \
                     allow that"
                )),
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

    /// BUILD-25: a peer across two layers is refused by both readers of the map.
    #[test]
    fn a_peer_across_two_layers_is_refused_by_both_readers() {
        let text =
            "(layers: {\"euc_math\": 0, \"euc_ecs\": 1}, peers: [(\"euc_math\", \"euc_ecs\")])";
        let err = LayerMap::from_ron(text).unwrap_err();
        assert!(err.contains("joins two layers"), "{err}");
        let map = LayerMap::new(
            &[("euc_math", 0), ("euc_ecs", 1)],
            &[("euc_math", "euc_ecs")],
        );
        assert!(!map.allows("euc_math", "euc_ecs"));
        let crates: BTreeMap<String, BTreeSet<String>> = [
            ("euc_math".to_string(), ["euc_ecs".to_string()].into()),
            ("euc_ecs".to_string(), BTreeSet::new()),
        ]
        .into_iter()
        .collect();
        let err = check_layers_with(&crates, &map).unwrap_err();
        assert!(err.contains("joins two layers"), "{err}");
        assert!(err.contains("up a layer"), "{err}");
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

    /// REND-47 K1: `euc_rhi/test-support` (or any test-only feature) turned on outside
    /// dev-dependencies is refused, by a dependency of any other kind or by a feature that is not
    /// itself test-only.
    #[test]
    fn a_test_only_feature_outside_dev_dependencies_is_refused() {
        let dep = |name: &str, kind: Value, features: &[&str]| serde_json::json!({"name": name, "kind": kind, "features": features});
        let json = serde_json::json!({
            "workspace_members": ["renderer 0.1.0", "lighting 0.1.0"],
            "packages": [
                {"id": "renderer 0.1.0", "name": "euc_renderer", "features": {
                    "tools": ["euc_rhi/test-support"],
                    "test-scene": ["euc_rhi/test-support"],
                }, "dependencies": [
                    dep("euc_rhi", Value::Null, &["test-support"]),
                    dep("euc_rhi", "build".into(), &["test-support"]),
                    dep("euc_rhi", "dev".into(), &["test-support"]),
                ]},
                {"id": "lighting 0.1.0", "name": "euc_lighting", "features": {}, "dependencies": [
                    dep("euc_rhi", "dev".into(), &["test-support"]),
                    dep("euc_rhi", Value::Null, &["fuzzing"]),
                ]},
                {"id": "game 0.1.0", "name": "game", "features": {}, "dependencies": [
                    dep("euc_rhi", Value::Null, &["test-support"]),
                ]},
            ],
        });
        let found = test_features_outside_tests(&json).unwrap();
        assert_eq!(found.len(), 3, "{found:#?}");
        assert!(found
            .iter()
            .any(|line| line.contains("in a normal dependency")));
        assert!(found
            .iter()
            .any(|line| line.contains("in a build dependency")));
        assert!(found
            .iter()
            .any(|line| line.contains("feature tools turns on euc_rhi/test-support")));
        assert!(found.iter().all(|line| line.starts_with("euc_renderer")));
        // C2 of the #908 review: its own test-only feature by bare name, from `default` or any
        // other feature that is not test-only, but for the allowed pair.
        let json = serde_json::json!({
            "workspace_members": ["rhi 0.1.0", "renderer 0.1.0"],
            "packages": [
                {"id": "rhi 0.1.0", "name": "euc_rhi", "features": {
                    "default": ["test-support"],
                    "fuzzing": ["dep:arbitrary"],
                    "test-support": [],
                    "test-all": ["test-support"],
                }, "dependencies": []},
                {"id": "renderer 0.1.0", "name": "euc_renderer", "features": {
                    "tools": ["dep:serde_json", "test-scene"],
                    "preview": ["test-scene"],
                }, "dependencies": []},
            ],
        });
        let found = test_features_outside_tests(&json).unwrap();
        assert_eq!(
            found,
            [
                "euc_renderer's feature preview turns on its own test-only feature test-scene; a test-only feature belongs under [dev-dependencies]",
                "euc_rhi's feature default turns on its own test-only feature test-support; a test-only feature belongs under [dev-dependencies]",
            ]
        );
        // The workspace itself has none.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let metadata = crate::server::metadata(&root).unwrap();
        assert_eq!(
            test_features_outside_tests(&metadata).unwrap(),
            Vec::<String>::new()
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
