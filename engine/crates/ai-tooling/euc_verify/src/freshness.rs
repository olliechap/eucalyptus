//! The `DocFreshness` gate's agent-surface check (VER-27): each module spec's "Agent surface"
//! table against engine-mcp's catalogue export (`catalogue.json`).
//!
//! [`spec_surfaces`] reads the first backticked tool name of each row of the tables under a
//! spec's `## Agent surface` heading. Specs written before EMCP-D9 name tools with dots
//! (`ecs.query`); the catalogue names them with underscores (`ecs_query`), so a dot reads as an
//! underscore. [`check_surfaces`] then finds the tools a spec names that the catalogue lacks,
//! and the catalogue's tools that no spec names.
//!
//! Most specs' tables are design written ahead of the code, so both lists are long today. A
//! checked-in [`FreshnessBaseline`] (`verify/doc_freshness.ron`) holds the gaps known when it was
//! last rewritten: the gate fails on a gap it does not list (a new row naming a tool that does not
//! exist, a tool renamed or dropped while a spec still names it, a new tool no spec names) and on
//! a listed gap that has closed, so the list only shrinks.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::VerifyError;

/// The tools one module spec's agent-surface tables name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpecSurface {
    /// The spec's path under the modules folder, with `/`: `core/ecs.md`.
    pub spec: String,
    /// Each tool name, as the catalogue spells it, with the 1-based line it is on.
    pub tools: Vec<(String, usize)>,
}

/// A spelling of a tool name as the catalogue writes it: `ecs.query` → `ecs_query`.
pub fn catalogue_name(name: &str) -> String {
    name.replace('.', "_")
}

/// The first backticked name in a table row's first cell, when it looks like a tool:
/// lower-case letters, digits and `_`, with a `.` or `_` after the namespace.
fn row_tool(line: &str) -> Option<String> {
    let cell = line.trim().strip_prefix('|')?.split('|').next()?;
    let start = cell.find('`')? + 1;
    let len = cell[start..].find('`')?;
    let name = &cell[start..start + len];
    let ok = !name.is_empty()
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
        && name.contains(['.', '_']);
    ok.then(|| catalogue_name(name))
}

/// The tools named in the tables under `## Agent surface` in one spec's text, in order.
pub fn surface_tools(text: &str) -> Vec<(String, usize)> {
    let mut tools = Vec::new();
    let mut inside = false;
    let mut fence = false;
    for (index, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        if let Some(heading) = line.strip_prefix("## ") {
            inside = heading.trim() == "Agent surface";
            continue;
        }
        if inside && let Some(tool) = row_tool(line) {
            tools.push((tool, index + 1));
        }
    }
    tools
}

/// Every module spec under `modules_dir` (`docs/game-engine/modules`) with an agent-surface
/// table, sorted by path.
pub fn spec_surfaces(modules_dir: &Path) -> Result<Vec<SpecSurface>, VerifyError> {
    let mut files = Vec::new();
    collect_markdown(modules_dir, &mut files)?;
    files.sort();
    let mut surfaces = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).map_err(|e| VerifyError::io(&file, e))?;
        let tools = surface_tools(&text);
        if tools.is_empty() {
            continue;
        }
        let spec = file
            .strip_prefix(modules_dir)
            .unwrap_or(&file)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        surfaces.push(SpecSurface { spec, tools });
    }
    Ok(surfaces)
}

