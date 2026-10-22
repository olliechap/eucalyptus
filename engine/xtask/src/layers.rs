//! Layer rules for the `euc_*` crates.
//!
//! A crate may depend on crates in lower layers. Same-layer edges must be listed in [`PEERS`].
//! Every `euc_*` workspace member must have a layer here, so a new crate cannot skip the check.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Layer of every `euc_*` crate (see `docs/game-engine/README.md` §5).
const LAYERS: &[(&str, u8)] = &[
    ("euc_math", 0),
    ("euc_memory", 0),
    ("euc_platform", 0),
    ("euc_reflect", 0),
    ("euc_reflect_macros", 0),
    ("euc_kernel", 0),
    ("euc_diagnostics", 0),
    ("euc_ecs", 0),
    // Layer-exempt by EMCP-D1: any module may implement the agent surface trait.
    ("euc_agent_surface", 0),
    // Server-safe audio ids and gameplay loudness; no mixer (audio spec, item 19).
    ("euc_audio_types", 1),
    ("euc_asset_db", 1),
    ("euc_io", 1),
    ("euc_asset_pipeline", 1),
    ("euc_rhi", 2),
    ("euc_audio", 2),
    ("euc_input", 2),
    ("euc_physics", 2),
    ("euc_transport", 2),
    ("euc_renderer", 3),
    ("euc_materials", 3),
    ("euc_post", 3),
    ("euc_vfx", 3),
    ("euc_geometry", 3),
    ("euc_char_render", 3),
    ("euc_lighting", 3),
    ("euc_env_render", 3),
    ("euc_voxel", 3),
    ("euc_animation", 3),
    ("euc_nav", 3),
    ("euc_nav_build", 3),
    ("euc_behavior", 3),
    ("euc_weather", 3),
    ("euc_tilemap", 3),
    ("euc_ui", 4),
    ("euc_settings", 4),
    ("euc_gameplay", 4),
    ("euc_script", 4),
    ("euc_narrative", 4),
    ("euc_telemetry", 5),
    ("euc_build", 5),
    ("euc_package", 5),
    // The game client, owned by runtime-kernel: it assembles L0 to L4 and calls packaging's
    // first-launch warm-up (runtime-kernel spec, "Game client").
    ("euc_client", 5),
    ("euc_agents", 6),
    ("euc_engine_mcp", 6),
    ("euc_knowledge", 6),
    ("euc_verify", 6),
    // A dev-dependency of any crate (VER-D1); dev-dependencies are not checked.
    ("euc_verify_harness", 6),
    ("euc_verify_harness_macros", 6),
    ("euc_editor", 6),
    ("euc_editor_core", 6),
    ("euc_collab", 6),
    ("euc_collab_vcs", 6),
    ("euc_editor_world", 6),
    ("euc_editor_graph", 6),
    ("euc_editor_graph_domains", 6),
];

/// Same-layer edges the specs name. Each one must be in use.
const PEERS: &[(&str, &str)] = &[
    ("euc_diagnostics", "euc_memory"),
    ("euc_diagnostics", "euc_math"),
    // Kernel latency markers as metrics, and the kernel's profiler hooks (kernel spec: diagnostics
    // depends on the kernel, never the other way).
    ("euc_diagnostics", "euc_kernel"),
    // Memory's and math's cvars, which neither can register itself (diagnostics spec, DIAG-D10).
    ("euc_diagnostics", "euc_reflect"),
    ("euc_kernel", "euc_memory"),
    // The shuffle job mode draws its order from a seeded `euc_math::Rng` (KERN-04).
    ("euc_kernel", "euc_math"),
    // `AppDesc::from_settings` reads the kernel rows from resolved settings (KERN-05).
    ("euc_kernel", "euc_reflect"),
    ("euc_platform", "euc_reflect"),
    // `#[derive(Reflect)]`, re-exported by reflection (REFL-02).
    ("euc_reflect", "euc_reflect_macros"),
    ("euc_ecs", "euc_kernel"),
    ("euc_ecs", "euc_memory"),
    // Components that derive `Reflect` are read and written by name (ECS-07).
    ("euc_ecs", "euc_reflect"),
    ("euc_geometry", "euc_renderer"),
    ("euc_lighting", "euc_renderer"),
    ("euc_post", "euc_renderer"),
    ("euc_materials", "euc_renderer"),
    ("euc_char_render", "euc_renderer"),
    ("euc_vfx", "euc_renderer"),
    ("euc_asset_pipeline", "euc_asset_db"),
    ("euc_asset_pipeline", "euc_io"),
    ("euc_io", "euc_asset_db"),
    ("euc_env_render", "euc_weather"),
    ("euc_env_render", "euc_renderer"),
    ("euc_env_render", "euc_lighting"),
    // Voxel meshes go to the renderer's mesh pool and draw with a pixel-art material (voxel
    // spec, Integration points).
    ("euc_voxel", "euc_renderer"),
    ("euc_voxel", "euc_materials"),
    // The bake builds euc_nav's tiles, and the tile cache swaps them into its NavMesh (navigation
    // spec, Crate(s)).
    ("euc_nav_build", "euc_nav"),
    // Player settings draws its Settings screen with the UI runtime's widgets (player-settings
    // spec, Dependencies).
    ("euc_settings", "euc_ui"),
    // The game client runs the installed package's first-launch PSO warm-up (runtime-kernel
    // and packaging-deployment specs).
    ("euc_client", "euc_package"),
    ("euc_engine_mcp", "euc_agents"),
    ("euc_engine_mcp", "euc_knowledge"),
    ("euc_editor", "euc_agents"),
    ("euc_editor", "euc_engine_mcp"),
    ("euc_editor", "euc_knowledge"),
    ("euc_collab_vcs", "euc_collab"),
    ("euc_editor", "euc_collab"),
    ("euc_editor", "euc_collab_vcs"),
    // The studio wraps the shell's toolkit-free core (EDSHELL-D10).
    ("euc_editor", "euc_editor_core"),
    // Graph tools edit through the shell's commands and transactions (graph-tools.md).
    ("euc_editor_graph", "euc_editor_core"),
    // The studio draws graph tools' Graphs page.
    ("euc_editor", "euc_editor_graph"),
    // Domain adapters plug into the graph framework; the studio registers them.
    ("euc_editor_graph_domains", "euc_editor_graph"),
    ("euc_editor", "euc_editor_graph_domains"),
    // Verification reads specs and settings through the engine MCP module's knowledge crate.
    ("euc_verify", "euc_knowledge"),
    // The harness re-exports its own attribute macro.
    ("euc_verify_harness", "euc_verify_harness_macros"),
    // The world editor's level is a shell transaction store (world-editor spec, Dependencies).
    ("euc_editor_world", "euc_editor_core"),
    // The studio's World page edits levels through the world editor.
    ("euc_editor", "euc_editor_world"),
    // The studio's Goldens page approves golden proposals through verification's store, and
    // gives it the task board as the approval record (verification spec, "Goldens").
    ("euc_editor", "euc_verify"),
];

pub fn check_layers(root: &Path) -> Result<(), String> {
    let layers: BTreeMap<&str, u8> = LAYERS.iter().copied().collect();
    let manifests = euc_manifests(root)?;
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
        for dep in euc_deps(text) {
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
