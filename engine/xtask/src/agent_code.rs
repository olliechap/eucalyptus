//! Shipping and server builds carry no agent code (MCP-16, README §7.1 rule 6): a crate below
//! L6 may depend on `euc_agent_surface` only as an optional dependency that its `tools` feature
//! alone turns on. Dev-dependencies do not count. The edges and features come from
//! `cargo metadata`, so target-specific dependencies and renames count too.

use std::collections::BTreeMap;
use std::path::Path;

use euc_agents::LayerMap;
use serde_json::Value;

/// The crate shipping and server builds must not link.
const AGENT_SURFACE: &str = "euc_agent_surface";
/// Crates in this layer and above (tools, the MCP server) may link it unconditionally.
const TOOL_LAYER: u8 = 6;
/// The only feature that may turn it on.
const TOOLS_FEATURE: &str = "tools";

/// Checks the workspace at `root` (the `engine/` folder). Returns how many crates below L6 depend
/// on the agent surface.
pub fn check_agent_code(root: &Path) -> Result<usize, String> {
    let map =
        LayerMap::load(&root.join("..")).map_err(|err| format!("read the layer map: {err}"))?;
    check_agent_code_with(&crate::server::metadata(root)?, &map.layers)
}

fn check_agent_code_with(json: &Value, layers: &BTreeMap<String, u8>) -> Result<usize, String> {
    let members: Vec<&str> = json["workspace_members"]
        .as_array()
        .ok_or("cargo metadata has no workspace_members")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut errors = Vec::new();
    let mut checked = 0;
    for package in json["packages"]
        .as_array()
        .ok_or("cargo metadata has no packages")?
    {
        let (Some(id), Some(name)) = (package["id"].as_str(), package["name"].as_str()) else {
            continue;
        };
        if !members.contains(&id) || name.starts_with(AGENT_SURFACE) {
            continue;
        }
        // A crate with no layer is the layer check's error; treat it as below L6 here.
        if layers.get(name).is_some_and(|l| *l >= TOOL_LAYER) {
            continue;
        }
        let deps: Vec<&Value> = package["dependencies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|dep| dep["name"].as_str() == Some(AGENT_SURFACE))
            .filter(|dep| dep["kind"].as_str() != Some("dev"))
            .collect();
        if deps.is_empty() {
            continue;
        }
        checked += 1;
        let mut keys = Vec::new();
        for dep in deps {
            if dep["optional"].as_bool() != Some(true) {
                errors.push(format!(
                    "{name} depends on {AGENT_SURFACE} unconditionally; make it `optional = true` \
                     under the `{TOOLS_FEATURE}` feature"
                ));
            }
            keys.push(dep["rename"].as_str().unwrap_or(AGENT_SURFACE).to_string());
        }
        for (feature, enables) in package["features"].as_object().into_iter().flatten() {
            if feature == TOOLS_FEATURE {
                continue;
            }
            let turns_on = enables
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|entry| keys.iter().any(|key| enables_dep(entry, key)));
            if turns_on {
                errors.push(format!(
                    "{name}'s `{feature}` feature turns on {AGENT_SURFACE}; only `{TOOLS_FEATURE}` may"
                ));
            }
        }
    }
    if errors.is_empty() {
        Ok(checked)
    } else {
        Err(errors.join("\n"))
    }
}

/// Whether a feature entry turns on the optional dependency `key`: `dep:key`, the implicit
/// feature `key`, or `key/feature` (but not the weak `key?/feature`).
fn enables_dep(entry: &str, key: &str) -> bool {
    entry
        .strip_prefix("dep:")
        .map_or(entry == key, |dep| dep == key)
        || entry
            .strip_prefix(key)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_crates_keep_agent_code_behind_tools() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let checked = check_agent_code(&root).unwrap();
        assert!(checked > 0, "some module implements the agent surface");
    }

    fn package(name: &str, deps: Value, features: Value) -> Value {
        serde_json::json!({"id": format!("{name} 0.1.0"), "name": name, "dependencies": deps, "features": features})
    }

    fn dep(kind: Value, optional: bool, rename: Value) -> Value {
        serde_json::json!({"name": AGENT_SURFACE, "kind": kind, "optional": optional, "rename": rename})
    }

    fn check(packages: Vec<Value>) -> Result<usize, String> {
        let members: Vec<Value> = packages.iter().map(|p| p["id"].clone()).collect();
        let json = serde_json::json!({"workspace_members": members, "packages": packages});
        let layers = [
            ("euc_mod".to_string(), 3),
            ("euc_tool".to_string(), 6),
            ("euc_agent_surface".to_string(), 0),
        ]
        .into_iter()
        .collect();
        check_agent_code_with(&json, &layers)
    }

    #[test]
    fn an_optional_dependency_under_tools_passes() {
        let ok = package(
            "euc_mod",
            serde_json::json!([
                dep(Value::Null, true, Value::Null),
                dep("dev".into(), false, Value::Null)
            ]),
            serde_json::json!({"default": ["tools"], "tools": ["dep:euc_agent_surface"], "x": ["euc_agent_surface?/host"]}),
        );
        // L6 and up, and the surface itself, link it as they like.
        let tool = package(
            "euc_tool",
            serde_json::json!([dep(Value::Null, false, Value::Null)]),
            serde_json::json!({}),
        );
        assert_eq!(check(vec![ok, tool]), Ok(1));
    }

    #[test]
    fn an_unconditional_dependency_is_refused() {
        let bad = package(
            "euc_mod",
            serde_json::json!([dep("build".into(), false, Value::Null)]),
            serde_json::json!({}),
        );
        let err = check(vec![bad]).unwrap_err();
        assert!(
            err.contains("euc_mod depends on euc_agent_surface unconditionally"),
            "{err}"
        );
    }

    #[test]
    fn another_feature_turning_it_on_is_refused() {
        for entry in ["dep:surface", "surface", "surface/host"] {
            let bad = package(
                "euc_mod",
                serde_json::json!([dep(Value::Null, true, "surface".into())]),
                serde_json::json!({"tools": ["dep:surface"], "editor": [entry]}),
            );
            let err = check(vec![bad]).unwrap_err();
            assert!(
                err.contains("euc_mod's `editor` feature turns on"),
                "{entry}: {err}"
            );
        }
    }
}
