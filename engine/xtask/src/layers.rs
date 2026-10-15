//! Downward-only edges for the crates that exist in this milestone.
//! A crate may depend on crates in lower layers. Same-layer peers are listed explicitly.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Rank(u8);

const CRATES: &[(&str, u8)] = &[
    ("mer_math", 0),
    ("mer_memory", 0),
    ("mer_platform", 0),
    ("mer_reflect", 0),
    ("mer_kernel", 0),
    ("mer_diagnostics", 0),
    ("mer_ecs", 0),
    ("mer_asset_db", 1),
    ("mer_io", 1),
    ("mer_asset_pipeline", 1),
    ("mer_rhi", 2),
    ("mer_audio", 2),
    ("mer_input", 2),
    ("mer_renderer", 3),
    ("mer_ui", 4),
    ("mer_agents", 6),
    ("mer_editor", 6),
];

/// Same-layer edges the specs name. Anything else must point at a lower rank.
const PEERS: &[(&str, &str)] = &[
    ("mer_platform", "mer_memory"),
    ("mer_platform", "mer_math"),
    ("mer_reflect", "mer_memory"),
    ("mer_reflect", "mer_math"),
    ("mer_kernel", "mer_memory"),
    ("mer_kernel", "mer_math"),
    ("mer_kernel", "mer_platform"),
    ("mer_kernel", "mer_reflect"),
    ("mer_diagnostics", "mer_kernel"),
    ("mer_diagnostics", "mer_memory"),
    ("mer_diagnostics", "mer_math"),
    ("mer_ecs", "mer_kernel"),
    ("mer_ecs", "mer_memory"),
    ("mer_ecs", "mer_reflect"),
    ("mer_ecs", "mer_diagnostics"),
    ("mer_asset_pipeline", "mer_asset_db"),
    ("mer_asset_pipeline", "mer_io"),
    ("mer_editor", "mer_agents"),
];

pub fn check_layers(root: &Path) -> Result<(), String> {
    let ranks: BTreeMap<&str, Rank> = CRATES.iter().map(|(name, rank)| (*name, Rank(*rank))).collect();
    let mut errors = Vec::new();
    for (name, _) in CRATES {
        let manifest = manifest_path(root, name);
        let text = fs::read_to_string(&manifest).map_err(|err| format!("read {}: {err}", manifest.display()))?;
        for dep in mer_deps(&text) {
            if !ranks.contains_key(dep.as_str()) {
                errors.push(format!("{name} depends on {dep}, which is not a milestone crate"));
                continue;
            }
            let from = ranks[name];
            let to = ranks[dep.as_str()];
            let downward = to < from;
            let peer = PEERS.contains(&(name, dep.as_str()));
            if !downward && !peer {
                errors.push(format!("{name} (L{}) depends on {dep} (L{}) without a downward or peer edge", from.0, to.0));
            }
            if downward && peer {
                errors.push(format!("{name} -> {dep} is listed as a peer but the rank is downward"));
            }
        }
    }
    if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
}

fn manifest_path(root: &Path, name: &str) -> PathBuf {
    let rel = match name {
        "mer_math" => "crates/core/mer_math/Cargo.toml",
        "mer_memory" => "crates/core/mer_memory/Cargo.toml",
        "mer_platform" => "crates/core/mer_platform/Cargo.toml",
        "mer_reflect" => "crates/core/mer_reflect/Cargo.toml",
        "mer_kernel" => "crates/core/mer_kernel/Cargo.toml",
        "mer_diagnostics" => "crates/core/mer_diagnostics/Cargo.toml",
        "mer_ecs" => "crates/core/mer_ecs/Cargo.toml",
        "mer_asset_db" => "crates/assets/mer_asset_db/Cargo.toml",
        "mer_io" => "crates/assets/mer_io/Cargo.toml",
        "mer_asset_pipeline" => "crates/assets/mer_asset_pipeline/Cargo.toml",
        "mer_rhi" => "crates/rendering/mer_rhi/Cargo.toml",
        "mer_renderer" => "crates/rendering/mer_renderer/Cargo.toml",
        "mer_audio" => "crates/audio/mer_audio/Cargo.toml",
        "mer_input" => "crates/gameplay/mer_input/Cargo.toml",
        "mer_ui" => "crates/gameplay/mer_ui/Cargo.toml",
        "mer_agents" => "crates/ai-tooling/mer_agents/Cargo.toml",
        "mer_editor" => "crates/editor/mer_editor/Cargo.toml",
        _ => unreachable!(),
    };
    root.join(rel)
}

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
        let Some(name) = trimmed.split('=').next() else { continue };
        let name = name.trim();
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
    fn milestone_crates_only_depend_downward() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        check_layers(&root).unwrap();
    }
}
