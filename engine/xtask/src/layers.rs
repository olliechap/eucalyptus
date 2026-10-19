//! Layer rules for the `mer_*` crates.
//!
//! A crate may depend on crates in lower layers. Same-layer edges must be listed in [`PEERS`].
//! Every `mer_*` workspace member must have a layer here, so a new crate cannot skip the check.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Layer of every `mer_*` crate (see `docs/game-engine/README.md` §5).
const LAYERS: &[(&str, u8)] = &[
    ("mer_math", 0),
    ("mer_memory", 0),
    ("mer_platform", 0),
    ("mer_reflect", 0),
    ("mer_kernel", 0),
    ("mer_diagnostics", 0),
    ("mer_ecs", 0),
    // Layer-exempt by EMCP-D1: any module may implement the agent surface trait.
    ("mer_agent_surface", 0),
    ("mer_asset_db", 1),
    ("mer_io", 1),
    ("mer_asset_pipeline", 1),
    ("mer_rhi", 2),
    ("mer_audio", 2),
    ("mer_input", 2),
    ("mer_physics", 2),
    ("mer_renderer", 3),
    ("mer_materials", 3),
    ("mer_post", 3),
    ("mer_vfx", 3),
    ("mer_geometry", 3),
    ("mer_char_render", 3),
    ("mer_lighting", 3),
    ("mer_env_render", 3),
    ("mer_animation", 3),
    ("mer_nav", 3),
    ("mer_behavior", 3),
    ("mer_weather", 3),
    ("mer_tilemap", 3),
    ("mer_ui", 4),
    ("mer_settings", 4),
    ("mer_gameplay", 4),
    ("mer_script", 4),
    ("mer_narrative", 4),
    ("mer_telemetry", 5),
    ("mer_build", 5),
    ("mer_package", 5),
    // The game client, owned by runtime-kernel: it assembles L0 to L4 and calls packaging's
    // first-launch warm-up (runtime-kernel spec, "Game client").
    ("mer_client", 5),
    ("mer_agents", 6),
    ("mer_engine_mcp", 6),
    ("mer_knowledge", 6),
    ("mer_verify", 6),
    // A dev-dependency of any crate (VER-D1); dev-dependencies are not checked.
    ("mer_verify_harness", 6),
    ("mer_verify_harness_macros", 6),
    ("mer_editor", 6),
    ("mer_editor_core", 6),
    ("mer_collab", 6),
    ("mer_collab_vcs", 6),
    ("mer_editor_world", 6),
    ("mer_editor_graph", 6),
    ("mer_editor_graph_domains", 6),
];

/// Same-layer edges the specs name. Each one must be in use.
const PEERS: &[(&str, &str)] = &[
    ("mer_diagnostics", "mer_memory"),
    ("mer_diagnostics", "mer_math"),
    ("mer_kernel", "mer_memory"),
    ("mer_platform", "mer_reflect"),
    ("mer_ecs", "mer_kernel"),
    ("mer_ecs", "mer_memory"),
    ("mer_geometry", "mer_renderer"),
    ("mer_lighting", "mer_renderer"),
    ("mer_post", "mer_renderer"),
    ("mer_materials", "mer_renderer"),
    ("mer_char_render", "mer_renderer"),
    ("mer_vfx", "mer_renderer"),
    ("mer_asset_pipeline", "mer_asset_db"),
    ("mer_asset_pipeline", "mer_io"),
    ("mer_io", "mer_asset_db"),
    ("mer_env_render", "mer_weather"),
    ("mer_env_render", "mer_renderer"),
    ("mer_env_render", "mer_lighting"),
    // Player settings draws its Settings screen with the UI runtime's widgets (player-settings
    // spec, Dependencies).
    ("mer_settings", "mer_ui"),
    // The game client runs the installed package's first-launch PSO warm-up (runtime-kernel
    // and packaging-deployment specs).
    ("mer_client", "mer_package"),
    ("mer_engine_mcp", "mer_agents"),
    ("mer_engine_mcp", "mer_knowledge"),
    ("mer_editor", "mer_agents"),
    ("mer_editor", "mer_engine_mcp"),
    ("mer_editor", "mer_knowledge"),
    ("mer_collab_vcs", "mer_collab"),
    ("mer_editor", "mer_collab"),
    ("mer_editor", "mer_collab_vcs"),
    // The studio wraps the shell's toolkit-free core (EDSHELL-D10).
    ("mer_editor", "mer_editor_core"),
    // Graph tools edit through the shell's commands and transactions (graph-tools.md).
    ("mer_editor_graph", "mer_editor_core"),
    // The studio draws graph tools' Graphs page.
    ("mer_editor", "mer_editor_graph"),
    // Domain adapters plug into the graph framework; the studio registers them.
    ("mer_editor_graph_domains", "mer_editor_graph"),
    ("mer_editor", "mer_editor_graph_domains"),
    // Verification reads specs and settings through the engine MCP module's knowledge crate.
    ("mer_verify", "mer_knowledge"),
    // The harness re-exports its own attribute macro.
    ("mer_verify_harness", "mer_verify_harness_macros"),
    // The world editor's level is a shell transaction store (world-editor spec, Dependencies).
    ("mer_editor_world", "mer_editor_core"),
    // The studio's World page edits levels through the world editor.
    ("mer_editor", "mer_editor_world"),
    // The studio's Goldens page approves golden proposals through verification's store, and
    // gives it the task board as the approval record (verification spec, "Goldens").
    ("mer_editor", "mer_verify"),
];

