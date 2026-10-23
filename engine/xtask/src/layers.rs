//! Layer rules for the `euc_*` crates, from the layer map in `engine/layers.ron`.
//!
//! A crate may depend on crates in lower layers. Same-layer edges must be listed in its `peers`.
//! Every `euc_*` workspace member must have a layer there, so a new crate cannot skip the check.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use euc_agents::LayerMap;

/// Checks the workspace at `root` (the `engine/` folder) against its layer map.
pub fn check_layers(root: &Path) -> Result<(), String> {
    let map =
        LayerMap::load(&root.join("..")).map_err(|err| format!("read the layer map: {err}"))?;
    check_layers_with(root, &map)
}

fn check_layers_with(root: &Path, map: &LayerMap) -> Result<(), String> {
    let layers: BTreeMap<&str, u8> = map.layers.iter().map(|(n, l)| (n.as_str(), *l)).collect();
    let manifests = euc_manifests(root)?;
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
    for (name, text) in &manifests {
        let Some(&from) = layers.get(name.as_str()) else {
            continue;
        };
        for dep in euc_deps(text) {
            let Some(&to) = layers.get(dep.as_str()) else {
                errors.push(format!("{name} depends on {dep}, which has no layer"));
                continue;
            };
            let peer = map.peers.iter().find(|(a, b)| a == name && b == &dep);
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

/// `euc_*` package name to manifest text, for every workspace member.
fn euc_manifests(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let workspace = read(&root.join("Cargo.toml"))?;
    let mut out = BTreeMap::new();
    for member in workspace_members(&workspace) {
        let text = read(&root.join(member).join("Cargo.toml"))?;
        if let Some(name) = package_name(&text).filter(|name| name.starts_with("euc_")) {
            out.insert(name, text);
        }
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

/// `euc_*` entries of `[dependencies]`. Dev-dependencies are not checked.
fn euc_deps(manifest: &str) -> Vec<String> {
    let mut deps = Vec::new();
    let mut in_deps = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_deps = trimmed == "[dependencies]";
            continue;
        }
        if !in_deps || trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        let name = trimmed.split('=').next().unwrap_or_default().trim();
        if name.starts_with("euc_") {
            deps.push(name.to_string());
        }
    }
    deps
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
        let err = check_layers_with(&root, &map).unwrap_err();
        assert!(err.contains("euc_voxel has no layer"), "{err}");
        assert!(
            err.contains("peer edge euc_math -> euc_memory is unused"),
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
        let krate = "[package]\nname = \"euc_ecs\"\n\n[dependencies]\neuc_kernel = { workspace = true }\nserde = \"1\"\n\n[dev-dependencies]\neuc_math = { workspace = true }\n";
        assert_eq!(package_name(krate).as_deref(), Some("euc_ecs"));
        assert_eq!(euc_deps(krate), ["euc_kernel"]);
    }
}
