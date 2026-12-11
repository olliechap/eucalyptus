//! Tool profiles (MCP-12): the engine's built-in set, and a project's own in `tools/profiles/`.
//!
//! The engine ships seven profiles from the module spec's initial set (`core_debug`,
//! `gameplay_debug`, `render_debug`, `netcode`, `content`, `perf`, `editor_assist`), compiled
//! into the server from `euc_engine_mcp/profiles/`, so a game's own repository has them too. A
//! project adds profiles, or replaces one by its id, with `.ron` files in
//! `<root>/tools/profiles/`, each one `ToolProfile(id, summary, include, exclude)`. A file that
//! does not read or check is reported on stderr and left out.

use std::fs;
use std::path::Path;

use euc_agent_surface::ToolProfile;

/// Where a project keeps its own profiles, from its root.
pub const PROJECT_PROFILES_DIR: &str = "tools/profiles";

/// The built-in profiles' files, by name.
const BUILT_IN: [(&str, &str); 7] = [
    ("content.ron", include_str!("../profiles/content.ron")),
    ("core_debug.ron", include_str!("../profiles/core_debug.ron")),
    (
        "editor_assist.ron",
        include_str!("../profiles/editor_assist.ron"),
    ),
    (
        "gameplay_debug.ron",
        include_str!("../profiles/gameplay_debug.ron"),
    ),
    ("netcode.ron", include_str!("../profiles/netcode.ron")),
    ("perf.ron", include_str!("../profiles/perf.ron")),
    (
        "render_debug.ron",
        include_str!("../profiles/render_debug.ron"),
    ),
];

/// Reads one profile file.
pub fn parse_profile(text: &str) -> Result<ToolProfile, String> {
    let profile: ToolProfile = ron::from_str(text).map_err(|e| e.to_string())?;
    profile.validate()?;
    Ok(profile)
}

/// The engine's built-in profiles.
pub fn built_in_profiles() -> Vec<ToolProfile> {
    BUILT_IN
        .iter()
        .map(|(name, text)| {
            // Checked by this module's tests, so a built-in file always reads.
            parse_profile(text).unwrap_or_else(|e| panic!("built-in profile {name}: {e}"))
        })
        .collect()
}

/// The built-in profiles with the project's own from `<root>/tools/profiles/*.ron` added or put
/// in place of a built-in one with the same id, sorted by id, with what did not read.
pub fn load_profiles(root: &Path) -> (Vec<ToolProfile>, Vec<String>) {
    let mut profiles = built_in_profiles();
    let mut problems = Vec::new();
    let mut files: Vec<_> = fs::read_dir(root.join(PROJECT_PROFILES_DIR))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "ron") && p.is_file())
        .collect();
    files.sort();
    let mut seen: Vec<String> = Vec::new();
    for path in files {
        let parsed = fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| parse_profile(&text));
        match parsed {
            Ok(profile) if seen.contains(&profile.id) => problems.push(format!(
                "{}: profile `{}` is already in another file",
                path.display(),
                profile.id
            )),
            Ok(profile) => {
                seen.push(profile.id.clone());
                profiles.retain(|p| p.id != profile.id);
                profiles.push(profile);
            }
            Err(e) => problems.push(format!("{}: {e}", path.display())),
        }
    }
    profiles.sort_by(|a, b| a.id.cmp(&b.id));
    (profiles, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_set_reads() {
        let ids: Vec<String> = built_in_profiles().into_iter().map(|p| p.id).collect();
        assert_eq!(
            ids,
            [
                "content",
                "core_debug",
                "editor_assist",
                "gameplay_debug",
                "netcode",
                "perf",
                "render_debug"
            ]
        );
        for (name, text) in BUILT_IN {
            let profile = parse_profile(text).unwrap();
            assert_eq!(format!("{}.ron", profile.id), name);
        }
    }

    #[test]
    fn a_project_adds_and_replaces_profiles() {
        let root = std::env::temp_dir().join(format!("euc_mcp_profiles_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join(PROJECT_PROFILES_DIR);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("a.ron"),
            r#"ToolProfile(id: "maps", summary: "Maps only", include: ["tilemap_*"])"#,
        )
        .unwrap();
        fs::write(
            dir.join("b.ron"),
            r#"ToolProfile(id: "perf", summary: "Mine", include: ["mem_*"])"#,
        )
        .unwrap();
        fs::write(dir.join("c.ron"), "ToolProfile(").unwrap();
        fs::write(
            dir.join("d.ron"),
            r#"ToolProfile(id: "maps", summary: "Again", include: ["*"])"#,
        )
        .unwrap();
        let (profiles, problems) = load_profiles(&root);
        assert_eq!(profiles.len(), 8);
        assert_eq!(
            profiles.iter().find(|p| p.id == "maps").unwrap().summary,
            "Maps only"
        );
        assert_eq!(
            profiles.iter().find(|p| p.id == "perf").unwrap().summary,
            "Mine"
        );
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[1].contains("already"));
        fs::remove_dir_all(&root).unwrap();
    }
}
