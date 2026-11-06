//! The module catalogue: what each spec under `docs/game-engine/modules/` says about itself.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub use euc_reflect::settings::files::MODULES_DIR;

/// One module spec, read from `docs/game-engine/modules/<group>/<name>.md`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleSpec {
    /// The file stem: `engine-mcp`.
    pub name: String,
    /// From the first heading, without the crate: `Engine MCP`.
    pub title: String,
    /// The folder: `ai-tooling`.
    pub group: String,
    /// The spec file, relative to the project root.
    pub path: PathBuf,
    /// From the field table: `L6 Tooling`.
    pub layer: String,
    /// Crate names in the `Crate(s)` row: `["euc_engine_mcp"]`.
    pub crates: Vec<String>,
    /// From the field table: `P1 (v1), v2 by P4, v3 by P7`.
    pub phase: String,
    /// Every **Done** paragraph of the implementation status, in order, separated by a blank
    /// line: the **Done.** paragraph as it stands, and each labelled one (`**Done (input, NETC-02,
    /// review).**`) as `input, NETC-02, review: ...`.
    pub done: String,
    /// The **Still to do.** paragraph of the implementation status.
    pub todo: String,
    /// Every `## ` heading, in order.
    pub sections: Vec<String>,
    /// Every heading below the title (`##`, `###` and deeper), in order.
    pub headings: Vec<String>,
}

impl ModuleSpec {
    pub fn parse(group: &str, name: &str, path: PathBuf, text: &str) -> Self {
        let mut spec = ModuleSpec {
            name: name.to_string(),
            group: group.to_string(),
            path,
            ..ModuleSpec::default()
        };
        let mut in_status = false;
        for line in text.lines() {
            if line.starts_with("##") {
                let heading = line.trim_start_matches('#').trim();
                if !heading.is_empty() {
                    spec.headings.push(heading.to_string());
                }
            }
            if let Some(title) = line.strip_prefix("# ") {
                if spec.title.is_empty() {
                    spec.title = title.split(" (").next().unwrap_or(title).trim().to_string();
                }
            } else if let Some(section) = line.strip_prefix("## ") {
                in_status = section.trim() == "Implementation status";
                spec.sections.push(section.trim().to_string());
            } else if let Some((field, value)) = table_row(line) {
                match field {
                    "Layer" => spec.layer = value.to_string(),
                    "Crate(s)" => spec.crates = crate_names(value),
                    "Phase first needed" => spec.phase = value.to_string(),
                    _ => {}
                }
            } else if in_status {
                if let Some(done) = done_paragraph(line) {
                    if !spec.done.is_empty() {
                        spec.done.push_str("\n\n");
                    }
                    spec.done.push_str(&done);
                } else if let Some(todo) = line.strip_prefix("**Still to do.**") {
                    spec.todo = todo.trim().to_string();
                }
            }
        }
        spec
    }

    /// False when the spec says the module is not started.
    pub fn started(&self) -> bool {
        !self.done.is_empty() && !self.done.starts_with("Not started")
    }
}

/// Reads every spec under `<root>/docs/game-engine/modules`, sorted by group then name.
pub fn load_modules(root: &Path) -> io::Result<Vec<ModuleSpec>> {
    let dir = root.join(MODULES_DIR);
    let mut specs = Vec::new();
    for group in sorted_entries(&dir)? {
        if !group.is_dir() {
            continue;
        }
        let group_name = file_name(&group);
        for file in sorted_entries(&group)? {
            if file.extension().and_then(|ext| ext.to_str()) != Some("md") {
                continue;
            }
            let text = fs::read_to_string(&file)?;
            let stem = file
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default();
            let relative = Path::new(MODULES_DIR)
                .join(&group_name)
                .join(file_name(&file));
            specs.push(ModuleSpec::parse(&group_name, stem, relative, &text));
        }
    }
    Ok(specs)
}

fn sorted_entries(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    entries.sort();
    Ok(entries)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_string()
}