fn collect_markdown(dir: &Path, out: &mut Vec<std::path::PathBuf>) -> Result<(), VerifyError> {
    let entries = std::fs::read_dir(dir).map_err(|e| VerifyError::io(dir, e))?;
    for entry in entries {
        let entry = entry.map_err(|e| VerifyError::io(dir, e))?;
        let path = entry.path();
        if path.is_dir() {
            collect_markdown(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
    Ok(())
}

/// Every tool name in a catalogue export.
pub fn catalogue_tools(catalogue: &Value) -> BTreeSet<String> {
    catalogue["namespaces"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|namespace| namespace["tools"].as_array().into_iter().flatten())
        .filter_map(|tool| tool["name"].as_str().map(str::to_string))
        .collect()
}

/// The gaps the gate accepts, read from `verify/doc_freshness.ron`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FreshnessBaseline {
    /// By spec: tools its agent-surface table names that the catalogue does not have yet.
    pub unbuilt: BTreeMap<String, BTreeSet<String>>,
    /// Catalogue tools that no spec's agent-surface table names yet.
    pub undocumented: BTreeSet<String>,
}

impl FreshnessBaseline {
    /// Reads a baseline; a missing file is an empty one.
    pub fn load(path: &Path) -> Result<Self, VerifyError> {
        match std::fs::read_to_string(path) {
            Ok(text) => ron::from_str(&text).map_err(|e| VerifyError::parse(path, e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(VerifyError::io(path, e)),
        }
    }

    /// The baseline that accepts exactly the gaps found now.
    pub fn from_gaps(gaps: &Gaps) -> Self {
        let mut unbuilt: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (spec, tool, _) in &gaps.unbuilt {
            unbuilt
                .entry(spec.clone())
                .or_default()
                .insert(tool.clone());
        }
        Self {
            unbuilt,
            undocumented: gaps.undocumented.clone(),
        }
    }

    /// The baseline as RON, with a header saying what it is.
    pub fn to_ron(&self) -> String {
        let body = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .expect("a baseline serialises");
        format!(
            "// The DocFreshness gate's known gaps between the module specs' \"Agent surface\" tables and\n\
             // engine-mcp's catalogue export (VER-27). `unbuilt`: tools a spec names that the catalogue\n\
             // does not have yet (most are design ahead of the code). `undocumented`: catalogue tools no\n\
             // spec's table names. euc_verify's tests/doc_freshness.rs fails on a gap not listed here and\n\
             // on a listed gap that has closed. Rewrite with\n\
             // `EUC_BLESS=1 cargo test -p euc_verify --test doc_freshness`, and review the diff: an entry\n\
             // added is drift.\n{body}\n"
        )
    }
}

/// Every gap between the specs and the catalogue, before the baseline.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gaps {
    /// `(spec, tool, line)`: a spec names a tool the catalogue lacks.
    pub unbuilt: Vec<(String, String, usize)>,
    /// Catalogue tools no spec names.
    pub undocumented: BTreeSet<String>,
}

/// Why the gate fails, one line each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FreshnessFailure {
    /// A spec's table names a tool that is not in the catalogue, and the baseline does not
    /// list it.
    NotInCatalogue {
        spec: String,
        tool: String,
        line: usize,
    },
    /// A catalogue tool no spec names, not listed in the baseline.
    Undocumented { tool: String },
    /// A baseline entry whose gap has closed (or whose spec no longer names the tool).
    Stale { entry: String },
}

impl fmt::Display for FreshnessFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FreshnessFailure::NotInCatalogue { spec, tool, line } => write!(
                f,
                "{spec}:{line}: the agent-surface table names `{tool}`, which catalogue.json does \
                 not have; fix the name, or, for a tool still to be built, add it to the baseline \
                 (EUC_BLESS=1)"
            ),
            FreshnessFailure::Undocumented { tool } => write!(
                f,
                "`{tool}` is in catalogue.json but in no module spec's agent-surface table; add a \
                 row to its module's spec, or accept it with EUC_BLESS=1"
            ),
            FreshnessFailure::Stale { entry } => write!(
                f,
                "{entry} is in the baseline but is no longer a gap; take it off (EUC_BLESS=1)"
            ),
        }
    }
}

/// The gaps between `specs` and the catalogue's `tools`.
pub fn find_gaps(specs: &[SpecSurface], tools: &BTreeSet<String>) -> Gaps {
    let mut gaps = Gaps::default();
    let mut named = BTreeSet::new();
    for spec in specs {
        for (tool, line) in &spec.tools {
            named.insert(tool.clone());
            if !tools.contains(tool) {
                gaps.unbuilt.push((spec.spec.clone(), tool.clone(), *line));
            }
        }
    }
    gaps.undocumented = tools.difference(&named).cloned().collect();
    gaps
}

