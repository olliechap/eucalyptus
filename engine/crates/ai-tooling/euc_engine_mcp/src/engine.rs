//! `engine_*`: what the engine is, what it has built, and what is still to do.

use std::path::{Path, PathBuf};

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_agents::{TaskState, TaskStore};
use euc_knowledge::{load_modules, ModuleSpec, MODULES_DIR};
use serde_json::{json, Value};

/// Engine status and the module catalogue, read from the specs in `docs/game-engine/modules/`.
pub struct EngineSurface {
    root: PathBuf,
}

impl EngineSurface {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    fn modules(&self) -> Result<Vec<ModuleSpec>, ToolError> {
        load_modules(&self.root).map_err(|err| {
            ToolError::not_found(
                format!("module specs in {MODULES_DIR}"),
                format!(
                    "The server's project root is {}. ({err})",
                    self.root.display()
                ),
            )
        })
    }

    fn status(&self) -> Value {
        let modules = load_modules(&self.root).unwrap_or_default();
        let started = modules.iter().filter(|spec| spec.started()).count();
        let tasks = TaskStore::for_project(&self.root)
            .list()
            .unwrap_or_default();
        let count = |state: TaskState| tasks.iter().filter(|task| task.state == state).count();
        json!({
            "engine": "Eucalyptus",
            "version": env!("CARGO_PKG_VERSION"),
            "project": self.root.display().to_string(),
            "modules": {
                "total": modules.len(),
                "started": started,
                "not_started": modules.len() - started
            },
            "games": self.games(),
            "tasks": {
                "todo": count(TaskState::Todo),
                "in_progress": count(TaskState::InProgress),
                "review": count(TaskState::Review)
            },
            "next": "engine_modules shows what each module has built; asset_list finds assets; tasks_list shows the board."
        })
    }

    /// Game plugin crates under `engine/games/`.
    fn games(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.root.join("engine/games")) else {
            return Vec::new();
        };
        let mut games: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().join("Cargo.toml").is_file())
            .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
            .collect();
        games.sort();
        games
    }
}

impl AgentSurface for EngineSurface {
    fn namespace(&self) -> &'static str {
        "engine"
    }

    fn summary(&self) -> &'static str {
        "Engine status and the module catalogue: what each module has built and what is still to do."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "engine_status",
                "Engine status",
                "Summarises the engine and this project: version, how many modules are started, the games, and the open tasks. Call it first.",
                Permission::CatalogueRead,
            ),
            ToolDesc::new(
                "engine_modules",
                "List engine modules",
                "Lists the engine modules from their specs: group, layer, crates, whether work has started, and the first thing still to do.",
                Permission::CatalogueRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "group": { "type": "string", "description": "Only this group, such as `core` or `rendering`." },
                    "started": { "type": "boolean", "description": "Only modules that have (true) or have not (false) been started." }
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "engine_module",
                "Read a module",
                "Returns one module's spec summary: crates, phase, the full done and still-to-do status, its sections, and the spec path to read for detail.",
                Permission::CatalogueRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "The module name from engine_modules, such as `ecs` or `engine-mcp`." }
                },
                "required": ["name"],
                "additionalProperties": false
            })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        match tool {
            "engine_status" => Ok(self.status().into()),
            "engine_modules" => {
                let group = args.str("group");
                let started = args.bool("started");
                let modules: Vec<Value> = self
                    .modules()?
                    .iter()
                    .filter(|spec| group.is_none_or(|group| spec.group == group))
                    .filter(|spec| started.is_none_or(|started| spec.started() == started))
                    .map(|spec| {
                        json!({
                            "name": spec.name,
                            "title": spec.title,
                            "group": spec.group,
                            "layer": spec.layer,
                            "crates": spec.crates,
                            "started": spec.started(),
                            "next": first_sentence(&spec.todo)
                        })
                    })
                    .collect();
                Ok(json!({ "count": modules.len(), "modules": modules }).into())
            }
            "engine_module" => {
                let name = args.required_str("name")?;
                let modules = self.modules()?;
                let Some(spec) = modules.iter().find(|spec| spec.name == name) else {
                    let names: Vec<&str> = modules.iter().map(|spec| spec.name.as_str()).collect();
                    return Err(ToolError::not_found(
                        format!("module `{name}`"),
                        format!("Modules: {}.", names.join(", ")),
                    ));
                };
                Ok(json!({
                    "name": spec.name,
                    "title": spec.title,
                    "group": spec.group,
                    "layer": spec.layer,
                    "crates": spec.crates,
                    "phase": spec.phase,
                    "started": spec.started(),
                    "done": spec.done,
                    "todo": spec.todo,
                    "sections": spec.sections,
                    "path": spec.path.to_string_lossy().replace('\\', "/")
                })
                .into())
            }
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
    }
}

/// Up to the first full stop, capped at 160 characters.
fn first_sentence(text: &str) -> String {
    let end = text.find(". ").map(|at| at + 1).unwrap_or(text.len());
    let sentence = &text[..end];
    if sentence.chars().count() > 160 {
        let cut: String = sentence.chars().take(157).collect();
        format!("{cut}...")
    } else {
        sentence.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface() -> EngineSurface {
        EngineSurface::new(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.."))
    }

    fn call(tool: &str, args: Value) -> Result<Value, ToolError> {
        surface()
            .call(tool, Args(&args), &CallContext::new("test"))
            .map(|out| out.value)
    }

    #[test]
    fn status_counts_modules_and_lists_the_games() {
        let status = call("engine_status", json!({})).unwrap();
        assert!(status["modules"]["total"].as_u64().unwrap() >= 50);
        assert!(status["modules"]["started"].as_u64().unwrap() > 0);
        // Every game folder is listed; the engine repository itself may hold none.
        let games: Vec<String> = status["games"]
            .as_array()
            .unwrap()
            .iter()
            .map(|game| game.as_str().unwrap().to_string())
            .collect();
        assert_eq!(games, surface().games());
    }

    #[test]
    fn modules_filter_and_detail() {
        let core = call("engine_modules", json!({ "group": "core" })).unwrap();
        let names: Vec<&str> = core["modules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"ecs"));
        assert!(names.iter().all(|name| !name.contains("render")));
        let ecs = call("engine_module", json!({ "name": "ecs" })).unwrap();
        assert_eq!(ecs["crates"][0], "euc_ecs");
        assert_eq!(ecs["path"], "docs/game-engine/modules/core/ecs.md");
        assert!(ecs["sections"].as_array().unwrap().len() > 5);
        let missing = call("engine_module", json!({ "name": "warp-drive" })).unwrap_err();
        assert!(missing.to_string().contains("Modules: "));
    }

    #[test]
    fn sentences_are_short() {
        assert_eq!(first_sentence("One. Two."), "One.");
        assert_eq!(first_sentence("No stop"), "No stop");
        assert_eq!(first_sentence(&"x".repeat(200)).chars().count(), 160);
    }
}