pub fn check_layers(root: &Path) -> Result<(), String> {
    let layers: BTreeMap<&str, u8> = LAYERS.iter().copied().collect();
    let manifests = mer_manifests(root)?;
    let mut errors = Vec::new();
    let mut used_peers = Vec::new();
    for name in manifests.keys() {
        if !layers.contains_key(name.as_str()) {
            errors.push(format!(
                "{name} has no layer; add it to LAYERS in xtask/src/layers.rs"
            ));
        }
    }
    for (name, _) in LAYERS {
        if !manifests.contains_key(*name) {
            errors.push(format!("{name} is in LAYERS but not in the workspace"));
        }
    }
    for (name, text) in &manifests {
        let Some(&from) = layers.get(name.as_str()) else {
            continue;
        };
        for dep in mer_deps(text) {
            let Some(&to) = layers.get(dep.as_str()) else {
                errors.push(format!("{name} depends on {dep}, which has no layer"));
                continue;
            };
            let peer = PEERS.iter().find(|(a, b)| a == name && *b == dep.as_str());
            match (to < from, peer) {
                (true, None) => {}
                (true, Some(_)) => errors.push(format!(
                    "{name} -> {dep} is listed as a peer but points down a layer"
                )),
                (false, Some(edge)) => used_peers.push(*edge),
                (false, None) => errors.push(format!(
                    "{name} (L{from}) depends on {dep} (L{to}) without a downward or peer edge"
                )),
            }
        }
    }
    for edge in PEERS {
        if !used_peers.contains(edge) {
            errors.push(format!(
                "peer edge {} -> {} is unused; remove it from PEERS",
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

/// `mer_*` package name to manifest text, for every workspace member.
fn mer_manifests(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let workspace = read(&root.join("Cargo.toml"))?;
    let mut out = BTreeMap::new();
    for member in workspace_members(&workspace) {
        let text = read(&root.join(member).join("Cargo.toml"))?;
        if let Some(name) = package_name(&text).filter(|name| name.starts_with("mer_")) {
            out.insert(name, text);
        }
    }
    Ok(out)
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|err| format!("read {}: {err}", path.display()))
}

/// Quoted entries of the workspace `members = [...]` array.
fn workspace_members(manifest: &str) -> Vec<String> {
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

fn package_name(manifest: &str) -> Option<String> {
    manifest
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("name") && line.contains('='))
        .and_then(|line| line.split('"').nth(1))
        .map(str::to_string)
}

/// `mer_*` entries of `[dependencies]`. Dev-dependencies are not checked.
fn mer_deps(manifest: &str) -> Vec<String> {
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
        if name.starts_with("mer_") {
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
    fn manifest_parsing_reads_members_names_and_deps() {
        let workspace =
            "[workspace]\nmembers = [\n    \"xtask\",\n    \"crates/core/mer_math\",\n]\n";
        assert_eq!(
            workspace_members(workspace),
            ["xtask", "crates/core/mer_math"]
        );
        let krate = "[package]\nname = \"mer_ecs\"\n\n[dependencies]\nmer_kernel = { workspace = true }\nserde = \"1\"\n\n[dev-dependencies]\nmer_math = { workspace = true }\n";
        assert_eq!(package_name(krate).as_deref(), Some("mer_ecs"));
        assert_eq!(mer_deps(krate), ["mer_kernel"]);
    }
}