/// Everything that fails the gate against `baseline`; empty when it passes.
pub fn check_surfaces(
    specs: &[SpecSurface],
    tools: &BTreeSet<String>,
    baseline: &FreshnessBaseline,
) -> Vec<FreshnessFailure> {
    let gaps = find_gaps(specs, tools);
    let mut failures = Vec::new();
    let mut seen: BTreeSet<(&str, &str)> = BTreeSet::new();
    for (spec, tool, line) in &gaps.unbuilt {
        seen.insert((spec, tool));
        let listed = baseline.unbuilt.get(spec).is_some_and(|t| t.contains(tool));
        if !listed {
            failures.push(FreshnessFailure::NotInCatalogue {
                spec: spec.clone(),
                tool: tool.clone(),
                line: *line,
            });
        }
    }
    for tool in gaps.undocumented.difference(&baseline.undocumented) {
        failures.push(FreshnessFailure::Undocumented { tool: tool.clone() });
    }
    for (spec, listed) in &baseline.unbuilt {
        for tool in listed {
            if !seen.contains(&(spec.as_str(), tool.as_str())) {
                failures.push(FreshnessFailure::Stale {
                    entry: format!("unbuilt `{tool}` in {spec}"),
                });
            }
        }
    }
    for tool in baseline.undocumented.difference(&gaps.undocumented) {
        failures.push(FreshnessFailure::Stale {
            entry: format!("undocumented `{tool}`"),
        });
    }
    failures
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SPEC: &str = "# Thing\n\n## Agent surface\n\nRegistered under `thing.`.\n\n\
| Command | Input | Output | Side effects |\n|---|---|---|---|\n\
| `thing.list` | — | `[x]` | None |\n| `thing_get` (built) | `{id}` | `{x}` | None |\n\
| Plain words | — | — | None |\n\n```\n| `thing.fenced` | | | |\n```\n\n\
## Data formats\n\n| `thing.elsewhere` | | | |\n";

    #[test]
    fn rows_under_the_agent_surface_heading_name_tools_as_the_catalogue_spells_them() {
        let tools: Vec<String> = surface_tools(SPEC).into_iter().map(|(t, _)| t).collect();
        assert_eq!(tools, ["thing_list", "thing_get"]);
        assert_eq!(surface_tools(SPEC)[0].1, 9);
    }

    fn specs() -> Vec<SpecSurface> {
        vec![SpecSurface {
            spec: "core/thing.md".into(),
            tools: surface_tools(SPEC),
        }]
    }

    #[test]
    fn a_table_naming_a_tool_not_in_the_catalogue_fails() {
        let catalogue = json!({"namespaces": [{"name": "thing", "tools": [
            {"name": "thing_get"}, {"name": "thing_list"}, {"name": "thing_extra"},
        ]}]});
        let tools = catalogue_tools(&catalogue);
        // thing_extra is in no table.
        let failures = check_surfaces(&specs(), &tools, &FreshnessBaseline::default());
        assert_eq!(
            failures,
            [FreshnessFailure::Undocumented {
                tool: "thing_extra".into()
            }]
        );
        // Drop thing_list from the catalogue: the spec now names a missing tool.
        let tools: BTreeSet<String> = ["thing_get".to_string()].into();
        let failures = check_surfaces(&specs(), &tools, &FreshnessBaseline::default());
        assert!(matches!(
            failures.as_slice(),
            [FreshnessFailure::NotInCatalogue { spec, tool, line: 9 }]
                if spec == "core/thing.md" && tool == "thing_list"
        ));
        assert!(failures[0].to_string().contains("core/thing.md:9"));
    }

    #[test]
    fn the_baseline_accepts_known_gaps_and_fails_closed_ones() {
        let tools: BTreeSet<String> = ["thing_get".to_string(), "thing_new".to_string()].into();
        let gaps = find_gaps(&specs(), &tools);
        let baseline = FreshnessBaseline::from_gaps(&gaps);
        assert!(check_surfaces(&specs(), &tools, &baseline).is_empty());
        let text = baseline.to_ron();
        assert_eq!(ron::from_str::<FreshnessBaseline>(&text).unwrap(), baseline);
        // thing_list gets built and thing_new documented: both entries are stale.
        let built: BTreeSet<String> = ["thing_get", "thing_list"]
            .into_iter()
            .map(String::from)
            .collect();
        let failures = check_surfaces(&specs(), &built, &baseline);
        assert_eq!(failures.len(), 2, "{failures:?}");
        assert!(failures
            .iter()
            .all(|f| matches!(f, FreshnessFailure::Stale { .. })));
    }
}
