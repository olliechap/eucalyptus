//! `tasks_*`: the task board people and agents share.

use std::path::Path;

use mer_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use mer_agents::{Task, TaskChange, TaskKind, TaskState, TaskStore};
use serde_json::{json, Value};

/// The task board in `<project>/.eucalyptus/tasks/`. Agents can move tasks up to `review`;
/// a person marks them `done` in the studio.
pub struct TaskSurface {
    store: TaskStore,
}

impl TaskSurface {
    pub fn new(root: &Path) -> Self {
        Self {
            store: TaskStore::for_project(root),
        }
    }

    fn get(&self, id: u64) -> Result<Task, ToolError> {
        self.store.get(id).map_err(io)?.ok_or_else(|| {
            ToolError::not_found(format!("task {id}"), "Call tasks_list to see the board.")
        })
    }
}

fn io(err: std::io::Error) -> ToolError {
    ToolError::failed(format!("task board: {err}"))
}

fn task_json(task: &Task) -> Value {
    serde_json::to_value(task).unwrap_or(Value::Null)
}

/// States an agent may set. `done` is left to a person.
const AGENT_STATES: [&str; 4] = ["todo", "in_progress", "review", "cancelled"];

impl AgentSurface for TaskSurface {
    fn namespace(&self) -> &'static str {
        "tasks"
    }

    fn summary(&self) -> &'static str {
        "The project's task board, shared with the people in the studio: list, read, file and update tasks."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let mut filters: Vec<&str> = TaskState::ALL.iter().map(|state| state.as_str()).collect();
        filters.extend(["open", "all"]);
        let kinds: Vec<&str> = TaskKind::ALL.iter().map(|kind| kind.as_str()).collect();
        let id = json!({ "type": "integer", "minimum": 1, "description": "The task number." });
        vec![
            ToolDesc::new(
                "tasks_list",
                "List tasks",
                "Lists tasks on the board with their state. By default only open tasks (todo, in_progress, review).",
                Permission::CatalogueRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "state": { "enum": filters, "default": "open" }
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "tasks_get",
                "Read a task",
                "Returns one task: title, intent (what done looks like), kind, state, and its history of notes.",
                Permission::CatalogueRead,
            )
            .input(json!({
                "type": "object",
                "properties": { "id": id },
                "required": ["id"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "tasks_create",
                "File a task",
                "Adds a task to the board in the todo state, for work you found but should not do now.",
                Permission::TaskWrite,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "minLength": 1, "maxLength": 200 },
                    "intent": { "type": "string", "description": "What should be true when it is done." },
                    "kind": { "enum": kinds, "default": "feature" }
                },
                "required": ["title"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "tasks_update",
                "Update a task",
                "Moves a task to a new state and/or adds a note. Set in_progress when you start and review when you finish, with a note on what changed and how to check it. Only a person can mark a task done.",
                Permission::TaskWrite,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "id": id,
                    "state": { "enum": AGENT_STATES },
                    "note": { "type": "string", "maxLength": 4000 },
                    "title": { "type": "string", "minLength": 1, "maxLength": 200 },
                    "intent": { "type": "string" }
                },
                "required": ["id"],
                "additionalProperties": false
            })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        ctx: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let value = match tool {
            "tasks_list" => {
                let filter = args.str("state").unwrap_or("open");
                let tasks: Vec<Value> = self
                    .store
                    .list()
                    .map_err(io)?
                    .iter()
                    .filter(|task| match filter {
                        "all" => true,
                        "open" => task.state.is_open(),
                        name => task.state.as_str() == name,
                    })
                    .map(|task| {
                        json!({
                            "id": task.id,
                            "title": task.title,
                            "kind": task.kind.as_str(),
                            "state": task.state.as_str(),
                            "notes": task.notes.len(),
                            "updated_ms": task.updated_ms
                        })
                    })
                    .collect();
                json!({ "count": tasks.len(), "tasks": tasks })
            }
            "tasks_get" => task_json(&self.get(args.required_u64("id")?)?),
            "tasks_create" => {
                let kind = args
                    .str("kind")
                    .and_then(TaskKind::parse)
                    .unwrap_or_default();
                let task = self
                    .store
                    .create(
                        args.required_str("title")?,
                        args.str("intent").unwrap_or(""),
                        kind,
                        &ctx.client,
                    )
                    .map_err(io)?;
                task_json(&task)
            }
            "tasks_update" => {
                let id = args.required_u64("id")?;
                self.get(id)?;
                let change = TaskChange {
                    state: args.str("state").and_then(TaskState::parse),
                    note: args.str("note").map(str::to_string),
                    title: args.str("title").map(str::to_string),
                    intent: args.str("intent").map(str::to_string),
                };
                let task = self
                    .store
                    .apply(id, &ctx.client, change)
                    .map_err(io)?
                    .ok_or_else(|| ToolError::not_found(format!("task {id}"), "It was removed."))?;
                task_json(&task)
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mer_agent_surface::{Grants, Registry};

    #[test]
    fn agents_file_work_and_move_it_to_review_but_not_done() {
        let root = std::env::temp_dir().join(format!("mer_task_surface_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut registry = Registry::new(Grants::all());
        registry.register(TaskSurface::new(&root)).unwrap();
        let ctx = CallContext::new("claude-code");
        let mut call =
            |tool: &str, args: Value| registry.call(tool, &args, &ctx).map(|out| out.value);
        let created = call(
            "tasks_create",
            json!({ "title": "Spin the box", "kind": "feature" }),
        )
        .unwrap();
        assert_eq!(created["id"], 1);
        assert_eq!(created["created_by"], "claude-code");
        let moved = call(
            "tasks_update",
            json!({ "id": 1, "state": "review", "note": "Added a spin system." }),
        )
        .unwrap();
        assert_eq!(moved["state"], "review");
        assert_eq!(moved["notes"][0]["text"], "Added a spin system.");
        let done = call("tasks_update", json!({ "id": 1, "state": "done" })).unwrap_err();
        assert!(matches!(done, ToolError::InvalidInput { ref pointer, .. } if pointer == "/state"));
        let open = call("tasks_list", json!({})).unwrap();
        assert_eq!(open["count"], 1);
        let finished = call("tasks_list", json!({ "state": "done" })).unwrap();
        assert_eq!(finished["count"], 0);
        assert!(matches!(
            call("tasks_get", json!({ "id": 7 })),
            Err(ToolError::NotFound { .. })
        ));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
