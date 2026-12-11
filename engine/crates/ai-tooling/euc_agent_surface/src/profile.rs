//! Tool profiles (MCP-12): named subsets of the catalogue a client lists, so a model's context
//! holds the tools one kind of task needs, not every tool (EMCP-D7).
//!
//! A profile names tools by pattern: a whole name (`physics_raycast`), a namespace and `_*`
//! (`ecs_*`), or `*` for every tool. A tool is in the profile when an `include` pattern names it
//! and no `exclude` pattern does. The registry's discovery tools (`surface_*`) are always
//! listed, so a client can still find the rest. A profile shapes the list only: grants and
//! tokens decide what a client may call, and a call to a tool outside the profile runs as
//! before.

use serde::{Deserialize, Serialize};

/// A named subset of the catalogue: `ToolProfile(id: "gameplay_debug", include: ["ecs_*"])`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolProfile {
    /// Lower-case letters, digits and `_`, such as `gameplay_debug`.
    pub id: String,
    /// One line on what kind of task it is for.
    pub summary: String,
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
}

impl ToolProfile {
    /// Whether `tool` is in the profile.
    pub fn includes(&self, tool: &str) -> bool {
        self.include.iter().any(|p| matches(p, tool))
            && !self.exclude.iter().any(|p| matches(p, tool))
    }

    /// Checks the id and patterns: a pattern is a tool name, `<namespace>_*` or `*`.
    pub fn validate(&self) -> Result<(), String> {
        let id_ok = !self.id.is_empty()
            && self.id.starts_with(|c: char| c.is_ascii_lowercase())
            && self
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !id_ok {
            return Err(format!(
                "profile id `{}` must be lower-case letters, digits and `_`, starting with a letter",
                self.id
            ));
        }
        if self.include.is_empty() {
            return Err(format!("profile `{}` includes nothing", self.id));
        }
        for pattern in self.include.iter().chain(&self.exclude) {
            let body = pattern.strip_suffix("_*").unwrap_or(pattern);
            let ok = pattern == "*"
                || (!body.is_empty()
                    && body
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'));
            if !ok {
                return Err(format!(
                    "profile `{}`: `{pattern}` is not a tool name, `<namespace>_*` or `*`",
                    self.id
                ));
            }
        }
        Ok(())
    }

    /// The patterns that name no tool of `tools`: a profile that names a tool the catalogue
    /// lacks has a typo or an out-of-date entry.
    pub fn unmatched<'a>(&'a self, tools: &[&str]) -> Vec<&'a str> {
        self.include
            .iter()
            .chain(&self.exclude)
            .filter(|p| !tools.iter().any(|t| matches(p, t)))
            .map(String::as_str)
            .collect()
    }
}

fn matches(pattern: &str, tool: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => tool.starts_with(prefix),
        None => pattern == tool,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(include: &[&str], exclude: &[&str]) -> ToolProfile {
        ToolProfile {
            id: "gameplay_debug".into(),
            summary: "Debug gameplay".into(),
            include: include.iter().map(|s| s.to_string()).collect(),
            exclude: exclude.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn patterns_name_tools_and_namespaces() {
        let p = profile(&["ecs_*", "physics_raycast"], &["ecs_despawn"]);
        p.validate().unwrap();
        assert!(p.includes("ecs_query"));
        assert!(!p.includes("ecs_despawn"));
        assert!(p.includes("physics_raycast"));
        assert!(!p.includes("physics_stats"));
        assert!(!p.includes("ecsx_query"));
        assert!(profile(&["*"], &[]).includes("anything_at_all"));
        assert_eq!(
            p.unmatched(&["ecs_query", "physics_stats"]),
            ["physics_raycast", "ecs_despawn"]
        );
    }

    #[test]
    fn bad_ids_and_patterns_are_refused() {
        assert!(profile(&[], &[]).validate().is_err());
        assert!(profile(&["ecs.*"], &[]).validate().is_err());
        assert!(profile(&["_*"], &[]).validate().is_err());
        assert!(profile(&["ecs_*"], &["Ecs"]).validate().is_err());
        let mut p = profile(&["ecs_*"], &[]);
        p.id = "Gameplay".into();
        assert!(p.validate().is_err());
    }
}