/// `**Done.** A server.` gives `A server.`; `**Done (input, NETC-02).** A buffer.` gives
/// `input, NETC-02: A buffer.`. Any other line gives `None`.
fn done_paragraph(line: &str) -> Option<String> {
    if let Some(rest) = line.strip_prefix("**Done.**") {
        return Some(rest.trim().to_string());
    }
    let rest = line.strip_prefix("**Done (")?;
    let (label, body) = rest.split_once(").**")?;
    Some(format!("{}: {}", label.trim(), body.trim()))
}

/// `| Layer | L6 Tooling |` gives `("Layer", "L6 Tooling")`.
fn table_row(line: &str) -> Option<(&str, &str)> {
    let cells: Vec<&str> = line
        .trim()
        .strip_prefix('|')?
        .strip_suffix('|')?
        .split('|')
        .map(str::trim)
        .collect();
    match cells.as_slice() {
        [field, value] => Some((field, value)),
        _ => None,
    }
}

/// The back-quoted names that start with `euc_`, in order.
fn crate_names(cell: &str) -> Vec<String> {
    cell.split('`')
        .skip(1)
        .step_by(2)
        .filter(|name| name.starts_with("euc_"))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = "# Engine MCP (`euc_engine_mcp`)\n\n| Field | Value |\n|---|---|\n| Group | ai-tooling |\n| Layer | L6 Tooling |\n| Crate(s) | `euc_agent_surface` (types), `euc_engine_mcp` (server) |\n| Phase first needed | P1 (v1) |\n\n## Implementation status\n\n**Done.** A server.\n\n**Still to do.** Tokens.\n\n## Purpose and scope\n\n**Done.** Not this one.\n";

    #[test]
    fn parses_the_header_and_status() {
        let spec = ModuleSpec::parse("ai-tooling", "engine-mcp", PathBuf::from("x.md"), SPEC);
        assert_eq!(spec.title, "Engine MCP");
        assert_eq!(spec.layer, "L6 Tooling");
        assert_eq!(spec.crates, ["euc_agent_surface", "euc_engine_mcp"]);
        assert_eq!(spec.phase, "P1 (v1)");
        assert_eq!(spec.done, "A server.");
        assert_eq!(spec.todo, "Tokens.");
        assert_eq!(
            spec.sections,
            ["Implementation status", "Purpose and scope"]
        );
        assert_eq!(spec.headings, spec.sections);
        assert!(spec.started());
        let empty = ModuleSpec::parse(
            "x",
            "y",
            PathBuf::new(),
            "## Implementation status\n**Done.** Not started.\n",
        );
        assert!(!empty.started());
    }

    #[test]
    fn reads_every_done_paragraph() {
        let text = "## Implementation status\n\n**Done.** Clock sync (NETC-01).\n\n**Done (input pipeline, NETC-02, review).** A jitter buffer.\n\nMore about it.\n\n**Done (phase 3).** Rewind.\n\n**Still to do.** Prediction.\n\n## Purpose and scope\n\n**Done (elsewhere).** Not status.\n";
        let spec = ModuleSpec::parse("networking", "netcode", PathBuf::new(), text);
        assert_eq!(
            spec.done,
            "Clock sync (NETC-01).\n\ninput pipeline, NETC-02, review: A jitter buffer.\n\nphase 3: Rewind."
        );
        assert_eq!(spec.todo, "Prediction.");
        assert!(spec.started());
    }

    #[test]
    fn loads_the_engine_specs() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let specs = load_modules(&root).unwrap();
        assert!(specs.len() >= 50, "found {} specs", specs.len());
        let mcp = specs.iter().find(|spec| spec.name == "engine-mcp").unwrap();
        assert_eq!(mcp.group, "ai-tooling");
        assert!(mcp.crates.contains(&"euc_engine_mcp".to_string()));
        assert!(
            specs.iter().all(|spec| !spec.done.is_empty()),
            "every spec has a status"
        );
    }
}
